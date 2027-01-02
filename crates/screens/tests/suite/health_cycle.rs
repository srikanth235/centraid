use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::health::cycle as reads;
use centraid_domain::read::Args;
use centraid_vault::clock::{Ids as _, SeededIds};
use serde_json::json;

use super::member_widgets;
use super::room_support::{
    change_flag, change_option, change_text_seq, command, first, key_of, open, phone, reader,
    shown_at, status_of, tap, text,
};

use super::search_rows::searched;

const TODAY: &str = "2026-11-26";
const CYCLE: &str = "health/cycle";
const PRIVATE: &str = "A reminder from Health";

fn bled(handle: &Handle, days: &[&str]) {
    for day in days {
        let id = SeededIds::new(*day).next();
        let input = json!({ "id": id, "day": day, "bleeding": "medium", "feelings": ["cramps"],
            "note": "Lavender tea" });
        command(handle, "cycle_day.add", input, &id);
    }
}

/// Three starts 28 days apart, the last on 5 November: the next is likely on 3 December.
fn three_periods(handle: &Handle) {
    bled(
        handle,
        &[
            "2026-09-10",
            "2026-09-11",
            "2026-10-08",
            "2026-10-09",
            "2026-11-05",
            "2026-11-06",
            "2026-11-07",
        ],
    );
}

fn entries(handle: &Handle) -> Vec<reads::Entry> {
    let args = Args::new()
        .day("from_day", "2026-01-01")
        .day("to_day", "2026-12-31")
        .text("query", "");
    reader(handle)
        .run(&reads::DAYS, &args)
        .expect("the days")
        .rows
}

fn notify(handle: &Handle, kind: wire::notify_request::Kind) -> wire::NotifyResponse {
    let request = wire::Request {
        kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(kind),
        })),
    };
    let answer = handle.call(&request).expect("notify").kind;
    let Some(wire::response::Kind::Notify(answer)) = answer else {
        panic!("a notify answer");
    };
    *answer
}

pub(super) fn launched(handle: &Handle) -> wire::ScheduleNotifications {
    let kind = wire::notify_request::Kind::Launched(wire::NotifyLaunched {
        pending_cap: 64,
        button_cap: 4,
        place_cap: 20,
        zone: "UTC".to_owned(),
        locale: "en".to_owned(),
    });
    notify(handle, kind).schedule.expect("the whole set")
}

fn turn_the_alert_on(handle: &Handle) {
    let sheet = open(handle, "health/cycle/day/2026-11-26", false);
    change_flag(handle, sheet.instance, "field/alert", true);
    tap(handle, sheet.instance, "form/save");
}

#[test]
fn the_page_works_out_the_day_and_the_likely_dates_from_the_members_own_periods() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "cycle-page");
    let empty = text(&open(&handle, CYCLE, false));
    assert!(!empty.contains("Day "), "{empty}");
    assert!(!empty.contains("likely around"), "{empty}");
    assert!(
        empty.contains("Not a way to avoid or plan a pregnancy."),
        "{empty}"
    );

    bled(&handle, &["2026-10-08", "2026-11-05", "2026-11-06"]);
    let one_cycle = text(&open(&handle, CYCLE, false));
    assert!(one_cycle.contains("Day 22"), "{one_cycle}");
    assert!(!one_cycle.contains("dashed"), "{one_cycle}");
    assert!(
        one_cycle.contains("A likely date comes after two whole cycles"),
        "{one_cycle}"
    );

    bled(&handle, &["2026-09-10"]);
    let shown = open(&handle, CYCLE, false);
    let page = text(&shown);
    assert!(
        page.contains("Next period likely around Thursday 3 December"),
        "{page}"
    );
    assert!(page.contains("5 to 6 November"), "{page}");
    assert!(page.contains("From your last 2"), "{page}");
    assert!(page.contains("28 days"), "{page}");
    assert!(
        page.contains(r#"day "5" filled said="Thursday 5 November, Period, Medium""#),
        "{page}"
    );
    assert!(
        page.contains(r#"day "26" today said="Thursday 26 November, Today""#),
        "{page}"
    );
    let ahead = page.find(r#"day "27""#).expect("tomorrow");
    assert!(
        !page[ahead..].lines().next().expect("a line").contains('#'),
        "a day still ahead opens nothing: {page}"
    );

    let december = text(&first(tap(&handle, shown.instance, "month/later")));
    assert!(december.contains("December 2026"), "{december}");
    assert!(
        december.contains(r#"day "3" dashed said="Thursday 3 December, period likely""#),
        "{december}"
    );
    assert!(december.contains(r#"day "4" dashed"#), "{december}");
    assert!(!december.contains(r#"day "5" dashed"#), "{december}");
}

#[test]
fn cycles_that_differ_by_more_than_a_few_days_give_a_range() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "cycle-range");
    bled(&handle, &["2026-09-10", "2026-10-06", "2026-11-10"]);
    let page = text(&open(&handle, CYCLE, false));
    assert!(
        page.contains("Next period likely between Sunday 6 December and Tuesday 15 December"),
        "{page}"
    );
}

#[test]
fn a_day_is_kept_changed_and_taken_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "cycle-day");
    let page = open(&handle, CYCLE, false);
    let key = format!("{CYCLE}/day/{TODAY}");
    let sheet = shown_at(&tap(&handle, page.instance, "key/add"), &key);
    let nothing = first(tap(&handle, sheet.instance, "form/save"));
    assert_eq!(key_of(&nothing), CYCLE);
    assert!(entries(&handle).is_empty());

    let sheet = shown_at(&tap(&handle, page.instance, "key/add"), &key);
    change_option(&handle, sheet.instance, "field/bleeding", "light");
    change_option(&handle, sheet.instance, "feelings", "tired");
    change_option(&handle, sheet.instance, "feelings", "headache");
    change_text_seq(&handle, sheet.instance, "field/note", 1, "Slept badly");
    let saved = first(tap(&handle, sheet.instance, "form/save"));
    assert_eq!(status_of(&saved).expect("a line").sentence, "Today saved");
    let kept = entries(&handle).remove(0);
    assert_eq!(
        (kept.day.as_str(), kept.bleeding.as_str()),
        (TODAY, "light")
    );
    assert_eq!(kept.feelings, ["headache", "tired"]);
    assert_eq!(kept.note.as_deref(), Some("Slept badly"));

    let sheet = shown_at(&tap(&handle, page.instance, &format!("day/{TODAY}")), &key);
    assert!(text(&sheet).contains("Slept badly"), "{}", text(&sheet));
    change_option(&handle, sheet.instance, "field/bleeding", "heavy");
    tap(&handle, sheet.instance, "form/save");
    assert_eq!(entries(&handle)[0].bleeding, "heavy");
    tap(&handle, page.instance, "status/undo");
    assert_eq!(entries(&handle)[0].bleeding, "light");
}

#[test]
fn its_alert_says_only_a_reminder_from_health_whatever_the_lock_screen_setting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "cycle-alert");
    three_periods(&handle);
    assert!(
        launched(&handle).all.is_empty(),
        "off until it is asked for"
    );
    turn_the_alert_on(&handle);

    for details in ["on", "off"] {
        let value = json!({ "v": 1, "value": details }).to_string();
        (*handle)
            .device_core_write("settings.details", Some(&value))
            .expect("the setting");
        let set = launched(&handle);
        let [alert] = set.all.as_slice() else {
            panic!("one alert: {:?}", set.all);
        };
        assert_eq!((alert.title.as_str(), alert.body.as_str()), (PRIVATE, ""));
        assert_eq!(alert.fire_local, "2026-12-01T09:00");
        assert!(
            alert
                .open_url
                .starts_with("centraid://open/cycle_day/cycle")
        );
    }

    let alert = launched(&handle).all.remove(0);
    let press = wire::NotifyPress {
        id: "press-1".to_owned(),
        verb: wire::NotificationVerb::Snooze as i32,
        reminder_id: alert.reminder_id.clone(),
        snooze: "tomorrow".to_owned(),
        at_ms: alert.fire_at_ms,
        owner_vault_id: alert.owner_vault_id.clone(),
        ..Default::default()
    };
    let presses = wire::NotifyPresses { items: vec![press] };
    let answer = notify(&handle, wire::notify_request::Kind::Presses(presses));
    assert_eq!(
        answer.results[0].outcome,
        wire::NotifyPressOutcome::Applied as i32
    );
    let moved = launched(&handle).all;
    assert_eq!(moved[0].fire_local, "2026-12-02T09:00");
    assert_eq!(moved[0].title, PRIVATE);

    bled(&handle, &["2026-11-25"]);
    let after = launched(&handle).all;
    assert_ne!(
        after[0].fire_local, "2026-12-02T09:00",
        "a snooze is for one period"
    );
}

#[test]
fn it_is_named_on_summary_only_and_never_on_home_in_a_widget_or_in_search() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "cycle-hidden");
    let summary = text(&open(&handle, "health", true));
    assert!(summary.contains("#more/cycle"), "{summary}");
    assert!(!summary.contains("#kept/cycle"), "{summary}");
    let id = SeededIds::new("a task").next();
    let task = json!({ "title": "Groceries" });
    command(&handle, "task.add", task, &id);
    let home_before = text(&open(&handle, "home", true));

    let ready = [
        "today/small",
        "today/large",
        "reminders/medium",
        "health/small",
        "next",
    ];
    let cards = member_widgets::place(&handle, &ready);

    three_periods(&handle);
    turn_the_alert_on(&handle);
    launched(&handle);

    let said = [
        "Period",
        "period",
        "Cramps",
        "cramps",
        "Lavender",
        "bleeding",
        "3 December",
    ];
    let summary = text(&open(&handle, "health", true));
    assert!(summary.contains("#kept/cycle"), "{summary}");
    let kept = summary.find("#kept/cycle").expect("the row");
    let row = summary[..kept].lines().last().expect("its line");
    for word in said {
        assert!(!row.contains(word), "{row}");
    }

    let home = text(&open(&handle, "home", true));
    assert_eq!(home, home_before);
    assert!(!home.contains("Cycle"), "{home}");
    assert_eq!(member_widgets::kept(&handle), cards);
    assert_eq!(member_widgets::place(&handle, &ready), cards);
    for query in ["Lavender", "cramps", "cycle", "period"] {
        let found = searched(&handle, "home", query);
        assert!(!found.contains("health/cycle"), "{query}: {found}");
        assert!(!found.contains("Lavender tea"), "{query}: {found}");
    }
}
