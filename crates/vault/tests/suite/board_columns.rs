//! The columns the ruled boards needed before the freeze (#1214: O-13 list sections, O-18 journal
//! mood): each is written by its command, read back, refused where the model says no, carried by
//! the export that holds its kind, and back after a backup is restored.

use crate::backup_support;

use backup_support::{Rig, T0};
use centraid_vault::backup::engine::{Env, GatewayPass, Policy, Step};
use centraid_vault::backup::restore::Restore;
use centraid_vault::backup::store::{MemoryStore, Store};
use centraid_vault::commands::Registry;
use centraid_vault::{Command, CommandStatus, Principal, Vault};
use serde_json::{Value, json};

struct Phone {
    rig: Rig,
    registry: Registry,
}

impl Phone {
    fn new(seed: &str) -> Self {
        Self {
            rig: Rig::new(seed),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn run(&self, name: &str, input: Value) -> centraid_vault::CommandOutcome {
        self.rig.scratch.clock.advance_ms(1_000);
        self.rig
            .vault()
            .execute(
                &self.registry,
                &Principal::owner("phone"),
                &Command::new(name, input),
            )
            .unwrap_or_else(|error| panic!("`{name}`: {error}"))
    }

    fn ok(&self, name: &str, input: Value) -> Value {
        let outcome = self.run(name, input);
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {:?}",
            outcome.detail
        );
        outcome.output
    }

    fn refused(&self, name: &str, input: Value) -> String {
        let outcome = self.run(name, input);
        assert_eq!(
            outcome.status,
            CommandStatus::Failed,
            "{name} was not refused"
        );
        crate::common::said(&outcome).expect("a sentence")
    }
}

fn text(vault: &Vault, sql: &str, id: &str) -> Option<String> {
    let id_bytes = centraid_vault::id::parse_id_bytes(id).expect("valid id");
    vault
        .read(|c| {
            Ok(c.query_row(sql, [id_bytes], |row| match row.get_ref(0)? {
                rusqlite::types::ValueRef::Null => Ok(None),
                rusqlite::types::ValueRef::Text(bytes) => {
                    Ok(Some(String::from_utf8(bytes.to_vec()).expect("utf-8")))
                }
                rusqlite::types::ValueRef::Blob(bytes) => {
                    let arr: [u8; 16] = bytes.try_into().expect("16-byte id");
                    Ok(Some(centraid_vault::id::format_id_bytes(&arr).expect("id")))
                }
                other => panic!("unexpected value: {other:?}"),
            })?)
        })
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

fn ics(phone: &Phone, input: Value) -> String {
    let out = phone.ok("task.export_ics", input);
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        out["content"].as_str().expect("content"),
    )
    .expect("base64");
    String::from_utf8(bytes)
        .expect("utf-8")
        .replace("\r\n ", "")
}

/// Back the vault up to one gateway and restore its records into a fresh file.
fn restored(phone: &Phone, dir: &std::path::Path) -> Vault {
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    phone.rig.pair(&store);
    phone.rig.snapshot(T0);
    let env = Env::new(
        phone.rig.vault(),
        &phone.rig.keys,
        &phone.rig.state,
        Policy::WIFI,
        T0,
    );
    let mut pass = GatewayPass::new(&env, &store as &dyn Store).expect("a pass");
    for _ in 0..10_000 {
        match pass.step().expect("step") {
            Step::Worked | Step::Restarted => {}
            Step::Done => break,
            Step::Stopped(stop) => panic!("stopped: {stop:?}"),
        }
    }
    assert!(pass.is_over(), "records pass completed");
    let head = store.head().expect("head").expect("a head");
    let path = dir.join("restored.db");
    Restore::open(&phone.rig.keys, &[&store as &dyn Store], &head.name)
        .expect("opens the tree")
        .records(&path)
        .expect("restores the records");
    Vault::open(&path).expect("opens")
}

#[test]
fn a_list_section_is_written_read_moved_exported_and_restored() {
    let phone = Phone::new("board_sections");
    let errands = phone.ok(
        "container.create",
        json!({ "kind": "task_list", "title": "Errands" }),
    )["id"]
        .as_str()
        .expect("a list")
        .to_owned();
    let home = phone.ok(
        "container.create",
        json!({ "kind": "task_list", "title": "Home" }),
    )["id"]
        .as_str()
        .expect("a list")
        .to_owned();
    let produce = phone.ok(
        "task_list.section_add",
        json!({ "id": errands, "title": " Produce " }),
    )["section_id"]
        .as_str()
        .expect("a section")
        .to_owned();
    let dairy = phone.ok(
        "task_list.section_add",
        json!({ "id": errands, "section_id": "01900000-0000-7000-8000-0000000000d1", "title": "Dairy" }),
    )["section_id"]
        .as_str()
        .expect("a section")
        .to_owned();
    assert_eq!(
        dairy, "01900000-0000-7000-8000-0000000000d1",
        "the phone's id is kept"
    );
    let order: Vec<String> = phone
        .rig
        .vault()
        .read(|c| {
            let mut statement = c.prepare(
                "SELECT title FROM task_section WHERE list_id = ?1 ORDER BY position, id",
            )?;
            let rows = statement
                .query_map([centraid_vault::id::parse_id_bytes(&errands)?], |row| {
                    row.get(0)
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
        .expect("reads");
    assert_eq!(
        order,
        ["Produce", "Dairy"],
        "a new section is last, its heading trimmed"
    );
    assert!(
        phone
            .refused(
                "task_list.section_add",
                json!({ "id": errands, "title": "  " })
            )
            .contains("heading")
    );
    let note = phone.ok("note.create", json!({ "title": "Shopping" }))["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    assert!(
        phone
            .refused(
                "task_list.section_add",
                json!({ "id": note, "title": "Odd" })
            )
            .contains("not a task list")
    );

    let bananas = phone.ok(
        "task.add",
        json!({ "title": "Bananas", "parent_id": errands, "section_id": produce,
                "due": "2026-03-05", "rule": "FREQ=WEEKLY" }),
    )["id"]
        .as_str()
        .expect("a task")
        .to_owned();
    let section_of =
        |vault: &Vault, id: &str| text(vault, "SELECT section_id FROM task WHERE id = ?1", id);
    assert_eq!(
        section_of(phone.rig.vault(), &bananas).as_deref(),
        Some(produce.as_str())
    );
    assert!(
        phone
            .refused(
                "task.add",
                json!({ "title": "Mop", "parent_id": home, "section_id": produce })
            )
            .contains("another list")
    );
    assert!(
        phone
            .refused(
                "task.add",
                json!({ "title": "Ripe ones", "parent_id": bananas, "section_id": produce })
            )
            .contains("subtask")
    );

    phone.ok("task.edit", json!({ "id": bananas, "section_id": dairy }));
    assert_eq!(
        section_of(phone.rig.vault(), &bananas).as_deref(),
        Some(dairy.as_str())
    );
    phone.ok("task.edit", json!({ "id": bananas, "section_id": null }));
    assert_eq!(section_of(phone.rig.vault(), &bananas), None);
    phone.ok("task.edit", json!({ "id": bananas, "section_id": produce }));

    // The next of a repeating task keeps its section.
    let next = phone.ok("task.complete", json!({ "id": bananas }))["next_id"]
        .as_str()
        .expect("a next")
        .to_owned();
    assert_eq!(
        section_of(phone.rig.vault(), &next).as_deref(),
        Some(produce.as_str())
    );

    phone.ok(
        "task_list.section_edit",
        json!({ "id": errands, "section_id": produce, "title": "Fruit and veg", "position": 9.0 }),
    );
    assert_eq!(
        text(
            phone.rig.vault(),
            "SELECT title FROM task_section WHERE id = ?1",
            &produce
        )
        .as_deref(),
        Some("Fruit and veg")
    );
    assert!(
        phone
            .refused(
                "task_list.section_edit",
                json!({ "id": home, "section_id": produce, "title": "Mine" })
            )
            .contains("not in this list")
    );

    let file = ics(&phone, json!({ "list_id": errands }));
    assert!(file.contains("X-CENTRAID-SECTION:Fruit and veg"), "{file}");

    // A backup restored has the sections and the tasks still in them.
    let dir = tempfile::tempdir().expect("a directory");
    let back = restored(&phone, dir.path());
    assert_eq!(section_of(&back, &next).as_deref(), Some(produce.as_str()));
    assert_eq!(
        text(
            &back,
            "SELECT title FROM task_section WHERE id = ?1",
            &produce
        )
        .as_deref(),
        Some("Fruit and veg")
    );

    // A task moved to another list leaves its section; removing a section leaves its tasks.
    phone.ok("entity.move", json!({ "id": bananas, "parent": home }));
    assert_eq!(section_of(phone.rig.vault(), &bananas), None);
    phone.ok(
        "task_list.section_remove",
        json!({ "id": errands, "section_id": produce }),
    );
    assert_eq!(section_of(phone.rig.vault(), &next), None);
    assert_eq!(
        text(
            phone.rig.vault(),
            "SELECT parent_id FROM entity WHERE id = ?1",
            &next
        )
        .as_deref(),
        Some(errands.as_str()),
        "the task stays in its list"
    );
}

#[test]
fn a_journal_mood_is_written_read_cleared_with_its_day_exported_and_restored() {
    let phone = Phone::new("board_mood");
    let entry = phone.ok(
        "note.create",
        json!({ "title": "Tuesday", "body": "A walk in the park.",
                "journal_on": "2026-03-03", "mood": " calm " }),
    )["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    let mood = |vault: &Vault, id: &str| text(vault, "SELECT mood FROM note WHERE id = ?1", id);
    assert_eq!(mood(phone.rig.vault(), &entry).as_deref(), Some("calm"));
    assert!(
        phone
            .refused("note.create", json!({ "title": "Plain", "mood": "calm" }))
            .contains("journal entry")
    );
    assert!(
        phone
            .refused("note.edit", json!({ "id": entry, "mood": " " }))
            .contains("a mood needs a word")
    );
    phone.ok("note.edit", json!({ "id": entry, "mood": "happy" }));
    assert_eq!(mood(phone.rig.vault(), &entry).as_deref(), Some("happy"));

    let out = phone.ok("note.export", json!({}));
    let archive = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        out["content"].as_str().expect("content"),
    )
    .expect("base64");
    let stored = String::from_utf8_lossy(&archive);
    assert!(
        stored.contains("journal: 2026-03-03\nmood: \"happy\"\n"),
        "{stored}"
    );

    let dir = tempfile::tempdir().expect("a directory");
    let back = restored(&phone, dir.path());
    assert_eq!(mood(&back, &entry).as_deref(), Some("happy"));

    // An ordinary note has no mood: clearing the day clears it.
    phone.ok("note.edit", json!({ "id": entry, "journal_on": null }));
    assert_eq!(mood(phone.rig.vault(), &entry), None);
    assert!(
        phone
            .refused("note.edit", json!({ "id": entry, "mood": "calm" }))
            .contains("journal entry")
    );
}

fn latest_version(vault: &Vault, id: &str) -> i64 {
    let id_bytes = centraid_vault::id::parse_id_bytes(id).expect("valid id");
    vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT ifnull(max(seq), 0) FROM revision WHERE entity_id = ?1",
                [id_bytes],
                |row| row.get(0),
            )?)
        })
        .expect("reads")
}

#[test]
fn an_earlier_version_puts_a_section_and_a_tasks_place_in_it_back() {
    let phone = Phone::new("board_sections_undo");
    let list = |title: &str| {
        phone.ok(
            "container.create",
            json!({ "kind": "task_list", "title": title }),
        )["id"]
            .as_str()
            .expect("a list")
            .to_owned()
    };
    let (errands, home) = (list("Errands"), list("Home"));
    let section = |title: &str| {
        phone.ok(
            "task_list.section_add",
            json!({ "id": errands, "title": title }),
        )["section_id"]
            .as_str()
            .expect("a section")
            .to_owned()
    };
    let produce = section("Produce");
    let task = phone.ok(
        "task.add",
        json!({ "title": "Bananas", "parent_id": errands, "section_id": produce }),
    )["id"]
        .as_str()
        .expect("a task")
        .to_owned();
    let section_of = |id: &str| {
        text(
            phone.rig.vault(),
            "SELECT section_id FROM task WHERE id = ?1",
            id,
        )
    };
    let home_of = |id: &str| {
        text(
            phone.rig.vault(),
            "SELECT parent_id FROM entity WHERE id = ?1",
            id,
        )
    };

    // Undo of a move: back in its list and in its section.
    phone.ok("entity.move", json!({ "id": task, "parent": home }));
    assert_eq!(section_of(&task), None);
    let seq = latest_version(phone.rig.vault(), &task);
    phone.ok("history.restore_version", json!({ "id": task, "seq": seq }));
    assert_eq!(home_of(&task).as_deref(), Some(errands.as_str()));
    assert_eq!(section_of(&task).as_deref(), Some(produce.as_str()));

    // A version that names a section since removed comes back without it.
    phone.ok("task.edit", json!({ "id": task, "title": "Ripe bananas" }));
    let named = latest_version(phone.rig.vault(), &task);
    phone.ok(
        "task_list.section_remove",
        json!({ "id": errands, "section_id": produce }),
    );
    assert_eq!(section_of(&task), None);
    phone.ok(
        "history.restore_version",
        json!({ "id": task, "seq": named }),
    );
    assert_eq!(
        text(
            phone.rig.vault(),
            "SELECT title FROM entity WHERE id = ?1",
            &task
        )
        .as_deref(),
        Some("Bananas")
    );
    assert_eq!(
        section_of(&task),
        None,
        "a section that is gone is not put back"
    );

    // Undo of adding a section: the list's earlier version has none.
    let before = latest_version(phone.rig.vault(), &errands);
    let dairy = section("Dairy");
    let after = latest_version(phone.rig.vault(), &errands);
    assert!(
        after > before,
        "adding a section makes a version of the list"
    );
    phone.ok(
        "history.restore_version",
        json!({ "id": errands, "seq": after }),
    );
    assert_eq!(
        text(
            phone.rig.vault(),
            "SELECT CAST(count(*) AS TEXT) FROM task_section WHERE id = ?1",
            &dairy
        )
        .as_deref(),
        Some("0"),
        "the restored list has no Dairy section"
    );
}

/// Undo runs `history.restore_many` over what the commit settled, newest first: removing a
/// section and undoing it puts the heading and every task's place under it back.
#[test]
fn undoing_a_section_removal_puts_the_heading_and_its_tasks_back() {
    let phone = Phone::new("board_section_remove_undo");
    let errands = phone.ok(
        "container.create",
        json!({ "kind": "task_list", "title": "Errands" }),
    )["id"]
        .as_str()
        .expect("a list")
        .to_owned();
    let produce = phone.ok(
        "task_list.section_add",
        json!({ "id": errands, "title": "Produce" }),
    )["section_id"]
        .as_str()
        .expect("a section")
        .to_owned();
    let tasks: Vec<String> = ["Bananas", "Spinach", "Lemons"]
        .into_iter()
        .map(|title| {
            phone.ok(
                "task.add",
                json!({ "title": title, "parent_id": errands, "section_id": produce }),
            )["id"]
                .as_str()
                .expect("a task")
                .to_owned()
        })
        .collect();
    let outside = phone.ok(
        "task.add",
        json!({ "title": "Stamps", "parent_id": errands }),
    )["id"]
        .as_str()
        .expect("a task")
        .to_owned();

    // The shell's Undo names every settled entity at its head, newest first; oldest first works too.
    for newest_first in [true, false] {
        let removed = phone.run(
            "task_list.section_remove",
            json!({ "id": errands, "section_id": produce }),
        );
        assert_eq!(removed.status, CommandStatus::Executed);
        for task in &tasks {
            assert_eq!(
                text(
                    phone.rig.vault(),
                    "SELECT section_id FROM task WHERE id = ?1",
                    task
                ),
                None
            );
        }
        let mut settled: Vec<&str> = removed
            .settled_entities
            .iter()
            .filter(|entity| !entity.created)
            .map(|entity| entity.id.as_str())
            .collect();
        settled.sort_unstable();
        let mut expected: Vec<&str> = tasks.iter().map(String::as_str).collect();
        expected.push(errands.as_str());
        expected.sort_unstable();
        assert_eq!(
            settled, expected,
            "the list and each task it held were settled"
        );
        let mut order: Vec<_> = removed.settled_entities.iter().collect();
        if newest_first {
            order.reverse();
        }
        let items: Vec<Value> = order
            .into_iter()
            .filter(|entity| !entity.created)
            .map(|entity| {
                json!({ "id": entity.id, "seq": entity.revision_head,
                        "expected_rev": entity.revision_head })
            })
            .collect();
        phone.ok("history.restore_many", json!({ "items": items }));
        assert_eq!(
            text(
                phone.rig.vault(),
                "SELECT title FROM task_section WHERE id = ?1",
                &produce
            )
            .as_deref(),
            Some("Produce")
        );
        for task in &tasks {
            assert_eq!(
                text(
                    phone.rig.vault(),
                    "SELECT section_id FROM task WHERE id = ?1",
                    task
                )
                .as_deref(),
                Some(produce.as_str()),
                "each task is under its heading again"
            );
        }
        assert_eq!(
            text(
                phone.rig.vault(),
                "SELECT section_id FROM task WHERE id = ?1",
                &outside
            ),
            None
        );
    }
}
