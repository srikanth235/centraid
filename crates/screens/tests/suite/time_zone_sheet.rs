use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::{calendar as reads, reminders as task_reads};
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{call, command, last, phone, read, rendered, send, tap, text_change};

fn step(handle: &Handle, shown: &wire::RoomShown, tag: &str) -> wire::RoomShown {
    last(send(handle, shown, tap(tag)))
}

fn typed(handle: &Handle, shown: &wire::RoomShown, seq: u64, term: &str) -> String {
    rendered(&last(send(
        handle,
        shown,
        text_change("field/zone_search", seq, term),
    )))
}

fn show(handle: &Handle, key: &str) -> wire::RoomShown {
    last(call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    ))
}

fn an_event(handle: &Handle, title: &str, starts: &str, ends: &str, zone: &str) -> String {
    let made =
        json!({ "title": title, "starts": starts, "ends": ends, "timing": "zoned", "zone": zone });
    command(handle, "event.propose", made, title)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn row<'a>(drawn: &'a str, title: &str) -> &'a str {
    drawn
        .lines()
        .find(|line| line.contains("row #zone") && line.contains(&format!("\"{title}\"")))
        .unwrap_or_else(|| panic!("no {title}: {drawn}"))
}

fn chosen(drawn: &str) -> Vec<&str> {
    let mut names: Vec<_> = drawn
        .lines()
        .filter(|line| line.contains("row #zone") && line.contains("selected"))
        .filter_map(|line| line.split('"').nth(1))
        .collect();
    names.dedup();
    names
}

#[test]
fn an_event_moves_to_a_city_found_by_name_and_keeps_its_clock_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "zones");
    an_event(
        &handle,
        "Call",
        "2026-11-02T09:00:00.000Z",
        "2026-11-02T10:00:00.000Z",
        "Europe/London",
    );
    let id = an_event(
        &handle,
        "Fitting",
        "2027-07-05T04:30:00.000Z",
        "2027-07-05T05:30:00.000Z",
        "Asia/Kolkata",
    );
    let form = show(&handle, &format!("calendar/event/{id}/edit"));
    let more = wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: "field/more".to_owned(),
        seq: 1,
        value: Some(wire::room_change::Value::Flag(true)),
    });
    let form = last(send(&handle, &form, more));
    assert!(rendered(&form).contains("Kolkata"), "{}", rendered(&form));

    let sheet = step(&handle, &form, "field/zone");
    let drawn = rendered(&sheet);
    let phone = row(&drawn, "Kolkata");
    assert!(
        phone.contains("India · where this phone is") && phone.contains("10:00"),
        "{phone}"
    );
    let london = row(&drawn, "London");
    assert!(
        london.contains("UK · 4 hours 30 minutes behind you") && london.contains("05:30"),
        "{london}"
    );
    assert!(drawn.contains("at 10:00 on 5 Jul"), "{drawn}");
    assert_eq!(chosen(&drawn), ["Kolkata"], "{drawn}");

    let drawn = typed(&handle, &sheet, 1, "man");
    let manila = row(&drawn, "Manila");
    assert!(
        manila.contains("Philippines · 2 hours 30 minutes ahead of you")
            && manila.contains("12:30"),
        "{manila}"
    );
    assert!(row(&drawn, "Muscat").contains("Oman"));
    assert!(
        row(&typed(&handle, &sheet, 2, "san fran"), "San Francisco").contains("21:30 · Sun 4 Jul")
    );
    assert!(row(&typed(&handle, &sheet, 3, "mumbai"), "Mumbai").contains("the same time as you"));
    let drawn = typed(&handle, &sheet, 4, "zzz");
    assert!(
        drawn.contains("Nothing matches “zzz”.") && drawn.contains("Used before"),
        "{drawn}"
    );

    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/zone_search", 5, "manila"),
    ));
    let drawn = rendered(&sheet);
    let place = row(&drawn, "Manila")
        .split_whitespace()
        .nth(1)
        .expect("a selector")
        .trim_start_matches('#')
        .to_owned();
    let form = step(&handle, &sheet, &place);
    assert!(
        rendered(&form).contains("Starts (Manila)"),
        "{}",
        rendered(&form)
    );
    step(&handle, &form, "form/save");
    let moved = read(&handle, &reads::BY_ID, &Args::new().text("id", &id));
    assert_eq!(moved[0].zone.as_deref(), Some("Asia/Manila"));
    assert_eq!(moved[0].starts, "2027-07-05T02:00:00.000Z");
}

#[test]
fn a_reminder_with_a_time_zone_uses_the_same_sheet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "zones-reminder");
    let id = command(
        &handle,
        "task.add",
        json!({ "title": "Ring", "due": "2027-07-05T10:00:00.000Z", "zone": "Europe/London" }),
        "ring",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let form = show(&handle, &format!("reminders/task/{id}/edit"));
    assert!(rendered(&form).contains("(London)"), "{}", rendered(&form));
    let sheet = step(&handle, &form, "field/zone");
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/zone_search", 1, "beijing"),
    ));
    let drawn = rendered(&sheet);
    let place = row(&drawn, "Beijing")
        .split_whitespace()
        .nth(1)
        .expect("a selector")
        .trim_start_matches('#')
        .to_owned();
    let form = step(&handle, &sheet, &place);
    assert!(rendered(&form).contains("Beijing"));
    step(&handle, &form, "form/save");
    let task = read(&handle, &task_reads::BY_ID, &Args::new().text("id", &id));
    assert_eq!(task[0].zone.as_deref(), Some("Asia/Shanghai"));
    assert_eq!(task[0].due.as_deref(), Some("2027-07-05T03:00:00.000Z"));
}
