//! Home's plus: a box that makes a note, and eight choices that open the apps' own forms.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::blocks;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler};
use super::{calendar, docs, health, locker, mint_uuid_v7, money, people, reminders};
use crate::strings::{Locale, health as health_words, home as words, shared};

const EN: Locale = Locale::En;
pub(super) const HOME_ADD: &str = "home/add";
pub(super) const DRAFT: &str = "home_note";
const HEALTH_ENTRY: &str = "home/add/health";
const WORDS: &str = "words";
const PHOTO: &str = "photo";
const MAX_WORDS: usize = 100_000;

pub fn registry() -> Registry {
    Registry::new()
        .exact(HOME_ADD, || Box::new(AddSheet::default()))
        .exact(HEALTH_ENTRY, || Box::new(HealthEntrySheet))
}

/// What Home says once a room opened from its plus has saved.
pub(super) fn sentence(key: &str) -> Option<String> {
    let base = |route: &str| key == route || key.starts_with(&format!("{route}/"));
    Some(if base(reminders::NEW_TASK) {
        words::added_reminder(EN)
    } else if base(calendar::NEW_EVENT) {
        words::added_event(EN)
    } else if base(money::NEW_TXN) {
        words::added_transaction(EN)
    } else if base(people::NEW_PERSON) {
        words::added_person(EN)
    } else if base(docs::ADD_SHEET) || base(docs::NEW_TEXT) {
        words::added_document(EN)
    } else if base(health::NEW_READING) || base(health::NEW_WORKOUT) {
        words::added_health_entry(EN)
    } else if base(locker::NEW_ITEM) {
        words::added_locker_item(EN)
    } else {
        return None;
    })
}

/// Words for a field that holds one line.
pub(super) fn one_line(words: &str) -> String {
    words.trim().replace(['\r', '\n'], " ")
}

struct Choice {
    id: &'static str,
    label: fn(Locale) -> String,
    icon: &'static str,
    hue: &'static str,
    route: &'static str,
    takes_words: bool,
}

const CHOICES: [Choice; 8] = [
    Choice {
        id: "reminder",
        label: words::add_reminder,
        icon: "Check",
        hue: "reminders",
        route: reminders::NEW_TASK,
        takes_words: true,
    },
    Choice {
        id: "event",
        label: words::add_event,
        icon: "Calendar",
        hue: "calendar",
        route: calendar::NEW_EVENT,
        takes_words: true,
    },
    Choice {
        id: "transaction",
        label: words::add_transaction,
        icon: "Coin",
        hue: "money",
        route: money::NEW_TXN,
        takes_words: true,
    },
    Choice {
        id: "person",
        label: words::add_person,
        icon: "User",
        hue: "people",
        route: people::NEW_PERSON,
        takes_words: true,
    },
    Choice {
        id: PHOTO,
        label: words::add_photo,
        icon: "Image",
        hue: "photos",
        route: "",
        takes_words: false,
    },
    Choice {
        id: "document",
        label: words::add_document,
        icon: "FileText",
        hue: "docs",
        route: docs::ADD_SHEET,
        takes_words: false,
    },
    Choice {
        id: "health",
        label: words::add_health_entry,
        icon: "Heart",
        hue: "health",
        route: HEALTH_ENTRY,
        takes_words: false,
    },
    Choice {
        id: "locker",
        label: words::add_locker_item,
        icon: "Lock",
        hue: "locker",
        route: locker::NEW_ITEM,
        takes_words: false,
    },
];

#[derive(Default)]
struct AddSheet {
    restored: bool,
}

fn typed(e: &Event<'_>) -> String {
    e.ui.fields.value(WORDS).unwrap_or("").to_owned()
}

/// Keep the words on this phone. `closed` says the member closed the sheet themselves, so the next
/// launch leaves it closed.
fn keep(e: &Event<'_>, closed: bool) {
    let text = typed(e);
    if text.trim().is_empty() {
        super::draft::clear(e.door, DRAFT);
    } else {
        super::draft::write(e.door, DRAFT, &json!({ "text": text, "closed": closed }));
    }
}

fn choices(b: &mut Build<'_>) -> wire::RoomBlock {
    let tiles = CHOICES
        .iter()
        .map(|choice| {
            let label = (choice.label)(EN);
            wire::RoomCategoryTile {
                selector_id: b.sel.on(
                    format!("add/{}", choice.id),
                    Handler::Tag(format!("add:{}", choice.id)),
                ),
                a11y_label: label.clone(),
                label,
                count_label: String::new(),
                glyph: Some(blocks::glyph(choice.icon, choice.hue)),
            }
        })
        .collect();
    blocks::block(wire::room_block::Kind::CategoryGrid(
        wire::RoomCategoryGrid {
            tiles,
            choices: true,
        },
    ))
}

impl RoomScreen for AddSheet {
    fn key(&self) -> String {
        HOME_ADD.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !std::mem::replace(&mut self.restored, true)
            && let Some(kept) = super::draft::read(b.door, DRAFT)
        {
            b.ui.fields
                .get_or(WORDS, kept["text"].as_str().unwrap_or_default());
        }
        let mut fields = vec![
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                WORDS,
                "",
                wire::RoomTextKind::Paragraph,
                "",
                MAX_WORDS,
            )
            .hint(&words::add_note_hint(EN))
            .focused()
            .lines(3)
            .build(),
        ];
        form::iconed(&mut fields, "app.notes", &[(WORDS, "Journal")], &[]);
        let written =
            b.ui.fields
                .value(WORDS)
                .is_some_and(|text| !text.trim().is_empty());
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::add_save_note(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_dismiss(EN),
                cancel: Handler::Tag("close".to_owned()),
                save_enabled: written,
                dirty: false,
                drafted: false,
            },
        );
        let note = form::form(fields, Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, HOME_ADD)
            .title(&words::add_title(EN))
            .ready(vec![note, choices(b)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(mut outcome) = super::attachments::handle(e, tag, input) {
            if let Some(status) = outcome.status.as_mut()
                && !status.refused
            {
                status.sentence = words::added_photo(EN);
                keep(e, true);
                outcome.nav = Nav::Pop;
            }
            return outcome;
        }
        match tag {
            WORDS => {
                keep(e, false);
                Outcome::default()
            }
            "close" => {
                keep(e, true);
                Outcome::pop()
            }
            "save" => {
                let act = Act::new(
                    "note.create",
                    json!({ "id": mint_uuid_v7(e.door.now_ms()), "title": "", "body": typed(e) }),
                );
                match e.door.act(&act) {
                    Ok(done) => {
                        super::draft::clear(e.door, DRAFT);
                        Outcome {
                            nav: Nav::Pop,
                            ..Outcome::done(&words::added_note(EN), done.undo)
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => {
                let Some(choice) = CHOICES
                    .iter()
                    .find(|choice| tag.strip_prefix("add:") == Some(choice.id))
                else {
                    return Outcome::default();
                };
                if choice.id == PHOTO {
                    return super::attachments::ask(PHOTO, "");
                }
                let text = typed(e);
                let words = (choice.takes_words && !text.trim().is_empty()).then_some(text);
                if words.is_some() {
                    super::draft::clear(e.door, DRAFT);
                } else {
                    keep(e, true);
                }
                Outcome {
                    nav: Nav::Add {
                        route: choice.route.to_owned(),
                        words,
                    },
                    ..Outcome::default()
                }
            }
        }
    }
}

struct HealthEntrySheet;

impl RoomScreen for HealthEntrySheet {
    fn key(&self) -> String {
        HEALTH_ENTRY.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let items = [
            (
                "reading",
                health_words::reading_add(EN),
                "Activity",
                health::NEW_READING,
            ),
            (
                "workout",
                health_words::workout_new(EN),
                "Gym",
                health::NEW_WORKOUT,
            ),
        ]
        .map(|(id, label, icon, route)| wire::RoomMenuItem {
            icon: icon.to_owned(),
            ..blocks::menu_item(
                &mut b.sel,
                &format!("health/{id}"),
                &label,
                Handler::Tag(route.to_owned()),
            )
        });
        let menu = blocks::menu(
            "health/menu",
            vec![blocks::menu_section("", items.to_vec())],
            &mut b.sel,
        );
        room(wire::RoomKind::Sheet, HEALTH_ENTRY)
            .title(&words::add_health_entry(EN))
            .ready(vec![blocks::menu_block(menu)])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        Outcome::swap(tag)
    }
}
