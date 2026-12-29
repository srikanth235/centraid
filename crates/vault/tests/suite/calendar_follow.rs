//! Calendar follows the phone one way, the vault's half (#1214): `follow.calendar` lands what the
//! phone states into a calendar of the vault that stands for the phone's calendar; the member's
//! edit stands over it field by field; nothing is ever written back. Each test plays the phone by
//! hand through the engine with the product's own map (`follow::SYSTEMS`).

use crate::common;

use common::world::World;
use serde_json::{Value, json};

fn read_into(
    w: &World,
    calendar: &str,
    color: Option<&str>,
    records: Vec<Value>,
    complete: bool,
) -> Value {
    let mut origin =
        json!({ "ref": format!("calendar:{calendar}"), "label": calendar, "device_id": "phone-1" });
    if let Some(color) = color {
        origin["color"] = json!(color);
    }
    w.ok(
        "follow.calendar",
        json!({ "origin": origin, "complete": complete, "records": records }),
    )
}

/// The phone calendar `work` read in full, stating `records`.
fn read(w: &World, records: Vec<Value>) -> Value {
    read_into(w, "work", None, records, true)
}

fn event_of(w: &World, uid: &str) -> String {
    w.one(
        "SELECT entity_id FROM source WHERE external_id = ?1",
        &[uid],
    )
}

fn meeting(uid: &str, title: &str) -> Value {
    json!({ "external_id": uid, "device_id": "phone-1", "fields": {
        "title": title, "starts": "2026-03-02T09:00", "ends": "2026-03-02T10:00",
        "timing": "floating", "description": "agenda", "rule": null, "busy": 1 } })
}

fn with(mut record: Value, field: &str, value: Value) -> Value {
    record["fields"][field] = value;
    record
}

fn deleted(w: &World, id: &str) -> bool {
    w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[id])
        .is_some()
}

fn alerts_of(w: &World, event: &str) -> i64 {
    w.vault()
        .read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM alert a JOIN reminder r ON r.id = a.reminder_id WHERE r.entity_id = ?1",
                [common::bind_param(event)],
                |r| r.get(0),
            )?)
        })
        .expect("alerts")
}

#[test]
fn a_phone_change_the_vault_did_not_touch_lands_and_a_members_edit_stands() {
    let w = World::new("cal_follow_edit");
    read(&w, vec![meeting("uid:1", "Sync")]);
    let event = event_of(&w, "uid:1");
    // It is in the calendar that stands for the phone's, and read as its own record: Phone says.
    assert_eq!(
        w.one::<String>("SELECT e.title FROM entity e WHERE e.id = (SELECT parent_id FROM entity WHERE id = ?1)", &[&event]),
        "work"
    );
    read(
        &w,
        vec![with(
            meeting("uid:1", "Sync"),
            "description",
            json!("new agenda"),
        )],
    );
    assert_eq!(
        w.one::<String>("SELECT description FROM event WHERE id = ?1", &[&event]),
        "new agenda"
    );
    // The member edits the title field by field; the phone's next word on another field still lands.
    w.ok(
        "event.edit",
        json!({ "id": &event, "title": "Mine", "description": "mine" }),
    );
    read(
        &w,
        vec![with(
            meeting("uid:1", "Sync 2"),
            "ends",
            json!("2026-03-02T11:00"),
        )],
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&event]),
        "Mine"
    );
    assert_eq!(
        w.one::<String>("SELECT description FROM event WHERE id = ?1", &[&event]),
        "mine"
    );
    assert_eq!(
        w.one::<String>("SELECT ends FROM event WHERE id = ?1", &[&event]),
        "2026-03-02T11:00"
    );
    // The phone's word stays readable: "Phone says X".
    let says = w
        .vault()
        .read(|c| centraid_vault::commands::follow::differences(c, &event))
        .expect("differences");
    let fields: Vec<&str> = says.iter().map(|d| d.field.as_str()).collect();
    assert!(
        fields.contains(&"title") && fields.contains(&"description"),
        "{fields:?}"
    );
}

#[test]
fn a_phone_delete_trashes_an_untouched_event_and_only_forgets_an_edited_one() {
    let w = World::new("cal_follow_gone");
    read(
        &w,
        vec![
            meeting("uid:1", "Sync"),
            meeting("uid:2", "Other"),
            meeting("uid:3", "Third"),
        ],
    );
    let (untouched, edited) = (event_of(&w, "uid:1"), event_of(&w, "uid:3"));
    w.ok(
        "event.edit",
        json!({ "id": &edited, "description": "mine" }),
    );
    let told = read(&w, vec![meeting("uid:2", "Other")]);
    assert!(deleted(&w, &untouched), "the untouched event is trashed");
    assert!(!deleted(&w, &edited), "the edited event is kept");
    assert_eq!(told["forgotten"], 1);
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM source WHERE entity_id = ?1",
            &[&edited]
        ),
        0
    );
    // Gone and back: the same record in a later read restores the row the follower trashed.
    read(
        &w,
        vec![meeting("uid:1", "Sync"), meeting("uid:2", "Other")],
    );
    assert!(!deleted(&w, &untouched), "back with the record");
    // What the member trashed stays trashed.
    let other = event_of(&w, "uid:2");
    w.ok("entity.trash", json!({ "id": &other }));
    read(
        &w,
        vec![meeting("uid:1", "Sync"), meeting("uid:2", "Other")],
    );
    assert!(deleted(&w, &other));
}

#[test]
fn a_phones_alerts_land_as_reminder_rows_the_members_change_stands_and_one_alert_sounds_per_thing()
{
    let w = World::new("cal_follow_alerts");
    let soon = |uid: &str, reminders: Value| {
        let mut record = with(meeting(uid, "Sync"), "reminders", reminders);
        record["fields"]["starts"] = json!("2099-03-02T09:00");
        record["fields"]["ends"] = json!("2099-03-02T10:00");
        record
    };
    read(&w, vec![soon("uid:1", json!([60, 10]))]);
    let event = event_of(&w, "uid:1");
    let leads = |w: &World| {
        w.one::<String>(
            "SELECT group_concat(offset_min) FROM (SELECT offset_min FROM reminder WHERE entity_id = ?1 ORDER BY offset_min)",
            &[&event],
        )
    };
    assert_eq!(leads(&w), "10,60");
    // The phone alerts for it: the vault's own alerts stay silent while it is what the phone stated.
    assert_eq!(
        alerts_of(&w, &event),
        0,
        "the phone's record is the phone's to alert"
    );
    // The member's change to the alerts is Centraid's: it alerts, and it stands over the phone's next word.
    w.ok("event.edit", json!({ "id": &event, "reminders": [5] }));
    assert_eq!(alerts_of(&w, &event), 1);
    read(&w, vec![soon("uid:1", json!([60, 10, 1440]))]);
    assert_eq!(leads(&w), "5");
    let refused = w.run(
        "follow.calendar",
        json!({ "origin": { "ref": "calendar:work", "label": "work", "device_id": "phone-1" },
                "complete": false,
                "records": [with(meeting("uid:9", "Bad"), "reminders", json!(["soon"]))] }),
    );
    assert_eq!(
        refused.output["refused"], 1,
        "an alert that is not minutes is left out"
    );

    let bounded = w.run(
        "follow.calendar",
        json!({
            "origin": { "ref": "calendar:work", "label": "work", "device_id": "phone-1" },
            "complete": false,
            "records": [
                soon("uid:10", json!([10])),
                with(soon("uid:11", json!([])), "reminders", json!([600000])),
                with(soon("uid:12", json!([])), "reminders", json!("[-5]"))
            ]
        }),
    );
    assert!(
        bounded.reason.is_none(),
        "bad alarm values must not abort the pass: {bounded:?}"
    );
    assert_eq!(
        bounded.output["refused"], 2,
        "both invalid forms are refused per record"
    );
    assert!(
        !event_of(&w, "uid:10").is_empty(),
        "valid record still lands"
    );
}

#[test]
fn a_phones_guests_are_guests_whether_or_not_they_are_in_people_and_follow_one_by_one() {
    let w = World::new("cal_follow_guests");
    let ann = w.person("Ann Lee");
    let point = w.mint();
    w.commit(|tx| {
        tx.connection().execute(
            "INSERT INTO contact_point (id, person_id, kind, value, normalized, position)
             VALUES (?1, ?2, 'email', 'Ann@Example.com', 'ann@example.com', 0)",
            rusqlite::params![common::bind_param(&point), common::bind_param(&ann)],
        )?;
        Ok(())
    });
    let guests = json!([
        { "name": "Ann", "email": "Ann@example.com", "state": "accepted" },
        { "name": "Stranger", "email": "who@example.com", "state": "tentative" },
        { "name": "No email" }
    ]);
    read(
        &w,
        vec![with(meeting("uid:1", "Sync"), "attendees", guests)],
    );
    let event = event_of(&w, "uid:1");
    assert_eq!(
        w.strings(
            &format!("SELECT address || '|' || status || '|' || ifnull({}, '-') FROM event_guest WHERE event_id = ?1 ORDER BY address", common::uuid_sql("person_id")),
            &[&event]
        ),
        vec![format!("ann@example.com|accepted|{ann}"), "who@example.com|tentative|-".to_owned()],
        "a matching address is that person's; one who is not in People is a guest all the same"
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM person", &[]),
        2,
        "the owner and Ann: nobody is minted"
    );
    let stated: Value = serde_json::from_str(
        &w.one::<String>("SELECT stated FROM source WHERE entity_id = ?1", &[&event]),
    )
    .expect("json");
    assert_eq!(
        stated["attendees"].as_array().map(Vec::len),
        Some(3),
        "a guest with no address stays in the statement"
    );
    // The member answers for Ann and takes Stranger off; the phone's next word does not undo either.
    w.ok(
        "event.respond",
        json!({ "id": &event, "address": "ann@example.com", "status": "declined" }),
    );
    w.ok(
        "event.edit",
        json!({ "id": &event, "guests": [{ "address": "ann@example.com" }] }),
    );
    read(
        &w,
        vec![with(
            meeting("uid:1", "Sync"),
            "attendees",
            json!([
                { "name": "Ann", "email": "ann@example.com", "state": "accepted" },
                { "name": "Stranger", "email": "who@example.com", "state": "accepted" },
                { "name": "New", "email": "new@example.com", "state": "needs-action" }
            ]),
        )],
    );
    assert_eq!(
        w.strings(
            "SELECT address || '|' || status FROM event_guest WHERE event_id = ?1 ORDER BY address",
            &[&event]
        ),
        vec!["ann@example.com|declined", "new@example.com|needs-action"],
        "the member's answer and removal stand; a new guest lands"
    );
}

#[test]
fn an_address_the_phone_brings_fills_the_row_of_a_guest_with_none_and_two_such_guests_survive_a_pass()
 {
    let w = World::new("cal_follow_person_guests");
    let maya = w.person("Maya");
    let sam = w.person("Sam");
    read(&w, vec![meeting("uid:g", "Walk")]);
    let event = event_of(&w, "uid:g");
    w.ok(
        "event.add_guest",
        json!({ "id": &event, "person_id": &maya }),
    );
    w.ok(
        "event.add_guest",
        json!({ "id": &event, "person_id": &sam }),
    );
    read(
        &w,
        vec![with(
            meeting("uid:g", "Walk"),
            "attendees",
            json!([{ "name": "Pat", "email": "pat@example.com", "state": "accepted" }]),
        )],
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM event_guest WHERE event_id = ?1 AND address IS NULL",
            &[&event]
        ),
        2,
        "two address-less guests survive a pass"
    );
    let point = w.mint();
    w.commit(|tx| {
        tx.connection().execute(
            "INSERT INTO contact_point (id, person_id, kind, value, normalized, position)
             VALUES (?1, ?2, 'email', 'maya@example.com', 'maya@example.com', 0)",
            rusqlite::params![common::bind_param(&point), common::bind_param(&maya)],
        )?;
        Ok(())
    });
    let row_before: String = w.one(
        "SELECT id FROM event_guest WHERE event_id = ?1 AND person_id = ?2",
        &[&event, &maya],
    );
    read(
        &w,
        vec![with(
            meeting("uid:g", "Walk"),
            "attendees",
            json!([
                { "name": "Pat", "email": "pat@example.com", "state": "accepted" },
                { "name": "Maya", "email": "maya@example.com", "state": "accepted" }
            ]),
        )],
    );
    assert_eq!(
        w.strings(
            &format!(
                "SELECT {} || '|' || address || '|' || status FROM event_guest
                  WHERE event_id = ?1 AND person_id = ?2",
                common::uuid_sql("id")
            ),
            &[&event, &maya]
        ),
        [format!("{row_before}|maya@example.com|accepted")],
        "the address filled the person's own row, and no second row was made"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM event_guest WHERE event_id = ?1 AND person_id = ?2",
            &[&event, &maya]
        ),
        1
    );
}

#[test]
fn a_phones_location_is_words_and_never_makes_a_place() {
    let w = World::new("cal_follow_location");
    let places = w.one::<i64>("SELECT COUNT(*) FROM entity WHERE kind = 'place'", &[]);
    read(
        &w,
        vec![with(
            meeting("uid:1", "Sync"),
            "location",
            json!("The depot"),
        )],
    );
    let event = event_of(&w, "uid:1");
    assert_eq!(
        w.one::<String>("SELECT location FROM event WHERE id = ?1", &[&event]),
        "The depot"
    );
    assert!(
        w.one::<Option<String>>("SELECT place_id FROM event WHERE id = ?1", &[&event])
            .is_none()
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE kind = 'place'", &[]),
        places
    );
}

// ---------------------------------------------------------------------------------------------
// A series' days
// ---------------------------------------------------------------------------------------------

fn series_fields(overrides: Value) -> Value {
    json!({
        "title": "Standup", "starts": "2026-03-02T09:00:00", "ends": "2026-03-02T09:30:00",
        "zone": "Europe/Paris", "rule": "FREQ=WEEKLY", "overrides": overrides,
    })
}

fn window(shown: &[&str], moved: Value) -> Value {
    json!({ "from": "2026-03-01T00:00:00Z", "to": "2026-04-01T00:00:00Z", "shown": shown, "moved": moved })
}

const WEEKS: [&str; 5] = [
    "2026-03-02T09:00:00",
    "2026-03-09T09:00:00",
    "2026-03-16T09:00:00",
    "2026-03-23T09:00:00",
    "2026-03-30T09:00:00",
];

fn standup(w: &World, fields: Value) -> Value {
    read(
        w,
        vec![json!({ "external_id": "uid:standup", "fields": fields })],
    )
}

fn days(w: &World, series: &str) -> Vec<(String, i64, Option<String>)> {
    w.vault()
        .read(|c| {
            Ok(c.prepare("SELECT original_start, cancelled, starts FROM occurrence WHERE series_id = ?1 ORDER BY 1")?
                .query_map([common::bind_param(series)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?)
        })
        .expect("rows")
}

#[test]
fn a_followed_series_skips_what_the_phone_does_not_show_and_moves_what_it_moved() {
    let w = World::new("cal_follow_series");
    let shown: Vec<&str> = WEEKS
        .iter()
        .copied()
        .filter(|k| *k != "2026-03-09T09:00:00")
        .collect();
    let moved = json!([{ "original_start": "2026-03-16T09:00:00", "starts": "2026-03-16T14:00:00",
                          "ends": "2026-03-16T14:30:00", "title": "Standup", "location": "Room 4" }]);
    let told = standup(&w, series_fields(window(&shown, moved)));
    assert_eq!(told["added"], 1, "{told}");
    let id: String = w.one("SELECT entity_id FROM source", &[]);
    assert_eq!(
        w.one::<String>("SELECT starts FROM event WHERE id = ?1", &[&id]),
        "2026-03-02T08:00:00.000Z"
    );
    assert_eq!(
        w.one::<i64>("SELECT rule_supported FROM event WHERE id = ?1", &[&id]),
        1
    );
    // The days are keyed by series-local wall clock (D3).
    assert_eq!(
        days(&w, &id),
        [
            ("2026-03-09T09:00:00".to_owned(), 1, None),
            (
                "2026-03-16T09:00:00".to_owned(),
                0,
                Some("2026-03-16T13:00:00.000Z".to_owned())
            ),
        ]
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT title FROM occurrence WHERE series_id = ?1 AND cancelled = 0",
            &[&id]
        ),
        None,
        "the title it shares is not copied"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT location FROM occurrence WHERE series_id = ?1 AND cancelled = 0",
            &[&id]
        ),
        "Room 4",
        "a day's location is its own words"
    );
}

#[test]
fn the_phone_does_not_undo_a_day_the_member_changed_and_a_slid_window_forgets_nothing() {
    let w = World::new("cal_follow_slide");
    let shown: Vec<&str> = WEEKS
        .iter()
        .copied()
        .filter(|k| *k != "2026-03-09T09:00:00")
        .collect();
    standup(&w, series_fields(window(&shown, json!([]))));
    let id: String = w.one("SELECT entity_id FROM source", &[]);
    // The member brings the skipped week back, and skips another.
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": "2026-03-09T09:00:00", "action": "restore" }),
    );
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": "2026-03-23T09:00:00", "action": "skip" }),
    );
    standup(&w, series_fields(window(&shown, json!([]))));
    assert_eq!(days(&w, &id), [("2026-03-23T09:00:00".to_owned(), 1, None)]);
    // The phone now drops the 30th over a window that slid past the 2nd.
    let shown_now = [
        "2026-03-09T09:00:00",
        "2026-03-16T09:00:00",
        "2026-03-23T09:00:00",
    ];
    let slid = json!({ "from": "2026-03-08T00:00:00Z", "to": "2026-04-01T00:00:00Z", "shown": shown_now, "moved": [] });
    standup(&w, series_fields(slid));
    assert_eq!(
        days(&w, &id),
        [
            ("2026-03-23T09:00:00".to_owned(), 1, None),
            ("2026-03-30T09:00:00".to_owned(), 1, None),
        ]
    );
}

#[test]
fn a_phones_moved_day_keeps_its_timing_link_and_location_through_the_follower() {
    let w = World::new("cal_follow_moved_day");
    let series = |moved: Value| {
        json!({ "external_id": "uid:trash", "fields": {
            "title": "Trash day", "starts": "2026-03-02", "ends": "2026-03-02", "timing": "all-day",
            "zone": null, "rule": "FREQ=WEEKLY",
            "overrides": { "from": "2026-03-01T00:00:00Z", "to": "2026-03-31T00:00:00Z",
                            "shown": ["2026-03-02", "2026-03-16"], "moved": [moved] } } })
    };
    let day = |location: &str| {
        series(json!({
            "original_start": "2026-03-09", "timing": "floating",
            "starts": "2026-03-09T15:00:00", "ends": "2026-03-09T16:00:00",
            "title": "Trash day", "url": "https://meet.example/c", "location": location }))
    };
    read_into(&w, "home", None, vec![day("The depot")], true);
    let id: String = w.one("SELECT entity_id FROM source", &[]);
    assert_eq!(
        w.strings("SELECT ifnull(timing,'-') || '|' || ifnull(starts,'-') || '|' || ifnull(url,'-') || '|' || ifnull(location,'-') FROM occurrence WHERE series_id = ?1 AND cancelled = 0", &[&id]),
        vec!["floating|2026-03-09T15:00|https://meet.example/c|The depot"]
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM place", &[]),
        0,
        "a location makes no place"
    );
    // Said again: nothing to update.
    let told = read_into(&w, "home", None, vec![day("The depot")], true);
    assert_eq!(
        told["updated"].as_i64(),
        Some(0),
        "the same word is no change: {told}"
    );
}

// ---------------------------------------------------------------------------------------------
// The calendars the phone's calendars become
// ---------------------------------------------------------------------------------------------

fn dated(i: usize, calendar: &str) -> Value {
    json!({ "external_id": format!("uid:{calendar}{i}"), "fields": {
        "title": format!("{calendar} {i}"), "starts": format!("2026-03-{:02}T09:00:00", i + 1),
        "ends": format!("2026-03-{:02}T10:00:00", i + 1), "zone": "Europe/Paris" } })
}

#[test]
fn each_phone_calendar_is_a_calendar_of_the_vault_with_the_phones_colour() {
    let w = World::new("cal_follow_calendars");
    read_into(&w, "home", Some("teal"), vec![dated(1, "home")], true);
    read_into(&w, "work", Some("rose"), vec![dated(1, "work")], true);
    let own = &format!(
        "SELECT COUNT(*) FROM grouping WHERE kind = 'calendar' AND id <> {}",
        common::sql_id("calendar:default")
    );
    assert_eq!(w.one::<i64>(own, &[]), 2, "one calendar per phone calendar");
    let home: String = w.one("SELECT fills FROM origin WHERE ref = 'calendar:home'", &[]);
    assert_eq!(
        w.one::<String>("SELECT color FROM grouping WHERE id = ?1", &[&home]),
        "teal"
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&home]),
        "home"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT n.parent_id FROM entity n WHERE n.title = 'home 1'",
            &[]
        ),
        home,
        "the event is on its own calendar, not calendar:default"
    );
    read_into(&w, "home", Some("indigo"), vec![dated(1, "home")], true);
    assert_eq!(
        w.one::<String>("SELECT color FROM grouping WHERE id = ?1", &[&home]),
        "indigo"
    );
    assert_eq!(w.one::<i64>(own, &[]), 2);
}

#[test]
fn a_calendar_the_member_renamed_keeps_their_name_and_one_they_did_not_follows_the_phone() {
    let w = World::new("cal_follow_rename");
    read_into(&w, "home", None, vec![dated(1, "home")], true);
    read_into(&w, "work", None, vec![dated(1, "work")], true);
    let (home, work): (String, String) = (
        w.one("SELECT fills FROM origin WHERE ref = 'calendar:home'", &[]),
        w.one("SELECT fills FROM origin WHERE ref = 'calendar:work'", &[]),
    );
    w.ok("entity.retitle", json!({ "id": home, "title": "Family" }));
    for (calendar, label) in [("home", "iCloud: Home"), ("work", "iCloud: Work")] {
        w.ok(
            "follow.calendar",
            json!({ "origin": { "ref": format!("calendar:{calendar}"), "label": label, "device_id": "phone-1" },
                    "complete": true, "records": [dated(1, calendar)] }),
        );
    }
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&home]),
        "Family"
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&work]),
        "iCloud: Work"
    );
}

#[test]
fn a_calendar_that_lost_most_of_its_events_trashes_none_of_them() {
    let w = World::new("cal_follow_doubt");
    read_into(
        &w,
        "home",
        None,
        (1..=6).map(|i| dated(i, "home")).collect(),
        true,
    );
    read_into(&w, "work", None, vec![dated(1, "work")], true);
    let told = read_into(&w, "home", None, vec![dated(1, "home")], true);
    assert_eq!(told["doubted"].as_i64(), Some(5), "{told}");
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE kind = 'event' AND deleted_at IS NOT NULL",
            &[]
        ),
        0
    );
}

#[test]
fn a_purged_phone_calendar_ends_its_follow_and_the_next_pass_makes_it_again() {
    let w = World::new("cal_follow_purge");
    read_into(&w, "home", Some("teal"), vec![dated(1, "home")], true);
    let home: String = w.one("SELECT fills FROM origin WHERE ref = 'calendar:home'", &[]);
    let sentence = w.refused("entity.purge", json!({ "id": home }));
    assert!(
        sentence.contains("Move “home” to Trash first."),
        "{sentence}"
    );
    w.ok("entity.trash", json!({ "id": home }));
    w.ok("entity.purge", json!({ "id": home }));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE parent_id = ?1", &[&home]),
        0
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM origin", &[]), 0);
    read_into(&w, "home", Some("teal"), vec![dated(1, "home")], true);
    let again: String = w.one("SELECT fills FROM origin WHERE ref = 'calendar:home'", &[]);
    assert_ne!(again, home, "a new calendar, since the old one is gone");
}

#[test]
fn a_followed_calendar_the_member_trashed_stays_trashed_until_the_member_restores_it() {
    let w = World::new("cal_follow_trashed");
    read(&w, vec![meeting("uid:1", "Sync")]);
    let event = event_of(&w, "uid:1");
    let calendar: String = w.one("SELECT parent_id FROM entity WHERE id = ?1", &[&event]);
    w.ok("entity.trash", json!({ "id": calendar }));
    assert!(deleted(&w, &event));
    // A pass does not restore the calendar, and nothing lands in a trashed one: it is refused with a
    // sentence, so a restore and the next pass bring everything.
    let refused = w.vault().execute(
        &w.registry,
        &centraid_vault::Principal::owner("phone"),
        &centraid_vault::Command::new(
            "follow.calendar",
            json!({ "origin": { "ref": "calendar:work", "label": "work", "device_id": "phone-1" },
                    "complete": true,
                    "records": [meeting("uid:1", "Sync"), meeting("uid:2", "New")] }),
        ),
    );
    assert!(
        refused.is_err_and(|error| error.to_string().contains("trash")),
        "a pass into a trashed calendar is refused with its sentence"
    );
    assert!(deleted(&w, &calendar) && deleted(&w, &event));
    w.ok("entity.restore", json!({ "id": calendar }));
    read(&w, vec![meeting("uid:1", "Sync"), meeting("uid:2", "New")]);
    let arrival = event_of(&w, "uid:2");
    assert!(!deleted(&w, &calendar) && !deleted(&w, &event) && !deleted(&w, &arrival));
}

// ---------------------------------------------------------------------------------------------
// Stopped and followed again; what differs; taking the phone's word back
// ---------------------------------------------------------------------------------------------

fn stop(w: &World, calendar: &str) {
    w.ok(
        "follow.stop",
        json!({ "system": "calendar", "ref": calendar }),
    );
}

fn differences(w: &World, id: &str) -> Vec<centraid_vault::commands::follow::Difference> {
    w.vault()
        .read(|c| centraid_vault::commands::follow::differences(c, id))
        .expect("differences")
}

#[test]
fn a_calendar_followed_again_keeps_its_calendar_and_adds_no_event_twice() {
    let w = World::new("cal_follow_again");
    read(&w, vec![meeting("uid:1", "Standup")]);
    let home: String = w.one("SELECT fills FROM origin WHERE ref = 'calendar:work'", &[]);
    let calendars = w.one::<i64>("SELECT COUNT(*) FROM entity WHERE kind = 'calendar'", &[]);
    stop(&w, "calendar:work");
    // The calendar and the event stay, and the event shows no "Phone says" while nothing follows it.
    let event = event_of(&w, "uid:1");
    assert!(
        differences(&w, &event).is_empty(),
        "a stopped calendar's event is not followed"
    );
    let again = read(&w, vec![meeting("uid:1", "Standup")]);
    assert_eq!(
        (again["added"].clone(), again["unchanged"].clone()),
        (json!(0), json!(1))
    );
    assert_eq!(
        w.one::<String>("SELECT fills FROM origin WHERE ref = 'calendar:work'", &[]),
        home
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE kind = 'calendar'", &[]),
        calendars
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM event", &[]), 1);
}

#[test]
fn an_event_the_member_trashed_or_edited_while_the_calendar_was_stopped_stays_that_way() {
    let w = World::new("cal_follow_stopped");
    read(
        &w,
        vec![meeting("uid:1", "Standup"), meeting("uid:2", "Retro")],
    );
    let (standup, retro) = (event_of(&w, "uid:1"), event_of(&w, "uid:2"));
    stop(&w, "calendar:work");
    w.ok("entity.trash", json!({ "id": &standup }));
    w.ok(
        "entity.retitle",
        json!({ "id": &retro, "title": "Retrospective" }),
    );
    read(
        &w,
        vec![meeting("uid:1", "Standup"), meeting("uid:2", "Retro")],
    );
    assert!(
        deleted(&w, &standup),
        "the event the member trashed stays trashed, not added again"
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&retro]),
        "Retrospective"
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM event", &[]), 2);
}

#[test]
fn an_event_reports_its_followed_fields_and_its_guests_item_by_item_and_a_take_puts_them_back() {
    let w = World::new("cal_follow_take");
    let guest = |name: &str, email: &str, state: &str| json!({ "name": name, "email": email, "state": state });
    let attend = |guests: Value| {
        read(
            &w,
            vec![with(meeting("uid:1", "Sync"), "attendees", guests)],
        )
    };
    attend(json!([
        guest("Ann", "ann@example.com", "needs-action"),
        guest("Ben", "ben@example.com", "needs-action")
    ]));
    let event = event_of(&w, "uid:1");
    assert!(differences(&w, &event).is_empty());
    w.ok("event.edit", json!({ "id": &event, "description": "mine" }));
    w.ok(
        "event.respond",
        json!({ "id": &event, "address": "ann@example.com", "status": "accepted" }),
    );
    let diff = differences(&w, &event);
    assert_eq!(
        diff.iter().map(|d| d.field.as_str()).collect::<Vec<_>>(),
        ["description", "attendees"]
    );
    assert_eq!(diff[0].stated, json!("agenda"));
    assert_eq!(diff[1].items.len(), 1, "only Ann differs; Ben is as stated");
    assert_eq!(diff[1].items[0].key, "ann@example.com");
    assert_eq!(
        diff[1].items[0].stated.as_ref().expect("stated")["state"],
        "needs-action"
    );
    assert_eq!(
        diff[1].items[0].held.as_ref().expect("held")["state"],
        "accepted"
    );
    // Ben taken off and Cy added are differences too.
    w.ok(
        "event.edit",
        json!({ "id": &event, "guests": [{ "address": "ann@example.com", "status": "accepted" }, { "address": "cy@example.com" }] }),
    );
    let keys: Vec<String> = differences(&w, &event)
        .into_iter()
        .flat_map(|d| d.items.into_iter().map(|i| i.key))
        .collect();
    assert_eq!(
        keys,
        ["ann@example.com", "ben@example.com", "cy@example.com"]
    );
    for key in ["cy@example.com", "ben@example.com", "ann@example.com"] {
        w.ok(
            "follow.take_stated",
            json!({ "entity": &event, "field": "attendees", "item_key": key }),
        );
    }
    assert!(
        differences(&w, &event)
            .iter()
            .all(|d| d.field != "attendees")
    );
    assert_eq!(
        w.strings(
            "SELECT address || '|' || status FROM event_guest WHERE event_id = ?1 ORDER BY address",
            &[&event]
        ),
        vec![
            "ann@example.com|needs-action",
            "ben@example.com|needs-action"
        ]
    );
    // The phone then answers for Ann: the taken guest follows again.
    attend(json!([
        guest("Ann", "ann@example.com", "declined"),
        guest("Ben", "ben@example.com", "needs-action")
    ]));
    assert_eq!(
        w.one::<String>(
            "SELECT status FROM event_guest WHERE event_id = ?1 AND address = 'ann@example.com'",
            &[&event]
        ),
        "declined"
    );
}

#[test]
fn taking_a_followed_series_puts_its_days_back() {
    let w = World::new("cal_follow_take_days");
    let series = |shown: Value| {
        json!({ "external_id": "uid:trash", "device_id": "phone-1", "fields": {
            "title": "Trash day", "starts": "2026-03-02", "ends": "2026-03-02", "timing": "all-day",
            "zone": null, "rule": "FREQ=WEEKLY",
            "overrides": { "from": "2026-03-01T00:00:00Z", "to": "2026-03-31T00:00:00Z", "shown": shown, "moved": [] } } })
    };
    read_into(
        &w,
        "home",
        None,
        vec![series(json!([
            "2026-03-02",
            "2026-03-09",
            "2026-03-16",
            "2026-03-23",
            "2026-03-30"
        ]))],
        true,
    );
    let id: String = w.one("SELECT entity_id FROM source", &[]);
    assert!(differences(&w, &id).is_empty());
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": "2026-03-09", "action": "skip" }),
    );
    let diff = differences(&w, &id);
    assert_eq!(
        (diff.len(), diff[0].field.as_str(), diff[0].items.len()),
        (1, "overrides", 0),
        "reported whole"
    );
    let sentence = w.refused(
        "follow.take_stated",
        json!({ "entity": &id, "field": "overrides", "item_key": "2026-03-09" }),
    );
    assert!(sentence.contains("as a whole"), "{sentence}");
    w.ok(
        "follow.take_stated",
        json!({ "entity": &id, "field": "overrides" }),
    );
    assert!(differences(&w, &id).is_empty());
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM occurrence WHERE series_id = ?1 AND cancelled = 1 AND original_start = '2026-03-09'", &[&id]),
        0,
        "the skipped day is back"
    );
}

#[test]
fn a_series_that_moves_in_the_day_takes_its_overrides_with_it_and_one_that_stops_landing_drops_them()
 {
    let w = World::new("cal_follow_rekey");
    let series = |starts: &str, rule: &str| {
        json!({ "external_id": "uid:standup", "fields": {
            "title": "Standup", "starts": starts, "zone": "Europe/Paris", "rule": rule } })
    };
    read(&w, vec![series("2026-03-02T09:00:00", "FREQ=WEEKLY")]);
    let id: String = w.one("SELECT entity_id FROM source", &[]);
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": "2026-03-09T09:00:00", "action": "skip" }),
    );
    read(&w, vec![series("2026-03-02T10:00:00", "FREQ=WEEKLY")]);
    assert_eq!(
        days(&w, &id),
        [("2026-03-09T10:00:00".to_owned(), 1, None)],
        "the skipped week is still skipped, at the hour the series keeps now"
    );
    read(&w, vec![series("2026-03-02T10:00:00", "FREQ=MONTHLY")]);
    assert!(
        days(&w, &id).is_empty(),
        "a day nothing will read is not kept"
    );
}

#[test]
fn a_second_identical_read_writes_no_source_row_and_makes_no_revision() {
    let w = World::new("cal_follow_quiet");
    let events: Vec<Value> = (0..12).map(|i| dated(i, "work")).collect();
    read(&w, events.clone());
    let mut sql = String::from("CREATE TEMP TABLE probe (what TEXT NOT NULL);");
    for table in ["source", "revision"] {
        for event in ["INSERT", "UPDATE", "DELETE"] {
            sql.push_str(&format!(
                "CREATE TEMP TRIGGER probe_{table}_{event} AFTER {event} ON main.{table}
                 BEGIN INSERT INTO probe VALUES ('{table}'); END;"
            ));
        }
    }
    w.commit(|tx| Ok(tx.connection().execute_batch(&sql)?));
    let again = read(&w, events);
    assert_eq!(again["unchanged"], 12, "{again}");
    let mut written = Vec::new();
    w.commit(|tx| {
        for table in ["source", "revision"] {
            written.push(tx.connection().query_row(
                "SELECT count(*) FROM temp.probe WHERE what = ?1",
                [common::bind_param(table)],
                |row| row.get::<_, i64>(0),
            )?);
        }
        Ok(())
    });
    assert_eq!(
        written,
        [0, 0],
        "an unchanged record writes no source row and no revision"
    );
}

#[test]
fn a_row_the_phone_unlinked_reports_nothing() {
    let w = World::new("cal_follow_unlinked");
    read(&w, vec![meeting("uid:1", "Sync")]);
    let event = event_of(&w, "uid:1");
    w.ok("event.edit", json!({ "id": event, "description": "mine" }));
    let held: Vec<String> = differences(&w, &event)
        .into_iter()
        .map(|d| d.field)
        .collect();
    assert_eq!(held, ["description"]);
    // The phone deletes it; the member's edit keeps the row, marked unlinked.
    read(&w, vec![]);
    assert!(differences(&w, &event).is_empty());
}

#[test]
fn follow_calendar_tier2_structured_location_status_travel_conference_and_attachments() {
    let w = World::new("cal_follow_tier2");
    let rec = json!({
        "external_id": "uid:tier2",
        "device_id": "phone-1",
        "fields": {
            "title": "Design Review",
            "starts": "2026-03-02T09:00",
            "ends": "2026-03-02T10:00",
            "timing": "floating",
            "structured_location": { "title": "HQ", "lat": 37.7749, "lon": -122.4194 },
            "status": "tentative",
            "travel_min": 15,
            "conference_url": " https://meet.example/design ",
            "attachments": [
                { "url": "https://docs.example/spec", "title": "Spec", "media_type": "text/html" },
                { "url": "https://docs.example/slides", "title": "Slides" }
            ]
        }
    });
    let bad_travel = with(meeting("uid:bad1", "Bad travel"), "travel_min", json!(-5));
    let bad_status = with(
        meeting("uid:bad2", "Bad status"),
        "status",
        json!("unknown"),
    );
    let out = read(&w, vec![rec, bad_travel, bad_status]);
    assert_eq!(out["added"], 1);
    assert_eq!(out["refused"], 2);

    let event = event_of(&w, "uid:tier2");
    assert_eq!(
        w.one::<String>(
            "SELECT location || '|' || status || '|' || travel_min || '|' || conference_url
               FROM event WHERE id = ?1",
            &[&event]
        ),
        "HQ|tentative|15|https://meet.example/design"
    );
    assert_eq!(
        w.one::<f64>("SELECT lat FROM event WHERE id = ?1", &[&event]),
        37.7749
    );
    assert_eq!(
        w.strings(
            "SELECT url || '=' || COALESCE(title, '') FROM event_attachment WHERE event_id = ?1 ORDER BY url",
            &[&event]
        ),
        vec![
            "https://docs.example/slides=Slides",
            "https://docs.example/spec=Spec"
        ]
    );
    assert!(differences(&w, &event).is_empty());

    // Member edits attachments; phone's next pass preserves member's edit on that item.
    w.ok(
        "event.edit",
        json!({
            "id": &event,
            "attachments": [
                { "url": "https://docs.example/spec", "title": "My Spec", "media_type": "text/html" },
                { "url": "https://docs.example/notes", "title": "Notes" }
            ]
        }),
    );
    let diff_fields: Vec<String> = differences(&w, &event)
        .into_iter()
        .map(|d| d.field)
        .collect();
    assert_eq!(diff_fields, vec!["attachments"]);
    w.ok(
        "follow.take_stated",
        json!({ "entity": &event, "field": "attachments" }),
    );
    assert!(differences(&w, &event).is_empty());
}

fn read_with_gone(w: &World, records: Vec<Value>, gone: &[&str]) -> Value {
    w.ok(
        "follow.calendar",
        json!({
            "origin": { "ref": "calendar:work", "label": "work", "device_id": "phone-1" },
            "since": "2026-03-01T00:00:00",
            "records": records,
            "gone": gone,
        }),
    )
}

fn read_standup_window(w: &World, view: Value) {
    let series = json!({ "external_id": "uid:standup", "device_id": "phone-1", "fields": series_fields(view) });
    read_with_gone(w, vec![series], &[]);
}

fn april() -> Value {
    json!({
        "from": "2026-04-01T00:00:00Z", "to": "2026-04-08T00:00:00Z",
        "shown": ["2026-04-06T09:00:00"], "moved": []
    })
}

#[test]
fn browsing_another_month_does_not_hide_a_local_exception_from_deletion() {
    let w = World::new("cal_local_month");
    read_standup_window(&w, window(&WEEKS, json!([])));
    let id = event_of(&w, "uid:standup");
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": WEEKS[0], "action": "skip" }),
    );
    read_standup_window(&w, april());
    let told = read_with_gone(&w, vec![], &["uid:standup"]);
    assert_eq!(told["forgotten"], 1, "{told}");
    assert!(!deleted(&w, &id));
    assert_eq!(days(&w, &id), [(WEEKS[0].to_owned(), 1, None)]);
}

#[test]
fn browsing_another_month_keeps_phone_exceptions_distinct_from_local_edits() {
    let w = World::new("cal_source_month");
    read_standup_window(&w, window(&WEEKS[1..], json!([])));
    let id = event_of(&w, "uid:standup");
    read_standup_window(&w, april());
    assert!(differences(&w, &id).is_empty());
    read_standup_window(&w, window(&WEEKS, json!([])));
    assert!(days(&w, &id).is_empty());
}

#[test]
fn a_phone_exception_change_keeps_the_members_restored_week_across_windows() {
    let w = World::new("cal_local_restore");
    read_standup_window(&w, window(&WEEKS[1..], json!([])));
    let id = event_of(&w, "uid:standup");
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": WEEKS[0], "action": "restore" }),
    );
    read_standup_window(&w, april());
    assert_eq!(differences(&w, &id)[0].field, "overrides");
    read_standup_window(&w, window(&WEEKS[2..], json!([])));
    assert_eq!(days(&w, &id), [(WEEKS[1].to_owned(), 1, None)]);
    read_standup_window(&w, april());
    w.ok(
        "follow.take_stated",
        json!({ "entity": &id, "field": "overrides" }),
    );
    assert_eq!(
        days(&w, &id),
        [
            (WEEKS[0].to_owned(), 1, None),
            (WEEKS[1].to_owned(), 1, None)
        ]
    );
    assert!(differences(&w, &id).is_empty());
}

#[test]
fn imported_skips_outside_the_last_window_do_not_block_a_proven_deletion() {
    let w = World::new("cal_source_skip");
    read_standup_window(&w, window(&WEEKS[1..], json!([])));
    let id = event_of(&w, "uid:standup");
    read_standup_window(&w, april());
    read_standup_window(&w, april());
    let told = read_with_gone(&w, vec![], &["uid:standup"]);
    assert_eq!(told["trashed"], 1, "{told}");
    assert!(deleted(&w, &id));
}

#[test]
fn a_local_move_and_a_phone_skip_survive_a_read_without_instances() {
    let w = World::new("cal_unseen_days");
    read_standup_window(&w, window(&WEEKS[1..], json!([])));
    let id = event_of(&w, "uid:standup");
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &id, "original_start": WEEKS[1], "action": "override",
                "starts": "2026-03-09T10:30", "title": "Late standup", "location": "Room 4" }),
    );
    read_standup_window(&w, april());
    read_standup_window(&w, Value::Null);
    read_standup_window(&w, window(&[WEEKS[0], WEEKS[3], WEEKS[4]], json!([])));
    assert_eq!(
        days(&w, &id),
        [
            (
                WEEKS[1].to_owned(),
                0,
                Some("2026-03-09T09:30:00.000Z".to_owned())
            ),
            (WEEKS[2].to_owned(), 1, None),
        ]
    );
    assert_eq!(
        w.one::<String>("SELECT title || '|' || location FROM occurrence WHERE series_id = ?1 AND original_start = ?2", &[&id, WEEKS[1]]),
        "Late standup|Room 4"
    );
}

#[test]
fn a_proven_deletion_trashes_only_what_the_member_never_edited() {
    let w = World::new("cal_follow_proven");
    let mut series = meeting("uid:4", "Weekly");
    series = with(series, "starts", json!("2025-01-06T09:00"));
    series = with(series, "ends", json!("2025-01-06T10:00"));
    series = with(series, "rule", json!("FREQ=WEEKLY"));
    let all = || {
        vec![
            meeting("uid:1", "Sync"),
            meeting("uid:2", "Other"),
            meeting("uid:3", "Third"),
            series.clone(),
        ]
    };
    read_with_gone(&w, all(), &[]);
    let (untouched, edited, weekly, unsaid) = (
        event_of(&w, "uid:1"),
        event_of(&w, "uid:3"),
        event_of(&w, "uid:4"),
        event_of(&w, "uid:2"),
    );
    w.ok(
        "event.edit",
        json!({ "id": &edited, "description": "mine" }),
    );
    let told = read_with_gone(&w, Vec::new(), &["uid:1", "uid:3", "uid:4"]);
    assert_eq!(
        (told["trashed"].as_u64(), told["forgotten"].as_u64()),
        (Some(2), Some(1))
    );
    assert!(deleted(&w, &untouched));
    assert!(deleted(&w, &weekly), "a series older than the read window");
    assert!(!deleted(&w, &edited));
    assert!(!deleted(&w, &unsaid), "absence alone says nothing");
    let told = read_with_gone(&w, all(), &[]);
    assert_eq!(told["restored"], 2);
    assert!(!deleted(&w, &untouched) && !deleted(&w, &weekly));
}

#[test]
fn a_proof_that_loses_most_of_a_calendar_is_doubted() {
    let w = World::new("cal_follow_proven_doubt");
    let ids: Vec<String> = (0..6).map(|n| format!("uid:{n}")).collect();
    let records = ids.iter().map(|id| meeting(id, id)).collect();
    read_with_gone(&w, records, &[]);
    let gone: Vec<&str> = ids.iter().map(String::as_str).collect();
    let told = read_with_gone(&w, Vec::new(), &gone);
    assert_eq!(told["doubted"], 6);
    assert_eq!(told["trashed"], 0);
}

#[test]
fn an_event_cannot_be_read_and_gone_in_one_pass() {
    let w = World::new("cal_follow_both");
    let refused = w.run(
        "follow.calendar",
        json!({
            "origin": { "ref": "calendar:work", "label": "work", "device_id": "phone-1" },
            "records": [meeting("uid:1", "Sync")],
            "gone": ["uid:1"],
        }),
    );
    assert!(refused.reason.is_some());
}
