//! Follow controls for phone stores. The core owns reader and permission decisions; rooms reload
//! when a follow pass or refusal changes state.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity::PhoneDifferenceRow;
use centraid_vault::commands::follow::SourceValue;

use super::blocks::{self, Confirm};
use super::door::Door;
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen, Status};
use super::selector::{Act, Handler, Sel};
use crate::kit::permission::{self, Resource, State};
use crate::strings::{Locale, fill, follow as words, shared};

const EN: Locale = Locale::En;

pub(super) fn take_stated(
    entity: &str,
    source: &PhoneDifferenceRow,
    field: &str,
    item: Option<&str>,
) -> Handler {
    let mut input = serde_json::json!({"entity":entity, "field":field, "origin":source.origin_id});
    if let Some(key) = item {
        input["item_key"] = key.into();
    }
    Handler::Act(Act::new("follow.take_stated", input))
}

/// Show only fields the phone stated that differ from the member's current values.
pub fn phone_says(
    sel: &mut Sel,
    door: &dyn Door,
    entity_id: &str,
    source: &PhoneDifferenceRow,
    current: &[(&str, String, serde_json::Value)],
) -> Option<wire::RoomBlock> {
    let stated: serde_json::Value = serde_json::from_str(&source.stated).ok()?;
    let mut fields = Vec::new();
    for (key, label, mine) in current {
        let title_value = if *key == "title" {
            source
                .stated_title
                .as_ref()
                .map(|title| serde_json::Value::String(title.clone()))
        } else {
            None
        };
        let Some(value) = (if *key == "title" {
            title_value.as_ref()
        } else {
            stated.get(*key)
        }) else {
            continue;
        };
        if SourceValue::compared(Some(mine), Some(value)).follows_source()
            || (value.is_array() && mine.is_array() && comparable(value) == comparable(mine))
        {
            continue;
        }
        let phone = display_value(door, key, value);
        let held = display_value(door, key, mine);
        fields.push(blocks::says_field(
            sel,
            &format!("phone-says/{}/{}", source.id, key),
            label,
            &phone,
            &held,
            take_stated(entity_id, source, key, None),
        ));
    }
    (!fields.is_empty()).then(|| {
        blocks::says(
            wire::RoomSaysSource::Phone,
            &shared::phone_says(EN),
            fields,
            &shared::take_phone_value(EN),
        )
    })
}

/// Entries the phone states that the person no longer holds, one "Add back" row each. Entries match on
/// the normalised reach key, so a number spaced differently is the same number.
pub fn still_has(
    sel: &mut Sel,
    entity_id: &str,
    source: &PhoneDifferenceRow,
    held: &serde_json::Value,
) -> Option<wire::RoomBlock> {
    use centraid_vault::commands::contact_point::reach_key;
    let stated: serde_json::Value = serde_json::from_str(&source.stated).ok()?;
    let key_of = |item: &serde_json::Value| -> Option<(String, String, String)> {
        let kind = item.get("kind")?.as_str()?;
        let value = item.get("value")?.as_str()?;
        let key = reach_key(kind, value);
        (!key.is_empty()).then(|| (kind.to_owned(), key, value.trim().to_owned()))
    };
    let held: std::collections::BTreeSet<(String, String)> = held
        .as_array()?
        .iter()
        .filter_map(key_of)
        .map(|(kind, key, _)| (kind, key))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut fields = Vec::new();
    for item in stated.get("points")?.as_array()? {
        let Some((kind, key, value)) = key_of(item) else {
            continue;
        };
        if held.contains(&(kind.clone(), key.clone())) || !seen.insert((kind.clone(), key.clone()))
        {
            continue;
        }
        fields.push(blocks::says_field(
            sel,
            &format!("phone-has/{}/{kind}:{key}", source.id),
            "",
            &value,
            "",
            take_stated(entity_id, source, "points", Some(&format!("{kind}:{key}"))),
        ));
    }
    (!fields.is_empty()).then(|| {
        blocks::says(
            wire::RoomSaysSource::Phone,
            &shared::phone_still_has(EN),
            fields,
            &shared::add_back(EN),
        )
    })
}

pub(super) fn contact_notice(door: &dyn Door) -> Option<String> {
    let status = status(door, "contacts").filter(|s| s.enrolled)?;
    if status.blocked != 0 {
        return Some(words::phone_unchecked(EN));
    }
    partial(&status, "contacts")
}

fn comparable(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Array(values) => {
            let mut stable: Vec<String> = values.iter().map(comparable).collect();
            stable.sort();
            serde_json::to_string(&stable).unwrap_or_default()
        }
        serde_json::Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn display_value(door: &dyn Door, field: &str, value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => shared::phone_value_none(EN),
        Value::Array(items) if items.is_empty() => shared::phone_value_none(EN),
        Value::Array(items) => items
            .iter()
            .map(|item| display_item(door, field, item))
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(text) => display_text(door, field, text),
        other => other.to_string(),
    }
}

fn display_item(door: &dyn Door, field: &str, item: &serde_json::Value) -> String {
    use serde_json::Value;
    if let Some(object) = item.as_object() {
        if matches!(field, "points" | "dates") {
            let label = object
                .get("label")
                .and_then(Value::as_str)
                .or_else(|| object.get("kind").and_then(Value::as_str));
            let value = object
                .get("value")
                .or_else(|| object.get("date"))
                .map(|value| {
                    display_value(door, if field == "dates" { "due" } else { field }, value)
                })
                .unwrap_or_default();
            return match (label, value.is_empty()) {
                (Some(label), false) => format!("{label}: {value}"),
                (Some(label), true) => label.to_owned(),
                (None, _) => value,
            };
        }
        if field == "attendees" {
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let email = object
                .get("email")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let status = object
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let role = object
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default();
            return [name, email, status, role]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
        }
    }
    if field == "reminders"
        && let Some(minutes) = item.as_i64()
    {
        return super::notify_words::lead(minutes, "At the time");
    }
    display_value(door, field, item)
}

fn display_text(door: &dyn Door, field: &str, text: &str) -> String {
    if matches!(field, "starts" | "ends" | "due") {
        return super::said::moment(EN, door, text);
    }
    text.to_owned()
}

pub fn status(door: &dyn Door, system: &str) -> Option<wire::FollowStatus> {
    let request = wire::Request {
        kind: Some(wire::request::Kind::Follow(wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: system.to_owned(),
            ..Default::default()
        })),
    };
    match door.call(&request).ok()?.kind {
        Some(wire::response::Kind::Follow(answer)) => answer.status,
        _ => None,
    }
}

pub(super) fn uncertain(status: &wire::FollowStatus) -> bool {
    !status.read
        || status.incomplete
        || status.doubted > 0
        || !status.refused.is_empty()
        || status.blocked != 0
}

/// A reading that ended without everything; one still under way has not fallen short.
pub(super) fn fell_short(status: &wire::FollowStatus) -> bool {
    status.incomplete && (!status.more || status.limited)
}

/// The sentence a partial or doubted pass leaves, in the words every store shares.
#[must_use]
pub fn partial(status: &wire::FollowStatus, system: &str) -> Option<String> {
    if system == "contacts" && status.blocked != 0 {
        None
    } else if status.doubted > 0 {
        Some(fill(
            &words::doubted_status(EN),
            &[("source", &source(system))],
        ))
    } else if system == "contacts" && status.limited {
        Some(words::contacts_limited(EN))
    } else if system == "contacts" && fell_short(status) {
        Some(words::contacts_incomplete(EN))
    } else if fell_short(status) {
        Some(fill(
            &words::incomplete_status(EN),
            &[("source", &source(system))],
        ))
    } else {
        None
    }
}

fn blocked_state(grant: wire::FollowGrant) -> Option<State> {
    match grant {
        wire::FollowGrant::Refused => Some(State::Refused),
        wire::FollowGrant::Restricted => Some(State::Restricted),
        _ => None,
    }
}

/// Why the phone keeps a store from Centraid, when it does.
pub(super) fn blocked(status: &wire::FollowStatus) -> Option<State> {
    blocked_state(wire::FollowGrant::try_from(status.blocked).unwrap_or_default())
}

/// What Centraid cannot see of `system`, and why.
pub(super) fn unseen(door: &dyn Door, system: &str) -> Option<(String, State)> {
    let status = status(door, system)?;
    let chosen = (status.limited && system == "camera_roll").then_some(State::Limited);
    let state = blocked(&status).or(chosen)?;
    Some((permission::unseen(EN, resource(system), state), state))
}

/// The rows a More sheet holds for `system`, and the watch that redraws them.
pub fn items(b: &mut Build<'_>, system: &str) -> Vec<wire::RoomMenuItem> {
    b.watch(&[WATCH]);
    let status = status(b.door, system).unwrap_or_default();
    let name = store(b.door, system);
    let slug = system.replace('_', "-");
    let with_store = |template: String| fill(&template, &[("store", &name)]);
    let tag = |verb: &str| Handler::Tag(format!("follow:{verb}:{system}"));
    let mut rows = Vec::new();
    let blocked = wire::FollowGrant::try_from(status.blocked).unwrap_or_default();
    if blocked == wire::FollowGrant::Unavailable && system != "files" {
        rows.push(wire::RoomMenuItem {
            selector_id: b.sel.anchor(format!("more/follow-{slug}")),
            label: with_store(words::unavailable_row(EN)),
            ..wire::RoomMenuItem::default()
        });
    } else if let Some(state) = blocked_state(blocked) {
        let mut row = blocks::menu_item(
            &mut b.sel,
            &format!("more/follow-{slug}"),
            &if system == "files" {
                words::files_off_row(EN)
            } else {
                with_store(words::off_row(EN))
            },
            if state == State::Refused {
                tag("settings")
            } else {
                tag("note")
            },
        );
        row.secondary = permission::says(EN, resource(system), state);
        rows.push(row);
        if state == State::Refused {
            rows.push(blocks::menu_item(
                &mut b.sel,
                &format!("more/follow-{slug}-settings"),
                &words::open_settings_row(EN),
                tag("settings"),
            ));
        }
    } else if status.enrolled && system != "files" {
        let mut row = blocks::menu_item(
            &mut b.sel,
            &format!("more/follow-{slug}"),
            &name,
            Handler::Open(format!("{STORE}{system}")),
        );
        row.secondary = partial(&status, system).unwrap_or_else(|| words::connected(EN));
        rows.push(row);
    } else {
        let mut row = blocks::menu_item(
            &mut b.sel,
            &format!("more/follow-{slug}"),
            &if system == "files" {
                crate::strings::docs::add_connect_folder(EN)
            } else if system == "health" {
                super::health::connect_label(b.door)
            } else {
                with_store(words::follow_row(EN))
            },
            if system == "health" {
                Handler::Open(super::health::CONNECT.to_owned())
            } else {
                tag("enrol")
            },
        );
        row.secondary = if blocked == wire::FollowGrant::Unavailable {
            words::files_unavailable_row(EN)
        } else if system == "files" {
            partial(&status, system).unwrap_or_else(|| super::docs::folder_hint(b.door))
        } else {
            words::not_connected(EN)
        };
        rows.push(row);
    }
    rows
}

pub(super) fn ask(
    door: &dyn Door,
    verb: wire::FollowVerb,
    system: &str,
) -> Result<(), super::door::Refused> {
    door.call(&wire::Request {
        kind: Some(wire::request::Kind::Follow(wire::FollowRequest {
            verb: verb as i32,
            system: system.to_owned(),
            ..Default::default()
        })),
    })
    .map(|_| ())
}

/// A tap on one of these rows. `None` when the tag is not a follow row's.
pub fn handle(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    let mut parts = tag.strip_prefix("follow:")?.splitn(2, ':');
    let (verb, system) = (parts.next()?, parts.next()?);
    let outcome = match verb {
        "enrol" => ask(e.door, wire::FollowVerb::Enrol, system).map_or_else(
            |refused| Outcome::refuse(&refused.0),
            |()| Outcome::default(),
        ),
        "settings" | "choose" => Outcome::effect(
            &format!("follow:settled:{system}"),
            wire::shell_effect::Kind::OpenSettings(wire::ShellOpenSettings {
                system: system.to_owned(),
                choose: verb == "choose",
            }),
        ),
        "settled" => ask(e.door, wire::FollowVerb::Settle, system).map_or_else(
            |refused| Outcome::refuse(&refused.0),
            |()| Outcome::default(),
        ),
        "note" => {
            let status = status(e.door, system).unwrap_or_default();
            let blocked = wire::FollowGrant::try_from(status.blocked).unwrap_or_default();
            match (partial(&status, system), blocked_state(blocked)) {
                (Some(sentence), _) => Outcome::say(&sentence),
                (None, Some(state)) => Outcome::say(&permission::says(EN, resource(system), state)),
                _ if status.asking => Outcome::say(&words::asking_status(EN)),
                _ => Outcome::default(),
            }
        }
        _ => return None,
    };
    Some(outcome)
}

/// A connected store's page, `follow/store/<store>`, and the confirm a stop asks first:
/// `follow/stop/<store>`, or `follow/stop/files:<ref>` for one folder.
#[must_use]
pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        if let Some(system) = key.strip_prefix(STORE) {
            return Some(Box::new(StorePage {
                system: system.to_owned(),
            }) as Box<dyn RoomScreen>);
        }
        let rest = key.strip_prefix("follow/stop/")?;
        let (system, origin) = match rest.split_once(':') {
            Some((system, origin)) => (system, Some(origin.to_owned())),
            None => (rest, None),
        };
        Some(Box::new(StopConfirm {
            system: system.to_owned(),
            origin,
        }) as Box<dyn RoomScreen>)
    }))
}

const STORE: &str = "follow/store/";

/// One connected store: what the vault holds from it, when a pass last read it, and the way to stop.
struct StorePage {
    system: String,
}

impl RoomScreen for StorePage {
    fn key(&self) -> String {
        format!("{STORE}{}", self.system)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.watch(&[WATCH]);
        let system = self.system.as_str();
        let status = status(b.door, system).unwrap_or_default();
        let name = store(b.door, system);
        let title = if system == "files" {
            crate::strings::docs::followed_title(EN)
        } else {
            name.clone()
        };
        let mut content = Vec::new();
        let access_off = super::first::access_off(b, system);
        let state = super::setup::link_of(Some(&status), system, false)
            .map_or_else(|| words::not_connected(EN), super::setup::said);
        if status.enrolled {
            match held(b, system) {
                Ok(facts) => content.push(blocks::inline_facts(facts)),
                Err(error) => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&title)
                        .back_from(b, &parent(system))
                        .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                        .build();
                }
            }
            if let Some(line) = partial(&status, system) {
                content.push(blocks::prose(&line));
            }
            if system == "health" {
                let guidance = if b.door.reminders_source() {
                    crate::strings::health::review_apple(EN)
                } else {
                    crate::strings::health::review_connect(EN)
                };
                content.push(blocks::prose(&guidance));
            }
            content.push(access_off.unwrap_or_else(|| {
                if system == "calendar" {
                    blocks::prose(&words::calendar_meta(EN))
                } else {
                    blocks::prose(&words::follow_meta(EN))
                }
            }));
            let stop = blocks::row(
                &mut b.sel,
                "store/stop",
                &fill(&words::stop_row(EN), &[("store", &name)]),
                Handler::Open(format!("follow/stop/{system}")),
            )
            .destructive();
            content.push(
                blocks::section(&mut b.sel, "section/store", "")
                    .block(stop.into_block())
                    .into_block(),
            );
        } else {
            content.push(access_off.unwrap_or_else(|| bring_in(b, system)));
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&state)
            .back_from(b, &parent(system))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        handle(e, tag).unwrap_or_default()
    }
}

fn mark(system: &str) -> (&'static str, &'static str) {
    match system {
        "contacts" => ("User", "people"),
        "calendar" => ("Calendar", ""),
        "reminders" => ("Check", "reminders"),
        "health" => ("Heart", "app.health"),
        "files" => ("Folder", "docs"),
        _ => ("Image", "photos"),
    }
}

/// A store not connected yet: what comes in, and one key.
fn bring_in(b: &mut Build<'_>, system: &str) -> wire::RoomBlock {
    let files = system == "files";
    let connect = blocks::action(
        &mut b.sel,
        "store/enrol",
        &if files {
            crate::strings::docs::add_connect_folder(EN)
        } else if system == "health" {
            super::health::connect_label(b.door)
        } else {
            words::connect(EN)
        },
        "",
        if system == "health" {
            Handler::Open(super::health::CONNECT.to_owned())
        } else {
            Handler::Tag(format!("follow:enrol:{system}"))
        },
    );
    let title = if files {
        words::bring_in_folder(EN)
    } else {
        fill(&words::bring_in(EN), &[("source", &source(system))])
    };
    let (icon, hue) = mark(system);
    blocks::explained(
        blocks::glyph(icon, hue),
        &title,
        &fill(&words::bring_in_body(EN), &[("items", &items_word(system))]),
        Some(connect),
    )
}

fn items_word(system: &str) -> String {
    match system {
        "contacts" => words::items_contacts(EN),
        "calendar" => words::items_calendar(EN),
        "reminders" => words::items_reminders(EN),
        "health" => words::items_health(EN),
        "files" => words::items_files(EN),
        _ => words::items_camera_roll(EN),
    }
}

/// The vault's own `origin.system` for a store.
fn origin_system(system: &str) -> &str {
    if system == "reminders" {
        "phone_reminders"
    } else {
        system
    }
}

pub(super) fn held_count(b: &mut Build<'_>, origin: &str, kind: &str) -> Result<i64, String> {
    use centraid_domain::read::Args;
    let answer = b
        .run(
            &centraid_domain::apps::entity::STORE_HELD,
            &Args::new().text("system", origin).text("kind", kind),
        )
        .map_err(|error| error.0)?;
    Ok(answer.rows.first().map_or(0, |row| row.count))
}

fn held_parts(
    b: &mut Build<'_>,
    origin: &str,
    read: &centraid_domain::read::Read<centraid_domain::apps::entity::StoreHeld>,
) -> Result<Vec<(String, i64)>, String> {
    let answer = b
        .run(
            read,
            &centraid_domain::read::Args::new().text("system", origin),
        )
        .map_err(|error| error.0)?;
    Ok(answer
        .rows
        .into_iter()
        .map(|row| (row.part, row.count))
        .collect())
}

fn figure(label: &str, n: i64) -> wire::RoomFact {
    blocks::fact(
        label,
        &crate::kit::quantity::grouped(n),
        wire::RoomFactKind::Text,
    )
}

/// What the vault holds from `system`'s live origins, one fact per thing it counts, then when a pass
/// last read the store. A store no pass has read yet has no "Last read".
fn held(b: &mut Build<'_>, system: &str) -> Result<Vec<wire::RoomFact>, String> {
    use centraid_domain::apps::entity as reads;
    let origin = origin_system(system);
    let origins = b
        .run(
            &reads::FOLLOWED_STORES,
            &centraid_domain::read::Args::new().text("system", origin),
        )
        .map_err(|error| error.0)?
        .rows;
    let live: Vec<_> = origins
        .into_iter()
        .filter(|row| row.retired_at.is_none())
        .collect();
    let homes = i64::try_from(live.len()).unwrap_or(i64::MAX);
    let mut facts = match system {
        "contacts" => vec![figure(
            &words::held_contacts(EN),
            held_count(b, origin, "person")?,
        )],
        "calendar" => vec![
            figure(&words::held_events(EN), held_count(b, origin, "event")?),
            figure(&words::held_calendars(EN), homes),
        ],
        "reminders" => vec![
            figure(&words::held_reminders(EN), held_count(b, origin, "task")?),
            figure(&words::held_lists(EN), homes),
        ],
        "health" => {
            let mut facts = vec![figure(
                &words::held_workouts(EN),
                held_count(b, origin, "workout")?,
            )];
            facts.extend(
                held_parts(b, origin, &reads::STORE_READING_METRICS)?
                    .into_iter()
                    .map(|(metric, n)| figure(&super::health::metric_label(&metric), n)),
            );
            facts
        }
        _ => photo_facts(&held_parts(b, origin, &reads::STORE_PHOTO_FORMS)?),
    };
    if let Some(read_at) = live.iter().filter_map(|row| row.read_at.as_deref()).max() {
        facts.push(blocks::fact(
            &words::last_read(EN),
            &super::said::moment(EN, b.door, read_at),
            wire::RoomFactKind::Text,
        ));
    }
    Ok(facts)
}

/// Photos and Videos are always said, with their zero (a library with no videos says so); Scans
/// only where there are some.
fn photo_facts(forms: &[(String, i64)]) -> Vec<wire::RoomFact> {
    let of = |form: &str| {
        forms
            .iter()
            .find(|(part, _)| part == form)
            .map_or(0, |(_, n)| *n)
    };
    let mut facts = vec![
        figure(&words::held_photos(EN), of("photo")),
        figure(&words::held_videos(EN), of("video")),
    ];
    if of("scan") > 0 {
        facts.push(figure(&words::held_scans(EN), of("scan")));
    }
    facts
}

fn parent(system: &str) -> String {
    use crate::strings::{calendar, docs, health, people, photos, reminders};
    match system {
        "contacts" => people::title(EN),
        "calendar" => calendar::app_title(EN),
        "reminders" => reminders::app_title(EN),
        "health" => health::title(EN),
        "files" => docs::title(EN),
        _ => photos::collections_title(EN),
    }
}

struct StopConfirm {
    system: String,
    origin: Option<String>,
}

impl StopConfirm {
    fn name(&self, door: &dyn Door) -> String {
        let Some(origin) = &self.origin else {
            return store(door, &self.system);
        };
        folder_label(door, origin).unwrap_or_else(|| words::stop_folder_fallback(EN))
    }
}

fn folder_label(door: &dyn Door, external_ref: &str) -> Option<String> {
    let reader = door.reader().ok()?;
    reader
        .all(
            &centraid_domain::apps::docs::FOLLOWED_FOLDERS,
            &centraid_domain::read::Args::new(),
        )
        .ok()?
        .into_iter()
        .find(|origin| origin.external_ref == external_ref)
        .map(|origin| origin.label)
        .filter(|label| !label.is_empty())
}

impl RoomScreen for StopConfirm {
    fn key(&self) -> String {
        match &self.origin {
            Some(origin) => format!("follow/stop/{}:{origin}", self.system),
            None => format!("follow/stop/{}", self.system),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let name = self.name(b.door);
        let holes = [("store", name.as_str())];
        let title = fill(&words::stop_title(EN), &holes);
        let body = fill(
            &if self.origin.is_some() {
                words::stop_folder_body(EN)
            } else {
                words::stop_body(EN)
            },
            &holes,
        );
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Filled,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &words::stop_confirm(EN),
                confirm: Handler::Tag("stop:confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag != "stop:confirm" {
            return Outcome::default();
        }
        let request = wire::Request {
            kind: Some(wire::request::Kind::Follow(wire::FollowRequest {
                verb: wire::FollowVerb::Stop as i32,
                system: self.system.clone(),
                input_json: self
                    .origin
                    .as_ref()
                    .map(|origin| serde_json::json!({ "ref": origin }).to_string())
                    .unwrap_or_default(),
                ..Default::default()
            })),
        };
        // Disconnecting removes the folder from the list used to resolve its name.
        let name = self.name(e.door);
        match e.door.call(&request) {
            Ok(_) => Outcome {
                nav: Nav::Pop,
                status: Some(Status {
                    sentence: fill(&words::stopped_status(EN), &[("store", &name)]),
                    undo: false,
                    refused: false,
                    seq: 0,
                }),
                ..Outcome::default()
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

pub const WATCH: &str = "follow";

fn resource(system: &str) -> Resource {
    match system {
        "contacts" => Resource::Contacts,
        "calendar" => Resource::Calendar,
        "reminders" => Resource::Reminders,
        "health" => Resource::Health,
        "files" => Resource::Files,
        _ => Resource::Photos,
    }
}

pub(super) fn store_name(door: &dyn Door, system: &str) -> String {
    store(door, system)
}

#[must_use]
pub(super) fn store_route(system: &str) -> String {
    format!("{STORE}{system}")
}

fn store(door: &dyn Door, system: &str) -> String {
    let iphone = door.reminders_source();
    match system {
        "contacts" if iphone => words::store_contacts(EN),
        "contacts" => words::store_contacts_android(EN),
        "calendar" if iphone => words::store_calendar(EN),
        "calendar" => words::store_calendar_android(EN),
        "reminders" => words::store_reminders(EN),
        "health" if iphone => words::store_health(EN),
        "health" => words::store_health_connect(EN),
        "files" => words::store_files(EN),
        _ if iphone => words::store_camera_roll(EN),
        _ => words::store_camera_roll_android(EN),
    }
}

fn source(system: &str) -> String {
    match system {
        "contacts" => words::source_contacts(EN),
        "calendar" => words::source_calendar(EN),
        "reminders" => words::source_reminders(EN),
        "health" => words::source_health(EN),
        "files" => words::source_files(EN),
        _ => words::source_camera_roll(EN),
    }
}

#[cfg(test)]
mod tests {
    use super::super::selector::Act;
    use super::phone_says;
    use crate::room::door::{Done, Refused};
    use crate::room::selector::Sel;
    use centraid_domain::apps::entity::PhoneDifferenceRow;

    struct TestDoor;

    impl super::super::door::Door for TestDoor {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            Err(Refused("not used".to_owned()))
        }

        fn undo(&self) -> Result<Done, Refused> {
            Err(Refused("not used".to_owned()))
        }

        fn now_ms(&self) -> i64 {
            0
        }
    }

    fn difference(stated: &str) -> PhoneDifferenceRow {
        PhoneDifferenceRow {
            id: "source-1".to_owned(),
            origin_id: "origin-1".to_owned(),
            system: "contacts".to_owned(),
            external_id: "external-1".to_owned(),
            stated: stated.to_owned(),
            stated_title: serde_json::from_str::<serde_json::Value>(stated)
                .ok()
                .and_then(|value| {
                    value
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                }),
            seen_at: "2026-11-27T00:00:00Z".to_owned(),
            origin_label: "Phone".to_owned(),
        }
    }

    #[test]
    fn phone_says_only_offers_a_changed_stated_field() {
        let current = [("given", "Given name".to_owned(), serde_json::json!("Jo"))];
        let mut matching = Sel::new();
        assert!(
            phone_says(
                &mut matching,
                &TestDoor,
                "person-1",
                &difference(r#"{"given":"Jo"}"#),
                &current
            )
            .is_none()
        );

        let mut changed = Sel::new();
        assert!(
            phone_says(
                &mut changed,
                &TestDoor,
                "person-1",
                &difference(r#"{"given":"Jordan"}"#),
                &current
            )
            .is_some()
        );
        let handlers = changed.finish().unwrap();
        assert_eq!(handlers.len(), 1);
        assert!(
            matches!(handlers.get("phone-says/source-1/given"), Some(crate::room::selector::Handler::Act(act)) if act.name == "follow.take_stated" && act.input == serde_json::json!({"entity":"person-1","field":"given","origin":"origin-1"}))
        );
    }

    #[test]
    fn an_explicit_phone_clear_is_shown_but_a_missing_field_is_not() {
        let mut cleared = Sel::new();
        assert!(
            phone_says(
                &mut cleared,
                &TestDoor,
                "person-1",
                &difference(r#"{"given":null}"#),
                &[("given", "Given name".to_owned(), serde_json::json!("Jo"))],
            )
            .is_some()
        );

        let mut unchanged = Sel::new();
        assert!(
            phone_says(
                &mut unchanged,
                &TestDoor,
                "person-1",
                &difference(r#"{"given":null}"#),
                &[("given", "Given name".to_owned(), serde_json::Value::Null)],
            )
            .is_none()
        );

        let mut absent = Sel::new();
        assert!(
            phone_says(
                &mut absent,
                &TestDoor,
                "person-1",
                &difference("{}"),
                &[("given", "Given name".to_owned(), serde_json::json!("Jo"))],
            )
            .is_none()
        );
    }

    #[test]
    fn canonical_collection_changes_are_one_scoped_take_action() {
        let mut selectors = Sel::new();
        let source = difference(r#"{"points":[{"kind":"phone","value":"+1 555 010 0000"}]}"#);
        let current = [(
            "points",
            "Contact details".to_owned(),
            serde_json::json!([{"kind":"phone","value":"+1 555 010 9999"}]),
        )];
        assert!(phone_says(&mut selectors, &TestDoor, "person-1", &source, &current).is_some());
        let handlers = selectors.finish().unwrap();
        assert_eq!(handlers.len(), 1);
        assert!(
            matches!(handlers.get("phone-says/source-1/points"), Some(crate::room::selector::Handler::Act(act)) if act.input == serde_json::json!({"entity":"person-1","field":"points","origin":"origin-1"}))
        );
    }

    #[test]
    fn imported_title_uses_its_separate_stated_title() {
        let mut selectors = Sel::new();
        let mut source = difference("{}");
        source.stated_title = Some("Phone name".to_owned());
        let current = [("title", "Title".to_owned(), serde_json::json!("Vault name"))];
        assert!(phone_says(&mut selectors, &TestDoor, "event-1", &source, &current).is_some());
        let handlers = selectors.finish().unwrap();
        assert!(
            matches!(handlers.get("phone-says/source-1/title"), Some(crate::room::selector::Handler::Act(act)) if act.input == serde_json::json!({"entity":"event-1","field":"title","origin":"origin-1"}))
        );
    }

    #[test]
    fn a_photos_store_says_its_videos_even_when_there_are_none() {
        let said = |forms: &[(&str, i64)]| -> Vec<(String, String)> {
            let forms: Vec<_> = forms.iter().map(|(f, n)| ((*f).to_owned(), *n)).collect();
            super::photo_facts(&forms)
                .into_iter()
                .map(|fact| (fact.label, fact.value))
                .collect()
        };
        let pair = |label: &str, value: &str| (label.to_owned(), value.to_owned());
        assert_eq!(
            said(&[("photo", 312)]),
            vec![pair("Photos", "312"), pair("Videos", "0")]
        );
        assert_eq!(said(&[]), vec![pair("Photos", "0"), pair("Videos", "0")]);
        assert_eq!(
            said(&[("photo", 208), ("video", 14), ("scan", 2)]),
            vec![
                pair("Photos", "208"),
                pair("Videos", "14"),
                pair("Scans", "2")
            ]
        );
    }
}
