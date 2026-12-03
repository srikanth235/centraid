//! "Around this": what else is dated the same day, read-only, on an item's page. State tests with a
//! fixed clock; they assert rows, never time.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

const CALENDAR: &str = "01900000-0000-7000-8000-0000000000b1";
const DINNER: &str = "01900000-0000-7000-8000-0000000000b2";
const NIGHTCAP: &str = "01900000-0000-7000-8000-0000000000b3";
const BRUNCH: &str = "01900000-0000-7000-8000-0000000000b4";
const OVERNIGHT: &str = "01900000-0000-7000-8000-0000000000b5";
const OTHER_DAY: &str = "01900000-0000-7000-8000-0000000000c3";
const ACCOUNT: &str = "01900000-0000-7000-8000-0000000000c1";
const LUNCH: &str = "01900000-0000-7000-8000-0000000000c2";
const SECRET: &str = "01900000-0000-7000-8000-0000000000d1";

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn page(handle: &Handle, key: &str) -> wire::RoomShown {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    tab: "home".to_owned(),
                    root: true,
                    ..Default::default()
                })),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    let wire::response::Kind::Room(response) = answer else {
        panic!("not a room response");
    };
    response
        .shown
        .into_iter()
        .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
        .unwrap_or_else(|| panic!("{key} not shown"))
}

fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("a room"))
}

fn world(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .unwrap()
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("around")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founded");
    centraid_screens::attach(&handle);
    cmd(
        &handle,
        "container.create",
        json!({ "id": CALENDAR, "kind": "calendar", "title": "Home" }),
        "calendar",
    );
    let event = |id: &str, title: &str, starts: &str, ends: &str| {
        cmd(
            &handle,
            "event.propose",
            json!({ "id": id, "title": title, "starts": starts, "ends": ends,
                    "timing": "floating", "calendar_id": CALENDAR }),
            &format!("ev-{id}"),
        );
    };
    event(DINNER, "Dinner", "2026-11-20T19:00", "2026-11-20T21:00");
    event(NIGHTCAP, "Nightcap", "2026-11-20T22:00", "2026-11-20T23:00");
    event(
        OVERNIGHT,
        "Night train",
        "2026-11-19T23:00",
        "2026-11-20T01:00",
    );
    event(BRUNCH, "Brunch", "2026-11-02T11:00", "2026-11-02T12:00");
    cmd(
        &handle,
        "account.add",
        json!({ "id": ACCOUNT, "title": "Cash", "type": "checking", "currency": "USD",
                "opening_minor": 0, "opening_on": "2026-01-01", "on_budget": true }),
        "account",
    );
    for (id, day, title) in [
        (LUNCH, "2026-11-20", "Lunch"),
        (OTHER_DAY, "2026-11-21", "Taxi"),
    ] {
        cmd(
            &handle,
            "txn.add",
            json!({ "id": id, "account_id": ACCOUNT, "posted_on": day,
                    "amount_minor": -900, "title": title }),
            &format!("txn-{id}"),
        );
    }
    cmd(
        &handle,
        "locker.add_item",
        json!({ "item_id": SECRET, "type": "login", "title": "Ana's bank", "fields": [] }),
        "secret",
    );
    handle
}

fn group(shown: &str) -> &str {
    shown
        .split("mentioned_in \"Around this\"")
        .nth(1)
        .unwrap_or("")
}

#[test]
fn a_page_lists_what_else_is_dated_its_day_including_an_event_that_crossed_midnight() {
    let dir = tempfile::tempdir().unwrap();
    let handle = world(dir.path());
    let shown = text(&page(&handle, &format!("calendar/event/{DINNER}")));
    let around = group(&shown);
    for title in ["Nightcap", "Night train", "Lunch"] {
        assert!(around.contains(&format!("\"{title}\"")), "{title}: {shown}");
    }
    for title in ["Brunch", "Taxi", "Ana's bank"] {
        assert!(
            !around.contains(title),
            "{title} is another day or a Locker item: {shown}"
        );
    }
    let rows = around
        .lines()
        .filter(|line| line.trim_start().starts_with("row #around/"))
        .count();
    assert_eq!(rows, 3, "{shown}");
}

#[test]
fn the_group_is_read_only_and_a_linked_item_is_left_out_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = world(dir.path());
    let shown = text(&page(&handle, &format!("calendar/event/{DINNER}")));
    let around = group(&shown);
    assert!(
        !around.contains("menu"),
        "nothing links or hides from here: {shown}"
    );

    cmd(
        &handle,
        "link.add",
        json!({ "a": DINNER, "b": NIGHTCAP }),
        "link",
    );
    let shown = text(&page(&handle, &format!("calendar/event/{DINNER}")));
    assert!(!group(&shown).contains("Nightcap"), "{shown}");
    assert!(group(&shown).contains("Lunch"), "{shown}");
}
