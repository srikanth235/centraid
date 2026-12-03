//! A person's last contact is also derived: a past event they were a guest at, a payment with them,
//! and the row names which (R6, #1219). A state test over a fixed clock.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000; // 2026-11-26 10:00 UTC

const ANA: &str = "01900000-0000-7000-8000-0000000000a1";
const BEN: &str = "01900000-0000-7000-8000-0000000000a2";
const CAL: &str = "01900000-0000-7000-8000-0000000000a3";
const DEE: &str = "01900000-0000-7000-8000-0000000000a4";
const CALENDAR: &str = "01900000-0000-7000-8000-0000000000b1";
const PAST_EVENT: &str = "01900000-0000-7000-8000-0000000000b2";
const FUTURE_EVENT: &str = "01900000-0000-7000-8000-0000000000b3";
const ACCOUNT: &str = "01900000-0000-7000-8000-0000000000c1";
const BOOK: &str = "01900000-0000-7000-8000-0000000000e1";
const NOTE: &str = "01900000-0000-7000-8000-0000000000e2";
const PAYMENT: &str = "01900000-0000-7000-8000-0000000000c2";

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn roster(handle: &Handle) -> String {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: "people".to_owned(),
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
    snapshot::render(response.shown[0].room.as_ref().expect("a room"))
}

fn line<'a>(text: &'a str, name: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(&format!("\"{name}\"")))
        .unwrap_or_else(|| panic!("no row for {name}:\n{text}"))
}

#[test]
fn the_roster_names_an_event_or_a_payment_as_the_last_contact_and_a_future_event_is_not_one() {
    let dir = tempfile::tempdir().unwrap();
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .unwrap()
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.path().join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("people-contact")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founded");
    centraid_screens::attach(&handle);

    for (id, name) in [(ANA, "Ana"), (BEN, "Ben"), (CAL, "Cal"), (DEE, "Dee")] {
        cmd(
            &handle,
            "person.add",
            json!({ "id": id, "title": name }),
            &format!("p-{id}"),
        );
    }
    cmd(
        &handle,
        "container.create",
        json!({ "id": CALENDAR, "kind": "calendar", "title": "Home" }),
        "cal",
    );
    cmd(
        &handle,
        "event.propose",
        json!({
            "id": PAST_EVENT, "title": "Dinner", "starts": "2026-11-20T19:00",
            "ends": "2026-11-20T21:00", "timing": "floating", "calendar_id": CALENDAR,
            "guests": [{ "person_id": ANA, "status": "accepted" }]
        }),
        "past-event",
    );
    cmd(
        &handle,
        "event.propose",
        json!({
            "id": FUTURE_EVENT, "title": "Trip", "starts": "2026-12-20T09:00",
            "ends": "2026-12-20T10:00", "timing": "floating", "calendar_id": CALENDAR,
            "guests": [{ "person_id": DEE, "status": "accepted" }]
        }),
        "future-event",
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
        json!({ "id": PAYMENT, "account_id": ACCOUNT, "posted_on": "2026-11-24",
                "amount_minor": -2500, "title": "Lunch" }),
        "payment",
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": PAYMENT, "rel": "with", "to": BEN }),
        "payment-with",
    );

    let text = roster(&handle);
    let ana = line(&text, "Ana");
    assert!(ana.contains("Last contact 6 days ago · an event"), "{ana}");
    let ben = line(&text, "Ben");
    assert!(ben.contains("Last contact 2 days ago · a payment"), "{ben}");
    let cal = line(&text, "Cal");
    assert!(cal.contains("No touch logged yet"), "{cal}");
    let dee = line(&text, "Dee");
    assert!(
        dee.contains("No touch logged yet"),
        "an event still to come is no contact: {dee}"
    );
}

#[test]
fn the_derived_contact_read_plans_on_indexes_with_no_sort() {
    let dir = tempfile::tempdir().unwrap();
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .unwrap()
        .seed();
    let handle =
        Core::open(CoreConfig::new(dir.path().join("vault.db")).with_seed(seed, 0)).expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founded");
    let plan = handle
        .with_vault(|vault| {
            Ok(vault.explain_query_plan(
                centraid_domain::apps::people::DERIVED_CONTACTS.decl.sql,
                &[],
            )?)
        })
        .expect("the plan");
    assert!(
        !plan.iter().any(|step| step.contains("TEMP B-TREE")),
        "{plan:#?}"
    );
    assert!(
        !plan
            .iter()
            .any(|step| step.starts_with("SCAN ") && !step.contains("USING")),
        "{plan:#?}"
    );
}

fn person_page(handle: &Handle, id: &str) -> String {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: format!("person/{id}"),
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
    snapshot::render(response.shown[0].room.as_ref().expect("a room"))
}

#[test]
fn a_persons_page_shows_what_is_linked_to_them_as_one_timeline_newest_first_and_a_note_is_a_contact()
 {
    let dir = tempfile::tempdir().unwrap();
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .unwrap()
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.path().join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("people-timeline")),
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
        "cal",
    );
    cmd(
        &handle,
        "event.propose",
        json!({ "id": PAST_EVENT, "title": "Dinner", "starts": "2026-11-10T19:00",
                "ends": "2026-11-10T21:00", "timing": "floating", "calendar_id": CALENDAR,
                "guests": [{ "person_id": ANA, "status": "accepted" }] }),
        "dinner",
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
        json!({ "id": PAYMENT, "account_id": ACCOUNT, "posted_on": "2026-11-18",
                "amount_minor": -900, "title": "Lunch" }),
        "payment",
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": PAYMENT, "rel": "with", "to": ANA }),
        "payment-ana",
    );

    let page = person_page(&handle, ANA);
    let lunch = page
        .find("\"Lunch\"")
        .expect("the payment is on the timeline");
    let dinner = page
        .find("\"Dinner\"")
        .expect("the event is on the timeline");
    assert!(lunch < dinner, "newest first: {page}");
    assert!(
        page.contains("Last contact 8 days ago · a payment"),
        "{page}"
    );

    cmd(
        &handle,
        "container.create",
        json!({ "id": BOOK, "kind": "notebook", "title": "General" }),
        "book",
    );
    cmd(
        &handle,
        "note.create",
        json!({ "id": NOTE, "title": "Ideas", "body": "Plans", "notebook_id": BOOK }),
        "note",
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": NOTE, "rel": "about", "to": ANA }),
        "note-ana",
    );
    let roster = roster(&handle);
    assert!(
        line(&roster, "Ana").contains("Last contact today · a note"),
        "{}",
        line(&roster, "Ana")
    );
}
