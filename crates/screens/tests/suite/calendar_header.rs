use centraid_api_proto::core_v1 as wire;

use super::room_support::{command, open, phone, room_call, tap, text};

fn pick(handle: &centraid_core::Handle, instance: u64, day: &str) -> wire::RoomShown {
    let response = room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
                    selector_id: "cal/grid".to_owned(),
                    kind: Some(wire::room_canvas_event::Kind::CalendarDay(
                        wire::RoomCalendarPickDay {
                            day: day.to_owned(),
                        },
                    )),
                })),
            }),
        }),
    );
    response.shown.last().expect("shown").clone()
}

fn then(handle: &centraid_core::Handle, instance: u64, selector: &str) -> wire::RoomShown {
    tap(handle, instance, selector)
        .shown
        .last()
        .expect("shown")
        .clone()
}

fn header(shown: &wire::RoomShown) -> wire::RoomHeader {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.clone())
        .expect("header")
}

fn keys(shown: &wire::RoomShown) -> Vec<String> {
    header(shown)
        .keys
        .into_iter()
        .map(|key| key.selector_id)
        .collect()
}

fn period(shown: &wire::RoomShown) -> String {
    let header = header(shown);
    header
        .lead
        .map_or(header.subtitle, |lead| format!("{} v", lead.label))
}

fn anchor(shown: &wire::RoomShown) -> String {
    let page = text(shown);
    let from = page.find("calendar_grid").expect("grid");
    let from = from + page[from..].find("anchor=\"").expect("anchor") + 8;
    page[from..from + 10].to_owned()
}

fn calendar(name: &str, dir: &std::path::Path) -> (centraid_core::Handle, wire::RoomShown) {
    let handle = phone(dir, name);
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "title": "Dentist",
            "starts": "2026-11-27T09:00",
            "ends": "2026-11-27T10:00",
            "timing": "floating",
        }),
        "event",
    );
    let shown = open(&handle, "calendar", true);
    (handle, shown)
}

#[test]
fn every_view_wears_one_header_and_the_period_goes_up_a_level() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, first) = calendar("calendar-header", dir.path());
    let instance = first.instance;
    for view in ["day", "three", "week", "month", "list", "year"] {
        let shown = then(&handle, instance, &format!("key/view/menu/{view}"));
        assert_eq!(header(&shown).title, "Calendar", "{view}");
        assert_eq!(keys(&shown), ["key/view", "key/add"], "{view}");
        let expected = match view {
            "year" => "2026",
            "three" => "26 to 28 November 2026 v",
            _ => "November 2026 v",
        };
        assert_eq!(period(&shown), expected, "{view}");
    }
    let day = then(&handle, instance, "key/view/menu/day");
    assert_eq!(
        header(&day).lead.expect("lead").selector_id,
        "header/period"
    );
    let month = then(&handle, instance, "header/period");
    assert!(text(&month).contains("calendar_grid month"));
    let year = then(&handle, instance, "header/period");
    assert!(text(&year).contains("calendar_grid year"));
    assert!(header(&year).lead.is_none());
}

#[test]
fn a_step_moves_one_period_and_today_shows_only_away_from_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, first) = calendar("calendar-steps", dir.path());
    let instance = first.instance;
    for (view, next, spoken) in [
        ("day", "2026-11-27", "Next day"),
        ("three", "2026-11-29", "Next 3 days"),
        ("week", "2026-12-03", "Next week"),
        ("month", "2026-12-26", "Next month"),
        ("year", "2027-11-26", "Next year"),
    ] {
        let shown = then(&handle, instance, &format!("key/view/menu/{view}"));
        assert_eq!(anchor(&shown), "2026-11-26", "{view}");
        assert!(text(&shown).contains("calendar_grid"));
        let moved = then(&handle, instance, "cal/next");
        assert_eq!(anchor(&moved), next, "{view} {spoken}");
        assert_eq!(keys(&moved)[0], "key/today", "{view}");
        let back = then(&handle, instance, "key/today");
        assert_eq!(anchor(&back), "2026-11-26", "{view}");
        assert_eq!(keys(&back), ["key/view", "key/add"], "{view}");
    }
}

#[test]
fn the_chosen_day_is_carried_across_views_and_over_month_and_year_ends() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, first) = calendar("calendar-edges", dir.path());
    let instance = first.instance;
    then(&handle, instance, "key/view/menu/month");
    let day = pick(&handle, instance, "2026-12-31");
    assert!(text(&day).contains("calendar_grid day"));
    assert_eq!(anchor(&day), "2026-12-31");

    let next = then(&handle, instance, "cal/next");
    assert_eq!(anchor(&next), "2027-01-01");
    assert_eq!(period(&next), "January 2027 v");
    let back = then(&handle, instance, "cal/prev");
    assert_eq!(anchor(&back), "2026-12-31");

    then(&handle, instance, "key/view/menu/month");
    then(&handle, instance, "cal/next");
    let february = then(&handle, instance, "cal/next");
    assert_eq!(anchor(&february), "2027-02-28");
    let march = then(&handle, instance, "cal/next");
    assert_eq!(anchor(&march), "2027-03-31");
    let week = then(&handle, instance, "key/view/menu/week");
    assert_eq!(anchor(&week), "2027-03-31");

    then(&handle, instance, "key/view/menu/year");
    let picked = pick(&handle, instance, "2027-04-01");
    assert!(text(&picked).contains("calendar_grid month"));
    assert_eq!(anchor(&picked), "2027-04-30");
}

#[test]
fn an_empty_calendar_opens_on_the_offer_to_connect_whatever_view_was_chosen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-empty-reopened");
    let shown = open(&handle, "calendar", true);
    let first = text(&shown);
    assert!(first.contains("calendar_grid day"), "{first}");
    assert!(first.contains("#first/calendar/also"), "{first}");
    let month = then(&handle, shown.instance, "header/period");
    assert!(text(&month).contains("calendar_grid month"));

    let reopened = text(&open(&handle, "calendar", true));
    assert!(reopened.contains("#first/calendar/action"), "{reopened}");

    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "title": "Dentist",
            "starts": "2026-11-27T09:00",
            "ends": "2026-11-27T10:00",
            "timing": "floating",
        }),
        "event",
    );
    let held = text(&open(&handle, "calendar", true));
    assert!(held.contains("calendar_grid month"), "{held}");
}

#[test]
fn three_days_start_on_the_chosen_day_and_name_time_and_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, first) = calendar("calendar-three", dir.path());
    for (title, starts, ends, timing, location) in [
        (
            "Lunch with Ravi",
            "2026-11-28T12:30",
            "2026-11-28T14:00",
            "floating",
            Some("Koshy’s"),
        ),
        ("Mum visiting", "2026-11-28", "2026-11-29", "all-day", None),
    ] {
        command(
            &handle,
            "event.propose",
            serde_json::json!({
                "title": title,
                "starts": starts,
                "ends": ends,
                "timing": timing,
                "location": location,
            }),
            "event",
        );
    }
    command(
        &handle,
        "task.add",
        serde_json::json!({
            "title": "Water the plants",
            "due": "2026-11-27",
            "rule": "FREQ=DAILY",
        }),
        "task",
    );
    let instance = first.instance;
    then(&handle, instance, "key/view/menu/day");
    pick(&handle, instance, "2026-11-27");
    let shown = then(&handle, instance, "key/view/menu/three");
    let page = text(&shown);
    assert!(page.contains("calendar_grid three_days"), "{page}");
    assert_eq!(period(&shown), "27 to 29 November 2026 v");
    let days: Vec<&str> = page
        .lines()
        .filter(|line| line.trim_start().starts_with("day "))
        .collect();
    assert_eq!(days.len(), 3, "{page}");
    assert!(days[0].contains("2026-11-27") && days[0].contains("initial=\"Fri\""));
    assert!(page.contains("time=\"12:30, Koshy’s\""), "{page}");
    assert!(page.contains("time=\"09:00\""), "{page}");
    assert!(
        page.contains("bar \"Mum visiting\" column=1 span=2"),
        "{page}"
    );
    assert_eq!(
        page.matches("bar \"Water the plants\"").count(),
        3,
        "{page}"
    );
    assert!(!page.contains("\"Water the plants\" span=2"), "{page}");

    let on = then(&handle, instance, "cal/next");
    assert_eq!(period(&on), "30 November to 2 December 2026 v");
    let reopened = open(&handle, "calendar", true);
    assert!(text(&reopened).contains("calendar_grid three_days"));
}
