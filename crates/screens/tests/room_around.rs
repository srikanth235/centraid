//! "Around this": derived suggestions on an item's page, never stored, capped, and the one fact the
//! member keeps about them (a hidden pair). State tests with a fixed clock; they assert rows, never time.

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

const ANA: &str = "01900000-0000-7000-8000-0000000000a1";
const CALENDAR: &str = "01900000-0000-7000-8000-0000000000b1";
const DINNER: &str = "01900000-0000-7000-8000-0000000000b2";
const NIGHTCAP: &str = "01900000-0000-7000-8000-0000000000b3";
const BRUNCH: &str = "01900000-0000-7000-8000-0000000000b4";
const FAR_AWAY: &str = "01900000-0000-7000-8000-0000000000b5";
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
        "person.add",
        json!({ "id": ANA, "title": "Ana" }),
        "ana",
    );
    cmd(
        &handle,
        "container.create",
        json!({ "id": CALENDAR, "kind": "calendar", "title": "Home" }),
        "calendar",
    );
    let event = |id: &str, title: &str, starts: &str, ends: &str, guests: serde_json::Value| {
        cmd(
            &handle,
            "event.propose",
            json!({ "id": id, "title": title, "starts": starts, "ends": ends,
                    "timing": "floating", "calendar_id": CALENDAR, "guests": guests }),
            &format!("ev-{id}"),
        );
    };
    let ana = json!([{ "person_id": ANA, "status": "accepted" }]);
    event(
        DINNER,
        "Dinner",
        "2026-11-20T19:00",
        "2026-11-20T21:00",
        ana.clone(),
    );
    event(
        NIGHTCAP,
        "Nightcap",
        "2026-11-20T22:00",
        "2026-11-20T23:00",
        json!([]),
    );
    event(
        BRUNCH,
        "Brunch",
        "2026-11-02T11:00",
        "2026-11-02T12:00",
        ana,
    );
    event(
        FAR_AWAY,
        "Conference",
        "2026-09-01T09:00",
        "2026-09-01T10:00",
        json!([]),
    );
    cmd(
        &handle,
        "account.add",
        json!({ "id": ACCOUNT, "title": "Cash", "type": "checking", "currency": "USD",
                "opening_minor": 0, "opening_on": "2026-01-01", "on_budget": true }),
        "account",
    );
    cmd(
        &handle,
        "txn.add",
        json!({ "id": LUNCH, "account_id": ACCOUNT, "posted_on": "2026-07-04",
                "amount_minor": -900, "title": "Lunch with Ana" }),
        "lunch",
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": LUNCH, "rel": "with", "to": ANA }),
        "lunch-ana",
    );
    cmd(
        &handle,
        "locker.add_item",
        json!({ "item_id": SECRET, "type": "login", "title": "Ana's bank", "fields": [] }),
        "secret",
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": SECRET, "rel": "with", "to": ANA }),
        "secret-ana",
    );
    handle
}

#[test]
fn a_page_suggests_what_shares_a_person_or_a_time_and_never_a_locker_item() {
    let dir = tempfile::tempdir().unwrap();
    let handle = world(dir.path());
    let shown = text(&page(&handle, &format!("calendar/event/{DINNER}")));
    assert!(shown.contains("Around this"), "{shown}");
    assert!(
        shown.contains("\"Brunch\"") && shown.contains("Same person"),
        "{shown}"
    );
    assert!(
        shown.contains("\"Nightcap\"") && shown.contains("Around the same time"),
        "{shown}"
    );
    assert!(
        shown.contains("\"Lunch with Ana\""),
        "a payment with a guest: {shown}"
    );
    assert!(
        !shown.contains("Ana's bank"),
        "a Locker item is never suggested: {shown}"
    );
    assert!(!shown.contains("Conference"), "{shown}");
}

#[test]
fn hide_is_permanent_for_the_pair_from_either_end_and_show_again_brings_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let handle = world(dir.path());
    let dinner = format!("calendar/event/{DINNER}");
    cmd(
        &handle,
        "link.hide_around",
        json!({ "a": DINNER, "b": NIGHTCAP }),
        "hide",
    );
    let shown = text(&page(&handle, &dinner));
    assert!(!shown.contains("\"Nightcap\""), "{shown}");
    assert!(shown.contains("Hidden suggestions"), "{shown}");
    let other_end = text(&page(&handle, &format!("calendar/event/{NIGHTCAP}")));
    assert!(
        !other_end.contains("\"Dinner\""),
        "the pair is one fact: {other_end}"
    );
    let hidden = text(&page(&handle, &format!("around/hidden/{DINNER}")));
    assert!(hidden.contains("Nightcap"), "{hidden}");

    cmd(
        &handle,
        "link.unhide_around",
        json!({ "a": NIGHTCAP, "b": DINNER }),
        "unhide",
    );
    assert!(text(&page(&handle, &dinner)).contains("\"Nightcap\""));
}

#[test]
fn a_linked_item_is_no_longer_a_suggestion_and_the_suggestions_are_capped() {
    let dir = tempfile::tempdir().unwrap();
    let handle = world(dir.path());
    cmd(
        &handle,
        "link.add",
        json!({ "a": DINNER, "b": BRUNCH }),
        "link",
    );
    let shown = text(&page(&handle, &format!("calendar/event/{DINNER}")));
    let around = shown.split("Around this").nth(1).unwrap_or("");
    assert!(
        !around.contains("\"Brunch\""),
        "a hand link promotes it out of the suggestions: {shown}"
    );
    let rows = around
        .lines()
        .filter(|line| line.trim_start().starts_with("row #around/0"))
        .count();
    assert!(rows <= 6, "capped by construction: {rows}");
}
