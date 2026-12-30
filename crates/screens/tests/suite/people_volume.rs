use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{calendar, people};
use centraid_domain::read::Args;
use centraid_vault::clock::{FixedClock, parse_iso_ms};
use rusqlite::Connection;
use serde_json::json;

use super::room_support::{NOW, command, open, phone, phone_at, reader, tap};

fn contacts(dir: &Path, count: i64) -> Connection {
    let db = Connection::open(dir.join("vault.db")).unwrap();
    db.pragma_update(None, "foreign_keys", "ON").unwrap();
    let tx = db.unchecked_transaction().unwrap();
    tx.execute(
        "WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < ?1)
         INSERT INTO entity(id, kind, title, created_at, updated_at)
         SELECT CAST(printf('%016d', i) AS BLOB), 'person', printf('李 %04d', i % 100), 1, 1 FROM s",
        [count],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO person(id) SELECT id FROM entity WHERE kind = 'person' AND created_at = 1",
        [],
    )
    .unwrap();
    tx.commit().unwrap();
    db
}

fn blocks(page: &wire::RoomShown) -> &[wire::RoomBlock] {
    let room = page.room.as_ref().unwrap();
    let Some(wire::room::State::Ready(shown)) = &room.state else {
        panic!("{} failed to open", room.key)
    };
    &shown.blocks
}

fn rows(page: &wire::RoomShown) -> impl Iterator<Item = &wire::RoomRow> {
    blocks(page)
        .iter()
        .flat_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) => section.blocks.as_slice(),
            _ => std::slice::from_ref(block),
        })
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Row(row)) => Some(row.as_ref()),
            _ => None,
        })
}

#[test]
fn my_card_is_separate_from_the_ten_thousand_contact_limit() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "roster-limit");
    let db = contacts(dir.path(), 10_000);
    let reader = reader(&handle);
    for decl in [&people::ROSTER.decl, &people::DERIVED_CONTACTS.decl] {
        let plan = reader.inspect(decl).unwrap();
        assert!(plan.findings.is_empty(), "{:?}", plan.findings);
        assert!(plan.plan.iter().any(|line| {
            line.detail
                .contains("entity_by_title_nocase (kind=? AND (title,created_at,id)>(?,?,?))")
        }));
    }
    let people = reader.all(&people::ROSTER, &Args::new()).unwrap();
    assert_eq!(people.len(), 10_001);
    assert_eq!(reader.answered(), 51);
    let args = Args::new()
        .int("now", NOW)
        .text("now_utc", "2026-11-26T12:00:00.000Z")
        .text("now_text", "2026-11-26T12:00")
        .day("today", "2026-11-26");
    let contacts = reader.all(&people::DERIVED_CONTACTS, &args).unwrap();
    assert_eq!(reader.answered(), 102);
    assert!(
        people
            .iter()
            .map(|p| &p.id)
            .eq(contacts.iter().map(|p| &p.id))
    );

    let page = open(&handle, "people", true);
    let mut ids = BTreeSet::new();
    for id in rows(&page).filter_map(|row| row.selector_id.strip_prefix("row/")) {
        assert!(ids.insert(id));
    }
    assert_eq!(ids.len(), 10_001);
    assert!(people.iter().all(|person| ids.contains(person.id.as_str())));
    drop(page);
    blocks(&open(&handle, "people/touch", true));

    db.execute_batch(
        "INSERT INTO entity(id, kind, title, created_at, updated_at)
         VALUES (zeroblob(16), 'person', 'One more', 1, 1);
         INSERT INTO person(id) VALUES (zeroblob(16));",
    )
    .unwrap();
    let page = open(&handle, "people", true);
    assert!(matches!(
        page.room.unwrap().state,
        Some(wire::room::State::Failed(_))
    ));
}

#[test]
fn repeated_names_offer_each_twin_once_and_refill_after_a_dismissal() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "doubles-pages");
    let db = contacts(dir.path(), 52);
    db.execute(
        "UPDATE entity SET title = iif(n % 2 = 0, 'Anne', 'anne') WHERE created_at = 1",
        [],
    )
    .unwrap();
    let reader = reader(&handle);
    let plan = reader.inspect(&people::DOUBLES.decl).unwrap();
    assert!(plan.findings.is_empty(), "{:?}", plan.findings);
    let pairs = reader.all(&people::DOUBLES, &Args::new()).unwrap();
    assert_eq!(pairs.len(), 52 * 51 / 2);
    let distinct: BTreeSet<_> = pairs.iter().map(|p| (&p.held, &p.twin)).collect();
    assert_eq!(distinct.len(), pairs.len());
    let page = open(&handle, "people/doubles", true);
    let links = |page: &wire::RoomShown| {
        rows(page)
            .filter(|row| row.selector_id.starts_with("double/"))
            .map(|row| row.selector_id.clone())
            .collect::<BTreeSet<_>>()
    };
    let shown = links(&page);
    assert_eq!(shown.len(), 50);
    let dismiss = format!("double/{}/apart", pairs[0].twin);
    let updated = tap(&handle, page.instance, &dismiss).shown.pop().unwrap();
    let next = links(&updated);
    assert_eq!(next.len(), 50);
    assert_eq!(next.difference(&shown).count(), 1);
}

#[test]
fn leap_day_is_included_at_the_thirty_day_boundary_only_when_due() {
    for (date, expected) in [("2026-01-29", 1), ("2028-01-29", 0), ("2028-01-30", 1)] {
        let dir = tempfile::tempdir().unwrap();
        let clock = FixedClock::at(parse_iso_ms(&format!("{date}T12:00:00.000Z")).unwrap());
        let handle = phone_at(dir.path(), date, Arc::new(clock));
        let id = command(&handle, "person.add", json!({"title":"Sam"}), "add");
        command(
            &handle,
            "person.add_date",
            json!({"id":id["id"], "kind":"birthday", "date":"--02-29", "reminders":[0]}),
            "birthday",
        );
        let page = open(&handle, "people/touch", true);
        let count = rows(&page)
            .filter(|row| row.selector_id.starts_with("upcoming/"))
            .count();
        assert_eq!(count, expected, "{date}");
    }
}

#[test]
fn upcoming_pages_finish_a_tied_day_before_moving_to_the_next_day_and_year() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::at(parse_iso_ms("2026-12-29T12:00:00.000Z").unwrap());
    let handle = phone_at(dir.path(), "new-year", Arc::new(clock));
    let db = contacts(dir.path(), 153);
    db.execute_batch(
        "INSERT INTO person_date(id, person_id, kind, date)
         SELECT id, id, 'birthday', CASE WHEN CAST(id AS TEXT) <= '0000000000000051' THEN '--12-30'
                                        WHEN CAST(id AS TEXT) <= '0000000000000102' THEN '--12-31'
                                        ELSE '--01-01' END
         FROM entity WHERE kind = 'person' AND created_at = 1;",
    )
    .unwrap();
    command(
        &handle,
        "person.set_birthday_alerts",
        json!({"on": true, "minute": 540, "before_days": null, "people": []}),
        "global",
    );
    let reader = reader(&handle);
    let args = Args::new().text("from_md", "12-29").text("to_md", "12-31");
    let dates = reader.all(&people::UPCOMING_DATES, &args).unwrap();
    assert_eq!(reader.answered(), 3);
    assert_eq!(dates.len(), 102);
    assert!(dates[..51].iter().all(|d| d.date == "--12-30"));
    assert!(dates[51..].iter().all(|d| d.date == "--12-31"));
    let page = open(&handle, "people/touch", true);
    let links = rows(&page)
        .filter_map(|row| row.selector_id.strip_prefix("upcoming/"))
        .collect::<Vec<_>>();
    assert_eq!(links.len(), 153);
    assert!(links.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn two_reminded_dates_on_a_page_boundary_keep_both_links_and_one_badge() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "people-dates");
    let db = contacts(dir.path(), 201);
    db.execute_batch(
        "INSERT INTO person_date(id, person_id, kind, date)
         SELECT id, id, 'birthday', '--11-26' FROM entity WHERE kind = 'person' AND created_at = 1;
         INSERT INTO person_date(id, person_id, kind, date)
         VALUES (zeroblob(16), CAST('0000000000000200' AS BLOB), 'anniversary', '2000-11-26');
         INSERT INTO reminder(id, entity_id, entity_kind, date_id, offset_min)
         SELECT id, person_id, 'person', id, 0 FROM person_date
         WHERE person_id = CAST('0000000000000200' AS BLOB);",
    )
    .unwrap();
    command(
        &handle,
        "person.set_birthday_alerts",
        json!({"on": true, "minute": 540, "before_days": null, "people": []}),
        "global",
    );
    let reader = reader(&handle);
    for decl in [
        &people::UPCOMING_DATES.decl,
        &calendar::PERSON_DATES_ON_MD.decl,
        &calendar::PERSON_DATES_FEB29.decl,
    ] {
        let plan = reader.inspect(decl).unwrap();
        assert!(plan.findings.is_empty(), "{:?}", plan.findings);
        assert!(
            plan.plan
                .iter()
                .any(|line| line.detail.contains("person_date_by_day"))
        );
    }
    let args = Args::new().text("from_md", "11-26").text("to_md", "12-26");
    let dates = reader.all(&people::UPCOMING_DATES, &args).unwrap();
    assert_eq!(reader.answered(), 5);
    assert_eq!(dates.len(), 202);
    let ids: BTreeSet<_> = dates.iter().map(|date| date.id.as_str()).collect();
    assert_eq!(ids.len(), 202);
    let page = open(&handle, "people", true);
    let mut marked = BTreeSet::new();
    for row in rows(&page).filter(|row| !row.meta_accent.is_empty()) {
        assert!(marked.insert(&row.selector_id));
    }
    assert_eq!(marked.len(), 201);
    let page = open(&handle, "people/touch", true);
    let mut upcoming = BTreeSet::new();
    for id in rows(&page).filter_map(|row| row.selector_id.strip_prefix("upcoming/")) {
        assert!(upcoming.insert(id));
    }
    assert_eq!(upcoming, ids);
    let page = open(&handle, "calendar", true);
    assert_eq!(calendar_dates(&page), ids);
}

fn calendar_dates(page: &wire::RoomShown) -> BTreeSet<&str> {
    let grid = blocks(page)
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
            _ => None,
        })
        .unwrap();
    let mut ids = BTreeSet::new();
    for item in &grid.days[0].items {
        let (_, id) = item.selector_id.split_once("/person-date/").unwrap();
        assert!(ids.insert(id));
    }
    ids
}

#[test]
fn february_28_in_a_common_year_includes_every_page_of_leap_day_dates() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FixedClock::at(parse_iso_ms("2026-02-28T12:00:00.000Z").unwrap());
    let handle = phone_at(dir.path(), "leap-birthdays", Arc::new(clock));
    let db = contacts(dir.path(), 201);
    db.execute_batch(
        "INSERT INTO person_date(id, person_id, kind, date)
         SELECT id, id, 'birthday', '--02-29' FROM entity WHERE kind = 'person' AND created_at = 1;
         INSERT INTO person_date(id, person_id, kind, date)
         VALUES (zeroblob(16), CAST('0000000000000200' AS BLOB), 'anniversary', '2000-02-29');",
    )
    .unwrap();
    let reader = reader(&handle);
    let dates = reader
        .all(
            &calendar::PERSON_DATES_FEB29,
            &Args::new().int("year", 2026),
        )
        .unwrap();
    assert_eq!(dates.len(), 202);
    assert_eq!(reader.answered(), 2);
    assert_eq!(calendar_dates(&open(&handle, "calendar", true)).len(), 202);
}
