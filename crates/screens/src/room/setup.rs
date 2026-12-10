//! HOME'S SETUP CARD (owner ruling 2026-12-09, courtyard): the mark fills one room per step, A apps
//! connected, B backed up, C the assistant downloaded, D data imported. Rust decides each step, its
//! words and its one verb; once all four are in, the card is drawn complete with a settle selector,
//! the shell plays the settle and sends it, and the card never returns.

use centraid_api_proto::core_v1 as wire;

use super::blocks::{self, ROOM_A, ROOM_B, ROOM_C, ROOM_D};
use super::chat_live;
use super::first;
use super::money;
use super::screen::Build;
use super::selector::Handler;
use super::shell;
use crate::strings::{Locale, fill, home as words};

const EN: Locale = Locale::En;

pub const CLOSED: &str = "setup.closed";
pub const IMPORTED: &str = "setup.imported";
pub const LANDED: &str = "setup.backup-landed";
pub const SETTLED_TAG: &str = "setup:settled";
pub const LANDED_TAG: &str = "setup:landed";

type Name = fn(Locale) -> String;

const STORES: [(&str, Name); 5] = [
    ("calendar", words::app_calendar),
    ("photos", words::app_photos),
    ("people", words::app_people),
    ("reminders", words::app_reminders),
    ("health", words::app_health),
];

pub struct State {
    apps: Vec<String>,
    backup: Option<String>,
    assistant: bool,
    data: bool,
}

impl State {
    fn done(&self) -> [bool; 4] {
        [
            !self.apps.is_empty(),
            self.backup.is_some(),
            self.assistant,
            self.data,
        ]
    }

    pub fn backed_up(&self) -> bool {
        self.backup.is_some()
    }
}

#[must_use]
pub fn closed(b: &Build<'_>) -> bool {
    b.door.device_get(CLOSED).is_some()
}

#[must_use]
pub fn landed(b: &Build<'_>) -> bool {
    b.door.device_get(LANDED).is_some()
}

pub fn read(b: &mut Build<'_>) -> State {
    let reminders = b.door.reminders_source();
    let apps = STORES
        .iter()
        .filter(|(store, _)| *store != "reminders" || reminders)
        .filter_map(|(store, name)| {
            let status = super::follow::status(b.door, first::system(store))?;
            if !status.enrolled || status.blocked != 0 {
                return None;
            }
            let name = name(EN);
            Some(if *store == "health" && super::follow::uncertain(&status) {
                fill(&words::setup_partial(EN), &[("app", &name)])
            } else {
                name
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
        .and_then(|(_, reading, _)| {
            reading
                .destinations
                .first()
                .map(|d| crate::backup::line::device_name(EN, d))
        });
    State {
        apps,
        backup,
        assistant: chat_live::model_downloaded(b.door),
        data: b.door.device_get(IMPORTED).is_some(),
    }
}

pub fn block(b: &mut Build<'_>, state: &State) -> wire::RoomBlock {
    let done = state.done();
    let ready = done.iter().filter(|done| **done).count();
    let next = done.iter().position(|done| !*done);
    let rooms = [ROOM_A, ROOM_B, ROOM_C, ROOM_D];
    let lit = rooms
        .iter()
        .zip(done)
        .filter(|(_, done)| *done)
        .fold(0, |mask, (room, _)| mask | room);
    let coming = next.map_or(0, |at| rooms[at]);
    let step = |at: usize, title: String, detail: String, action: Option<wire::RoomAction>| {
        wire::RoomSetupStep {
            room: Some(blocks::room_bar(rooms[at], done[at], next == Some(at))),
            title,
            detail,
            done: done[at],
            action: action.filter(|_| !done[at]).map(|mut action| {
                action.quiet = next != Some(at);
                action
            }),
        }
    };
    let download = blocks::action(
        &mut b.sel,
        "setup/download",
        &words::setup_download(EN),
        "",
        Handler::Tag("tab/chat".to_owned()),
    );
    let import = blocks::action(
        &mut b.sel,
        "setup/import",
        &words::setup_import(EN),
        "",
        Handler::Open(money::IMPORT_CSV.to_owned()),
    );
    let steps = vec![
        step(0, words::setup_apps(EN), state.apps.join(", "), None),
        step(
            1,
            words::setup_backup(EN),
            state.backup.clone().unwrap_or_default(),
            None,
        ),
        step(2, words::setup_assistant(EN), String::new(), Some(download)),
        step(3, words::setup_data(EN), String::new(), Some(import)),
    ];
    let complete = next.is_none();
    blocks::block(wire::room_block::Kind::Setup(wire::RoomSetup {
        title: if complete {
            words::setup_complete_title(EN)
        } else {
            words::setup_title(EN)
        },
        body: if complete {
            words::setup_complete_body(EN)
        } else {
            words::setup_body(EN)
        },
        mark: Some(wire::CourtyardMark {
            outline: true,
            ..blocks::courtyard(lit, coming)
        }),
        mark_label: fill(&words::setup_rooms_ready(EN), &[("n", &ready.to_string())]),
        steps,
        settle_selector_id: if complete {
            b.sel
                .on("setup/settle", Handler::Tag(SETTLED_TAG.to_owned()))
        } else {
            String::new()
        },
    }))
}

pub fn landed_selector(b: &mut Build<'_>, state: &State) -> String {
    if state.backed_up() && !landed(b) {
        b.sel.on("home/landed", Handler::Tag(LANDED_TAG.to_owned()))
    } else {
        String::new()
    }
}

pub fn settle(door: &dyn super::door::Door) {
    let _ = door.device_put(CLOSED, "1");
    let _ = door.device_put(LANDED, "1");
}

pub fn land(door: &dyn super::door::Door) {
    let _ = door.device_put(LANDED, "1");
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::super::door::{Done, Door, Refused};
    use super::super::selector::Act;
    use super::super::ui::Ui;
    use super::*;

    #[derive(Default)]
    struct Phone {
        flags: RefCell<BTreeMap<String, String>>,
    }

    impl Door for Phone {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn device_get(&self, key: &str) -> Option<String> {
            self.flags.borrow().get(key).cloned()
        }

        fn device_put(&self, key: &str, value: &str) -> Result<(), Refused> {
            self.flags
                .borrow_mut()
                .insert(key.to_owned(), value.to_owned());
            Ok(())
        }
    }

    fn state(done: [bool; 4]) -> State {
        State {
            apps: if done[0] {
                vec!["Calendar".to_owned(), "Photos".to_owned()]
            } else {
                Vec::new()
            },
            backup: done[1].then(|| "Study Mac".to_owned()),
            assistant: done[2],
            data: done[3],
        }
    }

    fn drawn(phone: &Phone, done: [bool; 4]) -> wire::RoomSetup {
        let mut ui = Ui::default();
        let mut b = Build::new(&mut ui, phone, 0);
        match block(&mut b, &state(done)).kind {
            Some(wire::room_block::Kind::Setup(setup)) => setup,
            other => panic!("not the setup card: {other:?}"),
        }
    }

    fn rooms(setup: &wire::RoomSetup) -> Vec<(u32, u32, u32)> {
        setup
            .steps
            .iter()
            .map(|step| {
                let room = step.room.as_ref().expect("each step is a room's bar");
                assert!(room.bar);
                (room.lit, room.coming, room.room)
            })
            .collect()
    }

    #[test]
    fn a_fresh_vault_has_four_open_rooms_and_the_first_is_coming() {
        let card = drawn(&Phone::default(), [false; 4]);
        assert_eq!(card.title, "Finish your courtyard");
        assert_eq!(card.mark_label, "0 of 4 rooms ready");
        assert_eq!(card.mark.as_ref().map(|m| (m.lit, m.coming)), Some((0, 1)));
        assert_eq!(
            rooms(&card),
            [(0, 1, 1), (0, 0, 2), (0, 0, 4), (0, 0, 8)],
            "only the next undone room is dashed in its colour"
        );
        assert!(card.settle_selector_id.is_empty());
        let verbs: Vec<&str> = card
            .steps
            .iter()
            .filter_map(|step| step.action.as_ref().map(|action| action.label.as_str()))
            .collect();
        assert_eq!(verbs, ["Download", "Import"], "A and B have no verb");
        assert!(card.mark.as_ref().is_some_and(|mark| mark.outline));
        let quiet: Vec<bool> = card
            .steps
            .iter()
            .filter_map(|step| step.action.as_ref().map(|action| action.quiet))
            .collect();
        assert_eq!(quiet, [true, true], "only the next step's verb is filled");
        let card = drawn(&Phone::default(), [true, true, false, false]);
        let quiet: Vec<bool> = card
            .steps
            .iter()
            .filter_map(|step| step.action.as_ref().map(|action| action.quiet))
            .collect();
        assert_eq!(quiet, [false, true]);
    }

    #[test]
    fn done_steps_name_what_they_hold_and_drop_their_verb() {
        let card = drawn(&Phone::default(), [true, true, false, false]);
        assert_eq!(card.mark_label, "2 of 4 rooms ready");
        assert_eq!(card.mark.as_ref().map(|m| (m.lit, m.coming)), Some((3, 4)));
        assert_eq!(rooms(&card), [(1, 0, 1), (2, 0, 2), (0, 4, 4), (0, 0, 8)],);
        let details: Vec<&str> = card.steps.iter().map(|s| s.detail.as_str()).collect();
        assert_eq!(details, ["Calendar, Photos", "Study Mac", "", ""]);
        let done: Vec<bool> = card.steps.iter().map(|step| step.done).collect();
        assert_eq!(done, [true, true, false, false]);
        assert_eq!(
            card.steps
                .iter()
                .filter(|step| step.action.is_some())
                .count(),
            2
        );
    }

    #[test]
    fn a_later_step_can_be_done_before_an_earlier_one() {
        let card = drawn(&Phone::default(), [false, false, true, true]);
        assert_eq!(card.mark.as_ref().map(|m| (m.lit, m.coming)), Some((12, 1)));
        assert!(
            card.steps[2..].iter().all(|step| step.action.is_none()),
            "a done step offers nothing"
        );
    }

    #[test]
    fn four_rooms_in_draws_the_complete_card_with_the_settle_selector_and_no_verbs() {
        let card = drawn(&Phone::default(), [true; 4]);
        assert_eq!(card.title, "Your courtyard is complete");
        assert_eq!(card.mark.as_ref().map(|m| (m.lit, m.coming)), Some((15, 0)));
        assert!(!card.settle_selector_id.is_empty());
        assert!(
            card.steps
                .iter()
                .all(|step| step.done && step.action.is_none())
        );
    }

    #[test]
    fn settling_closes_the_card_for_good() {
        let phone = Phone::default();
        let mut ui = Ui::default();
        assert!(!closed(&Build::new(&mut ui, &phone, 0)));
        settle(&phone);
        assert!(closed(&Build::new(&mut ui, &phone, 0)));
        assert!(landed(&Build::new(&mut ui, &phone, 0)));
    }

    #[test]
    fn the_first_backup_lands_once() {
        let phone = Phone::default();
        let mut ui = Ui::default();
        let backed = state([false, true, false, false]);
        let unbacked = state([false; 4]);
        let mut b = Build::new(&mut ui, &phone, 0);
        assert!(landed_selector(&mut b, &unbacked).is_empty());
        assert!(!landed_selector(&mut b, &backed).is_empty());
        land(&phone);
        let mut b = Build::new(&mut ui, &phone, 0);
        assert!(
            landed_selector(&mut b, &backed).is_empty(),
            "once the shell has played it, never again"
        );
    }
}
