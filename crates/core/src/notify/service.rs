//! THE SERVICE ON A CORE: the scheduler, the words a shell attached, and the three ways it is
//! driven: a shell's request, a commit that reaches the alert index, and a launch.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_vault::CommandStatus;

use super::desired::Words;
use super::outbox::{self, Ran, Runner};
use super::scheduler::{Said, Scheduler, watches};
use super::snooze::Choices;
use crate::error::Result;
use crate::handle::HandleState;
use crate::screens::ScreenCtx;

pub struct Service {
    pub scheduler: Scheduler,
    replay: std::sync::Mutex<()>,
    words: Arc<dyn Words>,
}

impl Service {
    #[must_use]
    pub fn new(words: Arc<dyn Words>) -> Self {
        Self::sharing(words, Said::default())
    }

    /// A service whose scheduler hears what the shell said through `said`, as the other cores
    /// on the phone that share it do.
    #[must_use]
    pub fn sharing(words: Arc<dyn Words>, said: Said) -> Self {
        Self {
            scheduler: Scheduler::sharing(said),
            replay: std::sync::Mutex::new(()),
            words,
        }
    }
}

struct Commands<'a> {
    state: &'a HandleState,
    zone: &'a str,
    now_ms: i64,
}

impl Runner for Commands<'_> {
    fn run(
        &self,
        name: &str,
        input: &serde_json::Value,
        key: &str,
    ) -> std::result::Result<Ran, String> {
        match self.state.command(name, input, key) {
            Ok(outcome) if outcome.status == CommandStatus::Executed || outcome.replayed => {
                Ok(Ran::Done)
            }
            Ok(outcome) => Ok(Ran::Declined(outcome.reason.unwrap_or_default())),
            Err(error) => Err(error.to_string()),
        }
    }

    fn snooze_cycle(&self, until_ms: i64) -> std::result::Result<Ran, String> {
        match self.state.snooze_cycle(self.zone, self.now_ms, until_ms) {
            Ok(true) => Ok(Ran::Done),
            Ok(false) => Ok(Ran::Declined(String::new())),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl HandleState {
    /// A screen producer changed its offer. Keep it in the one scheduler and immediately
    /// reconcile the whole desired set through the regular shell event path.
    pub(crate) fn screen_notify_offer(&self, producer: &str, offer: super::Offer) -> Result<()> {
        let service = self
            .notify
            .get()
            .ok_or_else(|| crate::error::CoreError::Unsupported {
                type_url: "centraid.core.v1.NotifyRequest".to_owned(),
            })?;
        if service.scheduler.offer(producer, offer) {
            self.notify_push();
        }
        Ok(())
    }

    /// A screen asked the OS permission through the same scheduler path as every other producer.
    pub(crate) fn screen_notify_ask(&self) -> Result<()> {
        let service = self
            .notify
            .get()
            .ok_or_else(|| crate::error::CoreError::Unsupported {
                type_url: "centraid.core.v1.NotifyRequest".to_owned(),
            })?;
        service.scheduler.ask_permission();
        self.notify_push();
        Ok(())
    }

    pub(crate) fn screen_place_cap(&self) -> usize {
        self.notify
            .get()
            .map_or(super::desired::DEFAULT_PLACE_CAP, |service| {
                service.scheduler.place_cap()
            })
    }

    pub(crate) fn screen_notify_facts(&self) -> Option<wire::NotificationsScheduled> {
        self.notify.get()?.scheduler.facts()
    }

    /// Whether notification details may be shown on the lock screen. A missing
    /// setting preserves the original default (on); any unreadable or malformed
    /// stored value is treated as off so a storage problem cannot expose titles.
    fn details_shown(&self) -> bool {
        let store = match self.device() {
            Ok(store) => store,
            Err(error) => {
                tracing::warn!(%error, "notification details preference unavailable; masking details");
                return false;
            }
        };
        let raw = match store.get(crate::device::DETAILS_KEY) {
            Ok(Some(raw)) => raw,
            Ok(None) => return true,
            Err(error) => {
                tracing::warn!(%error, "notification details preference unreadable; masking details");
                return false;
            }
        };
        let parsed = match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::warn!(%error, "notification details preference malformed; masking details");
                return false;
            }
        };
        match (
            parsed.get("v").and_then(serde_json::Value::as_u64),
            parsed.get("value").and_then(serde_json::Value::as_str),
        ) {
            (Some(1), Some("on")) => true,
            (Some(1), Some("off")) => false,
            _ => {
                tracing::warn!("notification details preference invalid; masking details");
                false
            }
        }
    }

    fn snooze_choices(&self) -> Choices {
        let stored = self
            .device()
            .ok()
            .and_then(|store| store.get(super::snooze::KEY).ok().flatten());
        Choices::read(stored.as_deref())
    }

    /// The set as it should be now: when it moved, or always when it is asked for `whole`.
    fn notify_set(
        &self,
        service: &Service,
        whole: bool,
    ) -> Result<Option<wire::ScheduleNotifications>> {
        let now = ScreenCtx::now_ms(self).unwrap_or_default();
        let owner_vault_id = self.device_vault_id();
        let details = self.details_shown();
        service.scheduler.set_details(details);
        service.scheduler.offer(
            "health",
            self.health_offer(
                &service.scheduler.zone(),
                now,
                details,
                service.words.as_ref(),
            ),
        );
        service.scheduler.set_snoozes(self.snooze_choices());
        self.with_vault(|vault| {
            if vault.self_id()?.is_none() {
                return Err(crate::error::CoreError::Unpaired);
            }
            // Repeating reminders live in the derived alert index. Advance the index
            // before reading it so a repeat remains scheduled after its first firing.
            let stale =
                vault.read(|connection| centraid_vault::alerts::has_stale(connection, now))?;
            if stale {
                vault.advance_alerts()?;
            }
            vault
                .read(|connection| {
                    let words = service.words.as_ref();
                    Ok(if whole {
                        service
                            .scheduler
                            .whole(connection, &owner_vault_id, now, words)
                            .map(Some)
                    } else {
                        service
                            .scheduler
                            .refresh(connection, &owner_vault_id, now, words)
                    })
                })
                .map_err(Into::into)
        })?
    }

    /// A shell's request: the launch, what the OS did, a batch of presses, the permission ask.
    ///
    /// # Errors
    /// A core with no notification service, or the vault's refusal.
    pub(crate) fn notify_call(
        &self,
        request: &wire::NotifyRequest,
    ) -> Result<wire::NotifyResponse> {
        use wire::notify_request::Kind as K;
        let service = self
            .notify
            .get()
            .ok_or_else(|| crate::error::CoreError::Unsupported {
                type_url: "centraid.core.v1.NotifyRequest".to_owned(),
            })?;
        let mut results = Vec::new();
        // The event stream may give the same set first. A launch learns its vault from the answer,
        // and an app opened only for a press may be gone before it hears an event.
        let whole = matches!(&request.kind, Some(K::Launched(_) | K::Presses(_)));
        match &request.kind {
            Some(K::Launched(launched)) => {
                service.scheduler.launched(launched);
                self.widget_refresh(service);
            }
            Some(K::Scheduled(scheduled)) => {
                let before = service.scheduler.facts();
                service
                    .scheduler
                    .scheduled(scheduled, &self.device_vault_id());
                if service.scheduler.facts() != before {
                    self.events().invalidate("alerts");
                }
                // The shell's zone accompanies launch/schedule state. Today and Health are
                // derived from that zone too, so a zone change must refresh the same snapshots.
                self.widget_refresh(service);
            }
            Some(K::AskPermission(_)) => service.scheduler.ask_permission(),
            Some(K::Presses(presses)) => {
                let now = ScreenCtx::now_ms(self).unwrap_or_default();
                let device = self.device()?;
                let _replay = service
                    .replay
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let zone = service.scheduler.zone();
                results = outbox::replay(
                    &presses.items,
                    &self.device_vault_id(),
                    now,
                    &zone,
                    &Commands {
                        state: self,
                        zone: &zone,
                        now_ms: now,
                    },
                    &outbox::DeviceLedger(&device),
                );
            }
            None => {}
        }
        Ok(wire::NotifyResponse {
            results,
            schedule: self
                .notify_set(service, whole)
                .map_err(|error| match error {
                    crate::error::CoreError::Unpaired if self.vault_unopened() => {
                        crate::error::CoreError::VaultNotOpen
                    }
                    error => error,
                })?,
        })
    }

    /// A commit wrote `tables`: when the alert index may have moved, the set is read again and,
    /// when it differs, pushed to the shell.
    pub(crate) fn notify_changed(&self, tables: &[String]) {
        let Some(service) = self.notify.get() else {
            return;
        };
        if tables.iter().any(|table| {
            matches!(
                table.as_str(),
                "event" | "task" | "entity" | "vault" | "measurement" | "workout" | "reading"
            ) || centraid_domain::apps::widgets::watches(table)
        }) {
            self.widget_refresh(service);
        }
        if !tables.iter().any(|table| watches(table)) {
            return;
        }
        self.events().refresh_notifications();
    }

    /// The phone's 12 or 24 hour setting, as the shell last said it: every time a room, a widget
    /// or a notification words follows it. False before the shell has spoken.
    pub(crate) fn hour_cycle_12(&self) -> bool {
        self.notify
            .get()
            .is_some_and(|service| service.scheduler.hour_cycle_12())
    }

    pub(crate) fn hear_clock(&self, environment: &wire::Environment) {
        let zone = environment.zone.as_str();
        let zone = (!zone.is_empty() && centraid_vault::time::FireZone::named(zone).is_ok())
            .then_some(zone);
        let mut changed = false;
        if let Some(service) = self.notify.get() {
            changed = service
                .scheduler
                .hear_clock(environment.hour_cycle_12, zone);
            if changed {
                self.widget_refresh(service);
                self.events().refresh_notifications();
            }
        }
        if let Some(rooms) = self.rooms.get() {
            rooms.environment_changed(self, zone, changed);
        }
    }

    pub(crate) fn refresh_visible_widgets(&self) {
        if let Some(service) = self.notify.get() {
            self.widget_refresh(service);
        }
    }

    /// Write the widget snapshot when a commit changed what it shows (D6).
    fn widget_refresh(&self, service: &Service) {
        let (Ok(store), now) = (self.device(), ScreenCtx::now_ms(self).unwrap_or_default()) else {
            return;
        };
        match self.with_vault(|vault| Ok(vault.self_id()?.is_some())) {
            Ok(true) => {}
            Ok(false) | Err(crate::error::CoreError::Unpaired) => {
                for key in [
                    "widget.today",
                    "widget.health",
                    crate::device::member_widgets::KEY,
                ] {
                    if let Err(reason) = store.delete_core_owned(key) {
                        tracing::warn!(key, %reason, "could not clear an unowned widget snapshot");
                    }
                }
                self.widget_snapshots_changed();
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "could not check widget snapshot owner");
                return;
            }
        }
        let zone = service.scheduler.zone();
        let refresh = self.with_vault(|vault| {
            vault
                .read(|connection| {
                    Ok(crate::device::widget::refresh(
                        connection,
                        &store,
                        now,
                        &zone,
                        &self.device_vault_id(),
                        service.words.as_ref(),
                        service.scheduler.hour_cycle_12(),
                    ))
                })
                .map_err(Into::into)
        });
        match refresh {
            Ok(Ok(false)) => return,
            Ok(Ok(true)) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "widget snapshot refresh failed");
            }
            Err(error) => {
                tracing::warn!(%error, "widget snapshot refresh could not read the vault");
                return;
            }
        }
        self.widget_snapshots_changed();
    }

    fn widget_snapshots_changed(&self) {
        self.events().invalidate("widget.snapshots");
    }

    pub(crate) fn notification_update(&self) -> Result<Option<wire::Event>> {
        let Some(service) = self.notify.get() else {
            return Ok(None);
        };
        Ok(self
            .notify_set(service, false)?
            .map(|schedule| wire::Event {
                kind: Some(wire::event::Kind::Notify(Box::new(schedule))),
            }))
    }

    /// The scheduler, for a producer that offers notices of its own (the backup's).
    #[must_use]
    pub fn notifier(&self) -> Option<&Scheduler> {
        self.notify.get().map(|service| &service.scheduler)
    }

    /// Push the set now (a producer's offer changed it).
    pub fn notify_push(&self) {
        let Some(service) = self.notify.get() else {
            return;
        };
        self.widget_refresh(service);
        self.events().refresh_notifications();
    }
}
