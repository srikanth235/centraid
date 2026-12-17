//! THE SERVICE ON A CORE: the scheduler, the words a shell attached, and the three ways it is
//! driven: a shell's request, a commit that reaches the alert index, and a launch.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_vault::CommandStatus;

use super::desired::Words;
use super::outbox::{self, Ran, Runner};
use super::scheduler::{Said, Scheduler, watches};
use crate::error::Result;
use crate::handle::HandleState;
use crate::screens::ScreenCtx;

pub struct Service {
    pub scheduler: Scheduler,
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
            words,
        }
    }
}

struct Commands<'a>(&'a HandleState);

impl Runner for Commands<'_> {
    fn run(
        &self,
        name: &str,
        input: &serde_json::Value,
        key: &str,
    ) -> std::result::Result<Ran, String> {
        match self.0.command(name, input, key) {
            Ok(outcome) if outcome.status == CommandStatus::Executed || outcome.replayed => {
                Ok(Ran::Done)
            }
            Ok(outcome) => Ok(Ran::Declined(outcome.reason.unwrap_or_default())),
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

    /// The set as it should be now, when it moved.
    fn notify_set(&self, service: &Service) -> Result<Option<wire::ScheduleNotifications>> {
        let now = ScreenCtx::now_ms(self).unwrap_or_default();
        let owner_vault_id = self.device_vault_id();
        service.scheduler.set_details(self.details_shown());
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
                    Ok(service.scheduler.refresh(
                        connection,
                        &owner_vault_id,
                        now,
                        service.words.as_ref(),
                    ))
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
        match &request.kind {
            Some(K::Launched(launched)) => {
                service.scheduler.launched(launched);
                self.widget_refresh(service);
            }
            Some(K::Scheduled(scheduled)) => {
                service
                    .scheduler
                    .scheduled(scheduled, &self.device_vault_id());
                // The shell's zone accompanies launch/schedule state. Today and Health are
                // derived from that zone too, so a zone change must refresh the same snapshots.
                self.widget_refresh(service);
            }
            Some(K::AskPermission(_)) => service.scheduler.ask_permission(),
            Some(K::Presses(presses)) => {
                let now = ScreenCtx::now_ms(self).unwrap_or_default();
                let device = self.device()?;
                results = outbox::replay(
                    &presses.items,
                    &self.device_vault_id(),
                    now,
                    &Commands(self),
                    &outbox::DeviceLedger(&device),
                );
            }
            None => {}
        }
        Ok(wire::NotifyResponse {
            results,
            schedule: self.notify_set(service)?,
        })
    }

    /// A commit wrote `table`: when the alert index may have moved, the set is read again and,
    /// when it differs, pushed to the shell.
    pub(crate) fn notify_changed(&self, table: &str) {
        let Some(service) = self.notify.get() else {
            return;
        };
        if matches!(
            table,
            "event" | "task" | "entity" | "vault" | "measurement" | "workout" | "reading"
        ) {
            self.widget_refresh(service);
        }
        if !watches(table) {
            return;
        }
        if let Ok(Some(schedule)) = self.notify_set(service) {
            self.events().push(wire::Event {
                kind: Some(wire::event::Kind::Notify(Box::new(schedule))),
            });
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
                for key in ["widget.today", "widget.health"] {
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
        const TABLE: &str = "widget.snapshots";
        let events = self.events();
        let change = wire::Event {
            kind: Some(wire::event::Kind::Change(wire::ChangeEvent {
                table: TABLE.to_owned(),
                pk_set: Vec::new(),
            })),
        };
        // This can run on the queue consumer itself, so a full queue must drain before retrying.
        if !events.push(change) {
            std::thread::spawn(move || {
                crate::events::ChangeFeed::new(events).tables_changed(&[TABLE.to_owned()]);
            });
        }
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
        if let Ok(Some(schedule)) = self.notify_set(service) {
            self.events().push(wire::Event {
                kind: Some(wire::event::Kind::Notify(Box::new(schedule))),
            });
        }
    }
}
