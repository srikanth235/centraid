//! Welcome and first-open content for Home and each app root.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use std::collections::BTreeMap;

use super::blocks::{self, glyph};
use super::door::Door;
use super::frame::room;
use super::screen::Build;
use super::screen::Outcome;
use super::selector::Handler;
use crate::strings::{Locale, home as words};

const EN: Locale = Locale::En;
pub const WELCOME_SEEN: &str = "welcome.seen";
pub const WELCOME: &str = "welcome";
pub const START: &str = "welcome:start";
pub const RESTORE: &str = "welcome:restore";

/// The kinds a member adds or imports, in the order Home's widgets list them.
const ADDED_KINDS: &[&str] = &[
    "person",
    "event",
    "task",
    "photo",
    "txn",
    "document",
    "workout",
    "note",
    "locker_item",
];

/// Live, member-owned Home counts across every parent, from one bounded aggregate read.
pub fn counts(b: &mut Build<'_>) -> Option<BTreeMap<String, usize>> {
    let answer = b
        .run(&entity_reads::LIVE_COUNTS_BY_KIND, &Args::new())
        .ok()?;
    Some(
        answer
            .rows
            .into_iter()
            .map(|row| (row.kind, usize::try_from(row.count).unwrap_or_default()))
            .collect(),
    )
}

pub fn holds(b: &mut Build<'_>, kind: &str) -> bool {
    b.run(
        &entity_reads::HAS_LIVE_MEMBER_ITEM,
        &Args::new().text("kind", kind),
    )
    .is_ok_and(|answer| answer.rows == [true])
}

/// Day one ends at the first thing the member adds or imports. A vault that cannot be read is
/// not called empty.
pub fn holds_count(counts: Option<&BTreeMap<String, usize>>, kind: &str) -> bool {
    counts
        .and_then(|counts| counts.get(kind))
        .copied()
        .unwrap_or_default()
        > 0
}

pub fn day_one(counts: Option<&BTreeMap<String, usize>>) -> bool {
    counts.is_some_and(|counts| {
        ADDED_KINDS
            .iter()
            .all(|kind| counts.get(*kind).copied().unwrap_or_default() == 0)
    })
}

#[must_use]
pub fn welcomed(door: &dyn Door) -> bool {
    door.device_get(WELCOME_SEEN).is_some()
}

pub fn mark_welcomed(door: &dyn Door) {
    let _ = door.device_put(WELCOME_SEEN, "1");
}

/// What Welcome's two buttons do. Without a vault, Get started opens the make flow, and the shelf
/// writes the key into the vault it founds first: the device store is the vault's own.
pub fn welcome_on(door: &dyn Door, tag: &str) -> Option<Outcome> {
    let route = match tag {
        START if door.founded() => {
            mark_welcomed(door);
            return Some(Outcome::replace(super::shell::HOME));
        }
        START => crate::custody::routes::make(),
        RESTORE => crate::custody::routes::restore(),
        _ => return None,
    };
    Some(Outcome::effect(
        "welcome:opened",
        wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen { route: Some(route) }),
    ))
}

/// The Welcome room: what Centraid is, then Get started or Restore backup.
pub fn welcome(b: &mut Build<'_>) -> wire::Room {
    let facts = [
        (
            blocks::ROOM_A,
            words::first_launch_apps_title(EN),
            words::first_launch_apps_body(EN),
        ),
        (
            blocks::ROOM_B,
            words::first_launch_backups_title(EN),
            words::first_launch_backups_body(EN),
        ),
        (
            blocks::ROOM_C,
            words::first_launch_chat_title(EN),
            words::first_launch_chat_body(EN),
        ),
        (
            blocks::ROOM_D,
            words::first_launch_data_title(EN),
            words::first_launch_data_body(EN),
        ),
    ];
    let points = facts
        .iter()
        .map(|(room, title, body)| wire::RoomIntroPoint {
            glyph: Some(blocks::mark_glyph(*room)),
            title: title.clone(),
            body: body.clone(),
        })
        .collect();
    let start = blocks::action(
        &mut b.sel,
        "welcome/start",
        &words::first_launch_make(EN),
        "",
        Handler::Tag(START.to_owned()),
    );
    let restore = blocks::action(
        &mut b.sel,
        "welcome/restore",
        &words::first_launch_restore(EN),
        "",
        Handler::Tag(RESTORE.to_owned()),
    );
    room(wire::RoomKind::SystemPlace, WELCOME)
        .ready(vec![blocks::intro(
            &words::first_launch_title(EN),
            &words::first_launch_body(EN),
            points,
            start,
            Some(restore),
        )])
        .build()
}

/// What follows a first-open sentence: the "Or" only where an import precedes it.
#[derive(Clone, Copy)]
pub enum Tail {
    None,
    OrWrite,
    OrAdd,
    Write,
}

/// One app's first-open card. `action` is the app's one add or import, when it has one, and
/// `refused` the title and body said instead when the member refused the OS permission.
pub struct FirstOpen<'a> {
    pub app: &'a str,
    pub icon: &'a str,
    pub hue: &'a str,
    pub sentence: String,
    pub action: Option<(Handler, String)>,
    pub tail: Tail,
    pub refused: Option<(String, String)>,
}

#[must_use]
pub fn first_open(b: &mut Build<'_>, card: FirstOpen<'_>) -> wire::RoomBlock {
    b.watch(&[super::follow::WATCH]);
    if let Some((title, body)) = card.refused {
        return access_off(b, card.app, glyph(card.icon, card.hue), &title, &body);
    }
    let tail = match card.tail {
        Tail::None => String::new(),
        Tail::OrWrite => words::first_open_or_write(EN),
        Tail::OrAdd => words::first_open_or_add(EN),
        Tail::Write => words::first_open_write(EN),
    };
    let action = card.action.map(|(handler, label)| {
        blocks::action(
            &mut b.sel,
            &format!("first/{}/action", card.app),
            &label,
            "Download",
            handler,
        )
    });
    let mut empty = blocks::empty(glyph(card.icon, card.hue), &card.sentence, "", action);
    if let Some(wire::room_block::Kind::Empty(held)) = empty.kind.as_mut() {
        held.hint = tail;
    }
    empty
}

/// The core's system for one of the stores a day-one widget or card names.
pub(super) fn system(store: &str) -> &str {
    match store {
        "photos" => "camera_roll",
        "people" => "contacts",
        other => other,
    }
}

/// The one import: the tap the follow rows send, so the core asks the OS itself.
#[must_use]
pub fn import(store: &str) -> Handler {
    Handler::Tag(format!("follow:enrol:{}", system(store)))
}

/// Open the OS settings page for a store whose permission was refused.
#[must_use]
pub fn settings(store: &str) -> Handler {
    Handler::Tag(format!("follow:settings:{}", system(store)))
}

/// Whether this phone already follows the store, so a tap has nothing left to ask.
#[must_use]
pub fn following(door: &dyn Door, store: &str) -> bool {
    super::follow::status(door, system(store)).is_some_and(|status| status.enrolled)
}

/// Whether the member refused (or the OS restricts) the permission this store needs.
#[must_use]
pub fn refused(door: &dyn Door, store: &str) -> bool {
    super::follow::status(door, system(store))
        .as_ref()
        .is_some_and(permission_refused)
}

pub(super) fn permission_refused(status: &wire::FollowStatus) -> bool {
    matches!(
        wire::FollowGrant::try_from(status.blocked),
        Ok(wire::FollowGrant::Refused | wire::FollowGrant::Restricted)
    )
}

pub(super) fn access_off(
    b: &mut Build<'_>,
    app: &str,
    icon: wire::RoomGlyph,
    title: &str,
    body: &str,
) -> wire::RoomBlock {
    let action = blocks::action(
        &mut b.sel,
        &format!("first/{app}/settings"),
        &words::refused_open_settings(EN),
        "",
        settings(app),
    );
    blocks::empty(icon, title, body, Some(action))
}

pub(super) fn store_access_off(b: &mut Build<'_>, system: &str) -> Option<wire::RoomBlock> {
    if !refused(b.door, system) {
        return None;
    }
    let (app, icon, hue, title, body) = match system {
        "contacts" => (
            "people",
            "User",
            "people",
            words::refused_contacts_title(EN),
            words::refused_contacts_body(EN),
        ),
        "calendar" => (
            "calendar",
            "Calendar",
            "",
            words::refused_calendar_title(EN),
            words::refused_calendar_body(EN),
        ),
        "reminders" => (
            "reminders",
            "Bell",
            "reminders",
            words::refused_reminders_title(EN),
            words::refused_reminders_body(EN),
        ),
        "health" => (
            "health",
            "Activity",
            "app.health",
            words::refused_health_title(EN),
            words::refused_health_body(EN),
        ),
        _ => return None,
    };
    Some(access_off(b, app, glyph(icon, hue), &title, &body))
}

pub(super) fn connected_empty(
    b: &mut Build<'_>,
    app: &str,
    icon: wire::RoomGlyph,
    title: &str,
    body: &str,
    hint: String,
) -> wire::RoomBlock {
    let action = blocks::action(
        &mut b.sel,
        &format!("first/{app}/connection"),
        &crate::strings::follow::connection_details(EN),
        "",
        Handler::Open(super::follow::store_route(system(app))),
    );
    let mut empty = blocks::empty(icon, title, body, Some(action));
    if let Some(wire::room_block::Kind::Empty(card)) = empty.kind.as_mut() {
        card.hint = hint;
    }
    empty
}
