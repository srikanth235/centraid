//! A save that names the revision it replaces (#1185): `expected_rev` on the edit of each record an
//! editor saves. The same four facts for each: a stale revision is refused as `stale_revision` and
//! writes nothing, a fresh one is accepted and answers the revision the next save names, a record
//! in the trash is refused as `stale_trashed` whether or not the revision matches, and a save that
//! names none is accepted as it always was.
//!
//! The kernel's own save is the shared retitle, proved here on a note. The four-facts helper also
//! checks stale, fresh, unguarded and trashed writes for the app commands whose revisions protect
//! a full editor save, including a filed transaction and a full event edit.

use crate::common;

use centraid_vault::commands::Registry;
use centraid_vault::{Command, CommandStatus, Principal};
use serde_json::{Value, json};

struct World {
    scratch: common::Scratch,
    registry: Registry,
}

impl World {
    fn new() -> Self {
        Self {
            scratch: common::Scratch::founded("stale_save").expect("a vault"),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn with_blobs() -> Self {
        Self {
            scratch: common::Scratch::founded_with_blobs("stale_save_blobs")
                .expect("a founded vault with its content store"),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn run(&self, name: &str, input: Value) -> centraid_vault::CommandOutcome {
        self.scratch
            .vault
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
            outcome.reason
        );
        outcome.output
    }

    fn count(&self, sql: &str, id: &str) -> i64 {
        let id_bytes = centraid_vault::id::parse_id_bytes(id).expect("valid id");
        self.scratch
            .vault
            .read(|c| Ok(c.query_row(sql, [id_bytes.as_slice()], |r| r.get(0))?))
            .expect("a count")
    }

    fn versions(&self, id: &str) -> i64 {
        self.count("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", id)
    }

    /// The four facts, for one edit command over one record: `edit` builds the command's input
    /// from a revision (or none) and a distinct value, `trash` puts the record in the trash.
    fn the_four_facts(
        &self,
        command: &str,
        id: &str,
        edit: impl Fn(Option<i64>, &str) -> Value,
        trash: impl Fn(),
    ) {
        // Another surface edits it: the record is at revision 1.
        self.ok(command, edit(None, "elsewhere"));
        assert_eq!(self.versions(id), 1, "{command} after first edit");
        // A save from revision 0 is refused and writes nothing.
        let stale = self.run(command, edit(Some(0), "mine"));
        assert_eq!(stale.status, CommandStatus::Failed, "{command}");
        assert_eq!(stale.predicate.as_deref(), Some("stale_revision"));
        assert!(stale.tables.is_empty());
        assert_eq!(self.versions(id), 1);
        // From revision 1 it lands, and answers the revision the next save names.
        let fresh = self.ok(command, edit(Some(1), "mine"));
        assert_eq!(fresh["rev"], 2, "{command}");
        assert_eq!(self.versions(id), 2);
        // A save naming none is accepted and answers none.
        let plain = self.ok(command, edit(None, "again"));
        assert!(plain.get("rev").is_none());
        // In the trash it is refused as trashed, matching revision or not.
        trash();
        for rev in [3, 99] {
            let trashed = self.run(command, edit(Some(rev), "late"));
            assert_eq!(trashed.status, CommandStatus::Failed);
            assert_eq!(trashed.predicate.as_deref(), Some("stale_trashed"));
        }
    }
}

#[test]
fn a_retitle_checks_the_revision_it_replaces() {
    let w = World::new();
    let id = common::insert_note(&w.scratch.vault, "Notes").expect("a note");
    w.the_four_facts(
        "entity.retitle",
        &id,
        |rev, title| {
            let mut input = json!({ "id": id, "title": title });
            if let Some(rev) = rev {
                input["expected_rev"] = rev.into();
            }
            input
        },
        || {
            w.ok("entity.trash", json!({ "id": id }));
        },
    );
}

#[test]
fn app_editor_saves_refuse_stale_revisions_for_documents_accounts_and_filed_lines() {
    let w = World::with_blobs();

    let document = w.ok(
        "document.create_text",
        json!({ "title": "Document", "body_text": "first" }),
    )["id"]
        .as_str()
        .expect("document id")
        .to_owned();
    w.the_four_facts(
        "document.edit",
        &document,
        |rev, title| {
            let mut input = json!({ "id": document, "title": title });
            if let Some(rev) = rev {
                input["expected_rev"] = rev.into();
            }
            input
        },
        || {
            w.ok("entity.trash", json!({ "id": document }));
        },
    );

    let account = w.ok(
        "account.add",
        json!({ "title": "Cash", "type": "cash", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    w.the_four_facts(
        "account.edit",
        &account,
        |rev, title| {
            let mut input = json!({ "id": account, "title": title });
            if let Some(rev) = rev {
                input["expected_rev"] = rev.into();
            }
            input
        },
        || {
            w.ok("entity.trash", json!({ "id": account }));
        },
    );

    // The account four-facts above ends by moving that account to the trash. Use fresh live
    // accounts for the transaction filing surface below.
    let cash = w.ok(
        "account.add",
        json!({ "title": "Cash for filing", "type": "cash", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("filing cash account")
        .to_owned();
    let card = w.ok(
        "account.add",
        json!({ "title": "Travel card", "type": "credit_card", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("card account")
        .to_owned();
    let line = w.ok(
        "txn.add",
        json!({ "account_id": &cash, "posted_on": "2026-03-05", "amount_minor": -1200, "title": "Ticket" }),
    )["id"]
        .as_str()
        .expect("transaction id")
        .to_owned();
    w.the_four_facts(
        "txn.edit",
        &line,
        |rev, title| {
            let account_id = if title == "elsewhere" || title == "again" {
                &card
            } else {
                &cash
            };
            let mut input = json!({ "id": line, "title": title, "account_id": account_id });
            if let Some(rev) = rev {
                input["expected_rev"] = rev.into();
            }
            input
        },
        || {
            w.ok("entity.trash", json!({ "id": line }));
        },
    );
}

#[test]
fn app_editor_saves_refuse_stale_revisions_for_locker_and_event() {
    let w = World::new();

    let locker_item = w.scratch.vault.ids().next();
    w.ok(
        "locker.add_item",
        json!({ "item_id": locker_item, "type": "login", "title": "Vault key" }),
    );
    // The first editor saves against the zero head created by `locker.add_item`; the competing
    // editor must then observe that new head rather than silently overwrite it.
    let first = w.ok(
        "locker.edit_item",
        json!({ "item_id": locker_item, "title": "Concurrent edit", "expected_rev": 0 }),
    );
    assert_eq!(first["rev"], 1);
    assert_eq!(w.versions(&locker_item), 1);
    let stale = w.run(
        "locker.edit_item",
        json!({ "item_id": locker_item, "title": "Stale edit", "expected_rev": 0 }),
    );
    assert_eq!(stale.status, CommandStatus::Failed);
    assert_eq!(stale.predicate.as_deref(), Some("stale_revision"));
    assert!(stale.tables.is_empty());
    assert_eq!(w.versions(&locker_item), 1);
    let fresh = w.ok(
        "locker.edit_item",
        json!({ "item_id": locker_item, "title": "Current edit", "expected_rev": 1 }),
    );
    assert_eq!(fresh["rev"], 2);
    assert_eq!(w.versions(&locker_item), 2);
    w.ok("entity.trash", json!({ "id": locker_item }));
    let trashed = w.run(
        "locker.edit_item",
        json!({ "item_id": locker_item, "title": "Late edit", "expected_rev": 2 }),
    );
    assert_eq!(trashed.status, CommandStatus::Failed);
    assert_eq!(trashed.predicate.as_deref(), Some("stale_trashed"));

    let event = w.ok(
        "event.propose",
        json!({ "title": "Review", "starts": "2026-03-05T10:00", "ends": "2026-03-05T10:30", "timing": "floating" }),
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned();
    w.the_four_facts(
        "event.edit",
        &event,
        |rev, title| {
            let mut input = json!({ "id": event, "title": title });
            if let Some(rev) = rev {
                input["expected_rev"] = rev.into();
            }
            input
        },
        || {
            w.ok("entity.trash", json!({ "id": event }));
        },
    );
}

#[test]
fn locker_edit_refuses_a_head_advanced_by_the_shared_retitle_surface() {
    let w = World::new();
    let item = w.scratch.vault.ids().next();
    w.ok(
        "locker.add_item",
        json!({ "item_id": item, "type": "login", "title": "Vault key" }),
    );

    let retitled = w.ok(
        "entity.retitle",
        json!({ "id": item, "title": "Renamed elsewhere", "expected_rev": 0 }),
    );
    assert_eq!(retitled["rev"], 1);
    assert_eq!(w.versions(&item), 1);

    let stale = w.run(
        "locker.edit_item",
        json!({ "item_id": item, "title": "Stale locker draft", "expected_rev": 0 }),
    );
    assert_eq!(stale.status, CommandStatus::Failed);
    assert_eq!(stale.predicate.as_deref(), Some("stale_revision"));
    assert!(stale.tables.is_empty());
    assert_eq!(w.versions(&item), 1);

    let fresh = w.ok(
        "locker.edit_item",
        json!({ "item_id": item, "title": "Current locker edit", "expected_rev": 1 }),
    );
    assert_eq!(fresh["rev"], 2);
    assert_eq!(w.versions(&item), 2);
}

#[test]
fn occurrence_edit_refuses_a_stale_series_head_without_counting_the_occurrence_as_a_revision() {
    let w = World::new();
    let series = w.ok(
        "event.propose",
        json!({
            "title": "Weekly review",
            "starts": "2026-03-02T09:00",
            "ends": "2026-03-02T09:30",
            "zone": "Europe/Paris",
            "rule": "FREQ=WEEKLY"
        }),
    )["id"]
        .as_str()
        .expect("series id")
        .to_owned();
    let original_start = "2026-03-09T09:00:00";

    let changed = w.ok(
        "event.edit",
        json!({ "id": series, "title": "Moved to Monday", "expected_rev": 0 }),
    );
    assert_eq!(changed["rev"], 1);
    assert_eq!(w.versions(&series), 1);

    let stale = w.run(
        "event.edit_occurrence",
        json!({
            "id": series,
            "original_start": original_start,
            "action": "override",
            "starts": "2026-03-09T10:00",
            "expected_rev": 0
        }),
    );
    assert_eq!(stale.status, CommandStatus::Failed);
    assert_eq!(stale.predicate.as_deref(), Some("stale_revision"));
    assert!(stale.tables.is_empty());
    assert_eq!(w.versions(&series), 1);
    assert_eq!(
        w.count(
            "SELECT COUNT(*) FROM occurrence WHERE series_id = ?1",
            &series
        ),
        0
    );

    let fresh = w.ok(
        "event.edit_occurrence",
        json!({
            "id": series,
            "original_start": original_start,
            "action": "override",
            "starts": "2026-03-09T10:00",
            "expected_rev": 1
        }),
    );
    assert_eq!(
        fresh["rev"], 2,
        "occurrence overrides record a series revision"
    );
    assert_eq!(w.versions(&series), 2);
    assert_eq!(
        w.count(
            "SELECT COUNT(*) FROM occurrence WHERE series_id = ?1",
            &series
        ),
        1
    );

    w.ok("entity.trash", json!({ "id": series }));
    let trashed = w.run(
        "event.edit_occurrence",
        json!({
            "id": series,
            "original_start": original_start,
            "action": "restore",
            "expected_rev": 2
        }),
    );
    assert_eq!(trashed.status, CommandStatus::Failed);
    assert_eq!(trashed.predicate.as_deref(), Some("stale_trashed"));
    assert!(trashed.tables.is_empty());
    assert_eq!(
        w.count(
            "SELECT COUNT(*) FROM occurrence WHERE series_id = ?1",
            &series
        ),
        1
    );
}
