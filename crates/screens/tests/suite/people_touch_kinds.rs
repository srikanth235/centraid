use serde_json::json;

use super::promise_support::{command, last, open, phone, push, rendered, send, tap, text_change};

#[test]
fn activity_logs_against_one_existing_person_without_creating_a_duplicate() {
    use super::promise_support::read;
    use centraid_domain::{apps::people, read::Args};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "activity-picker");
    let empty = open(&handle, "people/touch");
    assert!(rendered(&empty).contains("Add person"));
    assert!(!rendered(&empty).contains("Log interaction"));
    let id = command(
        &handle,
        "person.add",
        json!({"title": "Tess Finch"}),
        "tess",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    command(
        &handle,
        "person.add",
        json!({"title": "Rowan Hart"}),
        "rowan",
    );
    let roster = || {
        read(&handle, &people::PICKS, &Args::new())
            .into_iter()
            .map(|person| person.id)
            .collect::<Vec<_>>()
    };
    let before = roster();
    let page = open(&handle, "people/touch");
    let text = rendered(&page);
    assert!(
        text.contains("#recent/log") && text.contains("#add/person"),
        "{text}"
    );
    let picker = last(send(&handle, &page, tap("add/interaction")));
    assert!(rendered(&picker).contains("Rowan Hart"));
    assert_eq!(rendered(&picker).matches("#pick/").count(), 2);
    let cancelled = last(send(&handle, &picker, tap("back")));
    assert_eq!(cancelled.instance, page.instance);
    let picker = last(send(&handle, &cancelled, tap("recent/log")));
    let filtered = last(send(
        &handle,
        &picker,
        text_change("field/picker_query", 1, "Tess"),
    ));
    let text = rendered(&filtered);
    assert!(
        text.contains("Tess Finch") && !text.contains("Rowan Hart") && !text.contains("#pick/new"),
        "{text}"
    );
    let sheet = last(send(&handle, &filtered, tap(&format!("pick/{id}"))));
    let key = read(
        &handle,
        &people::LABELS,
        &Args::new().text("kind", "touch_kind"),
    )
    .into_iter()
    .find(|k| k.title == "Call")
    .expect("Call")
    .id;
    let logged = last(send(&handle, &sheet, tap(&format!("kind/{key}"))));
    assert_eq!(logged.instance, page.instance);
    assert!(rendered(&logged).contains("Interaction logged · Call"));
    let recent = read(&handle, &people::RECENT_TOUCHES, &Args::new());
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].person_id, id);
    assert_eq!(roster(), before);
    send(&handle, &logged, tap("status/undo"));
    assert!(read(&handle, &people::RECENT_TOUCHES, &Args::new()).is_empty());
}

#[test]
fn logging_a_touch_by_the_seeded_key_adds_no_second_met_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "touch-kinds");
    let person = command(
        &handle,
        "person.add",
        json!({ "title": "Leo Park" }),
        "person",
    )["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    command(
        &handle,
        "touch.add",
        json!({ "people": [person], "kind": "met-up", "notes": "climbing" }),
        "touch",
    );

    let sheet = rendered(&open(&handle, &format!("person/{person}/touch-kind")));
    assert_eq!(sheet.matches("Met up").count(), 1, "{sheet}");
    assert!(!sheet.contains("\"met-up\""), "{sheet}");
}

#[test]
fn a_person_page_marks_log_a_touch_primary_and_the_reach_keys_tonal() {
    use centraid_api_proto::core_v1 as wire;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "reach-keys");
    let person = command(
        &handle,
        "person.add",
        json!({ "title": "Leo Park" }),
        "person",
    )["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    command(
        &handle,
        "person.save_contact_point",
        json!({ "id": person, "kind": "phone", "value": "+44 20 7946 0000" }),
        "point",
    );

    let shown = open(&handle, &format!("person/{person}"));
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("the person page is ready");
    };
    let keys = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Actions(actions)) if actions.round => Some(actions),
            _ => None,
        })
        .expect("the round keys");
    let labels: Vec<_> = keys.actions.iter().map(|a| a.label.as_str()).collect();
    assert_eq!(labels, ["Message", "Call", "Log interaction"]);
    assert!(keys.actions[..2].iter().all(|a| a.tonal && !a.primary));
    let log = keys.actions.last().expect("log a touch");
    assert!(log.primary && !log.tonal);
}

#[test]
fn a_touch_opens_to_change_its_type_its_time_and_its_note_and_to_remove_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "touch-sheet");
    let person = command(
        &handle,
        "person.add",
        json!({ "title": "Leo Park" }),
        "person",
    )["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    let touch = command(
        &handle,
        "touch.add",
        json!({ "people": [person], "kind": "call", "starts": "2026-11-26T09:00:00.000Z" }),
        "touch",
    )["id"]
        .as_str()
        .expect("touch id")
        .to_owned();
    let page = push(&handle, &format!("person/{person}"));
    let row = tap(&format!("with/{touch}"));
    let sheet = last(send(&handle, &page, row.clone()));
    assert_eq!(
        sheet.room.as_ref().expect("a room").key,
        format!("people/touch/{touch}")
    );
    let sheet = last(super::room_support::change_moment(
        &handle,
        sheet.instance,
        "field/when",
        "2026-11-24T18:30",
    ));
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/note", 1, "Talked about the move"),
    ));
    let page = last(send(&handle, &sheet, tap("form/save")));
    let drawn = rendered(&page);
    assert!(drawn.contains("Touch · Tue 24 Nov"), "{drawn}");
    assert!(drawn.contains("#status/undo"), "{drawn}");
    let sheet = last(send(&handle, &page, row.clone()));
    assert!(
        rendered(&sheet).contains("Talked about the move"),
        "{}",
        rendered(&sheet)
    );

    let page = last(send(&handle, &sheet, tap("touch/remove")));
    assert!(!rendered(&page).contains(&format!("#with/{touch}")));
    let page = last(send(&handle, &page, tap("status/undo")));
    assert!(rendered(&page).contains(&format!("#with/{touch}")));
}

#[test]
fn keep_in_touch_switch_requires_a_cadence_and_preserves_the_contact_setting() {
    use super::promise_support::read;
    use centraid_domain::{apps::people, read::Args};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "contact-opt-in");
    let person = command(&handle, "person.add", json!({"title":"Rosa Stone"}), "rosa")["id"]
        .as_str()
        .expect("person")
        .to_owned();
    let key = format!("person/{person}");
    let page = open(&handle, &key);
    assert!(!rendered(&page).contains("cadence/notify"));
    command(
        &handle,
        "person.edit",
        json!({"id":person,"cadence_days":14}),
        "cadence",
    );
    let page = open(&handle, &key);
    let held = || {
        read(
            &handle,
            &people::CADENCE_REMINDER,
            &Args::new().text("person", &person),
        )
    };
    assert!(rendered(&page).contains("Remind me to keep in touch"));
    assert!(held().is_empty());
    let enabled = last(send(&handle, &page, tap("cadence/notify")));
    assert_eq!(held().len(), 1);
    last(send(&handle, &enabled, tap("cadence/notify")));
    assert!(held().is_empty());
    let detail = read(
        &handle,
        &people::BY_ID,
        &Args::new().text("id", &person).int("now", 0),
    );
    assert_eq!(detail[0].cadence_days, Some(14));
}

#[test]
fn changing_only_a_saved_interactions_date_updates_the_picker_and_survives_reopening() {
    use super::promise_support::read;
    use super::room_support::change_moment;
    use centraid_domain::{apps::people, read::Args};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "touch-date-only");
    let person = command(
        &handle,
        "person.add",
        json!({"title":"Mira Vale", "cadence_days":14}),
        "person",
    )["id"]
        .as_str()
        .expect("person")
        .to_owned();
    let touch = command(
        &handle,
        "touch.add",
        json!({"people":[person],"kind":"Call","starts":"2026-11-26T09:00:00.000Z"}),
        "touch",
    )["id"]
        .as_str()
        .expect("touch")
        .to_owned();
    let page = push(&handle, &format!("person/{person}"));
    let row = tap(&format!("with/{touch}"));
    let sheet = last(send(&handle, &page, row.clone()));
    assert!(rendered(&sheet).contains("save_disabled"));
    let change = |value| last(change_moment(&handle, sheet.instance, "field/when", value));
    let previous = change("2026-11-01T09:00");
    assert!(rendered(&previous).contains("2026-11-01T09:00"));
    assert!(!rendered(&previous).contains("save_disabled"));
    let original = change("2026-11-26T09:00");
    assert!(rendered(&original).contains("save_disabled"));
    let edited = change("2026-11-01T09:00");
    let saved = last(send(&handle, &edited, tap("form/save")));
    let held = read(
        &handle,
        &people::TOUCH_BY_ID,
        &Args::new().text("id", &touch),
    );
    assert_eq!(held[0].starts, "2026-11-01T09:00:00.000Z");
    let reopened = last(send(&handle, &saved, row));
    assert!(
        rendered(&reopened).contains("2026-11-01T09:00"),
        "{}",
        rendered(&reopened)
    );
    assert!(rendered(&reopened).contains("save_disabled"));
}
