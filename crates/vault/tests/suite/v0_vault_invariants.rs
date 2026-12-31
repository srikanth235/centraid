//! Integrity rules on the command, commit, and object-repair paths.

use crate::backup_support;
use backup_support::{Rig, T0, common::world::World};
use centraid_media::sealed::{self, Class, EncodingProfile};
use centraid_vault::backup::engine::{Env, Policy};
use serde_json::json;

#[test]
fn reconstruct_cached_node_using_its_original_record_profile() {
    let rig = Rig::new("verify_profile");
    let sample = rig.snapshot(T0);
    let plain = rig.state.get_node(&sample.root.name).unwrap().unwrap();
    let raw =
        sealed::seal_with_profile(&rig.keys, Class::Records, EncodingProfile::Raw, &plain).unwrap();
    rig.state.put_node(&raw.name, &plain).unwrap();
    let env = Env::new(rig.vault(), &rig.keys, &rig.state, Policy::WIFI, T0);
    let repaired = env.rebuild(&raw.reference(), &Default::default()).unwrap();
    assert!(
        repaired.as_ref() == Some(&raw.object),
        "valid cached raw-profile node must reconstruct the original object"
    );
}

#[test]
fn true_member_override_survives_sensor_crossing_and_clears_explicitly() {
    let w = World::new("verify_health_sweep");
    w.ok(
        "follow.advance_cursor",
        json!({"system":"health","ref":"wearable","device_id":"phone-1","cursor":"start"}),
    );
    let id = |sql: &str| {
        w.vault()
            .read(|c| Ok(c.query_row(sql, [], |r| centraid_vault::id::get_id(r, 0))?))
            .unwrap()
    };
    let health = id("SELECT id FROM origin WHERE system='health'");
    let person = id("SELECT self_id FROM vault");
    let day = "2026-03-02";
    let write = |v| {
        w.vault()
            .commit(|tx| {
                centraid_vault::commands::follow::write_day_totals(
                    tx.connection(),
                    &health,
                    &person,
                    day,
                    &[("steps", v)],
                )
            })
            .unwrap()
    };
    let figure = || w.one::<f64>("SELECT value FROM measurement WHERE metric='steps'", &[]);
    write(9000.0);
    w.ok(
        "measurement.add",
        json!({"metric":"steps","day":day,"value":10000}),
    );
    for value in [10000.0, 11000.0] {
        write(value);
        assert_eq!(figure(), 10000.0);
    }
    w.ok("measurement.clear", json!({"metric":"steps","day":day}));
    assert_eq!(figure(), 11000.0);
}

#[test]
fn replacement_match_requires_independent_namesake_contact_points() {
    let w = World::new("verify_contact_identity");
    let pass = |device: &str, entries: Vec<(&str, &str)>| {
        w.ok("follow.contacts",json!({
        "origin":{"ref":"phone","label":"Phone","device_id":device},"complete":false,
        "records":entries.into_iter().map(|(ext,addr)|json!({"external_id":ext,"device_id":device,
            "fields":{"title":"Alex","points":[{"kind":"email","value":addr}]}})).collect::<Vec<_>>()
    }))
    };
    let count = || {
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE kind='person' AND title='Alex'",
            &[],
        )
    };
    pass(
        "first",
        vec![("a", "one@example.test"), ("b", "two@example.test")],
    );
    assert_eq!(count(), 2);
    pass(
        "second",
        vec![("c", "ONE@example.test"), ("d", "three@example.test")],
    );
    assert_eq!(count(), 3);
}

#[test]
fn cross_currency_transfer_is_one_relationship_and_deletion_removes_it() {
    let w = World::new("verify_money_transfer");
    let account = |n: &str, c: &str| {
        w.ok(
            "account.add",
            json!({"title":n,"type":"checking","currency":c}),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let txn = |a: &str, amt: i64| {
        w.ok(
            "transaction.add",
            json!({"account_id":a,"posted_on":"2026-03-02","amount": centraid_vault::commands::money::magnitude(amt, "USD"), "flow": centraid_vault::commands::money::flow(amt),"title":"transfer"}),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (d, e) = (
        account("Left account", "USD"),
        account("Right account", "EUR"),
    );
    let (debit, credit) = (txn(&d, -10000), txn(&e, 9100));
    w.ok(
        "transaction.link_transfer",
        json!({"id":credit,"other_id":debit}),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM transfer WHERE outflow_id=?1 AND inflow_id=?2",
            &[&debit, &credit]
        ),
        1
    );
    w.ok("entity.trash", json!({"id":debit}));
    w.ok("entity.purge", json!({"id":debit}));
    assert_eq!(w.one::<i64>("SELECT count(*) FROM transfer", &[]), 0);
}

#[test]
fn bare_names_reappear_but_matching_followed_contact_stays_purged_on_new_phone() {
    let w = World::new("verify_contacts_purged");
    let pass = |dev: &str, ext: &str, title: &str, points: serde_json::Value| {
        w.ok(
            "follow.contacts",
            json!({
        "origin":{"ref":"phone","label":"Phone","device_id":dev},"complete":false,
        "records":[{"external_id":ext,"device_id":dev,"fields":{"title":title,"points":points}}]}),
        )
    };
    let points = json!([{"kind":"email","value":"two@example.test"}]);
    for (title, pts) in [("Alex", json!([])), ("Bo", points.clone())] {
        pass("old", title, title, pts);
        let id = w
            .vault()
            .read(|c| {
                Ok(c.query_row(
                    "SELECT id FROM entity WHERE kind='person' AND title=?1",
                    [title],
                    |r| centraid_vault::id::get_id(r, 0),
                )?)
            })
            .unwrap();
        w.ok("entity.trash", json!({"id":id}));
        w.ok("entity.purge", json!({"id":id}));
    }
    pass("new", "replacement-a", "Alex", json!([]));
    pass("new", "replacement-b", "Bo", points);
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM entity WHERE kind='person' AND title='Alex'",
            &[]
        ),
        1
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM entity WHERE kind='person' AND title='Bo'",
            &[]
        ),
        0
    );
}

#[test]
fn old_bulk_undo_receipt_cannot_reverse_a_later_unrelated_edit() {
    let w = World::new("verify_history_guard");
    let id = w.ok(
        "note.add",
        json!({"title":"Original","body":"body","format":"plain"}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.ok("entity.retitle", json!({"id":id,"title":"First edit"}));
    let seq = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&id]);
    let request = json!({"items":[{"id":id,"seq":seq,"expected_rev":seq}]});
    w.ok("history.restore_many", request.clone());
    w.ok(
        "entity.retitle",
        json!({"id":id,"title":"Second independent edit"}),
    );
    let latest = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&id]);
    let edit_version = w.one::<i64>("SELECT edit_version FROM entity WHERE id=?1", &[&id]);
    let out = w.run("history.restore_many", request);
    let after = w.one::<String>("SELECT title FROM entity WHERE id=?1", &[&id]);
    assert!(latest > seq && edit_version >= latest);
    assert_eq!(out.status, centraid_vault::CommandStatus::Failed);
    assert_eq!(
        after, "Second independent edit",
        "old undo receipt must leave the newer edit intact"
    );
}

#[test]
fn ordinary_commit_rejects_a_note_missing_its_typed_row() {
    let w = World::new("required_host");
    let id = w.mint();
    let err = w
        .vault()
        .commit(|tx| {
            tx.insert_entity(
                &id,
                centraid_vault::model::Kind::Note,
                "Orphan",
                "2026-03-01T12:00:00.000Z",
            )
        })
        .unwrap_err();
    assert!(err.to_string().contains("no matching row"));
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM entity WHERE id=?1", &[&id]),
        0
    );
}
