use std::collections::BTreeMap;

use centraid_api_proto::core_v1::{
    self as wire, FollowGrant, shell_effect::Kind, shell_effect_result::Outcome as Answer,
};
use centraid_domain::{apps::entity, read::Args};
use centraid_vault::creation_place::CreationPlace;
use serde_json::{Value, json};

use super::door::{Done, Door};
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen};
use super::{Handler, blocks};
use crate::strings::{Locale, follow as words, settings, shared};

const EN: Locale = Locale::En;
pub(crate) const ACCESS: &str = "location.access";
const CONNECTION: &str = "settings/location";
const SAVED: &str = "location/saved/";
const SAVED_SHEET: &str = "location/sheet/";
pub(super) const CHECK: &str = "location:check:";
const CAPTURE: &str = "location:capture:";
const MAX_AGE_MS: i64 = 60_000;

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(CONNECTION, || Box::<Connection>::default())
        .with(Box::new(|key| {
            let (id, presentation) = match key.strip_prefix(SAVED_SHEET) {
                Some(id) => (id, wire::RoomKind::Sheet),
                None => (key.strip_prefix(SAVED)?, wire::RoomKind::PushedPage),
            };
            centraid_vault::id::try_parse_id_bytes(id)?;
            Some(Box::new(Saved {
                id: id.to_owned(),
                removing: false,
                presentation,
            }))
        }))
}

fn consent(door: &dyn Door) -> Option<String> {
    let saved = serde_json::from_str::<Value>(&door.device_get(ACCESS)?).ok()?;
    let owner = door.vault_id();
    if owner.is_empty() || saved["vault"] != owner || saved["v"] != 1 {
        return None;
    }
    saved["token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn connected(door: &dyn Door) -> String {
    if consent(door).is_some() {
        words::connected(EN)
    } else {
        words::not_connected(EN)
    }
}

fn granted(grant: FollowGrant) -> bool {
    matches!(grant, FollowGrant::Granted | FollowGrant::Limited)
}

fn revoked(grant: FollowGrant) -> bool {
    matches!(
        grant,
        FollowGrant::Refused | FollowGrant::Restricted | FollowGrant::Unspecified
    )
}

pub(super) fn connection_row(b: &mut Build<'_>) -> wire::RoomBlock {
    blocks::row(
        &mut b.sel,
        "apps/location",
        &words::location(EN),
        Handler::Open(CONNECTION.to_owned()),
    )
    .meta(&connected(b.door))
    .chevron()
    .into_block()
}

pub(super) fn check(key: &str, door: &dyn Door) -> Option<Outcome> {
    if matches!(key, CONNECTION | super::setup::CONNECTED_APPS)
        && let Some(token) = consent(door)
    {
        return Some(Outcome::effect(
            &format!("{CHECK}{token}"),
            Kind::PermissionStatus(wire::ShellPermissionStatus {
                kind: "location".to_owned(),
            }),
        ));
    }
    None
}

fn grant(input: &Input) -> Option<FollowGrant> {
    let Input::Effect(effect) = input else {
        return None;
    };
    match effect.outcome.as_ref()? {
        Answer::Grant(answer) => Some(answer.grant()),
        Answer::Failed(answer) if answer.grant != 0 => Some(answer.grant()),
        _ => None,
    }
}

pub(super) fn check_result(e: &Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    let token = tag.strip_prefix(CHECK)?;
    if grant(input).is_some_and(revoked) && consent(e.door).as_deref() == Some(token) {
        return Some(disconnect(e.door));
    }
    Some(Outcome::default())
}

fn disconnect(door: &dyn Door) -> Outcome {
    if door.device_delete(ACCESS).is_err() {
        Outcome::refuse(&words::location_device(EN))
    } else {
        Outcome::default()
    }
}

#[derive(Default)]
struct Connection {
    requesting: bool,
    blocked: Option<FollowGrant>,
}

impl RoomScreen for Connection {
    fn key(&self) -> String {
        CONNECTION.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let enabled = consent(b.door).is_some();
        let mut content = vec![
            blocks::prose(&words::location_for(EN)),
            blocks::prose(&words::location_scope(EN)),
        ];
        let action = if enabled {
            blocks::row(
                &mut b.sel,
                "location/disconnect",
                &words::location_disconnect(EN),
                Handler::Tag("disconnect".to_owned()),
            )
            .destructive()
            .into_block()
        } else if self.requesting {
            blocks::prose(&words::asking_status(EN))
        } else if let Some(grant) = self.blocked {
            content.push(blocks::prose(&if grant == FollowGrant::Unavailable {
                words::location_unavailable(EN)
            } else {
                words::location_disabled(EN)
            }));
            blocks::row(
                &mut b.sel,
                "location/settings",
                &words::open_settings_row(EN),
                Handler::Tag("settings".to_owned()),
            )
            .into_block()
        } else {
            blocks::row(
                &mut b.sel,
                "location/connect",
                &words::location_connect(EN),
                Handler::Tag("connect".to_owned()),
            )
            .into_block()
        };
        content.push(
            blocks::section(&mut b.sel, "section/location", "")
                .block(action)
                .into_block(),
        );
        if enabled {
            content.push(blocks::footnote(&words::location_kept(EN)));
        }
        room(wire::RoomKind::PushedPage, CONNECTION)
            .title(&words::location(EN))
            .subtitle(&connected(b.door))
            .back_from(b, &settings::settings_apps(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "connect" if !self.requesting && consent(e.door).is_none() => {
                self.requesting = true;
                Outcome::effect(
                    "location:consent",
                    Kind::CurrentLocation(wire::ShellCurrentLocation {
                        ask_permission: true,
                    }),
                )
            }
            "location:consent" if self.requesting => {
                self.requesting = false;
                let Some(access) = grant(input) else {
                    return Outcome::default();
                };
                if !granted(access) {
                    self.blocked = matches!(
                        access,
                        FollowGrant::Refused | FollowGrant::Restricted | FollowGrant::Unavailable
                    )
                    .then_some(access);
                    return Outcome::default();
                }
                let owner = e.door.vault_id();
                let token = super::mint_uuid_v7(e.door.now_ms());
                let consent = json!({"v": 1, "vault": owner, "token": token});
                if owner.is_empty() || e.door.device_put(ACCESS, &consent.to_string()).is_err() {
                    return Outcome::refuse(&words::location_device(EN));
                }
                self.blocked = None;
                Outcome::default()
            }
            "disconnect" => disconnect(e.door),
            "settings" => {
                let key = if self.blocked.take() == Some(FollowGrant::Unavailable) {
                    "location_services"
                } else {
                    "location"
                };
                Outcome::effect(
                    "location:settings",
                    Kind::OpenSettings(wire::ShellOpenSettings {
                        system: key.to_owned(),
                        choose: false,
                    }),
                )
            }
            _ => Outcome::default(),
        }
    }
}

pub(super) fn capture(door: &dyn Door, done: &Done, saved: Outcome) -> Outcome {
    if !done.supersedes_undo || consent(door).is_none() {
        return saved;
    }
    let Some(result) = &done.output else {
        return saved;
    };
    let Some(id) = result["id"].as_str() else {
        return saved;
    };
    if result["deduped"] == true {
        return saved;
    }
    saved.and_effect(
        &format!("{CAPTURE}{id}"),
        Kind::CurrentLocation(wire::ShellCurrentLocation {
            ask_permission: false,
        }),
    )
}

#[derive(Default)]
pub(super) struct Pending(BTreeMap<u64, Capture>);

struct Capture {
    owner: String,
    consent: String,
    id: String,
    requested: i64,
}

impl Pending {
    pub(super) fn track(
        &mut self,
        door: &dyn Door,
        effect: &wire::ShellEffect,
        pending: &mut BTreeMap<u64, String>,
    ) {
        if !matches!(effect.kind.as_ref(), Some(Kind::CurrentLocation(request)) if !request.ask_permission)
        {
            return;
        }
        let Some(tag) = pending.remove(&effect.effect_id) else {
            return;
        };
        let Some(id) = tag.strip_prefix(CAPTURE) else {
            return;
        };
        let Some(consent) = consent(door) else { return };
        let requested = door.now_ms();
        self.0.retain(|_, c| fresh(requested, c.requested));
        if self.0.len() < 32 {
            self.0.insert(
                effect.effect_id,
                Capture {
                    owner: door.vault_id(),
                    consent,
                    id: id.to_owned(),
                    requested,
                },
            );
        }
    }

    pub(super) fn accept(&mut self, door: &dyn Door, result: &wire::ShellEffectResult) -> bool {
        let Some(capture) = self.0.remove(&result.effect_id) else {
            return false;
        };
        let now = door.now_ms();
        if door.vault_id() != capture.owner
            || !fresh(now, capture.requested)
            || consent(door).as_ref() != Some(&capture.consent)
        {
            return true;
        }
        match &result.outcome {
            Some(Answer::Position(fix)) => {
                if let Some(place) = position(fix, now) {
                    let _ = door.set_creation_place(&capture.owner, &capture.id, Some(place));
                }
            }
            Some(Answer::Grant(answer)) if revoked(answer.grant()) => {
                let _ = disconnect(door);
            }
            Some(Answer::Failed(answer)) if answer.grant != 0 && revoked(answer.grant()) => {
                let _ = disconnect(door);
            }
            _ => {}
        }
        true
    }
}

fn fresh(now: i64, measured: i64) -> bool {
    measured > 0 && (0..=MAX_AGE_MS).contains(&now.saturating_sub(measured))
}

fn position(fix: &wire::ShellPosition, now: i64) -> Option<CreationPlace> {
    if !fresh(now, fix.measured_at_ms)
        || !fix.accuracy_m.is_finite()
        || fix.accuracy_m < 0.0
        || !(-90.0..=90.0).contains(&fix.latitude)
        || !(-180.0..=180.0).contains(&fix.longitude)
    {
        return None;
    }
    Some(CreationPlace {
        lat_e2: (fix.latitude * 100.0).round() as i32,
        lon_e2: (fix.longitude * 100.0).round() as i32,
    })
}

pub(super) fn recorded(b: &mut Build<'_>, id: &str) -> bool {
    read(b, id).is_some()
}

fn read(b: &mut Build<'_>, id: &str) -> Option<CreationPlace> {
    b.run(&entity::CREATION_PLACE, &Args::new().text("id", id))
        .ok()?
        .rows
        .into_iter()
        .next()
}

pub(super) fn page(id: &str) -> Handler {
    Handler::Open(format!("{SAVED}{id}"))
}

pub(super) fn sheet(id: &str) -> Handler {
    Handler::Open(format!("{SAVED_SHEET}{id}"))
}

struct Saved {
    id: String,
    presentation: wire::RoomKind,
    removing: bool,
}

impl RoomScreen for Saved {
    fn key(&self) -> String {
        let prefix = if self.presentation == wire::RoomKind::Sheet {
            SAVED_SHEET
        } else {
            SAVED
        };
        format!("{prefix}{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.removing {
            let title = words::location_remove_sure(EN);
            let confirm = blocks::confirm(
                &mut b.sel,
                blocks::Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &title,
                    body: &words::location_accuracy(EN),
                    warning: "",
                    confirm_label: &words::location_remove(EN),
                    confirm: Handler::Tag("confirm".to_owned()),
                    cancel_label: &shared::kit_cancel(EN),
                    cancel: Handler::Tag("keep".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&title)
                .ready(vec![confirm])
                .build();
        }
        let frame = room(self.presentation, &self.key())
            .title(&words::location_saved(EN))
            .back_from(b, &shared::back(EN));
        let Some(place) = read(b, &self.id) else {
            return frame
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let point = format!(
            "{:.2}°, {:.2}°",
            f64::from(place.lat_e2) / 100.0,
            f64::from(place.lon_e2) / 100.0
        );
        let open = blocks::row(
            &mut b.sel,
            "location/open",
            &words::location_open(EN),
            Handler::Tag("map".to_owned()),
        )
        .into_block();
        let remove = blocks::row(
            &mut b.sel,
            "location/remove",
            &words::location_remove(EN),
            Handler::Tag("remove".to_owned()),
        )
        .destructive()
        .into_block();
        frame
            .subtitle(&point)
            .ready(vec![
                blocks::prose(&words::location_accuracy(EN)),
                blocks::section(&mut b.sel, "section/map", "")
                    .block(open)
                    .into_block(),
                blocks::section(&mut b.sel, "section/remove", "")
                    .block(remove)
                    .into_block(),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "map" => {
                let Some(place) = e
                    .door
                    .reader()
                    .ok()
                    .and_then(|reader| {
                        reader
                            .run(&entity::CREATION_PLACE, &Args::new().text("id", &self.id))
                            .ok()
                    })
                    .and_then(|answer| answer.rows.into_iter().next())
                else {
                    return Outcome::refuse(&shared::read_failed(EN));
                };
                let link = if e.door.platform() == "ios" {
                    "https://maps.apple.com/?q="
                } else {
                    "https://www.google.com/maps/search/?api=1&query="
                };
                let url = format!(
                    "{link}{:.2}%2C{:.2}",
                    f64::from(place.lat_e2) / 100.0,
                    f64::from(place.lon_e2) / 100.0
                );
                Outcome::effect("map:opened", Kind::OpenUrl(wire::ShellOpenUrl { url }))
            }
            "map:opened" if matches!(input,Input::Effect(answer) if matches!(answer.outcome, Some(Answer::Failed(_)))) => {
                Outcome::refuse(&words::location_map_error(EN))
            }
            "remove" | "keep" => {
                self.removing = tag == "remove";
                Outcome::default()
            }
            "confirm" if self.removing => {
                match e
                    .door
                    .set_creation_place(&e.door.vault_id(), &self.id, None)
                {
                    Ok(true) => Outcome {
                        nav: Nav::Pop,
                        ..Outcome::say(&words::location_gone(EN))
                    },
                    Ok(false) => Outcome::pop(),
                    Err(error) => Outcome::refuse(&error.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}
