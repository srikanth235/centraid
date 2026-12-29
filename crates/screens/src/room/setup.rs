//! THE COURTYARD (owner ruling 2026-12-10): each room's state read from what is true in the vault,
//! drawn as Home's lockup mark, the day-one card's next step, the "Your courtyard" sheet the mark
//! opens, and onboarding's Connect your apps step.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;

use super::blocks::{self, ROOM_A, ROOM_B, ROOM_C, ROOM_D};
use super::door::Door;
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::Handler;
use super::{calendar, chat_live, first, follow, money, shell};
use crate::strings::{
    Locale, fill, follow as follow_words, home as words, settings as settings_words, shared,
};

const EN: Locale = Locale::En;

pub const COURTYARD: &str = "courtyard";
pub const CONNECT: &str = "connect";
pub const CONNECTED_APPS: &str = "settings/apps";
pub const ASKED: &str = "setup.asked";
pub const RESTORED: &str = "setup.restored";
pub const NOT_NOW: &str = "setup.not-now";
pub const LANDED: &str = "setup.backup-landed";
pub const OPEN_TAG: &str = "courtyard:open";
pub const LANDED_TAG: &str = "setup:landed";
const SKIPPED: &str = "skipped";
pub const SKIP_TAG: &str = "connect:skip";
pub const CONNECTED_TAG: &str = "connect:done";
pub const WELCOME_TAG: &str = "connect:welcome";
pub const UNDER_WAY: &str = "0";
const RESUME: &str = "courtyard:resume:";
const LATER: &str = "courtyard:later:";
const PAIR: &str = "courtyard:pair";

const ROOMS: [u32; 4] = [ROOM_A, ROOM_B, ROOM_C, ROOM_D];

/// The phone stores room A lists: the store key and the kind its Home tile counts.
const STORES: [(&str, &str); 5] = [
    ("calendar", "event"),
    ("photos", "photo"),
    ("people", "person"),
    ("reminders", "task"),
    ("health", "workout"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Done,
    Partial,
    NotYet,
    NotNow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connected,
    Partly,
    Held,
    Off,
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    pub key: &'static str,
    pub name: String,
    pub link: Link,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub stores: Vec<Store>,
    pub backup: Option<String>,
    pub assistant: bool,
    pub import: Option<String>,
    pub restored: bool,
    pub not_now: u32,
}

impl Store {
    fn connecting(&self) -> bool {
        matches!(self.link, Link::Connected | Link::Partly)
    }
}

impl State {
    #[must_use]
    pub fn looks(&self) -> [Look; 4] {
        let connected = self
            .stores
            .iter()
            .filter(|store| store.link == Link::Connected)
            .count();
        let some = self
            .stores
            .iter()
            .any(|store| matches!(store.link, Link::Connected | Link::Partly | Link::Held));
        let apps = if !self.stores.is_empty() && connected == self.stores.len() {
            Look::Done
        } else if some {
            Look::Partial
        } else {
            Look::NotYet
        };
        let binary = |done: bool| if done { Look::Done } else { Look::NotYet };
        let looks = [
            apps,
            binary(self.backup.is_some()),
            binary(self.assistant),
            binary(self.import.is_some() || self.restored),
        ];
        let mut out = looks;
        for (at, look) in looks.iter().enumerate() {
            if *look != Look::Done && self.not_now & ROOMS[at] != 0 {
                out[at] = Look::NotNow;
            }
        }
        out
    }

    /// The next step: the first room in A, C, D order neither done nor set aside. Room B is never it,
    /// because the backup line under the vault name is backup's one seat.
    #[must_use]
    pub fn next(&self) -> Option<usize> {
        let looks = self.looks();
        [0, 2, 3]
            .into_iter()
            .find(|at| matches!(looks[*at], Look::NotYet | Look::Partial))
    }

    #[must_use]
    pub fn backed_up(&self) -> bool {
        self.backup.is_some()
    }

    #[must_use]
    pub fn mark(&self) -> wire::CourtyardMark {
        let mut looks = self.looks();
        if looks[0] == Look::NotNow && self.stores.iter().any(|store| store.link == Link::Held) {
            looks[0] = Look::Partial;
        }
        let mask = |want: Look| {
            looks
                .iter()
                .zip(ROOMS)
                .filter(|(look, _)| **look == want)
                .fold(0, |mask, (_, room)| mask | room)
        };
        let coming = self
            .next()
            .filter(|at| looks[*at] == Look::NotYet)
            .map_or(0, |at| ROOMS[at]);
        wire::CourtyardMark {
            lit: mask(Look::Done),
            half: mask(Look::Partial),
            coming,
            ..wire::CourtyardMark::default()
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        let next = self.next();
        let rooms: Vec<String> = self
            .looks()
            .iter()
            .enumerate()
            .map(|(at, look)| {
                let template = match look {
                    _ if next == Some(at) => words::courtyard_look_next(EN),
                    Look::Done => words::courtyard_look_done(EN),
                    Look::Partial => words::courtyard_look_partial(EN),
                    Look::NotYet => words::courtyard_look_not_yet(EN),
                    Look::NotNow => words::courtyard_look_not_now(EN),
                };
                fill(&template, &[("room", &room_name(at))])
            })
            .collect();
        fill(
            &words::courtyard_mark_label(EN),
            &[("rooms", &rooms.join(", "))],
        )
    }
}

fn room_name(at: usize) -> String {
    match at {
        0 => words::courtyard_room_apps(EN),
        1 => words::courtyard_room_backups(EN),
        2 => words::courtyard_room_chat(EN),
        _ => words::courtyard_room_data(EN),
    }
}

pub(super) fn link_of(status: Option<&wire::FollowStatus>, store: &str, has: bool) -> Option<Link> {
    let blocked = status.map(|status| wire::FollowGrant::try_from(status.blocked));
    if matches!(blocked, Some(Ok(wire::FollowGrant::Unavailable))) {
        return None;
    }
    let refused = matches!(
        blocked,
        Some(Ok(
            wire::FollowGrant::Refused | wire::FollowGrant::Restricted
        ))
    );
    let following = status.is_some_and(|status| status.enrolled) && !refused;
    let doubted = status.is_some_and(|status| {
        follow::fell_short(status)
            || status.doubted > 0
            || (store == "health" && (!status.refused.is_empty() || status.background_refused))
    });
    Some(match (following, doubted, refused, has) {
        (true, false, _, _) => Link::Connected,
        (true, true, _, _) => Link::Partly,
        (false, _, false, true) => Link::Held,
        (false, _, true, _) => Link::Refused,
        (false, _, false, false) => Link::Off,
    })
}

/// A store's state in words, the same on every page that lists it.
#[must_use]
pub fn said(link: Link) -> String {
    match link {
        Link::Connected => follow_words::connected(EN),
        Link::Partly => follow_words::partly_connected(EN),
        Link::Held | Link::Off | Link::Refused => follow_words::not_connected(EN),
    }
}

fn stores(b: &mut Build<'_>, counts: Option<&BTreeMap<String, usize>>) -> Vec<Store> {
    b.watch(&[follow::WATCH]);
    let reminders = b.door.reminders_source();
    STORES
        .iter()
        .filter(|(store, _)| *store != "reminders" || reminders)
        .filter_map(|(store, kind)| {
            let system = first::system(store);
            let status = follow::status(b.door, system);
            let link = link_of(status.as_ref(), store, first::holds_count(counts, kind))?;
            Some(Store {
                key: store,
                name: follow::store_name(b.door, system),
                link,
            })
        })
        .collect()
}

/// Every room read from the vault and this phone. `counts` are Home's live counts, so room A and the
/// tiles read the same facts.
pub fn read(
    b: &mut Build<'_>,
    counts: Option<&BTreeMap<String, usize>>,
    line: Option<&shell::Line>,
) -> State {
    b.watch(&["entity", "origin"]);
    let stores = stores(b, counts);
    let backup = line.and_then(backup_detail);
    let import = b
        .run(&entity_reads::LAST_IMPORTS, &Args::new())
        .ok()
        .and_then(|answer| {
            answer
                .rows
                .into_iter()
                .filter_map(|row| Some((row.at?, row.label.unwrap_or_default())))
                .max_by_key(|(at, _)| *at)
        })
        .map(|(_, label)| label);
    let mut deferred = not_now(b.door);
    if !stores.iter().any(Store::connecting) && b.door.device_get(ASKED).as_deref() == Some(SKIPPED)
    {
        deferred |= ROOM_A;
    }
    State {
        stores,
        backup,
        assistant: chat_live::model_downloaded(b.door),
        import,
        restored: b.door.device_get(RESTORED).is_some(),
        not_now: deferred,
    }
}

fn backup_detail((line, reading, _): &shell::Line) -> Option<String> {
    let backed_up = !reading.damaged
        && reading.last_ack_ms.is_some()
        && reading.records_held()
        && !reading.destinations.iter().all(|d| d.pair_again);
    let device = reading.destinations.first().filter(|_| backed_up)?;
    Some(fill(
        &words::courtyard_backup_detail(EN),
        &[
            ("device", &crate::backup::line::device_name(EN, device)),
            ("status", &line.status),
        ],
    ))
}

fn not_now(door: &dyn Door) -> u32 {
    door.device_get(NOT_NOW)
        .and_then(|mask| mask.parse().ok())
        .unwrap_or(0)
}

fn set_not_now(door: &dyn Door, mask: u32) {
    if mask != not_now(door) {
        let _ = door.device_put(NOT_NOW, &mask.to_string());
    }
}

/// Home's day-one card: the next step and how many are done. `None` once no step is left.
pub fn card(b: &mut Build<'_>, state: &State) -> Option<wire::RoomBlock> {
    let next = state.next()?;
    let step = match next {
        0 => words::courtyard_next_apps(EN),
        2 => words::courtyard_next_chat(EN),
        _ => words::courtyard_next_data(EN),
    };
    let done = state
        .looks()
        .iter()
        .filter(|look| **look == Look::Done)
        .count();
    Some(blocks::block(wire::room_block::Kind::Setup(
        wire::RoomSetup {
            title: words::courtyard_title(EN),
            body: step,
            progress: if done == 0 {
                words::courtyard_optional(EN)
            } else {
                fill(&words::courtyard_progress(EN), &[("n", &done.to_string())])
            },
            selector_id: b.sel.on("setup/open", Handler::Open(COURTYARD.to_owned())),
        },
    )))
}

/// The lockup's mark, what it says, and its tap, which opens the sheet.
pub fn lockup(b: &mut Build<'_>, state: &State, lockup: &mut wire::RoomLockup) {
    lockup.courtyard = Some(state.mark());
    lockup.courtyard_label = state.label();
    lockup.courtyard_selector_id = b
        .sel
        .on("home/courtyard", Handler::Open(COURTYARD.to_owned()));
}

pub fn landed_selector(b: &mut Build<'_>, state: &State) -> String {
    if state.backed_up() && b.door.device_get(LANDED).is_none() {
        b.sel.on("home/landed", Handler::Tag(LANDED_TAG.to_owned()))
    } else {
        String::new()
    }
}

pub fn land(door: &dyn Door) {
    let _ = door.device_put(LANDED, "1");
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(COURTYARD, || Box::new(Courtyard))
        .exact(CONNECTED_APPS, || Box::new(ConnectedApps))
        .merge(super::location::registry())
}

struct Courtyard;

/// Settings' list of the phone's stores, the same rows as the setup sheet's Apps, at any time.
struct ConnectedApps;

impl RoomScreen for ConnectedApps {
    fn key(&self) -> String {
        CONNECTED_APPS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let stores = stores(b, None);
        let mut rows = store_rows(b, &stores);
        rows.push(super::docs::connected_folders_row(b));
        rows.push(super::location::connection_row(b));
        let list = blocks::section(&mut b.sel, "apps/stores", "")
            .blocks(rows)
            .into_block();
        room(wire::RoomKind::PushedPage, CONNECTED_APPS)
            .title(&settings_words::settings_apps(EN))
            .back_from(b, &settings_words::settings_title(EN))
            .ready(vec![list, blocks::footnote(&follow_words::follow_meta(EN))])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

/// One row per phone store: its state in words, then the one key that changes it, or its page.
fn store_rows(b: &mut Build<'_>, stores: &[Store]) -> Vec<wire::RoomBlock> {
    stores
        .iter()
        .map(|store| {
            let id = format!("courtyard/store/{}", store.key);
            let said = said(store.link);
            if store.connecting() {
                return blocks::row(
                    &mut b.sel,
                    &id,
                    &store.name,
                    Handler::Open(follow::store_route(first::system(store.key))),
                )
                .meta(&said)
                .chevron()
                .into_block();
            }
            let (label, handler) = if store.link == Link::Refused {
                (
                    words::courtyard_open_settings(EN),
                    first::settings(store.key),
                )
            } else {
                (words::courtyard_connect(EN), first::import(store.key))
            };
            blocks::still_row(&mut b.sel, &id, &store.name)
                .meta(&said)
                .trailing_key(&mut b.sel, &format!("{id}/go"), &label, handler)
                .into_block()
        })
        .collect()
}

impl Courtyard {
    /// One group of the sheet. A step not done yet can be set aside from its heading.
    fn section(
        b: &mut Build<'_>,
        at: usize,
        look: Look,
        title: &str,
        rows: Vec<wire::RoomBlock>,
    ) -> wire::RoomBlock {
        let mut section = blocks::section(&mut b.sel, &format!("courtyard/{at}/room"), title);
        if matches!(look, Look::NotYet | Look::Partial) {
            section = section.trailing(blocks::action(
                &mut b.sel,
                &format!("courtyard/{at}/later"),
                &words::courtyard_not_now(EN),
                "",
                Handler::Tag(format!("{LATER}{at}")),
            ));
        }
        section.blocks(rows).into_block()
    }

    /// The one row a step set aside keeps, with the key that takes it up again.
    fn skipped(b: &mut Build<'_>, at: usize, title: &str, detail: &str) -> wire::RoomBlock {
        blocks::still_row(&mut b.sel, &format!("courtyard/{at}"), title)
            .meta(detail)
            .trailing_key(
                &mut b.sel,
                &format!("courtyard/{at}/go"),
                &words::courtyard_set_up(EN),
                Handler::Tag(format!("{RESUME}{at}")),
            )
            .into_block()
    }

    fn one(
        b: &mut Build<'_>,
        at: usize,
        look: Look,
        (title, detail): (&str, &str),
        (label, handler): (&str, Handler),
    ) -> wire::RoomBlock {
        let detail = if look == Look::NotNow {
            words::courtyard_skipped(EN)
        } else {
            detail.to_owned()
        };
        let mut row =
            blocks::still_row(&mut b.sel, &format!("courtyard/{at}"), title).meta(&detail);
        if look != Look::Done {
            row = row.trailing_key(&mut b.sel, &format!("courtyard/{at}/go"), label, handler);
        }
        Self::section(b, at, look, &room_name(at), vec![row.into_block()])
    }

    fn apps(b: &mut Build<'_>, state: &State) -> wire::RoomBlock {
        let look = state.looks()[0];
        let rows = if look == Look::NotNow {
            let mut detail = words::courtyard_skipped(EN);
            if !state.stores.iter().any(Store::connecting) {
                detail = format!("{detail} · {}", follow_words::not_connected(EN));
            }
            vec![Self::skipped(
                b,
                0,
                &words::courtyard_next_apps(EN),
                &detail,
            )]
        } else {
            store_rows(b, &state.stores)
        };
        Self::section(b, 0, look, &room_name(0), rows)
    }

    fn data(b: &mut Build<'_>, state: &State) -> wire::RoomBlock {
        let look = state.looks()[3];
        let title = words::courtyard_import(EN);
        if look == Look::NotNow {
            let row = Self::skipped(
                b,
                3,
                &words::courtyard_next_data(EN),
                &words::courtyard_skipped(EN),
            );
            return Self::section(b, 3, look, &title, vec![row]);
        }
        let mut rows = Vec::new();
        let done = match (&state.import, state.restored) {
            (Some(label), _) if !label.is_empty() => Some((
                words::courtyard_data_done(EN),
                fill(&words::courtyard_data_detail(EN), &[("label", label)]),
            )),
            (Some(_), _) => Some((words::courtyard_data_done(EN), String::new())),
            (None, true) => Some((
                words::courtyard_data_restored(EN),
                words::courtyard_data_restored_detail(EN),
            )),
            (None, false) => None,
        };
        if let Some((said, detail)) = done {
            rows.push(
                blocks::still_row(&mut b.sel, "courtyard/3", &said)
                    .meta(&detail)
                    .into_block(),
            );
        }
        let choices = [
            (
                "statement",
                words::courtyard_import_statement(EN),
                money::IMPORT_CSV,
            ),
            (
                "calendar",
                words::courtyard_import_calendar(EN),
                calendar::IMPORT_ICS,
            ),
            (
                "contacts",
                words::courtyard_import_contacts(EN),
                super::people::PEOPLE,
            ),
            (
                "notes",
                words::courtyard_import_notes(EN),
                super::notes::NOTES,
            ),
        ];
        rows.extend(choices.map(|(id, label, room)| {
            blocks::row(
                &mut b.sel,
                &format!("courtyard/import/{id}"),
                &label,
                Handler::Open(room.to_owned()),
            )
            .chevron()
            .into_block()
        }));
        Self::section(b, 3, look, &title, rows)
    }
}

impl RoomScreen for Courtyard {
    fn key(&self) -> String {
        COURTYARD.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let counts = first::counts(b);
        let line = shell::the_line(b.door).ok();
        let state = read(b, counts.as_ref(), line.as_ref());
        let apps = Self::apps(b, &state);
        let [_, backed_up, assistant, _] = state.looks();
        let backup_title = if backed_up == Look::Done {
            words::courtyard_backup_done(EN)
        } else {
            words::home_backup_unpaired_status(EN)
        };
        let backup_detail = state
            .backup
            .clone()
            .unwrap_or_else(|| words::first_launch_backups_body(EN));
        if let Some(line) =
            line.filter(|line| backed_up != Look::NotNow && shell::tells_ago(&backup_detail, line))
        {
            b.clock(move |door, room| {
                let line = shell::line_now(door, line.1.clone());
                if let Some(row) = blocks::row_of(room, "courtyard/1") {
                    row.meta = self::backup_detail(&line).unwrap_or_default();
                }
            });
        }
        let backups = Self::one(
            b,
            1,
            backed_up,
            (&backup_title, &backup_detail),
            (
                &words::home_backup_unpaired_action(EN),
                Handler::Tag(PAIR.to_owned()),
            ),
        );
        let chat_title = if assistant == Look::Done {
            words::courtyard_chat_done(EN)
        } else {
            words::courtyard_chat_none(EN)
        };
        let chat = Self::one(
            b,
            2,
            assistant,
            (&chat_title, &words::courtyard_chat_detail(EN)),
            (
                &words::courtyard_download(EN),
                Handler::Tag("tab/chat".to_owned()),
            ),
        );
        let data = Self::data(b, &state);
        room(wire::RoomKind::Sheet, COURTYARD)
            .title(&words::courtyard_title(EN))
            .mark(state.mark())
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .ready(vec![apps, backups, chat, data])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(at) = tag
            .strip_prefix(LATER)
            .or_else(|| tag.strip_prefix(RESUME))
            .and_then(|at| at.parse::<usize>().ok())
        {
            if let Some(room) = ROOMS.get(at) {
                if *room == ROOM_A {
                    let _ = e.door.device_put(ASKED, "1");
                }
                let mask = not_now(e.door);
                set_not_now(
                    e.door,
                    if tag.starts_with(RESUME) {
                        mask & !room
                    } else {
                        mask | room
                    },
                );
            }
            return Outcome::default();
        }
        match tag {
            PAIR => {
                set_not_now(e.door, not_now(e.door) & !ROOM_B);
                shell::open_backup()
            }
            "tab/chat" => {
                set_not_now(e.door, not_now(e.door) & !ROOM_C);
                Outcome::push(super::chat::CHAT)
            }
            _ => Outcome::default(),
        }
    }
}

/// Onboarding's one step after Welcome: a switch per store; switching one on asks the phone then.
/// Back returns to Welcome, and a store already connected stays connected.
pub fn connect(b: &mut Build<'_>) -> wire::Room {
    let stores = stores(b, None);
    let any_connected = stores.iter().any(Store::connecting);
    let rows: Vec<_> = stores
        .into_iter()
        .map(|store| {
            let on = store.connecting();
            let handler = match store.link {
                Link::Refused => first::settings(store.key),
                Link::Held | Link::Off => first::import(store.key),
                Link::Connected | Link::Partly => {
                    Handler::Open(follow::store_route(first::system(store.key)))
                }
            };
            blocks::still_row(&mut b.sel, &format!("connect/{}", store.key), &store.name)
                .toggle_key(
                    &mut b.sel,
                    &format!("connect/{}/switch", store.key),
                    on,
                    handler,
                )
                .into_block()
        })
        .collect();
    let list = blocks::section(&mut b.sel, "connect/stores", "")
        .blocks(rows)
        .into_block();
    let done = blocks::action(
        &mut b.sel,
        "connect/continue",
        &words::connect_continue(EN),
        "",
        Handler::Tag(
            if any_connected {
                CONNECTED_TAG
            } else {
                SKIP_TAG
            }
            .to_owned(),
        ),
    );
    room(wire::RoomKind::PushedPage, CONNECT)
        .title(&words::connect_title(EN))
        .back_to(
            &mut b.sel,
            &words::connect_back(EN),
            Handler::Tag(WELCOME_TAG.to_owned()),
        )
        .ready(vec![
            blocks::prose(&words::connect_body(EN)),
            list,
            blocks::footnote(&words::connect_foot(EN)),
        ])
        .foot(done)
        .build()
}

/// Setting up a new vault starts at Welcome and lasts until Connect your apps is answered. Data that
/// comes in meanwhile, from a store just switched on, does not end it.
pub fn begin(door: &dyn Door) {
    if door.device_get(ASKED).is_none() {
        let _ = door.device_put(ASKED, UNDER_WAY);
    }
}

#[must_use]
pub fn under_way(door: &dyn Door) -> bool {
    door.device_get(ASKED).as_deref() == Some(UNDER_WAY) && door.device_get(RESTORED).is_none()
}

pub fn connected(door: &dyn Door, skipped: bool) -> Outcome {
    let _ = door.device_put(ASKED, if skipped { SKIPPED } else { "1" });
    Outcome::replace(shell::HOME)
}

/// Back from Connect your apps to Welcome, where Restore backup is.
pub fn back_to_welcome(door: &dyn Door) -> Outcome {
    let _ = door.device_delete(first::WELCOME_SEEN);
    Outcome::replace(shell::HOME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(key: &'static str, link: Link) -> Store {
        Store {
            key,
            name: key.to_owned(),
            link,
        }
    }

    fn fresh() -> State {
        State {
            stores: vec![store("calendar", Link::Off), store("photos", Link::Off)],
            ..State::default()
        }
    }

    #[test]
    fn a_fresh_vault_reads_as_a_start_one_dashed_room_and_the_rest_unlit() {
        let state = fresh();
        assert_eq!(state.looks(), [Look::NotYet; 4]);
        assert_eq!(state.next(), Some(0));
        let mark = state.mark();
        assert_eq!((mark.lit, mark.half, mark.coming), (0, 0, ROOM_A));
    }

    #[test]
    fn some_stores_connected_is_partial_and_all_is_done() {
        let mut state = fresh();
        state.stores[0].link = Link::Connected;
        assert_eq!(state.looks()[0], Look::Partial);
        state.stores[1].link = Link::Partly;
        assert_eq!(state.looks()[0], Look::Partial);
        state.stores[1].link = Link::Connected;
        assert_eq!(state.looks()[0], Look::Done);
    }

    #[test]
    fn the_next_step_skips_backup_and_rooms_set_aside() {
        let mut state = fresh();
        state.not_now = ROOM_A;
        assert_eq!(state.looks()[0], Look::NotNow);
        assert_eq!(state.next(), Some(2), "B is never the card's step");
        state.assistant = true;
        state.import = Some("statement.csv".to_owned());
        assert_eq!(state.next(), None);
        assert_eq!(state.mark().lit, ROOM_C | ROOM_D);
    }

    #[test]
    fn a_partial_room_stays_half_filled_even_as_the_next_step() {
        let mut state = fresh();
        state.stores[0].link = Link::Connected;
        assert_eq!(state.next(), Some(0));
        let mark = state.mark();
        assert_eq!((mark.half, mark.coming), (ROOM_A, 0));
        state.not_now = ROOM_A;
        assert_eq!(state.looks()[0], Look::NotNow);
        assert_eq!(state.mark().coming, ROOM_C);
    }

    #[test]
    fn health_with_refused_types_is_partly_and_a_tile_with_data_is_held_not_off() {
        let health = wire::FollowStatus {
            enrolled: true,
            refused: vec!["sleep".to_owned()],
            ..wire::FollowStatus::default()
        };
        assert_eq!(link_of(Some(&health), "health", false), Some(Link::Partly));
        let mut photos = wire::FollowStatus {
            enrolled: true,
            incomplete: true,
            more: true,
            ..wire::FollowStatus::default()
        };
        assert_eq!(
            link_of(Some(&photos), "photos", false),
            Some(Link::Connected)
        );
        photos.more = false;
        assert_eq!(link_of(Some(&photos), "photos", false), Some(Link::Partly));
        assert_eq!(link_of(None, "calendar", true), Some(Link::Held));
        assert_eq!(link_of(None, "calendar", false), Some(Link::Off));
        let refused = wire::FollowStatus {
            blocked: wire::FollowGrant::Refused as i32,
            ..wire::FollowStatus::default()
        };
        assert_eq!(
            link_of(Some(&refused), "photos", false),
            Some(Link::Refused)
        );
        let missing = wire::FollowStatus {
            blocked: wire::FollowGrant::Unavailable as i32,
            ..wire::FollowStatus::default()
        };
        assert_eq!(link_of(Some(&missing), "reminders", false), None);
    }

    #[derive(Default)]
    struct Phone {
        flags: std::cell::RefCell<BTreeMap<String, String>>,
    }

    impl Door for Phone {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(
            &self,
            _: &super::super::selector::Act,
        ) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn device_get(&self, key: &str) -> Option<String> {
            self.flags.borrow().get(key).cloned()
        }

        fn device_put(&self, key: &str, value: &str) -> Result<(), super::super::door::Refused> {
            self.flags
                .borrow_mut()
                .insert(key.to_owned(), value.to_owned());
            Ok(())
        }

        fn device_delete(&self, key: &str) -> Result<(), super::super::door::Refused> {
            self.flags.borrow_mut().remove(key);
            Ok(())
        }
    }

    #[test]
    fn connect_your_apps_lasts_until_it_is_answered_and_is_never_asked_after_a_restore() {
        let phone = Phone::default();
        assert!(!under_way(&phone), "a vault that was not founded here");
        begin(&phone);
        assert!(under_way(&phone));
        let _ = back_to_welcome(&phone);
        assert!(!first::welcomed(&phone));
        assert!(under_way(&phone), "going back answers nothing");
        let _ = connected(&phone, false);
        assert!(!under_way(&phone));
        begin(&phone);
        assert!(!under_way(&phone), "it is asked once");
        let restored = Phone::default();
        let _ = restored.device_put(RESTORED, "1");
        begin(&restored);
        assert!(!under_way(&restored));
    }

    #[test]
    fn a_restored_vault_fills_data() {
        let state = State {
            restored: true,
            ..fresh()
        };
        assert_eq!(state.looks()[3], Look::Done);
    }
}
