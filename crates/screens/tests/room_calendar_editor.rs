//! The event editor, custom repeat and calendar style as their boards draw them (#1214 CA-6,
//! CA-7, O-11, CustomRepeat): two reminders longest first, Show as, Travel time, Joining link,
//! a custom rule built from its sheet, and a calendar's eight colours and icon.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::{calendar as reads, entity as entity_reads};
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000;
const EVENT: &str = "01900000-0000-7000-8000-000000000741";
const CALENDAR: &str = "01900000-0000-7000-8000-000000000742";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("calendar-editor")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    for (name, input) in [
        (
            "container.create",
            json!({ "id": CALENDAR, "kind": "calendar", "title": "Work", "color": "petrol" }),
        ),
        (
            "event.propose",
            json!({
                "id": EVENT, "title": "Design review", "calendar_id": CALENDAR,
                "starts": "2026-11-04T09:30:00.000Z", "ends": "2026-11-04T10:30:00.000Z",
                "timing": "zoned", "zone": "Asia/Kolkata", "reminders": [30, 10],
                "travel_min": 15
            }),
        ),
    ] {
        let outcome = handle.command(name, &input, name).expect("command runs");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "{name}: {:?}",
            outcome.reason
        );
    }
    handle
}

fn reader(handle: &Handle) -> Reader {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path).expect("reader")
}

fn event(handle: &Handle, id: &str) -> reads::EventDetail {
    reader(handle)
        .run(&reads::BY_ID, &Args::new().text("id", id))
        .expect("event read")
        .rows
        .into_iter()
        .next()
        .expect("the event is there")
}

fn reminders(handle: &Handle, id: &str) -> Vec<i64> {
    let mut leads: Vec<i64> = reader(handle)
        .run(&reads::REMINDERS, &Args::new().text("event_id", id))
        .expect("reminders read")
        .rows
        .into_iter()
        .map(|row| row.offset_min)
        .collect();
    leads.sort_unstable_by(|a, b| b.cmp(a));
    leads
}

fn titled(handle: &Handle, title: &str) -> reads::EventDetail {
    let reader = reader(handle);
    let mut args = Args::new().text("kind", "event");
    loop {
        let answer = reader
            .run(&entity_reads::TITLES_BY_KIND_PAGE, &args)
            .expect("titles read");
        if let Some(row) = answer.rows.iter().find(|row| row.title == title) {
            return event(handle, &row.id);
        }
        let next = answer.next.expect("the event is made");
        args = Args::new().text("kind", "event").after(next);
    }
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(response) => response.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "calendar".to_owned(),
            root: true,
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn change(selector: &str, seq: u64, value: wire::room_change::Value) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector.to_owned(),
        seq,
        value: Some(value),
    })
}

fn text(name: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        seq,
        wire::room_change::Value::Text(value.to_owned()),
    )
}

fn moment(name: &str, value: &str) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        1,
        wire::room_change::Value::Moment(value.to_owned()),
    )
}

fn option(name: &str, value: &str) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        1,
        wire::room_change::Value::Option(value.to_owned()),
    )
}

fn tap(selector: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector.to_owned(),
    })
}

fn render(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("room"))
}

#[test]
fn the_editor_draws_the_board_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for key in [
        "calendar/new".to_owned(),
        format!("calendar/event/{EVENT}/edit"),
    ] {
        let page = render(&open(&handle, &key));
        for field in [
            "#field/repeat",
            "#field/calendar_id",
            "#field/location",
            "#field/alert",
            "#field/alert2",
            "#field/busy",
            "#field/zone",
            "#field/travel",
            "#field/url",
        ] {
            assert!(page.contains(field), "{key}: no {field}\n{page}");
        }
        for words in [
            "Reminder",
            "Second reminder",
            "Show as",
            "Travel time",
            "Joining link",
        ] {
            assert!(page.contains(words), "{key}: no {words:?}\n{page}");
        }
    }
    let edit = render(&open(&handle, &format!("calendar/event/{EVENT}/edit")));
    for value in [
        "30 min before",
        "10 min before",
        "15 min before",
        "Kolkata, Asia",
    ] {
        assert!(edit.contains(value), "the edit loads {value:?}\n{edit}");
    }
}

#[test]
fn a_new_event_saves_two_reminders_longest_first_show_as_travel_and_link() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, "calendar/new");
    let _ = send(&handle, form.instance, text("title", 1, "Dentist"));
    let _ = send(&handle, form.instance, option("alert", "10"));
    let _ = send(&handle, form.instance, option("alert2", "60"));
    let _ = send(&handle, form.instance, option("busy", "free"));
    let _ = send(&handle, form.instance, option("travel", "30"));
    let _ = send(
        &handle,
        form.instance,
        text("url", 1, "https://meet.example/abc"),
    );
    let _ = send(&handle, form.instance, tap("form/save"));

    let saved = titled(&handle, "Dentist");
    assert!(!saved.busy, "Show as Free");
    assert_eq!(saved.travel_min, Some(30));
    assert_eq!(saved.url.as_deref(), Some("https://meet.example/abc"));
    assert_eq!(reminders(&handle, &saved.id), vec![60, 10]);
}

#[test]
fn an_edit_keeps_the_second_reminder_and_travel_time_it_did_not_touch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("calendar/event/{EVENT}/edit"));
    let _ = send(&handle, form.instance, option("alert", "60"));
    let _ = send(&handle, form.instance, tap("form/save"));
    assert_eq!(reminders(&handle, EVENT), vec![60, 10]);
    let saved = event(&handle, EVENT);
    assert_eq!(saved.travel_min, Some(15));
    assert!(saved.busy);

    let form = open(&handle, &format!("calendar/event/{EVENT}/edit"));
    let _ = send(&handle, form.instance, option("travel", "none"));
    let _ = send(&handle, form.instance, option("alert2", "none"));
    let _ = send(&handle, form.instance, tap("form/save"));
    assert_eq!(event(&handle, EVENT).travel_min, None);
    assert_eq!(reminders(&handle, EVENT), vec![60]);
}

#[test]
fn an_edit_moves_the_event_to_another_time_zone_keeping_its_wall_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("calendar/event/{EVENT}/edit"));
    let _ = send(&handle, form.instance, option("zone", "Europe/London"));
    let _ = send(&handle, form.instance, tap("form/save"));
    let saved = event(&handle, EVENT);
    assert_eq!(saved.zone.as_deref(), Some("Europe/London"));
    assert_eq!(saved.starts, "2026-11-04T15:00:00.000Z");
}

#[test]
fn custom_repeat_builds_its_rule_and_summary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, "calendar/new");
    let _ = send(&handle, form.instance, text("title", 1, "Standup"));
    let _ = send(&handle, form.instance, moment("starts", "2026-06-15T09:00"));
    let sheet = send(&handle, form.instance, option("repeat", "custom"));
    let page = render(sheet.last().expect("the sheet"));
    for part in [
        "Custom repeat",
        "#field/freq",
        "#field/interval",
        "#field/repeat_ends",
    ] {
        assert!(page.contains(part), "no {part}\n{page}");
    }
    let _ = send(&handle, form.instance, option("freq", "weekly"));
    let _ = send(&handle, form.instance, text("interval", 1, "2"));
    // The sheet opens on the start's weekday, Monday; Friday joins it.
    let _ = send(&handle, form.instance, option("weekday", "FR"));
    let _ = send(&handle, form.instance, option("repeat_ends", "on"));
    let shown = send(&handle, form.instance, moment("until", "2026-12-31"));
    let page = render(shown.last().expect("the sheet"));
    assert!(
        page.contains("Every 2 weeks on Monday and Friday, until Thursday 31 December 2026"),
        "{page}"
    );
    let back = send(&handle, form.instance, tap("form/save"));
    let page = render(back.last().expect("the editor"));
    assert!(
        page.contains("#field/title"),
        "Done returns to the editor\n{page}"
    );
    let _ = send(&handle, form.instance, tap("form/save"));

    let saved = titled(&handle, "Standup");
    assert_eq!(
        saved.rule.as_deref(),
        Some("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;UNTIL=20261231")
    );
}

#[test]
fn custom_repeat_ends_after_a_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, "calendar/new");
    let _ = send(&handle, form.instance, text("title", 1, "Course"));
    let _ = send(&handle, form.instance, option("repeat", "custom"));
    let _ = send(&handle, form.instance, option("freq", "daily"));
    let _ = send(&handle, form.instance, option("repeat_ends", "after"));
    let _ = send(&handle, form.instance, text("count", 1, "5"));
    let _ = send(&handle, form.instance, tap("form/save"));
    let _ = send(&handle, form.instance, tap("form/save"));
    assert_eq!(
        titled(&handle, "Course").rule.as_deref(),
        Some("FREQ=DAILY;COUNT=5")
    );
}

#[test]
fn a_new_calendar_and_an_edit_keep_their_colour_and_icon() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, "calendar/calendars/new");
    let page = render(&form);
    for part in [
        "#field/color",
        "#field/glyph",
        "Indigo",
        "Orchid",
        "No icon",
        "Create",
    ] {
        assert!(page.contains(part), "no {part}\n{page}");
    }
    let _ = send(&handle, form.instance, text("title", 1, "Garden"));
    let _ = send(&handle, form.instance, option("color", "indigo"));
    let _ = send(&handle, form.instance, option("glyph", "Plant"));
    let _ = send(&handle, form.instance, tap("form/save"));
    let garden = reader(&handle)
        .run(&reads::CALENDARS, &Args::new())
        .expect("calendars read")
        .rows
        .into_iter()
        .find(|row| row.title == "Garden")
        .expect("the calendar is made");
    assert_eq!(garden.color.as_deref(), Some("indigo"));
    assert_eq!(garden.icon.as_deref(), Some("Plant"));

    let form = open(&handle, &format!("calendar/calendar/{CALENDAR}/edit"));
    let page = render(&form);
    assert!(page.contains("Move to trash"), "{page}");
    let _ = send(&handle, form.instance, option("glyph", "Star"));
    let _ = send(&handle, form.instance, tap("form/save"));
    let work = reader(&handle)
        .run(&reads::CALENDAR_BY_ID, &Args::new().text("id", CALENDAR))
        .expect("calendar read")
        .rows
        .into_iter()
        .next()
        .expect("still there");
    assert_eq!(work.icon.as_deref(), Some("Star"));
    assert_eq!(work.color.as_deref(), Some("petrol"));
}

#[test]
fn the_event_detail_is_one_card_with_its_repeat_chip_and_new_facts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let page = render(&open(&handle, &format!("calendar/event/{EVENT}")));
    for part in [
        "Wednesday 4 November · 15:00–16:00",
        "Show as",
        "Travel time",
        "15 min before",
    ] {
        assert!(page.contains(part), "no {part}\n{page}");
    }
}

#[test]
fn custom_repeat_on_a_date_defaults_to_a_month_after_the_start() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, "calendar/new");
    let _ = send(&handle, form.instance, text("title", 1, "Physio"));
    let _ = send(&handle, form.instance, moment("starts", "2026-06-15T09:00"));
    let _ = send(&handle, form.instance, option("repeat", "custom"));
    let shown = send(&handle, form.instance, option("repeat_ends", "on"));
    let page = render(shown.last().expect("the sheet"));
    assert!(
        page.contains("Every week on Monday, until Wednesday 15 July 2026"),
        "{page}"
    );
    let _ = send(&handle, form.instance, tap("form/save"));
    let _ = send(&handle, form.instance, tap("form/save"));
    assert_eq!(
        titled(&handle, "Physio").rule.as_deref(),
        Some("FREQ=WEEKLY;BYDAY=MO;UNTIL=20260715")
    );
}

#[test]
fn a_phone_calendar_says_why_it_has_no_trash_until_its_follow_stops() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let followed = handle
        .command(
            "follow.calendar",
            &json!({
                "origin": { "ref": "calendar:home", "label": "home", "device_id": "phone-1" },
                "complete": true,
                "records": [{ "external_id": "uid:home1", "fields": {
                    "title": "home 1", "starts": "2026-03-02T09:00:00",
                    "ends": "2026-03-02T10:00:00", "zone": "Europe/Paris" } }]
            }),
            "follow.calendar",
        )
        .expect("command runs");
    assert_eq!(
        followed.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        followed.reason
    );
    let home = reader(&handle)
        .run(
            &entity_reads::FOLLOWED_STORES,
            &Args::new().text("system", "calendar"),
        )
        .expect("followed stores")
        .rows
        .into_iter()
        .find_map(|store| store.fills)
        .expect("the phone calendar fills a calendar");
    let page = render(&open(&handle, &format!("calendar/calendar/{home}/edit")));
    assert!(page.contains("Connected from your phone"), "{page}");
    assert!(!page.contains("Move to trash"), "{page}");

    let stopped = handle
        .command(
            "follow.stop",
            &json!({ "system": "calendar", "ref": "calendar:home" }),
            "follow.stop",
        )
        .expect("command runs");
    assert_eq!(stopped.status, centraid_vault::CommandStatus::Executed);
    let page = render(&open(&handle, &format!("calendar/calendar/{home}/edit")));
    assert!(
        page.contains("Move to trash"),
        "a stopped follow frees it\n{page}"
    );
}

fn follow_meeting(handle: &Handle, external_id: &str, title: &str, organizer: bool) {
    let mut guests =
        vec![json!({ "name": "Sam", "email": "sam@example.com", "state": "accepted" })];
    if organizer {
        guests.push(json!({
            "name": "Alex", "email": "alex@example.com", "state": "accepted", "organizer": true
        }));
    }
    let followed = handle
        .command(
            "follow.calendar",
            &json!({
                "origin": { "ref": "calendar:work", "label": "work", "device_id": "phone-1" },
                "complete": false,
                "records": [{ "external_id": external_id, "device_id": "phone-1", "fields": {
                    "title": title, "starts": "2026-06-15T09:00",
                    "ends": "2026-06-15T10:00", "timing": "floating", "attendees": guests } }]
            }),
            "follow.calendar",
        )
        .expect("command runs");
    assert_eq!(
        followed.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        followed.reason
    );
}

fn open_on(handle: &Handle, platform: &str, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "calendar".to_owned(),
            root: true,
            time_zone: "UTC".to_owned(),
            platform: platform.to_owned(),
            ..Default::default()
        }),
    )
    .remove(0)
}

#[test]
fn an_invite_from_the_phone_offers_reply_in_calendar_and_nothing_else_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    follow_meeting(&handle, "uid:invite", "Budget sync", true);
    follow_meeting(&handle, "uid:plain", "Lunch", false);

    let invite = titled(&handle, "Budget sync").id;
    let shown = open_on(&handle, "ios", &format!("calendar/event/{invite}"));
    let page = render(&shown);
    assert!(page.contains("Reply in Calendar"), "{page}");
    assert!(!page.contains("Reply in Mail"), "{page}");

    let tapped = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(tap("reply")),
                    }),
                })),
            })),
        })
        .expect("room call answers")
        .kind;
    let Some(wire::response::Kind::Room(answer)) = tapped else {
        panic!("not a room response: {tapped:?}");
    };
    let effect = answer
        .effects
        .first()
        .expect("the tap asks the shell to open it");
    assert!(
        matches!(
            &effect.kind,
            Some(wire::shell_effect::Kind::OpenUrl(open)) if open.url == "calshow:803206800"
        ),
        "{:?}",
        effect.kind
    );

    let plain = titled(&handle, "Lunch").id;
    let page = render(&open_on(&handle, "ios", &format!("calendar/event/{plain}")));
    assert!(
        !page.contains("Reply in"),
        "no organizer, no invite\n{page}"
    );

    let page = render(&open_on(&handle, "ios", &format!("calendar/event/{EVENT}")));
    assert!(!page.contains("Reply in"), "a self-made event\n{page}");

    let imported = "01900000-0000-7000-8000-000000000743";
    let proposed = handle
        .command(
            "event.propose",
            &json!({
                "id": imported, "title": "Imported invite", "calendar_id": CALENDAR,
                "starts": "2026-06-16T09:00", "ends": "2026-06-16T10:00", "timing": "floating",
                "guests": [{ "address": "alex@example.com", "name": "Alex", "organizer": true }],
                "arrived_via": "ics", "arrived_label": "invite.ics"
            }),
            "propose-ics",
        )
        .expect("command runs");
    assert_eq!(proposed.status, centraid_vault::CommandStatus::Executed);
    let page = render(&open_on(
        &handle,
        "ios",
        &format!("calendar/event/{imported}"),
    ));
    assert!(
        page.contains("Reply in Mail"),
        "an .ics invite replies by mail\n{page}"
    );
    assert!(!page.contains("Reply in Calendar"), "{page}");
}

#[test]
fn editor_and_detail_surface_conference_url_and_coordinates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());

    let new_page = render(&open(&handle, "calendar/new"));
    for field in [
        "#field/conference_url",
        "#field/lat",
        "#field/lon",
        "#repeat/attachments",
    ] {
        assert!(new_page.contains(field), "missing {field}\n{new_page}");
    }

    let meeting_id = "01900000-0000-7000-8000-000000000744";
    let proposed = handle
        .command(
            "event.propose",
            &json!({
                "id": meeting_id,
                "title": "Architecture Sync",
                "calendar_id": CALENDAR,
                "starts": "2026-11-05T10:00:00.000Z",
                "ends": "2026-11-05T11:00:00.000Z",
                "timing": "zoned",
                "zone": "Asia/Kolkata",
                "conference_url": "https://meet.example.com/123",
                "lat": 51.5074,
                "lon": -0.1278
            }),
            "propose-with-geo-conf",
        )
        .expect("command runs");
    assert_eq!(proposed.status, centraid_vault::CommandStatus::Executed);

    let detail = render(&open(&handle, &format!("calendar/event/{meeting_id}")));
    assert!(detail.contains("meet.example.com/123"), "{detail}");
    assert!(detail.contains("51.50740, -0.12780"), "{detail}");

    let edit = open(&handle, &format!("calendar/event/{meeting_id}/edit"));
    send(
        &handle,
        edit.instance,
        text("conference_url", 1, "https://meet.example.com/456"),
    );
    send(&handle, edit.instance, tap("form/save"));
    assert_eq!(
        event(&handle, meeting_id).conference_url.as_deref(),
        Some("https://meet.example.com/456")
    );
}
