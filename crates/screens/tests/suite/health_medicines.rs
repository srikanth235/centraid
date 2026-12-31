use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::health::medicine as reads;
use centraid_domain::read::Args;
use centraid_vault::clock::{Ids as _, SeededIds};
use serde_json::{Value, json};

use super::room_support::{
    change_flag, change_moment, change_option, change_text_seq, command, first, key_of, open,
    phone, reader, shown_at, status_of, tap, text,
};

const TODAY: &str = "2026-11-26";
const MEDICINES: &str = "health/medicines";
const NEW: &str = "health/medicines/new";

fn add(handle: &Handle, name: &str, more: Value) -> String {
    let id = SeededIds::new(name).next();
    let mut input = json!({ "id": id, "title": name, "zone": "UTC", "plan": {
        "starts_on": "2026-01-01", "dose": "1 tablet", "note": "With food",
        "rule": "FREQ=DAILY", "times": ["08:00"] } });
    for (field, value) in more.as_object().expect("fields") {
        if field == "low_at" {
            input[field] = value.clone();
        } else {
            input["plan"][field] = value.clone();
        }
    }
    command(handle, "medicine.add", input, &id);
    id
}

fn held(handle: &Handle) -> Vec<reads::Medicine> {
    let args = Args::new().day("day", TODAY).text("query", "");
    reader(handle)
        .run(&reads::DAY, &args)
        .expect("the medicines")
        .rows
}

fn pending(handle: &Handle) -> Vec<wire::PendingNotification> {
    let kind = wire::notify_request::Kind::Launched(wire::NotifyLaunched {
        pending_cap: 64,
        button_cap: 4,
        place_cap: 20,
        zone: "UTC".to_owned(),
        locale: "en".to_owned(),
    });
    let request = wire::Request {
        kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(kind),
        })),
    };
    let answer = handle.call(&request).expect("launch").kind;
    let Some(wire::response::Kind::Notify(answer)) = answer else {
        panic!("a notify answer");
    };
    answer.schedule.expect("the whole set").all
}

#[test]
fn a_dose_due_now_is_taken_in_one_tap_and_undo_brings_it_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "medicine-day");
    let id = add(
        &handle,
        "Metformin",
        json!({ "times": ["00:00", "23:59"], "supply": 12, "low_at": 11 }),
    );
    let shown = open(&handle, MEDICINES, false);
    let page = text(&shown);
    assert!(page.contains("Now, 00:00"), "{page}");
    assert!(page.contains("Later"), "{page}");
    assert!(!page.contains("Earlier"), "{page}");
    assert!(page.contains("Twice a day"), "{page}");
    assert!(page.contains("12 left"), "{page}");

    let taken = first(tap(&handle, shown.instance, &format!("taken/{id}/00:00")));
    assert_eq!(
        status_of(&taken).expect("a line").sentence,
        "Metformin taken"
    );
    let page = text(&taken);
    assert!(!page.contains("Now"), "{page}");
    assert!(page.contains("Earlier"), "{page}");
    assert!(page.contains("Taken "), "{page}");
    assert!(page.contains("11 left"), "{page}");

    let undone = text(&first(tap(&handle, shown.instance, "status/undo")));
    assert!(undone.contains("Now, 00:00"), "{undone}");
    assert!(undone.contains("12 left"), "{undone}");

    let skipped = text(&first(tap(
        &handle,
        shown.instance,
        &format!("skipped/{id}/00:00"),
    )));
    assert!(skipped.contains("Skipped"), "{skipped}");
    assert!(skipped.contains("12 left"), "{skipped}");
}

#[test]
fn a_new_medicine_keeps_its_days_times_and_supply() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "medicine-new");
    let page = open(&handle, MEDICINES, false);
    let sheet = shown_at(&tap(&handle, page.instance, "key/add"), NEW);
    assert!(
        text(&sheet).contains("ask your doctor or pharmacist"),
        "{}",
        text(&sheet)
    );
    let at = sheet.instance;
    let refused = first(tap(&handle, at, "form/save"));
    assert!(text(&refused).contains("Enter the name of the medicine."));
    assert!(held(&handle).is_empty());

    change_text_seq(&handle, at, "field/name", 1, "Vitamin D");
    change_text_seq(&handle, at, "field/dose", 1, "1 capsule");
    change_option(&handle, at, "field/days", "chosen");
    let refused = first(tap(&handle, at, "form/save"));
    let line = status_of(&refused).expect("a line");
    assert_eq!(line.sentence, "Choose at least one day.");
    change_option(&handle, at, "field/weekday", "TH");
    change_option(&handle, at, "field/weekday", "MO");
    change_moment(&handle, at, "field/time_0", "07:30");
    tap(&handle, at, "times/add");
    change_text_seq(&handle, at, "field/low", 1, "5");
    let refused = first(tap(&handle, at, "form/save"));
    assert!(text(&refused).contains("Enter how many you have first."));
    change_text_seq(&handle, at, "field/have", 1, "30");
    change_flag(&handle, at, "field/alert", false);
    let saved = first(tap(&handle, at, "form/save"));
    assert_eq!(key_of(&saved), MEDICINES);
    assert_eq!(
        status_of(&saved).expect("a line").sentence,
        "Vitamin D added"
    );

    let kept = held(&handle).remove(0);
    assert_eq!(kept.plan.rule, "FREQ=WEEKLY;BYDAY=MO,TH");
    assert_eq!(kept.plan.times, ["07:30", "08:00"]);
    assert_eq!((kept.supply, kept.low_at), (Some(30), Some(5)));
    assert!(!kept.alert);
    let page = text(&saved);
    assert!(page.contains("Mon and Thu, twice a day"), "{page}");
}

#[test]
fn a_changed_plan_leaves_what_was_already_recorded_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "medicine-edit");
    let id = add(&handle, "Metformin", json!({ "times": ["00:00"] }));
    let edit = format!("health/medicines/{id}/edit");
    let page = open(&handle, MEDICINES, false);
    tap(&handle, page.instance, &format!("taken/{id}/00:00"));

    let form = shown_at(
        &tap(&handle, page.instance, &format!("medicine/{id}")),
        &edit,
    );
    change_text_seq(&handle, form.instance, "field/dose", 1, "2 tablets");
    let saved = first(tap(&handle, form.instance, "form/save"));
    assert_eq!(
        status_of(&saved).expect("a line").sentence,
        "Metformin saved. The change starts tomorrow, as today already has a dose."
    );
    let page = text(&saved);
    assert!(page.contains("1 tablet"), "{page}");
    assert!(!page.contains("2 tablets"), "{page}");

    let form = shown_at(&open_edit(&handle, &edit), &edit);
    assert!(text(&form).contains("2 tablets"), "{}", text(&form));
}

fn open_edit(handle: &Handle, key: &str) -> wire::RoomResponse {
    let page = open(handle, MEDICINES, false);
    let id = key.split('/').nth(2).expect("an id");
    tap(handle, page.instance, &format!("medicine/{id}"))
}

#[test]
fn the_lock_screen_names_a_medicine_only_when_details_are_on() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "medicine-private");
    add(
        &handle,
        "Metformin",
        json!({ "times": ["23:59"], "supply": 3, "low_at": 3 }),
    );
    let details = |on: &str| {
        let value = json!({ "v": 1, "value": on }).to_string();
        (*handle)
            .device_core_write("settings.details", Some(&value))
            .expect("the setting");
    };
    details("on");
    let open_words = pending(&handle);
    assert!(!open_words.is_empty());
    let dose = &open_words[0];
    assert_eq!(dose.title, "Metformin");
    assert_eq!(dose.body, "1 tablet · With food");

    details("off");
    let private = pending(&handle);
    assert_eq!(private.len(), open_words.len());
    for alert in &private {
        assert_eq!(alert.title, "A reminder from Health");
        assert_eq!(alert.body, "");
        let whole = format!("{alert:?}");
        for word in ["Metformin", "tablet", "With food"] {
            assert!(!whole.contains(word), "{whole}");
        }
    }
}

#[test]
fn health_shows_medicines_only_once_there_is_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "medicine-summary");
    let summary = text(&open(&handle, "health", true));
    assert!(summary.contains("#more/medicines"), "{summary}");
    assert!(!summary.contains("#kept/medicines"), "{summary}");
    add(&handle, "Metformin", json!({ "times": ["00:00"] }));
    let summary = text(&open(&handle, "health", true));
    assert!(summary.contains("#kept/medicines"), "{summary}");
    assert!(summary.contains("1 due now"), "{summary}");
    assert!(!summary.contains("Metformin"), "{summary}");
}
