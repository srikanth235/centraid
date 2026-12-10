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
use crate::strings::{Locale, fill, home as words};

const EN: Locale = Locale::En;

pub const COURTYARD: &str = "courtyard";
pub const CONNECT: &str = "connect";
pub const ASKED: &str = "setup.asked";
pub const RESTORED: &str = "setup.restored";
pub const NOT_NOW: &str = "setup.not-now";
pub const LANDED: &str = "setup.backup-landed";
pub const OPEN_TAG: &str = "courtyard:open";
pub const LANDED_TAG: &str = "setup:landed";
pub const CONNECTED_TAG: &str = "connect:done";
const LATER: &str = "courtyard:later:";
const PAIR: &str = "courtyard:pair";

const ROOMS: [u32; 4] = [ROOM_A, ROOM_B, ROOM_C, ROOM_D];

/// The phone stores room A lists: the store key, the kind its Home tile counts, and its name.
const STORES: [(&str, &str, fn(Locale) -> String); 5] = [
    ("calendar", "event", words::app_calendar),
    ("photos", "photo", words::app_photos),
    ("people", "person", words::app_people),
    ("reminders", "task", words::app_reminders),
    ("health", "workout", words::app_health),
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
            .any(|store| matches!(store.link, Link::Connected | Link::Partly));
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
        let looks = self.looks();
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

fn link_of(status: Option<&wire::FollowStatus>, store: &str, has: bool) -> Option<Link> {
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
        status.incomplete
            || status.doubted > 0
            || (store == "health" && (!status.refused.is_empty() || status.background_refused))
    });
    Some(match (following, doubted, refused, has) {
        (true, false, _, _) => Link::Connected,
        (true, true, _, _) | (false, _, false, true) => Link::Partly,
        (false, _, true, _) => Link::Refused,
        (false, _, false, false) => Link::Off,
    })
}

/// Every room read from the vault and this phone. `counts` are Home's live counts, so room A and the
/// tiles read the same facts.
pub fn read(b: &mut Build<'_>, counts: Option<&BTreeMap<String, usize>>) -> State {
    b.watch(&[follow::WATCH, "entity", "origin"]);
    let reminders = b.door.reminders_source();
    let stores = STORES
        .iter()
        .filter(|(store, _, _)| *store != "reminders" || reminders)
        .filter_map(|(store, kind, name)| {
            let status = follow::status(b.door, first::system(store));
            let link = link_of(status.as_ref(), store, first::holds_count(counts, kind))?;
            Some(Store {
                key: store,
                name: name(EN),
                link,
            })
        })
        .collect();
    let backup = shell::the_line(b.door)
        .ok()
        .filter(|(_, reading, _)| {
            !reading.damaged
                && reading.last_ack_ms.is_some()
                && reading.records_held()
                && !reading.destinations.iter().all(|d| d.pair_again)
        })
        .and_then(|(line, reading, _)| {
            reading.destinations.first().map(|d| {
                fill(
                    &words::courtyard_backup_detail(EN),
                    &[
                        ("device", &crate::backup::line::device_name(EN, d)),
                        ("status", &line.status),
                    ],
                )
            })
        });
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
    State {
        stores,
        backup,
        assistant: chat_live::model_downloaded(b.door),
        import,
        restored: b.door.device_get(RESTORED).is_some(),
        not_now: not_now(b.door),
    }
}

fn not_now(door: &dyn Door) -> u32 {
    door.device_get(NOT_NOW)
        .and_then(|mask| mask.parse().ok())
        .unwrap_or(0)
}

/// Home's day-one card: the mark and the next step. `None` once no step is left.
pub fn card(b: &mut Build<'_>, state: &State) -> Option<wire::RoomBlock> {
    let next = state.next()?;
    let step = match next {
        0 => words::courtyard_next_apps(EN),
        2 => words::courtyard_next_chat(EN),
        _ => words::courtyard_next_data(EN),
    };
    let settled = state
        .looks()
        .iter()
        .filter(|look| matches!(look, Look::Done | Look::NotNow))
        .count();
    Some(blocks::block(wire::room_block::Kind::Setup(
        wire::RoomSetup {
            title: words::courtyard_title(EN),
            body: fill(
                &words::courtyard_next(EN),
                &[("step", &step), ("n", &(settled + 1).min(4).to_string())],
            ),
            mark: Some(state.mark()),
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
    Registry::new().exact(COURTYARD, || Box::new(Courtyard))
}

struct Courtyard;

fn bar(at: usize, look: Look, next: bool) -> wire::RoomMark {
    let room = ROOMS[at];
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Glyph(wire::RoomGlyph {
            mark: Some(wire::CourtyardMark {
                lit: if look == Look::Done { room } else { 0 },
                half: if look == Look::Partial { room } else { 0 },
                coming: if next && look == Look::NotYet {
                    room
                } else {
                    0
                },
                bar: true,
                room,
                ..wire::CourtyardMark::default()
            }),
            ..blocks::glyph("", "")
        })),
    }
}

impl Courtyard {
    fn status_row(
        b: &mut Build<'_>,
        at: usize,
        state: &State,
        detail: &str,
        action: Option<(&str, Handler)>,
    ) -> wire::RoomBlock {
        let look = state.looks()[at];
        let next = state.next() == Some(at);
        let title = match (at, look) {
            (_, Look::NotNow) => words::courtyard_not_now(EN),
            (0, Look::Done) => words::courtyard_apps_done(EN),
            (0, Look::Partial) => words::courtyard_apps_partial(EN),
            (0, _) => words::courtyard_apps_none(EN),
            (1, Look::Done) => words::courtyard_backup_done(EN),
            (1, _) => words::home_backup_unpaired_status(EN),
            (2, Look::Done) => words::courtyard_chat_done(EN),
            (2, _) => words::courtyard_chat_none(EN),
            (_, Look::Done) if state.import.is_none() => words::courtyard_data_restored(EN),
            (_, Look::Done) => words::courtyard_data_done(EN),
            _ => words::courtyard_data_none(EN),
        };
        let detail = if look == Look::NotNow {
            words::courtyard_not_now_detail(EN)
        } else {
            detail.to_owned()
        };
        let mut row = blocks::still_row(&mut b.sel, &format!("courtyard/{at}"), &title)
            .mark(bar(at, look, next))
            .meta(&detail);
        if let Some((label, handler)) = action.filter(|_| look != Look::Done) {
            row = row.trailing_key(&mut b.sel, &format!("courtyard/{at}/go"), label, handler);
        }
        row.into_block()
    }

    fn section(
        b: &mut Build<'_>,
        at: usize,
        state: &State,
        rows: Vec<wire::RoomBlock>,
    ) -> wire::RoomBlock {
        let look = state.looks()[at];
        let mut section =
            blocks::section(&mut b.sel, &format!("courtyard/{at}/room"), &room_name(at));
        if look != Look::Done {
            let label = if look == Look::NotNow {
                words::courtyard_set_up(EN)
            } else {
                words::courtyard_not_now(EN)
            };
            section = section.trailing(blocks::action(
                &mut b.sel,
                &format!("courtyard/{at}/later"),
                &label,
                "",
                Handler::Tag(format!("{LATER}{at}")),
            ));
        }
        section.blocks(rows).into_block()
    }

    fn apps(b: &mut Build<'_>, state: &State) -> wire::RoomBlock {
        let connected = state
            .stores
            .iter()
            .filter(|store| store.link == Link::Connected)
            .count();
        let detail = fill(
            &words::courtyard_apps_count(EN),
            &[
                ("n", &connected.to_string()),
                ("m", &state.stores.len().to_string()),
            ],
        );
        let mut rows = vec![Self::status_row(b, 0, state, &detail, None)];
        for store in &state.stores {
            let id = format!("courtyard/store/{}", store.key);
            let system = first::system(store.key);
            let (said, action) = match store.link {
                Link::Connected => (words::courtyard_store_connected(EN), None),
                Link::Partly => (
                    words::courtyard_store_partly(EN),
                    Some((words::courtyard_connect(EN), first::import(store.key))),
                ),
                Link::Off => (
                    words::courtyard_store_off(EN),
                    Some((words::courtyard_connect(EN), first::import(store.key))),
                ),
                Link::Refused => (
                    words::courtyard_store_off(EN),
                    Some((
                        words::courtyard_open_settings(EN),
                        first::settings(store.key),
                    )),
                ),
            };
            let partly_following =
                store.link == Link::Partly && first::following(b.door, store.key);
            let row = if store.link == Link::Connected || partly_following {
                blocks::row(
                    &mut b.sel,
                    &id,
                    &store.name,
                    Handler::Open(follow::store_route(system)),
                )
                .meta(&said)
                .chevron()
            } else if let Some((label, handler)) = action {
                blocks::still_row(&mut b.sel, &id, &store.name)
                    .meta(&said)
                    .trailing_key(&mut b.sel, &format!("{id}/go"), &label, handler)
            } else {
                blocks::still_row(&mut b.sel, &id, &store.name).meta(&said)
            };
            rows.push(row.indent().into_block());
        }
        Self::section(b, 0, state, rows)
    }

    fn data(b: &mut Build<'_>, state: &State) -> wire::RoomBlock {
        let detail = match (&state.import, state.restored) {
            (Some(label), _) if !label.is_empty() => {
                fill(&words::courtyard_data_detail(EN), &[("label", label)])
            }
            (Some(_), _) => String::new(),
            (None, true) => words::courtyard_data_restored_detail(EN),
            (None, false) => words::first_launch_data_body(EN),
        };
        let mut rows = vec![Self::status_row(b, 3, state, &detail, None)];
        let choices = [
            (
                "statement",
                words::courtyard_import_statement(EN),
                Handler::Open(money::IMPORT_CSV.to_owned()),
            ),
            (
                "calendar",
                words::courtyard_import_calendar(EN),
                Handler::Open(calendar::IMPORT_ICS.to_owned()),
            ),
            (
                "contacts",
                words::courtyard_import_contacts(EN),
                Handler::Open(super::people::PEOPLE.to_owned()),
            ),
            (
                "notes",
                words::courtyard_import_notes(EN),
                Handler::Open(super::notes::NOTES.to_owned()),
            ),
        ];
        for (id, label, handler) in choices {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    &format!("courtyard/import/{id}"),
                    &label,
                    handler,
                )
                .chevron()
                .indent()
                .into_block(),
            );
        }
        Self::section(b, 3, state, rows)
    }
}

impl RoomScreen for Courtyard {
    fn key(&self) -> String {
        COURTYARD.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let counts = first::counts(b);
        let state = read(b, counts.as_ref());
        let apps = Self::apps(b, &state);
        let backup_row = Self::status_row(
            b,
            1,
            &state,
            &state
                .backup
                .clone()
                .unwrap_or_else(|| words::first_launch_backups_body(EN)),
            Some((
                &words::home_backup_unpaired_action(EN),
                Handler::Tag(PAIR.to_owned()),
            )),
        );
        let backups = Self::section(b, 1, &state, vec![backup_row]);
        let chat_detail = if state.assistant {
            words::courtyard_chat_done_detail(EN)
        } else {
            words::first_launch_chat_body(EN)
        };
        let chat_row = Self::status_row(
            b,
            2,
            &state,
            &chat_detail,
            Some((
                &words::courtyard_download(EN),
                Handler::Tag("tab/chat".to_owned()),
            )),
        );
        let chat = Self::section(b, 2, &state, vec![chat_row]);
        let data = Self::data(b, &state);
        let mut header = blocks::hero(&words::courtyard_title(EN));
        header = header.mark(wire::RoomMark {
            kind: Some(wire::room_mark::Kind::Glyph(wire::RoomGlyph {
                mark: Some(state.mark()),
                ..blocks::glyph("", "")
            })),
        });
        room(wire::RoomKind::Sheet, COURTYARD)
            .title(&words::courtyard_title(EN))
            .ready(vec![header.block(), apps, backups, chat, data])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(at) = tag
            .strip_prefix(LATER)
            .and_then(|at| at.parse::<usize>().ok())
        {
            if let Some(room) = ROOMS.get(at) {
                let mask = not_now(e.door) ^ room;
                let _ = e.door.device_put(NOT_NOW, &mask.to_string());
            }
            return Outcome::default();
        }
        match tag {
            PAIR => shell::open_backup(),
            "tab/chat" => Outcome::push(super::chat::CHAT),
            _ => Outcome::default(),
        }
    }
}

/// Onboarding's one step after Welcome: a switch per store; switching one on asks the phone then.
pub fn connect(b: &mut Build<'_>) -> wire::Room {
    b.watch(&[follow::WATCH]);
    let reminders = b.door.reminders_source();
    let mut rows = Vec::new();
    for (store, _, _) in STORES
        .iter()
        .filter(|(store, _, _)| *store != "reminders" || reminders)
    {
        let system = first::system(store);
        let status = follow::status(b.door, system);
        let Some(link) = link_of(status.as_ref(), store, false) else {
            continue;
        };
        let on = matches!(link, Link::Connected | Link::Partly);
        let handler = match link {
            Link::Refused => first::settings(store),
            Link::Off => first::import(store),
            Link::Connected | Link::Partly => Handler::Open(follow::store_route(system)),
        };
        rows.push(
            blocks::still_row(
                &mut b.sel,
                &format!("connect/{store}"),
                &follow::store_name(b.door, system),
            )
            .toggle_key(&mut b.sel, &format!("connect/{store}/switch"), on, handler)
            .into_block(),
        );
    }
    let list = blocks::section(&mut b.sel, "connect/stores", "")
        .blocks(rows)
        .into_block();
    let done = blocks::action(
        &mut b.sel,
        "connect/continue",
        &words::connect_continue(EN),
        "",
        Handler::Tag(CONNECTED_TAG.to_owned()),
    );
    room(wire::RoomKind::SystemPlace, CONNECT)
        .title(&words::connect_title(EN))
        .ready(vec![
            blocks::hero(&words::connect_title(EN))
                .mark(wire::RoomMark {
                    kind: Some(wire::room_mark::Kind::Glyph(wire::RoomGlyph {
                        mark: Some(blocks::courtyard(0, ROOM_A)),
                        ..blocks::glyph("", "")
                    })),
                })
                .block(),
            blocks::prose(&words::connect_body(EN)),
            list,
            blocks::footer(&words::connect_foot(EN)),
        ])
        .foot(done)
        .build()
}

/// Whether Home shows Connect your apps instead: a day-one vault not restored, not yet answered.
#[must_use]
pub fn owes_connect(door: &dyn Door, day_one: bool) -> bool {
    day_one && door.device_get(ASKED).is_none() && door.device_get(RESTORED).is_none()
}

pub fn connected(door: &dyn Door) -> Outcome {
    let _ = door.device_put(ASKED, "1");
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
    fn health_with_refused_types_is_partly_and_a_tile_with_data_is_never_off() {
        let health = wire::FollowStatus {
            enrolled: true,
            refused: vec!["sleep".to_owned()],
            ..wire::FollowStatus::default()
        };
        assert_eq!(link_of(Some(&health), "health", false), Some(Link::Partly));
        assert_eq!(link_of(None, "calendar", true), Some(Link::Partly));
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
    }

    #[test]
    fn connect_your_apps_is_asked_once_on_day_one_and_never_after_a_restore() {
        let phone = Phone::default();
        assert!(owes_connect(&phone, true));
        assert!(
            !owes_connect(&phone, false),
            "a vault with content skips it"
        );
        let _ = connected(&phone);
        assert!(!owes_connect(&phone, true));
        let restored = Phone::default();
        let _ = restored.device_put(RESTORED, "1");
        assert!(!owes_connect(&restored, true));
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
