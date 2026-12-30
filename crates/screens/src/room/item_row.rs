//! The row an item has in its own app's list, drawn on the pages that show every app together:
//! search results and a tag's page.

use std::collections::BTreeMap;

use centraid_domain::apps::cards::{self, EventCard, Filed};
use centraid_domain::apps::docs::DocRow;
use centraid_domain::apps::health::WorkoutSummary;
use centraid_domain::apps::locker::{self, LockerItemSummary};
use centraid_domain::apps::money::TxnSummary;
use centraid_domain::apps::notes::NoteRow;
use centraid_domain::apps::people::PersonSummary;
use centraid_domain::apps::reminders::TaskSummary;
use centraid_domain::read::Read;

use super::blocks;
use super::door::Door;
use super::screen::Build;
use super::selector::Handler;
use crate::kit::civil;
use crate::strings::Locale;

const EN: Locale = Locale::En;

enum Card {
    Task(Box<Filed<TaskSummary>>),
    Note(Box<Filed<NoteRow>>),
    Doc(Box<DocRow>),
    Payment(Box<TxnSummary>),
    Workout(Box<WorkoutSummary>),
    Person(Box<PersonSummary>),
    Event(Box<EventCard>),
    Locker(Box<LockerItemSummary>),
}

/// The rows of a page's items, read a few at a time and never one by one.
#[derive(Default)]
pub(super) struct Cards(BTreeMap<String, Card>);

impl Cards {
    /// The cards of `items`, each a kind and an id. Locker's are left out: only Locker draws those.
    pub(super) fn of<'a>(
        b: &mut Build<'_>,
        items: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let mut by_kind: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (kind, id) in items {
            by_kind.entry(kind).or_default().push(id.to_owned());
        }
        let mut found = Self::default();
        for (kind, ids) in by_kind {
            match kind {
                "task" => found.take(b, &cards::TASKS, &ids, |card| {
                    (card.row.id.clone(), Card::Task(Box::new(card)))
                }),
                "note" => found.take(b, &cards::NOTES, &ids, |card| {
                    (card.row.id.clone(), Card::Note(Box::new(card)))
                }),
                "document" => found.take(b, &cards::DOCS, &ids, |card| {
                    (card.id.clone(), Card::Doc(Box::new(card)))
                }),
                "txn" => found.take(b, &cards::PAYMENTS, &ids, |card| {
                    (card.id.clone(), Card::Payment(Box::new(card)))
                }),
                "workout" => found.take(b, &cards::WORKOUTS, &ids, |card| {
                    (card.id.clone(), Card::Workout(Box::new(card)))
                }),
                "person" => found.take(b, &cards::PEOPLE, &ids, |card| {
                    (card.id.clone(), Card::Person(Box::new(card)))
                }),
                "event" => found.take(b, &cards::EVENTS, &ids, |card| {
                    (card.id.clone(), Card::Event(Box::new(card)))
                }),
                _ => {}
            }
        }
        found
    }

    /// Locker's own rows, for the search inside Locker while it is open.
    pub(super) fn of_locker(b: &mut Build<'_>, ids: &[String]) -> Self {
        let mut found = Self::default();
        found.take(b, &locker::CARDS, ids, |card| {
            (card.id.clone(), Card::Locker(Box::new(card)))
        });
        found
    }

    pub(super) fn holds(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    /// Each repeating event on the day it is shown for: its start there, by its id.
    pub(super) fn held_on(&mut self, starts: &BTreeMap<String, String>) {
        for (id, start) in starts {
            if let Some(Card::Event(event)) = self.0.get_mut(id) {
                let timing = if start.len() > 10 {
                    "floating"
                } else {
                    "all-day"
                };
                event.starts.clone_from(start);
                timing.clone_into(&mut event.timing);
            }
        }
    }

    /// The reminders without the name of their list, under a sentence that says it.
    pub(super) fn unfiled(&mut self) {
        for card in self.0.values_mut() {
            if let Card::Task(card) = card {
                card.home = None;
            }
        }
    }

    pub(super) fn title(&self, id: &str) -> Option<&str> {
        Some(match self.0.get(id)? {
            Card::Task(card) => &card.row.title,
            Card::Note(card) => &card.row.title,
            Card::Doc(card) => &card.title,
            Card::Payment(card) => &card.title,
            Card::Workout(card) => &card.title,
            Card::Person(card) => &card.title,
            Card::Event(card) => &card.title,
            Card::Locker(card) => &card.title,
        })
    }

    /// The lists its reminders are in: a name and an id.
    pub(super) fn lists(&self) -> impl Iterator<Item = (String, String)> {
        self.0.values().filter_map(|card| match card {
            Card::Task(card) => card.home.clone().zip(card.row.parent_id.clone()),
            _ => None,
        })
    }

    fn take<R: 'static>(
        &mut self,
        b: &mut Build<'_>,
        read: &Read<R>,
        ids: &[String],
        card: impl Fn(R) -> (String, Card),
    ) {
        for batch in ids.chunks(cards::BATCH) {
            if let Ok(answer) = b.run(read, &cards::args(batch)) {
                self.0.extend(answer.rows.into_iter().map(&card));
            }
        }
    }

    /// The item's row under `key`, or nothing for a kind with no list row of its own.
    pub(super) fn row(
        &self,
        b: &mut Build<'_>,
        id: &str,
        key: &str,
        tap: Handler,
    ) -> Option<blocks::Row> {
        let (door, sel) = (b.door, &mut b.sel);
        Some(match self.0.get(id)? {
            Card::Task(card) => {
                let extra = super::reminders::RowExtra {
                    list: card.home.as_deref(),
                    ..super::reminders::RowExtra::new(door)
                };
                let row = super::reminders::task_look(
                    sel,
                    &card.row,
                    &door.today(),
                    key,
                    tap,
                    false,
                    &extra,
                );
                row.mark(super::reminders::tick_mark(
                    sel,
                    &format!("{key}/check"),
                    &card.row,
                ))
            }
            Card::Note(card) => {
                super::notes::note_look(b, key, &card.row, card.home.as_deref(), tap)
            }
            Card::Doc(card) => super::docs::library_look(door, sel, key, card, tap),
            Card::Payment(card) => super::money::dated_look(sel, key, card, tap, &door.today()),
            Card::Workout(card) => super::health::workout_look(
                door,
                sel,
                key,
                super::health::member_units(door),
                card,
                tap,
            ),
            Card::Person(card) => {
                let role = [card.role.as_deref(), card.org.as_deref()]
                    .into_iter()
                    .flatten()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                let row = blocks::row(sel, key, &card.title, tap)
                    .mark(super::people::avatar(&card.title, &card.id))
                    .meta(&role);
                if card.starred_at.is_some() {
                    row.starred()
                } else {
                    row
                }
            }
            Card::Event(card) => {
                let row = blocks::row(sel, key, &card.title, tap)
                    .mark(blocks::glyph_mark("CalendarBlank", "calendar"))
                    .meta(&event_words(door, card));
                if card.starred_at.is_some() {
                    row.starred()
                } else {
                    row
                }
            }
            Card::Locker(card) => super::locker::item_look(sel, key, card, tap, &door.today()),
        })
    }
}

/// "Fri 12 Dec · 21:15 · Rossio": an event's day, its start and its place.
fn event_words(door: &dyn Door, event: &EventCard) -> String {
    let start = super::calendar::local_wall(door, &event.starts, &event.timing)
        .unwrap_or_else(|| event.starts.clone());
    let mut parts = vec![civil::short(
        EN,
        start.get(..10).unwrap_or_default(),
        &door.today(),
    )];
    if event.timing != "all-day"
        && let Some(time) = start.get(11..16)
    {
        parts.push(civil::time_for(EN, time, door.hour_cycle()));
    }
    parts.extend(event.place.clone().filter(|place| !place.is_empty()));
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::around::tests::{Reading, made, vault};
    use super::super::ui::Ui;
    use super::*;

    #[test]
    fn a_page_of_results_is_read_ten_at_a_time_and_never_one_by_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = vault(dir.path(), "card-bounds");
        let tasks: Vec<String> = (0..12)
            .map(|n| made(&handle, "task.add", json!({ "title": format!("Task {n}") })))
            .collect();
        let note = made(
            &handle,
            "note.create",
            json!({ "title": "Note", "body": "x" }),
        );
        let door = Reading {
            path: handle
                .with_vault(|vault| Ok(vault.path().to_owned()))
                .expect("path"),
            naming: Vec::new(),
        };
        let mut ui = Ui::default();
        let mut build = Build::new(&mut ui, &door, 1);
        let cards = Cards::of(
            &mut build,
            tasks.iter().map(|id| ("task", id.as_str())).chain([
                ("note", note.as_str()),
                ("photo", "p"),
                ("locker_item", "l"),
            ]),
        );
        assert_eq!(cards.0.len(), 13);
        assert_eq!(build.reader().expect("reader").answered(), 3);
    }
}
