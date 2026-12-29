//! A calendar-file arrival is one preflighted command, not a followed source.

use crate::common;

use common::world::World;
use serde_json::{Value, json};

fn event(uid: &str, title: &str, description: &str) -> Value {
    json!({
        "uid": uid,
        "title": title,
        "starts": "2026-03-02T10:00",
        "timing": "floating",
        "description": description
    })
}

fn file(events: Vec<Value>, calendar_id: Option<&str>) -> Value {
    let mut input = json!({
        "events": events,
        "arrived_label": "calendar.ics",
        "arrived_via": "ics"
    });
    if let Some(calendar_id) = calendar_id {
        input["calendar_id"] = json!(calendar_id);
    }
    input
}

fn event_id(world: &World, title: &str) -> String {
    world.one::<String>(
        "SELECT id FROM entity WHERE kind = 'event' AND title = ?1 ORDER BY id LIMIT 1",
        &[title],
    )
}

#[test]
fn import_is_atomic_has_no_source_and_uid_retries_do_not_update_arrivals() {
    let w = World::new("ics-batch");
    let selected = w.ok(
        "container.create",
        json!({"kind":"calendar","title":"Work"}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.ok(
        "follow.calendar",
        json!({
            "origin":{"ref":"phone-calendar-1","label":"Phone Calendar","fills":selected,
                      "device_id":"phone"},
            "records":[], "complete":false
        }),
    );
    let mut invalid = event("uid-bad", "Bad Start", "");
    invalid["starts"] = json!("not-a-timestamp");
    let mut unsupported_rule = event("uid-raw-rule", "Custom Repeat", "Keep unsupported RRULE");
    unsupported_rule["rule"] = json!("FREQ=NO_SUCH_RULE");
    let first = w.ok(
        "event.import_ics",
        file(
            vec![
                event("uid-a", "Planning", "Plan agenda"),
                unsupported_rule,
                invalid,
            ],
            Some(&selected),
        ),
    );
    assert_eq!(first["imported"], 2, "{first}");
    assert_eq!(first["skipped"], 1, "{first}");
    assert_eq!(first["created_items"].as_array().unwrap().len(), 2);
    let raw_rule_id = event_id(&w, "Custom Repeat");
    assert_eq!(
        w.one::<i64>(
            "SELECT rule_supported FROM event WHERE id = ?1",
            &[&raw_rule_id]
        ),
        0
    );
    assert_eq!(
        w.one::<String>("SELECT rule FROM event WHERE id = ?1", &[&raw_rule_id]),
        "FREQ=NO_SUCH_RULE"
    );
    let id_a = event_id(&w, "Planning");
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&id_a]),
        selected
    );
    assert_eq!(
        w.one::<String>("SELECT arrived_via FROM entity WHERE id = ?1", &[&id_a]),
        "ics"
    );
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM origin WHERE system = 'ics'", &[]),
        0
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM source WHERE external_id LIKE 'uid-%'",
            &[]
        ),
        0
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM action_key WHERE key LIKE 'ics:%'",
            &[]
        ),
        2
    );

    let corrected = w.ok(
        "event.import_ics",
        file(
            vec![
                event("uid-a", "Changed from file", "changed"),
                event("uid-bad", "Recovered", "valid now"),
            ],
            Some(&selected),
        ),
    );
    assert_eq!(corrected["imported"], 1, "{corrected}");
    assert_eq!(corrected["skipped"], 1, "{corrected}");
    let recovered_id = event_id(&w, "Recovered");

    let created_items = vec![
        first["created_items"][0].clone(),
        corrected["created_items"][0].clone(),
    ];
    let undone = w.ok(
        "history.restore_many",
        json!({"items": [], "trash_items": created_items}),
    );
    assert!(undone.is_object());
    for id in [&id_a, &recovered_id] {
        assert!(
            w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[id])
                .is_some()
        );
    }
}

#[test]
fn uid_retry_does_not_overwrite_member_edits_or_move_the_event_home() {
    let w = World::new("ics-member-edit");
    let selected = w.ok(
        "container.create",
        json!({"kind":"calendar","title":"Work"}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let moved_home = w.ok(
        "container.create",
        json!({"kind":"calendar","title":"Personal"}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.ok(
        "event.import_ics",
        file(
            vec![event("stable-uid", "Planning", "Plan agenda")],
            Some(&selected),
        ),
    );
    let id = event_id(&w, "Planning");
    w.ok("entity.retitle", json!({"id":id,"title":"My Planning"}));
    w.ok("entity.move", json!({"id":id,"parent":moved_home}));
    let retry = w.ok(
        "event.import_ics",
        file(
            vec![event("stable-uid", "Another file title", "new file words")],
            Some(&selected),
        ),
    );
    assert_eq!(retry["created"], 0, "{retry}");
    assert_eq!(retry["skipped"], 1, "{retry}");
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "My Planning"
    );
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&id]),
        moved_home
    );
    assert_eq!(
        w.one::<String>("SELECT description FROM event WHERE id = ?1", &[&id]),
        "Plan agenda"
    );
}

#[test]
fn import_defaults_to_vault_calendar_and_does_not_recreate_a_trashed_arrival() {
    let w = World::new("ics-default-home");
    let result = w.ok(
        "event.import_ics",
        file(vec![event("stable-uid", "Appointment", "")], None),
    );
    assert_eq!(result["created"], 1);
    let id = event_id(&w, "Appointment");
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&id]),
        centraid_vault::model::DEFAULT_CALENDAR_ID
    );
    w.ok("entity.trash", json!({"id":id}));
    let retry = w.ok(
        "event.import_ics",
        file(vec![event("stable-uid", "Appointment", "new words")], None),
    );
    assert_eq!(retry["created"], 0, "{retry}");
    assert_eq!(retry["skipped"], 1, "{retry}");
    assert!(
        w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[&id])
            .is_some(),
        "retry does not resurrect a member-trashed event"
    );
}

#[test]
fn a_partial_share_stages_no_events_or_uid_keys_before_a_reviewed_import() {
    let world = World::new("ics-share-partial");
    let good = event("weekly-a", "Weekly Planning", "");
    let mut missing = event("weekly-b", "Visit", "");
    missing.as_object_mut().unwrap().remove("uid");
    let reviewed = file(vec![good, missing], None);
    let mut preview = reviewed.clone();
    preview["dry_run"] = json!(true);
    let before = world.one::<i64>("SELECT writes FROM vault", &[]);
    let planned = world.ok("event.import_ics", preview);
    assert_eq!(planned["readable"], json!([1]));
    assert_eq!(world.one::<i64>("SELECT writes FROM vault", &[]), before);
    let mut shared = reviewed.clone();
    shared["require_complete"] = json!(true);
    let kept = world.ok("event.import_ics", shared);
    assert_eq!(kept["imported"], 0, "{kept}");
    assert_eq!(kept["skipped"], 2);
    assert_eq!(kept["created_items"], json!([]));
    let accepted = world.ok("event.import_ics", reviewed.clone());
    assert_eq!(accepted["imported"], 1);
    assert_eq!(accepted["skipped"], 1);
    let id = event_id(&world, "Weekly Planning");
    let retry = world.ok("event.import_ics", reviewed);
    assert_eq!(retry["imported"], 0);
    assert_eq!(event_id(&world, "Weekly Planning"), id);
}
