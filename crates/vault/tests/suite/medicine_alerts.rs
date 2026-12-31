use crate::common;

use centraid_vault::alerts;
use centraid_vault::commands::Registry;
use centraid_vault::{Command, CommandStatus, Principal};
use serde_json::{Value, json};

struct World {
    scratch: common::Scratch,
    registry: Registry,
}

impl World {
    fn new(seed: &str) -> Self {
        Self {
            scratch: common::Scratch::founded(seed).expect("a vault"),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn run(&self, name: &str, input: Value) -> Result<Value, String> {
        let command = Command::new(name, input);
        let owner = Principal::owner("phone");
        let outcome = self
            .scratch
            .vault
            .execute(&self.registry, &owner, &command)
            .map_err(|error| error.to_string())?;
        if outcome.status == CommandStatus::Executed {
            Ok(outcome.output)
        } else {
            Err(common::said(&outcome).unwrap_or_default())
        }
    }

    fn ok(&self, name: &str, input: Value) -> Value {
        self.run(name, input)
            .unwrap_or_else(|why| panic!("`{name}`: {why}"))
    }

    fn add(&self, more: Value) -> String {
        let id = self.scratch.vault.ids().next();
        let mut input = json!({"id": id, "title": "Metformin", "plan": {
            "starts_on": "2026-01-01", "dose": "1 tablet", "note": "With food",
            "rule": "FREQ=DAILY", "times": ["08:00", "20:00"]}});
        for (key, value) in more.as_object().expect("fields") {
            if key == "supply" {
                input["plan"][key] = value.clone();
            } else {
                input[key] = value.clone();
            }
        }
        self.ok("medicine.add", input);
        id
    }

    fn edit(&self, id: &str, more: Value) -> Result<Value, String> {
        let rev: i64 = self
            .scratch
            .vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT edit_version FROM entity WHERE kind = 'medicine'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .expect("a revision");
        let mut input = json!({"id": id, "expected_rev": rev});
        for (key, value) in more.as_object().expect("fields") {
            input[key] = value.clone();
        }
        self.run("medicine.edit", input)
    }

    fn record(&self, id: &str, day: &str, slot: &str, status: &str, at: &str) {
        self.ok(
            "medicine.record",
            json!({"id": id, "dose": {"day": day, "slot": slot, "status": status, "at": at}}),
        );
    }

    /// Every firing: its key, and the name a phone keeps for it without the reminder.
    fn firings(&self) -> Vec<(String, String)> {
        common::index::drain(&self.scratch.vault);
        let mut rows: Vec<_> = self
            .scratch
            .vault
            .read(|c| {
                let ahead = alerts::next(c, "0000", "0000", 1000)?;
                let ids: Vec<&str> = ahead.iter().map(|a| a.reminder_id.as_str()).collect();
                let notices = alerts::notices_for(c, &ids)?;
                Ok(ahead
                    .iter()
                    .map(|alert| {
                        let key = (alert.reminder_id.clone(), alert.fire_key.clone());
                        let dose = notices[&key].at.clone().unwrap_or_default();
                        (alert.fire_key.clone(), dose)
                    })
                    .collect())
            })
            .expect("rows");
        rows.sort();
        rows
    }

    fn keys(&self) -> Vec<String> {
        self.firings().into_iter().map(|(key, _)| key).collect()
    }

    fn name_of(&self, dose: &str) -> String {
        self.scratch
            .vault
            .read(|c| {
                let rows = alerts::next(c, "0000", "0000", 1000)?;
                let row = rows
                    .iter()
                    .find(|row| row.fire_key == dose)
                    .expect("a dose");
                Ok(alerts::firing_id(&row.reminder_id, Some(dose)))
            })
            .expect("a name")
    }
}

#[test]
fn the_next_doses_ring_even_when_nobody_opens_the_app() {
    let w = World::new("medicine_ahead");
    let id = w.add(json!({}));
    let keys = w.keys();
    assert_eq!(keys.len(), 28);
    assert_eq!(keys[0], "2026-01-01T08:00");
    assert_eq!(keys[27], "2026-01-14T20:00");

    w.scratch.vault.rebuild_index().expect("rebuilds");
    assert_eq!(w.keys(), keys);

    w.record(&id, "2026-01-01", "08:00", "taken", "2026-01-01T08:01:00Z");
    assert!(!w.keys().contains(&"2026-01-01T08:00".to_owned()));
    w.ok("history.undo", json!({"id": id}));
    assert_eq!(w.keys()[0], "2026-01-01T08:00");

    w.scratch.clock.advance_days(1);
    assert_eq!(w.scratch.vault.advance_alerts().expect("advance"), 1);
    assert_eq!(w.scratch.vault.advance_alerts().expect("again"), 0);
    let keys = w.keys();
    assert_eq!(keys.last().expect("a dose"), "2026-01-15T20:00");
    assert_eq!(
        keys[0], "2026-01-01T08:00",
        "a missed dose keeps its banner"
    );
}

#[test]
fn a_snooze_moves_one_dose_of_one_day() {
    let w = World::new("medicine_snooze");
    let id = w.add(json!({}));
    w.scratch.clock.advance_days(1);
    w.scratch.vault.advance_alerts().expect("advance");
    let yesterday = w.name_of("2026-01-01T20:00");
    assert_eq!(
        alerts::named(&yesterday).1,
        Some(("2026-01-01".to_owned(), "20:00".to_owned()))
    );
    let until = "2026-01-02T09:30:00.000Z";
    let snooze = json!({"entity_id": id, "reminder_id": yesterday, "until": until});
    w.ok("alert.snooze", snooze.clone());
    let firings = w.firings();
    assert!(firings.contains(&(until.to_owned(), "2026-01-01T20:00".to_owned())));
    let keys = w.keys();
    assert!(!keys.contains(&"2026-01-01T20:00".to_owned()));
    assert!(keys.contains(&"2026-01-02T20:00".to_owned()));

    w.record(
        &id,
        "2026-01-01",
        "20:00",
        "skipped",
        "2026-01-02T00:10:00Z",
    );
    assert!(!w.keys().contains(&until.to_owned()));
    w.run("alert.snooze", snooze)
        .expect_err("a recorded dose has no alert to move");
}

#[test]
fn a_low_supply_says_so_once_and_undo_takes_it_back() {
    let w = World::new("medicine_supply");
    let id = w.add(json!({"supply": 12, "low_at": 10, "alert": false}));
    assert!(w.keys().is_empty());
    w.record(&id, "2026-01-01", "08:00", "taken", "2026-01-01T08:00:00Z");
    w.record(
        &id,
        "2026-01-01",
        "20:00",
        "skipped",
        "2026-01-01T20:00:00Z",
    );
    assert!(w.keys().is_empty());
    w.record(&id, "2026-01-02", "08:00", "taken", "2026-01-02T08:05:00Z");
    assert_eq!(w.keys(), ["2026-01-02T08:06:00.000Z"]);
    w.ok("history.undo", json!({"id": id}));
    assert!(w.keys().is_empty());
    w.record(&id, "2026-01-02", "08:00", "taken", "2026-01-02T08:05:00Z");
    w.record(&id, "2026-01-02", "20:00", "taken", "2026-01-02T20:00:00Z");
    assert_eq!(w.keys(), ["2026-01-02T08:06:00.000Z"]);

    w.edit(&id, json!({"supply": 60})).expect("a new box");
    assert!(w.keys().is_empty(), "a new box starts again");
    w.ok("history.undo", json!({"id": id}));
    assert_eq!(w.keys(), ["2026-01-02T08:06:00.000Z"]);
}

#[test]
fn one_save_changes_the_medicine_and_one_undo_brings_it_back() {
    let w = World::new("medicine_edit");
    let id = w.add(json!({}));
    w.record(&id, "2026-01-01", "08:00", "taken", "2026-01-01T08:00:00Z");
    let before = w.keys();
    let edit = json!({"title": "Metformin XR", "alert": true, "supply": 30, "low_at": 5,
        "plan": {"starts_on": "2026-01-02", "dose": "2 tablets", "rule": "FREQ=DAILY", "times": ["09:15"]}});
    let mut today = edit.clone();
    today["plan"]["starts_on"] = json!("2026-01-01");
    w.edit(&id, today).expect_err("today already has a dose");
    w.edit(&id, edit).expect("an edit");
    let keys = w.keys();
    assert_eq!(keys[0], "2026-01-01T20:00", "today keeps its own plan");
    assert_eq!(keys[1], "2026-01-02T09:15");
    assert!(!keys.contains(&"2026-01-02T08:00".to_owned()));
    w.ok("history.undo", json!({"id": id}));
    assert_eq!(w.keys(), before, "one undo, alerts and all");

    w.edit(&id, json!({"alert": false})).expect("alerts off");
    assert!(w.keys().is_empty());
    w.edit(&id, json!({"low_at": 5}))
        .expect_err("nothing to count");
    w.run("reminder.add", json!({"entity_id": id, "offset_min": 10}))
        .expect_err("a lead no dose reads would never ring");
}

#[test]
fn a_medicine_in_the_trash_is_silent() {
    let w = World::new("medicine_trash");
    let id = w.add(json!({}));
    w.ok("entity.trash", json!({"id": id}));
    assert!(w.keys().is_empty());
    w.ok("entity.restore", json!({"id": id}));
    assert_eq!(w.keys().len(), 28);
}
