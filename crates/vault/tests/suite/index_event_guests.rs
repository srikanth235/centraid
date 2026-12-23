//! Event guest names and addresses are searchable with their owning event.

use crate::common;

use common::{index::drain, world::World};
use serde_json::json;

const CIPHER: &str = "lk1:cXdlcnR5U0VDUkVUY2lwaGVydGV4dEJPRFlib2R5Ym9keQ==";

fn hits(dir: &std::path::Path, table: &str, term: &str) -> i64 {
    rusqlite::Connection::open(common::index::index_path(dir))
        .expect("index opens")
        .query_row(
            &format!("SELECT count(*) FROM {table}_vocab WHERE term = ?1"),
            [term],
            |row| row.get(0),
        )
        .expect("search query")
}

#[test]
fn event_guest_name_and_address_are_searchable_now_and_in_the_saved_version() {
    let world = World::new("event_guest_search");
    let event = world.ok(
        "event.propose",
        json!({ "title": "Garden visit", "starts": "2026-03-02T09:00",
                "ends": "2026-03-02T09:30", "timing": "floating", "rule": "FREQ=WEEKLY" }),
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned();
    world.ok(
        "event.add_guest",
        json!({ "id": event, "address": "guest-search@example.test", "name": "Quartz Guest" }),
    );
    drain(world.vault());
    assert_eq!(hits(world.scratch.dir(), "search", "quartz"), 1);
    assert_eq!(hits(world.scratch.dir(), "search", "example"), 1);

    world.ok(
        "event.edit_occurrence",
        json!({ "id": event, "original_start": "2026-03-09T09:00", "action": "override",
                "starts": "2026-03-09T10:00", "ends": "2026-03-09T10:30", "location": "Quartz Observatory" }),
    );
    drain(world.vault());
    assert_eq!(hits(world.scratch.dir(), "search", "observatory"), 1);
    world.ok(
        "event.edit_occurrence",
        json!({ "id": event, "original_start": "2026-03-09T09:00", "action": "override",
                "starts": "2026-03-09T10:00", "ends": "2026-03-09T10:30", "location": "Cedar Studio" }),
    );
    drain(world.vault());
    assert_eq!(hits(world.scratch.dir(), "search", "observatory"), 0);
    assert_eq!(hits(world.scratch.dir(), "search", "studio"), 1);

    // A normal command edit settles the former guest row into the event's earlier text.
    world.ok(
        "event.add_guest",
        json!({ "id": event, "address": "guest-search@example.test", "name": "Cedar Guest" }),
    );
    drain(world.vault());
    assert_eq!(hits(world.scratch.dir(), "search", "quartz"), 0);
    assert_eq!(hits(world.scratch.dir(), "search", "cedar"), 1);
    assert_eq!(hits(world.scratch.dir(), "search_past", "quartz"), 1);
    assert_eq!(hits(world.scratch.dir(), "search_past", "example"), 1);

    // Even a hostile text value with the ciphertext marker is excluded from both indexes.
    world.ok(
        "event.add_guest",
        json!({ "id": event, "address": "cipher-guest@example.test", "name": CIPHER }),
    );
    drain(world.vault());
    assert_eq!(hits(world.scratch.dir(), "search", "lk1"), 0);
    assert_eq!(hits(world.scratch.dir(), "search", "cXdlcnR5"), 0);
    assert_eq!(hits(world.scratch.dir(), "search_past", "lk1"), 0);
    assert_eq!(hits(world.scratch.dir(), "search_past", "cXdlcnR5"), 0);
}

#[test]
fn an_event_is_found_by_its_own_day_and_not_by_the_utc_one() {
    let world = World::new("event_local_day_search");
    world.ok(
        "event.propose",
        json!({ "title": "Late call", "starts": "2026-11-30T20:00:00.000Z",
                "ends": "2026-11-30T21:00:00.000Z", "timing": "zoned", "zone": "Asia/Kolkata" }),
    );
    drain(world.vault());
    assert_eq!(hits(world.scratch.dir(), "search", "december"), 1);
    assert_eq!(hits(world.scratch.dir(), "search", "november"), 0);
}
