//! THE READ REGISTRY'S OWN TESTS (app-plane §2): every declared read passes the authorizer and
//! its shape's plan gate over the founded schema, and each rule is shown to fail on a read that
//! breaks it.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::READS;
use centraid_domain::apps::{
    self, calendar, connected, entity, health, money, notes, people, shared,
};
use centraid_domain::read::door::run_on;
use centraid_domain::read::plan::{Allowlist, Finding};
use centraid_domain::read::{
    Args, Key, Param, ParamTy, Read, ReadDecl, ReadError, Shape, asc, asc_int, desc, desc_int,
    param, read,
};
use common::{World, Year3Shape};
use proptest::prelude::*;

fn root() -> std::path::PathBuf {
    centraid_ontology::scratch::repo_root()
}

fn the_registry() -> &'static [ReadDecl] {
    READS
}

#[test]
fn every_declared_read_passes_its_authorizer_and_its_plan_gate() {
    let world = World::new("reads-gate");
    let reader = world.reader();
    let series_plan = reader
        .inspect(&calendar::OCCURRENCES_BY_SERIES.decl)
        .expect("series exception read has a valid plan");
    assert!(
        series_plan
            .plan
            .iter()
            .any(|line| line.detail.contains("sqlite_autoindex_occurrence_1")),
        "series exceptions use the composite primary key: {:?}",
        series_plan.plan
    );
    assert!(
        series_plan.findings.is_empty(),
        "{:?}",
        series_plan.findings
    );
    let moved_plan = reader
        .inspect(&calendar::MOVED_OCCURRENCES.decl)
        .expect("moved exception read has a valid plan");
    assert!(
        moved_plan
            .plan
            .iter()
            .any(|line| line.detail.contains("occurrence_by_moved")),
        "moved exceptions use their start index: {:?}",
        moved_plan.plan
    );
    assert!(moved_plan.findings.is_empty(), "{:?}", moved_plan.findings);
    let allowlist = Allowlist::load(&root()).expect("the query-plan allowlist");
    assert!(
        allowlist.homes.is_empty(),
        "registered reads need no query-plan exceptions"
    );
    let mut excused = BTreeSet::new();
    let mut names = BTreeSet::new();
    for read in the_registry() {
        assert!(names.insert(read.name), "{} is declared twice", read.name);
        let inspection = reader
            .inspect(read)
            .unwrap_or_else(|error| panic!("{}: {error}", read.name));
        let declared: BTreeSet<&str> = read.tables().collect();
        let touched: BTreeSet<&str> = inspection.touched.iter().map(String::as_str).collect();
        assert_eq!(
            declared, touched,
            "{}: reads ∪ across is what it touches",
            read.name
        );
        for finding in inspection.findings {
            assert!(
                finding.allowlistable() && allowlist.excuses(read.name),
                "{}: {finding}\nplan: {:#?}",
                read.name,
                inspection.plan
            );
            excused.insert(read.name.to_owned());
        }
    }
    let listed: BTreeSet<String> = allowlist.homes.iter().cloned().collect();
    assert_eq!(
        excused, listed,
        "an allowlist row no read needs any more is removed"
    );
    assert_eq!(
        allowlist.allowed,
        allowlist.homes.len(),
        "the allowlist counts its rows"
    );
}

#[test]
fn app_read_plans_keep_the_note_people_and_calendar_indexes_bounded() {
    let world = World::new("app-read-plans");
    let reader = world.reader();

    let checks: [(&str, &ReadDecl, &[&str], &[&str]); 14] = [
        (
            "people.reconnect_count",
            &people::RECONNECT_COUNT.decl,
            &[
                "person_by_cadence (cadence_days=?)",
                "person_by_cadence (cadence_days>?)",
                "edge_reverse",
                "event_guest_by_person",
            ],
            &["SCAN ", "USE TEMP B-TREE"],
        ),
        (
            "shared.trash",
            &shared::TRASH.decl,
            &["entity_trashed", "entity_by_trashed_by (trashed_by=?)"],
            &["USE TEMP B-TREE"],
        ),
        (
            "shared.trashed",
            &shared::TRASHED.decl,
            &["entity_by_trashed_by (trashed_by=?)"],
            &["SCAN entity", "SCAN h", "USE TEMP B-TREE"],
        ),
        (
            "money.statement_known",
            &money::STATEMENT_KNOWN.decl,
            &[
                "origin_one_per_home",
                "source_key (origin_id=? AND external_id=?)",
            ],
            &["SCAN ", "USE TEMP B-TREE"],
        ),
        (
            "money.statement_homes",
            &money::STATEMENT_HOMES.decl,
            &[
                "entity_by_title",
                "origin_one_per_home",
                "source_key (origin_id=? AND external_id=?)",
            ],
            &["SCAN ", "USE TEMP B-TREE"],
        ),
        (
            "health.workouts_filtered",
            &health::WORKOUTS_FILTERED.decl,
            &["activity_by_start (kind=? AND (starts,id)<(?,?))"],
            &["SCAN ", "USE TEMP B-TREE"],
        ),
        (
            "notes.list",
            &notes::LIST.decl,
            &["entity_by_updated"],
            &["SCAN e", "USE TEMP B-TREE"],
        ),
        (
            "notes.in_notebook",
            &notes::IN_NOTEBOOK.decl,
            &["entity_by_home"],
            &["SCAN e", "USE TEMP B-TREE"],
        ),
        (
            "notes.journal",
            &notes::JOURNAL.decl,
            &["note_by_journal"],
            &["SCAN n", "USE TEMP B-TREE"],
        ),
        (
            "notes.journal_by_title",
            &notes::JOURNAL_BY_TITLE.decl,
            &["note_by_sort_title"],
            &["SCAN n", "USE TEMP B-TREE"],
        ),
        (
            "connected.named_in",
            &connected::NAMED_IN.decl,
            &["match_by_target"],
            &["SCAN m", "USE TEMP B-TREE"],
        ),
        (
            "people.contact_points",
            &people::CONTACT_POINTS.decl,
            &["contact_point_by_person"],
            &["SCAN contact_point", "USE TEMP B-TREE"],
        ),
        (
            "people.dates",
            &people::DATES.decl,
            &["person_date_by_person"],
            &["SCAN person_date", "USE TEMP B-TREE"],
        ),
        (
            "calendar.person_dates_on_md",
            &calendar::PERSON_DATES_ON_MD.decl,
            &["person_date_by_day"],
            &["SCAN d", "USE TEMP B-TREE"],
        ),
    ];

    for (name, decl, required, forbidden) in checks {
        let inspection = reader
            .inspect(decl)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let details = inspection
            .plan
            .iter()
            .map(|line| line.detail.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            inspection.findings.is_empty(),
            "{name}: {:?}\n{details}",
            inspection.findings
        );
        for index in required {
            assert!(
                details.contains(index),
                "{name}: expected indexed plan {index:?}\n{details}"
            );
        }
        for pattern in forbidden {
            assert!(
                !details.contains(pattern),
                "{name}: forbidden plan operation {pattern:?}\n{details}"
            );
        }
    }
}

#[test]
fn reconnect_counts_only_overdue_contacts_and_seeks_the_next_cadence() {
    use serde_json::json;

    let world = World::new("reconnect-count");
    for (name, days) in [("Due", 14), ("At cutoff", 14), ("Later", 30), ("Gone", 14)] {
        let person = world.made("person.add", json!({ "title": name }));
        world.ok("person.edit", json!({ "id": person, "cadence_days": days }));
        match name {
            "At cutoff" => {
                world.ok(
                    "touch.log",
                    json!({
                        "people": [person], "kind": "Met up", "starts": "2026-01-02T00:00:00Z"
                    }),
                );
            }
            "Gone" => {
                world.ok("entity.trash", json!({ "id": person }));
            }
            _ => {}
        }
    }
    let reader = world.reader();
    let count = |days, cutoff: &str| {
        let millis =
            |value| centraid_vault::time::recurrence::parse_instant_ms(value).expect("instant");
        reader
            .run(
                &people::RECONNECT_COUNT,
                &Args::new()
                    .int("now", millis("2026-01-16T12:00:00Z"))
                    .text("now_utc", "2026-01-16T12:00:00.000Z")
                    .text("now_text", "2026-01-16T12:00")
                    .day("today", "2026-01-16")
                    .int("cadence", days)
                    .int("cutoff", millis(cutoff))
                    .day("cutoff_day", cutoff)
                    .text("cutoff_utc", format!("{cutoff}T00:00:00.000Z")),
            )
            .expect("reconnect count")
            .rows
    };
    for (days, cutoff, due, next_cadence) in [
        (0, "2026-01-16", 0, Some(14)),
        (14, "2026-01-02", 1, Some(30)),
        (30, "2025-12-17", 0, None),
    ] {
        assert_eq!(
            count(days, cutoff),
            [people::ReconnectCount { due, next_cadence }]
        );
    }
}

#[test]
fn contacts_use_the_members_date_for_payments_and_the_actual_instant_for_zoned_events() {
    use serde_json::json;

    let world = World::new("reconnect-zones");
    let person = world.made("person.add", json!({"title":"Eve"}));
    world.ok("person.edit", json!({"id":person,"cadence_days":14}));
    let account = world.made(
        "account.add",
        json!({"title":"Cash","type":"checking","currency":"USD"}),
    );
    let txn = world.made(
        "txn.add",
        json!({"title":"Eve","account_id":account,"amount_minor":-200,"posted_on":"2026-11-12"}),
    );
    world.ok("edge.add", json!({"from":txn,"rel":"with","to":person}));
    let now = "2026-11-26T10:00:00.000Z";
    let reader = world.reader();
    let millis = |text| centraid_vault::time::recurrence::parse_instant_ms(text).expect("instant");
    let args = |wall: &str| {
        Args::new()
            .int("now", millis(now))
            .text("now_utc", now)
            .text("now_text", wall)
            .day("today", "2026-11-26")
    };
    let cutoff = "2026-11-12T05:00:00.000Z";
    let count = reader
        .run(
            &people::RECONNECT_COUNT,
            &args("2026-11-26T05:00")
                .int("cadence", 14)
                .int("cutoff", millis(cutoff))
                .day("cutoff_day", "2026-11-12")
                .text("cutoff_utc", cutoff),
        )
        .expect("payment on local cutoff day");
    assert_eq!(count.rows[0].due, 0);

    for (start, status) in [
        ("08:00", "confirmed"),
        ("09:00", "cancelled"),
        ("12:00", "confirmed"),
    ] {
        world.ok(
            "event.propose",
            json!({
                "title": "Coffee", "starts": format!("2026-11-26T{start}:00Z"),
                "zone": "Europe/Paris", "status": status, "guests": [{"person_id": person}]
            }),
        );
    }
    for local in ["2026-11-26T05:00", "2026-11-26T15:30"] {
        let contact = reader
            .run(
                &people::DERIVED_CONTACT,
                &args(local).text("person", &person),
            )
            .expect("latest meeting");
        assert_eq!(
            contact.rows[0].zoned_event.as_deref(),
            Some("2026-11-26T08:00:00.000Z")
        );
    }
}

#[test]
fn money_activity_filters_apply_before_the_posted_date_page() {
    let world = World::new("money-filtered-activity");
    let account = world.ok(
        "account.add",
        serde_json::json!({ "title": "Everyday", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let category = world.ok(
        "category.add",
        serde_json::json!({ "title": "Test category", "parent_id": "category:food" }),
    )["id"]
        .as_str()
        .expect("category id")
        .to_owned();
    for index in 0..60 {
        world.ok(
            "txn.add",
            serde_json::json!({
                "account_id": account,
                "posted_on": format!("2026-03-{:02}", (index % 28) + 1),
                "amount_minor": -100,
                "title": format!("Recent {index}"),
            }),
        );
    }
    let pending_categorized = world.ok(
        "txn.add",
        serde_json::json!({
            "account_id": account,
            "posted_on": "2026-01-01",
            "amount_minor": -300,
            "title": "Older pending category",
            "status": "pending",
        }),
    )["id"]
        .as_str()
        .expect("transaction id")
        .to_owned();
    world.ok(
        "txn.split",
        serde_json::json!({
            "id": pending_categorized,
            "parts": [{ "category_id": category, "amount_minor": -300 }],
        }),
    );
    let pending_uncategorized = world.ok(
        "txn.add",
        serde_json::json!({
            "account_id": account,
            "posted_on": "2025-12-31",
            "amount_minor": -200,
            "title": "Older pending uncat",
            "status": "pending",
        }),
    )["id"]
        .as_str()
        .expect("transaction id")
        .to_owned();

    let reader = world.reader();
    let categorized = reader
        .run(
            &money::TXN_ACTIVITY_FILTERED,
            &Args::new()
                .day("from_day", "2000-01-01")
                .day("to_day", "2100-12-31")
                .text("account_id", &account)
                .text("category_id", &category)
                .int("pending_only", 1)
                .int("uncategorized_only", 0)
                .int("transfers_only", 0),
        )
        .expect("pending category page");
    assert_eq!(categorized.rows.len(), 1);
    assert_eq!(categorized.rows[0].id, pending_categorized);
    assert_eq!(categorized.rows[0].amount_minor, -300);
    assert!(categorized.next.is_none());

    let uncat = reader
        .run(
            &money::TXN_ACTIVITY_FILTERED,
            &Args::new()
                .day("from_day", "2000-01-01")
                .day("to_day", "2100-12-31")
                .text("account_id", &account)
                .text("category_id", "")
                .int("pending_only", 1)
                .int("uncategorized_only", 1)
                .int("transfers_only", 0),
        )
        .expect("pending uncategorized page");
    assert_eq!(uncat.rows.len(), 1);
    assert_eq!(uncat.rows[0].id, pending_uncategorized);
    assert!(uncat.next.is_none());
}

#[test]
fn every_name_is_a_module_and_a_read_and_every_paged_list_has_a_cursor() {
    for read in the_registry() {
        let (module, name) = read.name.split_once('.').expect("<module>.<read>");
        assert!(!module.is_empty() && !name.is_empty(), "{}", read.name);
        if read.shape == Shape::PagedList {
            assert!(
                !read.cursor.is_empty(),
                "{} is a PagedList with no cursor",
                read.name
            );
            assert!((1..=200).contains(&read.bound), "{}: page size", read.name);
        } else {
            assert!(read.cursor.is_empty(), "{} is not paged", read.name);
        }
    }
}

const HOME: &[Param] = &[param("home", ParamTy::Id)];
const BY_ID: &[Param] = &[param("id", ParamTy::Id)];
const BY_ID_AND_DAY: &[Param] = &[param("id", ParamTy::Id), param("day", ParamTy::Day)];
const ID_AND_KIND: &[Param] = &[param("id", ParamTy::Id), param("kind", ParamTy::Text)];
const TITLE: &[Param] = &[param("title", ParamTy::Text)];

const NULLABLE_KEYS: &[Key] = &[centraid_domain::read::desc_id("id", "b"), desc("at", "a")];

const SCANS: ReadDecl = ReadDecl {
    name: "t.scan",
    shape: Shape::ByKey,
    sql: "SELECT id FROM entity WHERE title = :title",
    params: TITLE,
    reads: &["entity"],
    across: &[],
    bound: 1,
    cursor: &[],
};

#[test]
fn a_full_scan_fails_its_gate() {
    let world = World::new("reads-scan");
    let found = world
        .reader()
        .inspect(&SCANS)
        .expect("it prepares")
        .findings;
    assert!(
        found
            .iter()
            .any(|finding| matches!(finding, Finding::Scan(_))),
        "{found:?}"
    );
    assert!(found.iter().all(Finding::allowlistable) || found.len() > 1);
}

#[test]
fn a_temp_b_tree_outside_the_allowlist_fails_its_gate() {
    let world = World::new("reads-sort");
    let sorted = ReadDecl {
        name: "t.sorted",
        shape: Shape::BoundedChild,
        sql: "SELECT id FROM entity WHERE parent_id = :home ORDER BY title LIMIT 10",
        params: HOME,
        reads: &["entity"],
        bound: 10,
        ..SCANS
    };
    let found = world
        .reader()
        .inspect(&sorted)
        .expect("it prepares")
        .findings;
    assert!(
        found
            .iter()
            .any(|finding| matches!(finding, Finding::TempBTree(_))),
        "{found:?}"
    );
    let allowlist = Allowlist::load(&root()).expect("the query-plan allowlist");
    assert!(
        !allowlist.excuses("t.sorted"),
        "nothing excuses a read that is not declared"
    );
}

#[test]
fn a_cursorless_paged_list_fails_its_gate() {
    let world = World::new("reads-cursorless");
    let cursorless = ReadDecl {
        name: "t.cursorless",
        shape: Shape::PagedList,
        sql: "SELECT id, created_at AS at FROM entity WHERE kind = 'photo' LIMIT :n",
        params: &[],
        reads: &["entity"],
        bound: 50,
        ..SCANS
    };
    let reader = world.reader();
    let found = reader.inspect(&cursorless).expect("it prepares").findings;
    assert!(
        found
            .iter()
            .any(|finding| matches!(finding, Finding::Shape(text) if text.contains("no cursor"))),
        "{found:?}"
    );
}

#[test]
fn a_sealed_column_is_denied_to_every_module() {
    let world = World::new("reads-sealed");
    let reader = world.reader();
    for (table, column) in [
        ("locker_item_field", "value_sealed"),
        ("locker_item_field", "value_blob"),
        ("locker_item_passkey", "private_key"),
        ("pdf_signature", "sealed"),
    ] {
        let sql: &'static str = Box::leak(format!("SELECT {column} FROM {table}").into_boxed_str());
        let sealed = ReadDecl {
            name: "locker.sealed",
            shape: Shape::Aggregate,
            sql,
            params: &[],
            reads: Box::leak(
                vec![&*Box::leak(table.to_owned().into_boxed_str())].into_boxed_slice(),
            ),
            bound: 5,
            ..SCANS
        };
        assert!(
            matches!(reader.inspect(&sealed), Err(ReadError::Refused { why, .. }) if why.contains("sealed")),
            "{table}.{column} was read"
        );
    }
    // `SELECT *` reads them too.
    let star = ReadDecl {
        name: "locker.star",
        sql: "SELECT * FROM locker_item_field",
        params: &[],
        reads: &["locker_item_field"],
        shape: Shape::Aggregate,
        bound: 5,
        ..SCANS
    };
    assert!(matches!(
        reader.inspect(&star),
        Err(ReadError::Refused { .. })
    ));
}

#[test]
fn a_table_outside_reads_and_across_fails_to_prepare() {
    let world = World::new("reads-undeclared");
    let reader = world.reader();
    let joins = ReadDecl {
        name: "t.joins",
        sql: "SELECT e.id FROM entity e JOIN edge x ON x.from_id = e.id WHERE e.id = :id",
        params: BY_ID,
        ..SCANS
    };
    assert!(matches!(
        reader.inspect(&joins),
        Err(ReadError::Refused { why, .. }) if why.contains("edge")
    ));
    let over_declared = ReadDecl {
        name: "t.over",
        sql: "SELECT id FROM entity WHERE id = :id",
        params: BY_ID,
        across: &["edge"],
        ..SCANS
    };
    assert!(matches!(
        reader.inspect(&over_declared),
        Err(ReadError::Declared { .. })
    ));
}

#[test]
fn a_read_only_selects_and_calls_only_the_allowed_functions() {
    let world = World::new("reads-policy");
    let reader = world.reader();
    for (sql, why) in [
        ("SELECT random() FROM entity WHERE id = :id", "random"),
        ("SELECT date('now') FROM entity WHERE id = :id", "clock"),
        ("SELECT datetime('now') FROM entity WHERE id = :id", "clock"),
        ("SELECT time('now') FROM entity WHERE id = :id", "clock"),
        (
            "SELECT strftime('%Y', 'now') FROM entity WHERE id = :id",
            "clock",
        ),
        (
            "SELECT date('n' || 'ow') FROM entity WHERE id = :id",
            "clock",
        ),
        ("SELECT date('now ') FROM entity WHERE id = :id", "clock"),
        (
            "SELECT date(char(110, 111, 119)) FROM entity WHERE id = :id",
            "clock",
        ),
        (
            "SELECT date(substr('now', 1)) FROM entity WHERE id = :id",
            "clock",
        ),
        (
            "SELECT date('now' /* comment hides nothing */) FROM entity WHERE id = :id",
            "clock",
        ),
        (
            "SELECT date('now' /* unterminated comment) FROM entity WHERE id = :id",
            "clock",
        ),
        ("SELECT date(title) FROM entity WHERE id = :id", "clock"),
        (
            "SELECT date(title) FROM entity WHERE id = :id /* date('2026-01-01') */",
            "clock",
        ),
        ("SELECT date(:kind) FROM entity WHERE id = :id", "clock"),
        (
            "SELECT load_extension('x') FROM entity WHERE id = :id",
            "load_extension",
        ),
    ] {
        let wrong = ReadDecl {
            name: "t.policy",
            sql,
            params: BY_ID,
            ..SCANS
        };
        assert!(
            matches!(reader.inspect(&wrong), Err(ReadError::Refused { why: found, .. }) if found.contains(why)),
            "{sql}"
        );
    }
    let spoofed_match_day = ReadDecl {
        name: "money.match_proposals",
        shape: Shape::ByKey,
        sql: "WITH h AS (SELECT 'now' AS posted_on FROM entity WHERE id = :id) \
              SELECT date(h.posted_on) AS day FROM h",
        params: BY_ID,
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    };
    assert!(matches!(
        reader.inspect(&spoofed_match_day),
        Err(ReadError::Refused { why, .. }) if why.contains("clock")
    ));
    let deterministic = ReadDecl {
        name: "t.deterministic_day",
        sql: "SELECT date('2026-01-01') AS day FROM entity WHERE id = :id",
        params: BY_ID,
        ..SCANS
    };
    assert!(reader.inspect(&deterministic).is_ok());
    let deterministic_math = ReadDecl {
        name: "t.deterministic_day_math",
        sql: "SELECT date('2026-01-01', '+1 day') AS day FROM entity WHERE id = :id",
        params: BY_ID,
        ..SCANS
    };
    assert!(reader.inspect(&deterministic_math).is_ok());
    let typed_day = ReadDecl {
        name: "t.validated_day_parameter",
        sql: "SELECT date(:day, '+1 day') AS day FROM entity WHERE id = :id",
        params: BY_ID_AND_DAY,
        ..SCANS
    };
    assert!(reader.inspect(&typed_day).is_ok());
    let writes = ReadDecl {
        name: "t.writes",
        sql: "DELETE FROM entity WHERE id = :id",
        params: BY_ID,
        ..SCANS
    };
    assert!(reader.inspect(&writes).is_err());
    assert!(
        reader
            .connection()
            .execute("DELETE FROM entity", [])
            .is_err()
    );
}

#[test]
fn a_parameter_the_statement_does_not_take_is_a_declaration_error() {
    let world = World::new("reads-params");
    let extra = ReadDecl {
        name: "t.extra",
        sql: "SELECT id FROM entity WHERE id = :id",
        params: ID_AND_KIND,
        ..SCANS
    };
    assert!(matches!(
        world.reader().inspect(&extra),
        Err(ReadError::Declared { .. })
    ));
}

#[test]
fn a_page_walk_serves_each_row_once_newest_first_and_the_extra_row_only_decides_next() {
    let world = World::new("reads-walk");
    let book = world.notebook("Everything");
    let made: Vec<String> = (0..120)
        .map(|at| world.note(&format!("Note {at:03}"), &book))
        .collect();
    let reader = world.reader();
    let args = Args::new().text("home", &book).text("kind", "note");
    let mut seen = Vec::new();
    let mut after = None;
    let mut pages = 0;
    loop {
        let mut asked = args.clone();
        if let Some(cursor) = &after {
            asked = asked.after(cursor);
        }
        let page = reader.run(&entity::IN_HOME, &asked).expect("a page");
        pages += 1;
        assert!(page.rows.len() <= entity::IN_HOME.decl.bound);
        seen.extend(page.rows.iter().map(|row| row.id.clone()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(pages, 3, "120 rows at 50 a page");
    let mut newest_first = made.clone();
    newest_first.reverse();
    assert_eq!(seen, newest_first);
}

#[test]
fn moved_calendar_exceptions_page_same_series_same_start_without_skipping() {
    let world = World::new("calendar-moved-exception-pages");
    let series = world.ok(
        "event.propose",
        serde_json::json!({
            "title": "Daily series",
            "starts": "2026-03-01T09:00",
            "ends": "2026-03-01T09:30",
            "timing": "floating",
            "rule": "FREQ=DAILY;COUNT=51"
        }),
    )["id"]
        .as_str()
        .expect("series id")
        .to_owned();
    for offset in 0..51 {
        let day = if offset < 31 {
            format!("2026-03-{:02}", offset + 1)
        } else {
            format!("2026-04-{:02}", offset - 30)
        };
        world.ok(
            "event.edit_occurrence",
            serde_json::json!({
                "id": &series,
                "original_start": format!("{day}T09:00"),
                "action": "override",
                "starts": "2026-04-20T10:00",
                "ends": "2026-04-20T10:30"
            }),
        );
    }

    let reader = world.reader();
    let mut overrides = Vec::new();
    let mut after = None;
    loop {
        let mut args = Args::new()
            .text("series_id", &series)
            .text("low", "2026-03-01T00:00")
            .text("high", "2026-05-01T00:00");
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&calendar::OCCURRENCES_BY_SERIES, &args)
            .expect("series exception page");
        overrides.extend(page.rows);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(overrides.len(), 51);

    let mut moved = Vec::new();
    let mut after = None;
    loop {
        let mut args = Args::new()
            .text("low", "2026-04-20T00:00")
            .text("high", "2026-04-21T00:00");
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&calendar::MOVED_OCCURRENCES, &args)
            .expect("moved exception page");
        moved.extend(page.rows);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(moved.len(), 51);
    assert!(moved.iter().all(|row| row.series_id == series));
    assert!(
        moved
            .iter()
            .all(|row| row.starts.as_deref() == Some("2026-04-20T10:00"))
    );
    assert_eq!(
        moved
            .iter()
            .map(|row| row.original_start.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        51,
        "same-start moved rows retain unique original keys across pages"
    );
}

#[test]
fn calendar_guest_projection_prefers_person_name_then_guest_name_then_address() {
    let world = World::new("calendar-guest-display-name");
    let person = world.ok("person.add", serde_json::json!({ "title": "Rhea Rao" }))["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    let event = world.ok(
        "event.propose",
        serde_json::json!({
            "title": "Review",
            "starts": "2026-03-01T09:00",
            "timing": "floating"
        }),
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned();
    world.ok(
        "event.add_guest",
        serde_json::json!({
            "id": event,
            "person_id": person,
            "name": "Outdated import name",
            "address": "rhea@example.test"
        }),
    );
    let guest = world
        .reader()
        .run(&calendar::GUESTS, &Args::new().text("event_id", &event))
        .expect("guest read")
        .rows
        .into_iter()
        .next()
        .expect("guest row");
    assert_eq!(guest.name.as_deref(), Some("Rhea Rao"));
}

#[test]
fn file_source_ids_are_unique_keyset_pages_over_the_origin_device() {
    let world = World::new("file-source-id-pages");
    let mut connection = rusqlite::Connection::open(world.vault.path()).expect("fixture writer");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    let tx = connection.transaction().expect("fixture transaction");
    let at_ms = centraid_vault::clock::parse_iso_ms("2026-03-01T09:00:00.000Z").expect("iso");
    let origin_b = centraid_vault::id::parse_id_bytes("origin:files:pages").expect("origin id");
    tx.execute(
        "INSERT INTO origin (id, system, ref, label, device_id, created_at)
         VALUES (?1, 'files', '/Docs', 'Docs', 'phone-a', ?2)",
        rusqlite::params![origin_b.as_slice(), at_ms],
    )
    .expect("Files origin");
    for index in 0..111 {
        let source_b =
            centraid_vault::id::parse_id_bytes(&format!("source:{index:03}")).expect("source id");
        tx.execute(
            "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at)
             VALUES (NULL, ?1, ?2, 'files', ?3, 'phone-a', NULL, NULL, NULL, ?4)",
            rusqlite::params![
                source_b.as_slice(),
                origin_b.as_slice(),
                format!("/Docs/{index:03}.pdf"),
                at_ms
            ],
        )
        .expect("source row");
    }
    tx.commit().expect("fixture data");
    drop(connection);

    let reader = world.reader();
    let inspection = reader
        .inspect(&entity::FILE_SOURCE_IDS.decl)
        .expect("registered source-id page plan");
    assert!(
        inspection
            .plan
            .iter()
            .any(|line| line.detail.contains("source_key")),
        "stable source key index: {:?}",
        inspection.plan
    );
    assert!(inspection.findings.is_empty(), "{:?}", inspection.findings);
    let mut ids = Vec::new();
    let mut after = None;
    loop {
        let mut args = Args::new().text("ref", "/Docs");
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&entity::FILE_SOURCE_IDS, &args)
            .expect("source id page");
        assert!(page.rows.len() <= entity::FILE_SOURCE_IDS.decl.bound);
        ids.extend(page.rows.into_iter().map(|row| row.external_id));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 111);
    assert_eq!(ids[0], "/Docs/000.pdf");
    assert_eq!(ids[110], "/Docs/110.pdf");
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 111);
}

#[test]
fn people_child_reads_page_the_complete_contact_and_date_state() {
    let world = World::new("people-child-pages");
    let person = world.ok("person.add", serde_json::json!({ "title": "Paged Person" }))["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    let mut connection = rusqlite::Connection::open(world.vault.path()).expect("fixture writer");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    let tx = connection.transaction().expect("fixture transaction");
    let id_bytes = |s: &str| centraid_vault::id::parse_id_bytes(s).expect("id bytes");
    let point_id = |index: usize| format!("01900000-0000-7000-8001-{index:012x}");
    let date_id = |index: usize| format!("01900000-0000-7000-8002-{index:012x}");
    let rem_id = |index: usize| format!("01900000-0000-7000-8003-{index:012x}");
    let person_b = id_bytes(&person);
    for index in 0..111 {
        let n = format!("{index:03}");
        let point_b = id_bytes(&point_id(index));
        let date_b = id_bytes(&date_id(index));
        let rem_b = id_bytes(&rem_id(index));
        tx.execute(
            "INSERT INTO contact_point (id, person_id, kind, value, normalized, position)
             VALUES (?1, ?2, 'email', ?3, ?3, ?4)",
            rusqlite::params![
                point_b.as_slice(),
                person_b.as_slice(),
                format!("person{n}@example.test"),
                index as f64
            ],
        )
        .expect("contact point");
        tx.execute(
            "INSERT INTO person_date (id, person_id, kind, date, position)
             VALUES (?1, ?2, 'other', ?3, ?4)",
            rusqlite::params![
                date_b.as_slice(),
                person_b.as_slice(),
                format!("2000-01-{:02}", index % 28 + 1),
                index as f64 / 7.0
            ],
        )
        .expect("person date");
        tx.execute(
            "INSERT INTO reminder (id, entity_id, entity_kind, date_id, offset_min)
             VALUES (?1, ?2, 'person', ?3, ?4)",
            rusqlite::params![
                rem_b.as_slice(),
                person_b.as_slice(),
                date_b.as_slice(),
                index as i64
            ],
        )
        .expect("date reminder");
    }
    tx.commit().expect("fixture data");
    drop(connection);

    let reader = world.reader();
    for read in [
        &people::CONTACT_POINTS.decl,
        &people::DATES.decl,
        &people::DATE_REMINDERS.decl,
    ] {
        let inspection = reader.inspect(read).expect("people child read plan");
        assert!(
            inspection.findings.is_empty(),
            "{}: {:?}; plan: {:?}",
            read.name,
            inspection.findings,
            inspection.plan
        );
    }
    assert!(
        people::DATE_REMINDERS
            .decl
            .cursor
            .iter()
            .any(|key| key.term == ParamTy::Int)
    );
    let point = Args::new().text("point", point_id(110));
    assert_eq!(
        reader
            .run(
                &people::CONTACT_VALUE,
                &point.clone().text("person", &person)
            )
            .expect("copy a contact on the last page")
            .rows,
        ["person110@example.test"]
    );
    assert!(
        reader
            .run(&people::CONTACT_VALUE, &point.text("person", point_id(1)))
            .expect("a different owner")
            .rows
            .is_empty()
    );
    let point_ids = walk_ids(
        &reader,
        &people::CONTACT_POINTS,
        Args::new().text("person", &person),
        111,
        |row| row.id.clone(),
    );
    let date_ids = walk_ids(
        &reader,
        &people::DATES,
        Args::new().text("person", &person),
        111,
        |row| row.id.clone(),
    );
    let reminder_ids = walk_ids(
        &reader,
        &people::DATE_REMINDERS,
        Args::new().text("person", &person),
        111,
        |row| row.reminder_id.clone(),
    );
    assert_eq!(
        point_ids.first().map(String::as_str),
        Some(point_id(0).as_str())
    );
    assert_eq!(
        date_ids.first().map(String::as_str),
        Some(date_id(0).as_str())
    );
    assert_eq!(
        reminder_ids.first().map(String::as_str),
        Some(rem_id(0).as_str())
    );
}

#[test]
fn account_import_refs_page_without_exposing_the_fallback_as_a_bank_number() {
    use centraid_domain::apps::money;

    let world = World::new("account-import-refs");
    let mut ids = Vec::new();
    for index in 0..111 {
        let mut input = serde_json::json!({
            "title": format!("Import account {index:03}"),
            "type": "checking",
            "currency": "USD"
        });
        if index % 2 == 0 {
            input["external_ref"] = serde_json::json!(format!("000000000000{index:03}"));
        }
        let result = world.ok("account.add", input);
        ids.push(result["id"].as_str().expect("account id").to_owned());
    }

    let reader = world.reader();
    let inspection = reader
        .inspect(&money::ACCOUNT_IMPORT_REFS.decl)
        .expect("account import refs plan");
    assert!(inspection.findings.is_empty(), "{:?}", inspection.findings);
    let rows = walk_ids(
        &reader,
        &money::ACCOUNT_IMPORT_REFS,
        Args::new(),
        111,
        |row| row.account_id.clone(),
    );
    assert_eq!(rows.len(), 111);
    let page = reader
        .run(&money::ACCOUNT_IMPORT_REFS, &Args::new())
        .expect("first account import-ref page");
    assert_eq!(page.rows.len(), money::ACCOUNT_IMPORT_REFS.decl.bound);
    let by_id: BTreeMap<_, _> = page
        .rows
        .iter()
        .map(|row| (row.account_id.as_str(), row.external_ref.as_deref()))
        .collect();
    assert!(by_id.values().any(|reference| reference.is_some()));
    assert!(ids.iter().any(|id| by_id.get(id.as_str()) == Some(&None)));
}

fn walk_ids<R: 'static>(
    reader: &centraid_domain::read::Reader,
    read: &centraid_domain::read::Read<R>,
    args: Args,
    expected: usize,
    id_of: impl Fn(&R) -> String,
) -> Vec<String> {
    let mut seen = Vec::with_capacity(expected);
    let mut after: Option<String> = None;
    loop {
        let asked = after
            .as_ref()
            .map_or_else(|| args.clone(), |cursor| args.clone().after(cursor));
        let page = reader
            .run(read, &asked)
            .unwrap_or_else(|error| panic!("{}: {error}", read.decl.name));
        assert!(
            page.rows.len() <= read.decl.bound,
            "{} returned an oversized window",
            read.decl.name
        );
        seen.extend(page.rows.iter().map(&id_of));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen.len(),
        expected,
        "{} covers every fixture row",
        read.decl.name
    );
    assert_eq!(
        seen.iter().collect::<BTreeSet<_>>().len(),
        expected,
        "{} repeats no row",
        read.decl.name
    );
    seen
}

#[test]
fn named_year3_shape_walks_bounded_hot_reads_for_every_domain_app() {
    use centraid_domain::apps::{
        calendar, chat, docs, entity as entities, health, locker, money, notes, people, photos,
        reminders,
    };

    let shape = Year3Shape::YEAR_3;
    assert_eq!(
        shape.rows(),
        27_600,
        "the named corpus models three years of app rows"
    );
    let world = World::new("read-registry-year3");
    let ids = world.seed_year3();
    let reader = world.reader();

    let people_seen = walk_ids(&reader, &people::PICKS, Args::new(), shape.people, |row| {
        row.id.clone()
    });
    assert!(people_seen.contains(&ids.first_person));
    let contact_rows = walk_ids(
        &reader,
        &people::CONTACT_POINTS,
        Args::new().text("person", &ids.first_person),
        shape.contact_points,
        |row| row.id.clone(),
    );
    assert_eq!(contact_rows.len(), shape.contact_points);
    assert_eq!(
        walk_ids(
            &reader,
            &entities::STARRED,
            Args::new().text("kind", "person"),
            1,
            |row| row.id.clone()
        )
        .len(),
        1
    );

    assert_eq!(
        walk_ids(
            &reader,
            &photos::LIBRARY_GRID,
            Args::new(),
            shape.photos,
            |row| row.id.clone()
        )
        .len(),
        shape.photos
    );
    assert_eq!(
        walk_ids(&reader, &chat::THREADS, Args::new(), shape.threads, |row| {
            row.id.clone()
        })
        .len(),
        shape.threads
    );
    let messages = reader
        .run(
            &chat::MESSAGES,
            &Args::new()
                .text("thread_id", &ids.first_thread)
                .int("before", i64::MAX),
        )
        .expect("bounded chat turns");
    assert_eq!(messages.rows.len(), shape.messages / shape.threads);
    assert!(messages.rows.len() <= chat::MESSAGES.decl.bound);

    let note_ids = walk_ids(&reader, &notes::LIST, Args::new(), shape.notes, |row| {
        row.id.clone()
    });
    assert!(
        !note_ids[..notes::LIST.decl.bound].contains(&ids.special_note),
        "special row sits past the ordinary first window"
    );
    assert_eq!(
        walk_ids(&reader, &notes::STARRED, Args::new(), 1, |row| row
            .id
            .clone()),
        vec![ids.special_note.clone()]
    );
    let documents = walk_ids(
        &reader,
        &docs::TOP_LEVEL,
        Args::new(),
        shape.documents,
        |row| row.id.clone(),
    );
    assert_eq!(documents.len(), shape.documents);
    for decl in [&docs::PDF_FORM.decl, &docs::PDF_SIGNATURE.decl] {
        let inspection = reader.inspect(decl).unwrap();
        assert!(inspection.findings.is_empty(), "{:?}", inspection.plan);
        assert!(
            inspection
                .plan
                .iter()
                .all(|step| !step.detail.contains("SCAN "))
        );
        assert_eq!(decl.bound, 1);
    }
    let form = reader
        .run(
            &docs::PDF_FORM,
            &Args::new().text("id", documents.last().unwrap()),
        )
        .unwrap();
    assert_eq!(form.rows.len(), 1);
    let absent = reader
        .run(&docs::PDF_FORM, &Args::new().text("id", &ids.special_note))
        .unwrap();
    assert!(absent.rows.is_empty());
    let signature = reader.run(&docs::PDF_SIGNATURE, &Args::new()).unwrap();
    assert!(signature.rows.is_empty());
    assert_eq!(
        walk_ids(
            &reader,
            &calendar::RANGE_SHORT,
            Args::new()
                .text("low", "2025-01-01")
                .text("high", "2027-01-01"),
            shape.events,
            |row| row.id.clone()
        )
        .len(),
        shape.events
    );
    assert_eq!(
        walk_ids(
            &reader,
            &reminders::INBOX,
            Args::new(),
            shape.tasks,
            |row| row.id.clone()
        )
        .len(),
        shape.tasks
    );

    assert_eq!(
        walk_ids(
            &reader,
            &money::TXN_ACTIVITY,
            Args::new(),
            shape.transactions,
            |row| row.id.clone()
        )
        .len(),
        shape.transactions
    );
    assert_eq!(
        walk_ids(
            &reader,
            &health::WORKOUTS,
            Args::new(),
            shape.workouts,
            |row| row.id.clone()
        )
        .len(),
        shape.workouts
    );
    assert_eq!(
        walk_ids(
            &reader,
            &health::READINGS_BY_METRIC,
            Args::new()
                .text("person", &ids.reading_person)
                .text("metric", &ids.reading_metric),
            shape.readings,
            |row| row.id.clone()
        )
        .len(),
        shape.readings
    );
    assert_eq!(
        walk_ids(
            &reader,
            &locker::ITEMS,
            Args::new().text("item_type", "").int("codes_only", 0),
            shape.locker_items,
            |row| row.id.clone()
        )
        .len(),
        shape.locker_items
    );

    let inbox_count = reader
        .run(
            &reminders::SMART_COUNTS,
            &reminders::day_args(
                &centraid_vault::time::FireZone::named("UTC").expect("zone"),
                "2026-01-01",
            )
            .expect("day"),
        )
        .expect("exact inbox count");
    assert_eq!(inbox_count.rows[0].inbox, shape.tasks as i64);
    assert!(matches!(
        reader.run(
            &health::METRIC_TREND,
            &Args::new()
                .text("metric", &ids.measurement_metric)
                .text("person", &ids.reading_person)
                .day("from_day", "2025-01-01")
                .day("to_day", "2025-12-31"),
        ),
        Err(ReadError::Bound { bound: 90, .. })
    ));
}

#[test]
fn money_match_hands_and_candidates_are_paged_without_dropping_dense_matches() {
    let world = World::new("money-match-pages");
    let account = world.made(
        "account.add",
        serde_json::json!({ "title": "Everyday", "type": "checking", "currency": "USD" }),
    );
    let hand = world.made(
        "txn.add",
        serde_json::json!({
            "account_id": account,
            "posted_on": "2026-03-02",
            "amount_minor": -4250,
            "title": "Whole Foods"
        }),
    );
    let records: Vec<serde_json::Value> = (0..55)
        .map(|number| {
            serde_json::json!({
                "external_id": format!("statement:{number:03}"),
                "fields": {
                    "title": format!("WHOLE FOODS {number:03}"),
                    "posted_on": "2026-03-03",
                    "amount_minor": -4250,
                    "line": { "memo": "market", "imported_from": "csv" }
                }
            })
        })
        .collect();
    world.ok(
        "follow.statement",
        serde_json::json!({
            "origin": { "ref": account, "label": "Everyday", "fills": account },
            "records": records
        }),
    );
    let reader = world.reader();
    let hands = reader
        .run(
            &apps::money::MATCH_PROPOSALS,
            &Args::new().text("account", &account).int("days", 5),
        )
        .expect("matching hand rows");
    assert_eq!(hands.rows.len(), 1);
    assert!(hands.next.is_none());
    assert_eq!(hands.rows[0].hand_id, hand);
    assert_eq!(hands.rows[0].hand_title, "Whole Foods");
    assert_eq!(hands.rows[0].currency, "USD");
    let counted = reader
        .run(
            &apps::money::MATCH_PROPOSAL_COUNT,
            &Args::new().text("account", &account).int("days", 5),
        )
        .expect("the proposals counted");
    assert_eq!(counted.rows[0].0, 1);

    let mut candidates = Vec::new();
    let mut after = None;
    let mut pages = 0;
    loop {
        let mut args = Args::new().text("hand", &hand).int("days", 5);
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&apps::money::MATCH_CANDIDATES, &args)
            .expect("candidate page");
        assert!(page.rows.len() <= apps::money::MATCH_CANDIDATES.decl.bound);
        candidates.extend(
            page.rows
                .into_iter()
                .map(|candidate| candidate.statement_id),
        );
        pages += 1;
        match page.next {
            Some(cursor) => after = Some(cursor),
            None => break,
        }
    }
    assert_eq!(pages, 2, "the 55 pairs cross the 50 row page boundary");
    assert_eq!(candidates.len(), 55);
    let distinct: BTreeSet<&str> = candidates.iter().map(String::as_str).collect();
    assert_eq!(distinct.len(), 55, "no candidate repeats across pages");

    let dismissed = candidates[0].clone();
    world.ok(
        "txn.dismiss_match",
        serde_json::json!({ "hand_id": hand, "statement_id": dismissed }),
    );
    let candidates = reader
        .run(
            &apps::money::MATCH_CANDIDATES,
            &Args::new().text("hand", &hand).int("days", 5),
        )
        .expect("dismissed candidate page");
    assert_eq!(candidates.rows.len(), 50);
    assert!(candidates.next.is_some());
    assert!(
        !candidates
            .rows
            .iter()
            .any(|row| row.statement_id == dismissed)
    );
}

#[test]
fn a_reload_rereads_what_was_loaded_in_one_statement_and_caps_it() {
    let world = World::new("reads-reload");
    let book = world.notebook("Everything");
    for at in 0..60 {
        world.note(&format!("Note {at:03}"), &book);
    }
    let reader = world.reader();
    let args = Args::new().text("home", &book).text("kind", "note");
    let loaded = reader
        .reload(&entity::IN_HOME, &args, 60)
        .expect("a reload");
    assert_eq!(loaded.rows.len(), 60);
    assert!(loaded.next.is_none());
    let capped = reader
        .reload(&entity::IN_HOME, &args, 10_000)
        .expect("a reload");
    assert_eq!(capped.rows.len(), 60, "fewer rows than the cap exist");
    let short = reader
        .reload(&entity::IN_HOME, &args, 55)
        .expect("a reload");
    assert_eq!(short.rows.len(), 55);
    assert!(short.next.is_some(), "what was dropped is still there");
}

#[test]
fn a_cursor_of_another_read_or_another_arity_is_refused_as_a_stale_list() {
    let world = World::new("reads-foreign");
    let book = world.notebook("Everything");
    for at in 0..60 {
        world.note(&format!("Note {at:03}"), &book);
    }
    let reader = world.reader();
    let first = reader
        .run(
            &entity::IN_HOME,
            &Args::new().text("home", &book).text("kind", "note"),
        )
        .expect("a page");
    let cursor = first.next.expect("more rows");
    // Another read's cursor.
    let foreign = reader.run(
        &entity::STARRED,
        &Args::new().text("kind", "note").after(cursor.clone()),
    );
    assert!(matches!(foreign, Err(ReadError::StaleCursor)));
    assert_eq!(
        foreign.err().map(|error| error.to_string()).as_deref(),
        Some("This list changed. Reload.")
    );
    // Not a cursor at all.
    assert!(matches!(
        reader.run(
            &entity::STARRED,
            &Args::new().text("kind", "note").after("c1.nonsense")
        ),
        Err(ReadError::StaleCursor)
    ));
}

#[test]
fn a_parameter_that_is_missing_extra_or_mistyped_is_refused() {
    let world = World::new("reads-args");
    let reader = world.reader();
    assert!(matches!(
        reader.run(&entity::HELD_COUNTS, &Args::new()),
        Err(ReadError::Param {
            why: "is missing",
            ..
        })
    ));
    assert!(matches!(
        reader.run(&entity::HELD_COUNTS, &Args::new().text("home", "a b")),
        Err(ReadError::Param { .. })
    ));
    assert!(matches!(
        reader.run(
            &entity::HELD_COUNTS,
            &Args::new().text("home", "x").int("n", 3)
        ),
        Err(ReadError::Param {
            why: "is not declared",
            ..
        })
    ));
}

#[test]
fn a_holder_counts_what_it_holds_and_its_trash_lists_only_what_was_trashed_alone() {
    let world = World::new("reads-held");
    let book = world.notebook("Recipes");
    let kept = world.note("Dal", &book);
    let gone = world.note("Soup", &book);
    world.ok("entity.trash", serde_json::json!({ "id": gone }));
    let reader = world.reader();
    let held = reader
        .run(&entity::HELD_COUNTS, &Args::new().text("home", &book))
        .expect("counts");
    assert_eq!(
        held.rows
            .iter()
            .map(|held| (held.kind.as_str(), held.count))
            .collect::<Vec<_>>(),
        vec![("note", 1)]
    );
    world.ok("entity.trash", serde_json::json!({ "id": book }));
    let trash = reader
        .run(&apps::notes::TRASH, &Args::new())
        .expect("a trash");
    let listed: Vec<&str> = trash.rows.iter().map(|row| row.id.as_str()).collect();
    assert!(
        listed.contains(&book.as_str()),
        "the notebook was trashed on its own"
    );
    assert!(
        listed.contains(&gone.as_str()),
        "so was the note trashed earlier"
    );
    assert!(
        !listed.contains(&kept.as_str()),
        "a note that went with its notebook is listed with it, never alone"
    );
}

#[test]
fn a_keyset_key_may_not_be_null() {
    let world = World::new("reads-null");
    let reader = world.reader();
    let nullable = centraid_domain::read::read(
        ReadDecl {
            name: "t.nullable",
            shape: Shape::PagedList,
            sql: "SELECT id, deleted_at AS at FROM entity \
                  WHERE kind = 'notebook' AND id < :b AND :a IS NOT NULL \
                  ORDER BY id DESC LIMIT :n",
            params: &[],
            reads: &["entity"],
            across: &[],
            bound: 2,
            cursor: NULLABLE_KEYS,
        },
        |row| centraid_vault::id::get_id_by_name(row, "id"),
    );
    world.notebook("One");
    world.notebook("Two");
    world.notebook("Three");
    assert!(reader.run(&nullable, &Args::new()).is_err());
}

fn rust_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn product_part(source: &str) -> &str {
    source.split("\n#[cfg(test)]").next().unwrap_or(source)
}

#[test]
fn every_index_has_a_reader() {
    let world = World::new("reads-indexes");
    let reader = world.reader();
    let mut plans = Vec::new();
    for read in the_registry() {
        let inspection = reader
            .inspect(read)
            .unwrap_or_else(|error| panic!("{}: {error}", read.name));
        plans.extend(inspection.plan.into_iter().map(|line| line.detail));
    }
    let repo = root();
    let mut files = Vec::new();
    for dir in [
        "crates/vault/src",
        "crates/domain/src",
        "crates/search/src",
        "crates/ontology/src",
    ] {
        rust_sources(&repo.join(dir), &mut files);
    }
    files.sort();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("source reads");
        for statement in centraid_vault::plans::statements_in_source(product_part(&text)) {
            if statement.is_dynamic() {
                continue;
            }
            if let Ok(plan) = world.vault.explain_query_plan(&statement.sql, &[]) {
                plans.extend(plan);
            }
        }
    }
    let file = rusqlite::Connection::open_with_flags(
        world.vault.path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("a file");
    for shape in common::chat_shapes::explained(&file) {
        plans.extend(shape.plan.into_iter().map(|line| line.detail));
    }
    let unread = world.vault.unread_indexes(&plans).expect("unread indexes");
    // Exact ratchet: unique constraint plus remaining unread indexes.
    let awaiting: Vec<String> = [
        "locker_item_field.locker_item_field_by_url",
        "message.message_by_notice",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        unread, awaiting,
        "unread indexes changed; add a reader or shrink awaiting"
    );
}

#[test]
fn glance_reads_run_through_the_registered_reads() {
    let world = World::new("reads-glance");
    let book = world.notebook("Notes");
    let held = world
        .vault
        .read(|conn| Ok(centraid_domain::glance::entity_held(conn, &book)?))
        .expect("entity_held");
    assert!(held);
    let missing = world
        .vault
        .read(|conn| Ok(centraid_domain::glance::entity_held(conn, "no-such-id")?))
        .expect("entity_held missing");
    assert!(!missing);

    let event_id = world.made(
        "event.propose",
        serde_json::json!({
            "title": "Standup",
            "starts": "2026-06-15T09:00",
            "ends": "2026-06-15T09:30",
            "timing": "floating",
        }),
    );
    let long_id = world.made(
        "event.propose",
        serde_json::json!({
            "title": "Summer trip",
            "starts": "2026-06-01",
            "ends": "2026-06-20",
            "timing": "all-day",
        }),
    );
    let due_id = world.made(
        "task.add",
        serde_json::json!({
            "title": "Send invoice",
            "due": "2026-06-15",
        }),
    );
    let sched_id = world.made(
        "task.add",
        serde_json::json!({
            "title": "Water plants",
            "scheduled_on": "2026-06-15",
        }),
    );
    let zone = centraid_vault::time::FireZone::named("UTC").unwrap();
    let today = world
        .vault
        .read(|conn| {
            Ok(centraid_domain::glance::today(
                conn,
                &centraid_domain::glance::Day {
                    day: "2026-06-15",
                    from: "2026-06-15T00:00:00.000Z",
                    to: "2026-06-16T00:00:00.000Z",
                    floating_from: "2026-06-15T00:00",
                    floating_to: "2026-06-15T23:59",
                    hidden_calendars: &std::collections::BTreeSet::new(),
                    zone: &zone,
                },
            )?)
        })
        .expect("today");
    let event_ids: Vec<&str> = today.events.iter().map(|i| i.id.as_str()).collect();
    let task_ids: Vec<&str> = today.tasks.iter().map(|i| i.id.as_str()).collect();
    assert!(event_ids.contains(&event_id.as_str()), "{event_ids:?}");
    assert!(event_ids.contains(&long_id.as_str()), "{event_ids:?}");
    assert!(task_ids.contains(&due_id.as_str()), "{task_ids:?}");
    assert!(task_ids.contains(&sched_id.as_str()), "{task_ids:?}");
}

#[test]
fn the_device_glance_includes_only_overnight_events_still_underway_at_local_midnight() {
    let world = World::new("glance-overnight");
    for (title, starts, ends) in [
        ("Late shift", "2026-06-14T23:30", "2026-06-15T00:30"),
        ("Done at midnight", "2026-06-14T23:30", "2026-06-15T00:00"),
        ("Flight", "2026-06-14T18:00:00Z", "2026-06-14T18:45:00Z"),
        ("Landed", "2026-06-14T18:00:00Z", "2026-06-14T18:30:00Z"),
        ("Week away", "2026-06-07T22:00:00Z", "2026-06-14T19:00:00Z"),
        ("Long stay", "2026-05-31T18:00:00Z", "2026-06-14T20:00:00Z"),
        ("Long visit", "2026-06-01T12:00", "2026-06-15T00:00"),
        ("Day trip", "2026-06-14", "2026-06-15"),
    ] {
        let mut input = serde_json::json!({"title":title,"starts":starts,"ends":ends});
        if starts.ends_with('Z') {
            input["zone"] = serde_json::json!("Asia/Kolkata");
        }
        world.made("event.propose", input);
    }
    let zone = centraid_vault::time::FireZone::named("Asia/Kolkata").unwrap();
    let read = |hidden_calendars: &BTreeSet<String>| {
        world
            .vault
            .read(|conn| {
                Ok(centraid_domain::glance::today(
                    conn,
                    &centraid_domain::glance::Day {
                        day: "2026-06-15",
                        from: "2026-06-14T18:30:00.000Z",
                        to: "2026-06-15T18:30:00.000Z",
                        floating_from: "2026-06-15T00:00",
                        floating_to: "2026-06-15T23:59",
                        zone: &zone,
                        hidden_calendars,
                    },
                )?)
            })
            .expect("today")
    };
    let today = read(&BTreeSet::new());
    let mut titles: Vec<_> = today.events.iter().map(|e| e.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        ["Day trip", "Flight", "Late shift", "Long stay", "Week away"]
    );
    let hidden = BTreeSet::from([centraid_vault::model::DEFAULT_CALENDAR_ID.to_owned()]);
    assert!(read(&hidden).events.is_empty());
}

#[test]
fn first_ascending_text_page_includes_low_lexical_titles() {
    let world = World::new("cursor-text-floor");
    let mut expected = BTreeSet::new();
    for title in ["! Ada", "(Ada", "-1 Ada", "Apple"] {
        expected.insert(world.made("person.add", serde_json::json!({"title": title})));
    }
    let answer = world
        .reader()
        .run(&people::PICKS, &Args::new())
        .expect("the first text page");
    let found: BTreeSet<_> = answer.rows.into_iter().map(|row| row.id).collect();
    assert!(
        expected.is_subset(&found),
        "missing low lexical titles: {:?}",
        expected.difference(&found).collect::<Vec<_>>()
    );
}

#[test]
fn bounded_child_overfetch_reports_overflow_instead_of_truncating() {
    let connection = rusqlite::Connection::open_in_memory().expect("in-memory SQLite");
    connection
        .execute_batch("CREATE TABLE item(value INTEGER); INSERT INTO item VALUES (1),(2),(3);")
        .expect("fixture rows");
    let read = read(
        ReadDecl {
            name: "t.bounded",
            shape: Shape::BoundedChild,
            sql: "SELECT value FROM item ORDER BY value LIMIT 3",
            params: &[],
            reads: &["item"],
            across: &[],
            bound: 2,
            cursor: &[],
        },
        |row| row.get::<_, i64>(0),
    );
    assert!(matches!(
        run_on(&connection, &read, &Args::new()),
        Err(ReadError::Bound { bound: 2, .. })
    ));
}

#[test]
fn calendar_people_dates_map_february_twenty_ninth_to_february_twenty_eighth_only_in_common_years()
{
    let world = World::new("calendar-leap-day");
    for (name, date) in [
        ("Yearful leap", "2000-02-29"),
        ("Future leap", "2032-02-29"),
        ("Yearless leap", "--02-29"),
        ("February twenty-eight", "2001-02-28"),
    ] {
        let person = world.made("person.add", serde_json::json!({"title": name}));
        world.ok(
            "person.add_date",
            serde_json::json!({"id": person, "date": date}),
        );
    }
    let reader = world.reader();
    let non_leap = reader
        .run(
            &apps::calendar::PERSON_DATES_ON_MD,
            &Args::new().text("md", "02-28").int("year", 2025),
        )
        .expect("common-year date names");
    let leap_day_rows = reader
        .run(
            &apps::calendar::PERSON_DATES_FEB29,
            &Args::new().int("year", 2025),
        )
        .expect("bounded Feb 29 names");
    assert_eq!(non_leap.rows.len() + leap_day_rows.rows.len(), 3);
    let leap = reader
        .run(
            &apps::calendar::PERSON_DATES_ON_MD,
            &Args::new().text("md", "02-29").int("year", 2024),
        )
        .expect("leap-year date names");
    assert_eq!(leap.rows.len(), 2);

    let month_day_counts = reader
        .run(
            &apps::calendar::PERSON_DATE_COUNTS_BY_MD,
            &Args::new().int("year", 2025),
        )
        .expect("bounded month-day date counts");
    assert_eq!(month_day_counts.rows.len(), 366);
    let common_counts =
        apps::calendar::person_date_counts_for_year(month_day_counts.rows.clone(), 2025);
    assert_eq!(
        common_counts
            .iter()
            .find(|row| row.day == "2025-02-28")
            .map(|row| row.count),
        Some(3)
    );
    assert!(!common_counts.iter().any(|row| row.day == "2025-02-29"));
    let leap_month_day_counts = reader
        .run(
            &apps::calendar::PERSON_DATE_COUNTS_BY_MD,
            &Args::new().int("year", 2024),
        )
        .expect("leap-year month-day date counts");
    let leap_counts = apps::calendar::person_date_counts_for_year(leap_month_day_counts.rows, 2024);
    assert_eq!(
        leap_counts
            .iter()
            .find(|row| row.day == "2024-02-29")
            .map(|row| row.count),
        Some(2)
    );
    let future_month_day_counts = reader
        .run(
            &apps::calendar::PERSON_DATE_COUNTS_BY_MD,
            &Args::new().int("year", 2032),
        )
        .expect("future-origin dates are eligible in their first year");
    let future_counts =
        apps::calendar::person_date_counts_for_year(future_month_day_counts.rows, 2032);
    assert_eq!(
        future_counts
            .iter()
            .find(|row| row.day == "2032-02-29")
            .map(|row| row.count),
        Some(3)
    );
}

#[test]
fn locker_child_metadata_is_not_readable_after_its_item_is_trashed() {
    let world = World::new("locker-trashed-read");
    let item_id = "018f0000-0000-7000-8000-000000000001";
    world.ok(
        "locker.add_item",
        serde_json::json!({
            "item_id": item_id,
            "type": "login",
            "title": "Mailbox",
            "fields": [{"field_key": "username", "value": "reader"}]
        }),
    );
    let reader = world.reader();
    let args = Args::new().text("item_id", item_id);
    assert_eq!(
        reader
            .run(&apps::locker::FIELDS_OF_ITEM, &args)
            .expect("live item fields")
            .rows
            .len(),
        1
    );
    world.ok("entity.trash", serde_json::json!({"ids": [item_id]}));
    assert!(
        reader
            .run(&apps::locker::FIELDS_OF_ITEM, &args)
            .expect("trashed item fields")
            .rows
            .is_empty()
    );
    assert!(
        reader
            .run(&apps::locker::PASSKEYS_OF_ITEM, &args)
            .expect("trashed item passkeys")
            .rows
            .is_empty()
    );
}

#[test]
fn money_window_aggregates_are_posted_only_and_separate_by_currency() {
    let world = World::new("money-currency-aggregates");
    let usd = world.made(
        "account.add",
        serde_json::json!({"title": "Dollar", "type": "checking", "currency": "USD"}),
    );
    let eur = world.made(
        "account.add",
        serde_json::json!({"title": "Euro", "type": "checking", "currency": "EUR"}),
    );
    let category = world.made(
        "category.add",
        serde_json::json!({"title": "Food Currency Fixture"}),
    );
    for (account, amount, status) in [
        (&usd, -125, "posted"),
        (&eur, -240, "posted"),
        (&usd, -900, "pending"),
    ] {
        world.ok(
            "txn.add",
            serde_json::json!({
                "account_id": account, "posted_on": "2026-03-10", "amount_minor": amount,
                "title": "Groceries", "status": status, "category_id": category
            }),
        );
    }
    world.ok(
        "txn.add",
        serde_json::json!({
            "account_id": usd, "posted_on": "2026-03-11", "amount_minor": -75,
            "title": "Uncategorized", "status": "posted"
        }),
    );
    let reader = world.reader();
    let window = Args::new()
        .day("from_day", "2026-03-01")
        .day("to_day", "2026-03-31");
    let amounts = reader
        .run(
            &apps::money::CATEGORY_AMOUNTS,
            &window.clone().text("account", ""),
        )
        .expect("posted category rows");
    let grouped: BTreeMap<_, _> = amounts
        .rows
        .into_iter()
        .map(|row| (row.currency, row.total_minor))
        .collect();
    assert_eq!(
        grouped,
        BTreeMap::from([("EUR".to_owned(), -240), ("USD".to_owned(), -125)])
    );
    let cashflow = reader
        .run(&apps::money::CASHFLOW_WINDOW, &window)
        .expect("currency cashflow");
    let cash: BTreeMap<_, _> = cashflow
        .rows
        .into_iter()
        .map(|row| (row.currency, row.outflow_minor))
        .collect();
    assert_eq!(cash.get("USD"), Some(&200));
    assert_eq!(cash.get("EUR"), Some(&240));
    let spending = reader
        .run(
            &apps::money::SPENDING_BY_CATEGORY,
            &Args::new()
                .text("account", "")
                .text("category", &category)
                .day("from_day", "2026-03-01")
                .day("to_day", "2026-03-31"),
        )
        .expect("currency spending");
    let spent: BTreeMap<_, _> = spending
        .rows
        .into_iter()
        .map(|row| (row.currency, row.total_minor))
        .collect();
    assert_eq!(spent.get("USD"), Some(&-125));
    assert_eq!(spent.get("EUR"), Some(&-240));
    let uncategorized = reader
        .run(
            &apps::money::SPENDING_UNCATEGORIZED,
            &Args::new()
                .text("account", "")
                .day("from_day", "2026-03-01")
                .day("to_day", "2026-03-31"),
        )
        .expect("uncategorized spending by currency");
    let uncategorized: BTreeMap<_, _> = uncategorized
        .rows
        .into_iter()
        .map(|row| (row.currency, row.total_minor))
        .collect();
    assert_eq!(uncategorized.get("USD"), Some(&-75));
    assert_eq!(uncategorized.get("EUR"), None);
}

#[test]
fn currency_catalogue_pages_every_live_account_currency_once() {
    let world = World::new("money-currency-pages");
    let euro = world.made(
        "account.add",
        serde_json::json!({"title":"Euro", "type":"checking", "currency":"EUR"}),
    );
    let dollar = world.made(
        "account.add",
        serde_json::json!({"title":"Dollar", "type":"checking", "currency":"USD"}),
    );
    let category = world.made(
        "category.add",
        serde_json::json!({"title":"Paged currency category"}),
    );
    let mut accounts = vec![(euro, "EUR".to_owned()), (dollar, "USD".to_owned())];
    for (currency, name) in centraid_domain::money::CURRENCIES
        .iter()
        .filter(|(code, _)| !matches!(*code, "EUR" | "USD"))
        .take(101)
    {
        let account = world.made(
            "account.add",
            serde_json::json!({"title": name, "type":"checking", "currency":currency}),
        );
        accounts.push((account, (*currency).to_owned()));
    }
    for (account, _) in &accounts {
        world.ok(
            "txn.add",
            serde_json::json!({
                "account_id": account, "posted_on": "2026-03-10", "amount_minor": -25,
                "title": "Paged currency purchase", "status": "posted", "category_id": category
            }),
        );
    }
    let reader = world.reader();
    let mut currencies = Vec::new();
    let mut after = None;
    loop {
        let args = after
            .take()
            .map_or_else(Args::new, |cursor| Args::new().after(cursor))
            .text("from_day", "2026-01-01");
        let page = reader
            .run(&apps::money::CURRENCIES, &args)
            .expect("currency page");
        assert!(page.rows.len() <= apps::money::CURRENCIES.decl.bound);
        assert!(page.rows.iter().all(|row| row.line_count == 1));
        currencies.extend(page.rows.into_iter().map(|row| row.currency));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    let all: BTreeSet<_> = currencies.into_iter().collect();
    assert_eq!(all.len(), 103);
    assert!(all.contains("EUR") && all.contains("USD"));

    let mut spending_rows = Vec::new();
    let mut after = None;
    loop {
        let mut args = Args::new()
            .text("account", "")
            .text("category", &category)
            .day("from_day", "2026-03-01")
            .day("to_day", "2026-03-31");
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&apps::money::SPENDING_BY_CATEGORY, &args)
            .expect("currency-spending page");
        spending_rows.extend(page.rows);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(spending_rows.len(), 103);
    let spending: BTreeMap<_, _> = spending_rows
        .into_iter()
        .map(|row| (row.currency, row.total_minor))
        .collect();
    assert_eq!(spending.len(), 103);
    assert!(spending.values().all(|total| *total == -25));

    let mut cashflow_rows = Vec::new();
    let mut after = None;
    loop {
        let mut args = Args::new()
            .day("from_day", "2026-03-01")
            .day("to_day", "2026-03-31");
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&apps::money::CASHFLOW_WINDOW, &args)
            .expect("currency-cashflow page");
        cashflow_rows.extend(page.rows);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(cashflow_rows.len(), 103);
    assert!(cashflow_rows.iter().all(|row| row.outflow_minor == 25));

    for read in [
        &apps::money::SPENDING_BY_CATEGORY.decl,
        &apps::money::SPENDING_UNCATEGORIZED.decl,
        &apps::money::CASHFLOW_WINDOW.decl,
    ] {
        let inspection = reader.inspect(read).expect("aggregate plan");
        eprintln!("{}: {:#?}", read.name, inspection.plan);
        assert!(
            inspection.findings.is_empty(),
            "{} must keep indexed grouping without scans or temp sorts: {:#?}",
            read.name,
            inspection.findings
        );
        assert!(
            inspection
                .plan
                .iter()
                .any(|line| { line.detail.contains("account_by_currency") }),
            "{} must stream currencies from account_by_currency: {:#?}",
            read.name,
            inspection.plan
        );
    }
}

#[test]
fn photo_location_reads_have_stable_index_order_and_refuse_overflow() {
    use rusqlite::{Connection, params};

    let world = World::new("photo-location-order");
    let connection = Connection::open(world.vault.path()).expect("fixture connection");
    let form: String = connection
        .query_row(
            "SELECT code FROM vocab WHERE domain = 'photo_form' ORDER BY code LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("photo form");
    let blob = [0xaa_u8; 32];
    connection
        .execute(
            "INSERT INTO blob(hash, size) VALUES (?1, 1)",
            [blob.as_slice()],
        )
        .expect("blob");
    let id_bytes = |s: &str| centraid_vault::id::parse_id_bytes(s).expect("id bytes");
    let place = "place:photo-order";
    let place_b = id_bytes(place);
    let at = centraid_vault::clock::parse_iso_ms("2026-01-01T00:00:00.000Z").expect("iso");
    connection.execute(
        "INSERT INTO entity(id,kind,title,created_at,updated_at) VALUES (?1,'place','Place',?2,?2)",
        params![place_b.as_slice(), at],
    ).expect("place entity");
    connection
        .execute("INSERT INTO place(id) VALUES (?1)", [place_b.as_slice()])
        .expect("place");

    let insert_photo = |id: &str, when: &str, burst: Option<&str>, photo_place: &str| {
        let photo_b = id_bytes(&format!("photo:{id}"));
        let photo_id = centraid_vault::id::format_id_bytes(&photo_b).expect("photo id");
        let place_b = id_bytes(photo_place);
        let when_ms = centraid_vault::clock::parse_iso_ms(when).expect("iso");
        connection.execute(
            "INSERT INTO entity(id,kind,title,created_at,updated_at) VALUES (?1,'photo',?2,?3,?3)",
            params![photo_b.as_slice(), id, at],
        ).expect("photo entity");
        connection.execute(
            "INSERT INTO photo(id,blob,media_type,form,taken_at,effective_at,width,height,burst,place_id) \
             VALUES (?1,?2,'image/jpeg',?3,?4,?4,1,1,?5,?6)",
            params![photo_b.as_slice(), blob.as_slice(), form, when_ms, burst, place_b.as_slice()],
        ).expect("photo");
        photo_id
    };
    let oldest = insert_photo("old", "2026-01-01T00:00:00.000Z", Some("burst-1"), place);
    let middle = insert_photo("middle", "2026-01-02T00:00:00.000Z", Some("burst-1"), place);
    let newest = insert_photo("new", "2026-01-03T00:00:00.000Z", Some("burst-1"), place);
    let crowded_place = "place:photo-overflow";
    let crowded_place_b = id_bytes(crowded_place);
    connection.execute(
        "INSERT INTO entity(id,kind,title,created_at,updated_at) VALUES (?1,'place','Crowded',?2,?2)",
        params![crowded_place_b.as_slice(), at],
    ).expect("crowded place entity");
    connection
        .execute(
            "INSERT INTO place(id) VALUES (?1)",
            [crowded_place_b.as_slice()],
        )
        .expect("crowded place");
    for index in 0..51 {
        insert_photo(
            &format!("crowded-{index:02}"),
            "2026-01-04T00:00:00.000Z",
            None,
            crowded_place,
        );
    }
    drop(connection);

    let reader = world.reader();
    let burst = reader
        .run(&apps::photos::BURST, &Args::new().text("burst", "burst-1"))
        .expect("burst order");
    assert_eq!(
        burst
            .rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        [oldest.as_str(), middle.as_str(), newest.as_str()]
    );
    let at_place = |place: &str| {
        reader
            .run(
                &apps::photos::PLACE_ORDER,
                &Args::new().text("place", place),
            )
            .expect("the photos of a place")
            .rows
            .remove(0)
            .ids
    };
    assert_eq!(at_place(place), [oldest, middle, newest]);
    let crowded = at_place(crowded_place);
    assert_eq!(crowded.len(), 51, "a place holds as many photos as it has");
    let tiles = reader
        .run(&apps::photos::TILES, &apps::photos::tiles_of(&crowded))
        .expect("a page of tiles")
        .rows;
    assert_eq!(tiles.len(), apps::photos::TILES_AT_ONCE);

    for read in [
        &apps::photos::BURST.decl,
        &apps::photos::AT_PLACE_EVENTS.decl,
        &apps::photos::AT_PLACE_WORKOUTS.decl,
        &apps::photos::AT_PLACE_TOUCHES.decl,
    ] {
        let inspection = reader.inspect(read).expect("the location read plan");
        assert!(
            inspection
                .findings
                .iter()
                .all(|finding| !matches!(finding, Finding::TempBTree(_))),
            "{} must use its deterministic index order: {:#?}",
            read.name,
            inspection.plan,
        );
    }
}

#[test]
fn txn_category_groups_same_category_splits_and_pages_unique_transactions() {
    let world = World::new("txn-category-split-cursor");
    let account = world.made(
        "account.add",
        serde_json::json!({"title": "Everyday", "type": "checking", "currency": "USD"}),
    );
    let category = world.made(
        "category.add",
        serde_json::json!({"title": "Food Cursor Fixture"}),
    );
    let first = world.made(
        "txn.add",
        serde_json::json!({
            "account_id": account, "posted_on": "2026-03-09", "amount_minor": -5,
            "title": "Split receipt", "splits": [
                {"category_id": category, "amount_minor": -2},
                {"category_id": category, "amount_minor": -3}
            ]
        }),
    );
    let mut ids = BTreeSet::from([first.clone()]);
    for n in 0..50 {
        ids.insert(world.made(
            "txn.add",
            serde_json::json!({
                "account_id": account, "posted_on": "2026-03-10", "amount_minor": -1,
                "title": format!("Transaction {n}"), "category_id": category
            }),
        ));
    }
    let reader = world.reader();
    let mut after = None;
    let mut rows = Vec::new();
    loop {
        let mut args = Args::new().text("category", &category);
        if let Some(cursor) = after.take() {
            args = args.after(cursor);
        }
        let page = reader
            .run(&apps::money::TXN_BY_CATEGORY, &args)
            .expect("category page");
        assert!(page.rows.len() <= apps::money::TXN_BY_CATEGORY.decl.bound);
        rows.extend(page.rows);
        if let Some(cursor) = page.next {
            after = Some(cursor);
        } else {
            break;
        }
    }
    assert_eq!(rows.len(), 51);
    let found: BTreeSet<_> = rows.iter().map(|row| row.id.clone()).collect();
    assert_eq!(
        found, ids,
        "each transaction has one stable row across pages"
    );
    let split = rows
        .iter()
        .find(|row| row.id == first)
        .expect("the split transaction");
    assert_eq!(split.amount_minor, -5);
}

#[test]
fn first_page_sentinels_match_integer_and_text_sqlite_affinity() {
    use centraid_domain::read::{asc, asc_int};
    const NUMERIC_KEYS: &[Key] = &[asc_int("rank", "after_rank"), asc("id", "after_id")];
    const TEXT_KEYS: &[Key] = &[asc("title", "after_title"), asc("id", "after_id")];
    let connection = rusqlite::Connection::open_in_memory().expect("in-memory SQLite");
    connection
        .execute_batch(
            "CREATE TABLE item(rank INTEGER NOT NULL, title TEXT NOT NULL, id TEXT NOT NULL);\
         INSERT INTO item VALUES (-1,'a','a'),(0,'b','b'),(1,'c','c');\
         CREATE INDEX item_rank_id ON item(rank,id);\
         CREATE TABLE title_item(title TEXT NOT NULL, id TEXT NOT NULL);\
         INSERT INTO title_item VALUES ('!','1'),(' ','2'),('(x)','3'),('-1','4');\
         CREATE INDEX title_item_title_id ON title_item(title,id);",
        )
        .expect("typed fixture tables");
    let numeric = read(
        ReadDecl {
            name: "t.numeric",
            shape: Shape::PagedList,
            sql: "SELECT rank AS rank, id FROM item WHERE (rank,id) > (:after_rank,:after_id) ORDER BY rank,id LIMIT :n",
            params: &[],
            reads: &["item"],
            across: &[],
            bound: 50,
            cursor: NUMERIC_KEYS,
        },
        |row| row.get::<_, i64>("rank"),
    );
    assert_eq!(
        run_on(&connection, &numeric, &Args::new())
            .expect("integer first page")
            .rows,
        vec![-1, 0, 1]
    );
    let text = read(
        ReadDecl {
            name: "t.text",
            shape: Shape::PagedList,
            sql: "SELECT title, id FROM title_item WHERE (title,id) > (:after_title,:after_id) ORDER BY title,id LIMIT :n",
            params: &[],
            reads: &["title_item"],
            across: &[],
            bound: 50,
            cursor: TEXT_KEYS,
        },
        |row| row.get::<_, String>("title"),
    );
    assert_eq!(
        run_on(&connection, &text, &Args::new())
            .expect("text first page")
            .rows
            .len(),
        4
    );
}

#[test]
fn populated_keyset_walks_match_sqlite_order_for_text_integer_ties_and_both_directions() {
    const TEXT_ASC_KEYS: &[Key] = &[asc("title", "after_title"), asc("id", "after_id")];
    const TEXT_DESC_KEYS: &[Key] = &[desc("title", "after_title"), desc("id", "after_id")];
    const INT_ASC_KEYS: &[Key] = &[asc_int("rank", "after_rank"), asc("id", "after_id")];
    const INT_DESC_KEYS: &[Key] = &[desc_int("rank", "after_rank"), desc("id", "after_id")];
    const TEXT_ASC: ReadDecl = ReadDecl {
        name: "test.text_asc",
        shape: Shape::PagedList,
        sql: "SELECT title,id FROM item WHERE (title,id) > (:after_title,:after_id) ORDER BY title,id LIMIT :n",
        params: &[],
        reads: &["item"],
        across: &[],
        bound: 3,
        cursor: TEXT_ASC_KEYS,
    };
    const TEXT_DESC: ReadDecl = ReadDecl {
        name: "test.text_desc",
        sql: "SELECT title,id FROM item WHERE (title,id) < (:after_title,:after_id) ORDER BY title DESC,id DESC LIMIT :n",
        cursor: TEXT_DESC_KEYS,
        ..TEXT_ASC
    };
    const INT_ASC: ReadDecl = ReadDecl {
        name: "test.int_asc",
        sql: "SELECT rank,id FROM item WHERE (rank,id) > (:after_rank,:after_id) ORDER BY rank,id LIMIT :n",
        cursor: INT_ASC_KEYS,
        ..TEXT_ASC
    };
    const INT_DESC: ReadDecl = ReadDecl {
        name: "test.int_desc",
        sql: "SELECT rank,id FROM item WHERE (rank,id) < (:after_rank,:after_id) ORDER BY rank DESC,id DESC LIMIT :n",
        cursor: INT_DESC_KEYS,
        ..TEXT_ASC
    };

    fn collect<R: 'static>(connection: &rusqlite::Connection, query: &Read<R>) -> Vec<R> {
        let mut result = Vec::new();
        let mut after = None;
        loop {
            let args = after
                .take()
                .map_or_else(Args::new, |cursor| Args::new().after(cursor));
            let answer = run_on(connection, query, &args).expect("a keyset page");
            result.extend(answer.rows);
            match answer.next {
                Some(cursor) => after = Some(cursor),
                None => return result,
            }
        }
    }

    proptest!(|(records in prop::collection::vec(("[ -~]{0,5}", -8_i64..=8), 1..25))| {
        let connection = rusqlite::Connection::open_in_memory().expect("SQLite fixture");
        connection.execute_batch("CREATE TABLE item(id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, rank INTEGER NOT NULL)").expect("fixture schema");
        for (index, (title, rank)) in records.iter().enumerate() {
            connection.execute("INSERT INTO item VALUES (?1,?2,?3)", rusqlite::params![format!("id-{index:03}"), title, rank]).expect("fixture row");
        }

        let mut text_expected: Vec<(String, String)> = records.iter().enumerate()
            .map(|(index, (title, _))| (title.clone(), format!("id-{index:03}"))).collect();
        text_expected.sort();
        let text_asc = read(TEXT_ASC, |row| Ok((row.get(0)?, row.get(1)?)));
        prop_assert_eq!(collect(&connection, &text_asc), text_expected.clone());
        text_expected.reverse();
        let text_desc = read(TEXT_DESC, |row| Ok((row.get(0)?, row.get(1)?)));
        prop_assert_eq!(collect(&connection, &text_desc), text_expected);

        let mut int_expected: Vec<(i64, String)> = records.iter().enumerate()
            .map(|(index, (_, rank))| (*rank, format!("id-{index:03}"))).collect();
        int_expected.sort();
        let int_asc = read(INT_ASC, |row| Ok((row.get(0)?, row.get(1)?)));
        prop_assert_eq!(collect(&connection, &int_asc), int_expected.clone());
        int_expected.reverse();
        let int_desc = read(INT_DESC, |row| Ok((row.get(0)?, row.get(1)?)));
        prop_assert_eq!(collect(&connection, &int_desc), int_expected);
    });
}

#[test]
fn calendar_person_date_counts_uses_bounded_cte_and_plan_gate_rejects_aliased_scans() {
    let world = World::new("calendar-person-date-counts-cte");
    for (name, dates) in [
        (
            "Ada",
            vec![
                ("birthday", "1996-02-29"),
                ("anniversary", "2020-01-01"),
                ("other", "--07-04"),
            ],
        ),
        (
            "Grace",
            vec![("birthday", "2024-02-29"), ("other", "2025-12-31")],
        ),
        ("Linus", vec![("birthday", "2028-02-29")]),
        ("Margot", vec![("birthday", "2023-02-28")]),
    ] {
        let person = world.ok("person.add", serde_json::json!({ "title": name }))["id"]
            .as_str()
            .expect("person id")
            .to_owned();
        for (kind, date) in dates {
            world.ok(
                "person.add_date",
                serde_json::json!({ "id": person, "kind": kind, "date": date }),
            );
        }
    }

    let reader = world.reader();
    let inspection = reader
        .inspect(&apps::calendar::PERSON_DATE_COUNTS_BY_MD.decl)
        .expect("inspect person date counts");
    assert!(
        inspection.findings.is_empty(),
        "expected no findings, got {:?}\nplan: {:#?}",
        inspection.findings,
        inspection.plan
    );
    assert!(
        inspection.plan.iter().any(|line| line
            .detail
            .contains("SEARCH d USING INDEX person_date_by_day")),
        "expected person_date_by_day index seek: {:#?}",
        inspection.plan
    );

    // Verify counts across 4 mixed leap and non-leap years (2023, 2024, 2025, 2028).
    let expected: [(i64, &[(&str, i64)]); 4] = [
        (
            2023,
            &[
                ("01-01", 1),
                ("02-28", 1),
                ("02-29", 1),
                ("07-04", 1),
                ("12-31", 0),
            ],
        ),
        (
            2024,
            &[
                ("01-01", 1),
                ("02-28", 1),
                ("02-29", 2),
                ("07-04", 1),
                ("12-31", 0),
            ],
        ),
        (
            2025,
            &[
                ("01-01", 1),
                ("02-28", 1),
                ("02-29", 2),
                ("07-04", 1),
                ("12-31", 1),
            ],
        ),
        (
            2028,
            &[
                ("01-01", 1),
                ("02-28", 1),
                ("02-29", 3),
                ("07-04", 1),
                ("12-31", 1),
            ],
        ),
    ];

    for (year, checks) in expected {
        let answer = reader
            .run(
                &apps::calendar::PERSON_DATE_COUNTS_BY_MD,
                &Args::new().int("year", year),
            )
            .expect("person date counts");
        assert_eq!(
            answer.rows.len(),
            366,
            "year {year} emits all 366 MM-DD rows"
        );
        assert_eq!(answer.rows.first().map(|r| r.day.as_str()), Some("01-01"));
        assert_eq!(answer.rows.last().map(|r| r.day.as_str()), Some("12-31"));
        let by_day: BTreeMap<&str, i64> = answer
            .rows
            .iter()
            .map(|row| (row.day.as_str(), row.count))
            .collect();
        assert_eq!(by_day.len(), 366, "year {year} has 366 distinct MM-DD days");
        for &(md, count) in checks {
            assert_eq!(by_day.get(md).copied(), Some(count), "year {year} day {md}");
        }
    }

    // `SELECT * FROM entity e` (`SCAN e`) must STILL be rejected as a full table scan.
    let aliased_scan = ReadDecl {
        name: "t.aliased_scan",
        shape: Shape::Aggregate,
        sql: "SELECT * FROM entity e",
        params: &[],
        reads: &["entity"],
        across: &[],
        bound: 10,
        cursor: &[],
    };
    let found = reader
        .inspect(&aliased_scan)
        .expect("aliased scan prepares")
        .findings;
    assert!(
        found
            .iter()
            .any(|finding| matches!(finding, Finding::Scan(detail) if detail.contains("SCAN e"))),
        "expected SCAN e rejection, got {found:?}"
    );

    // Aliasing a real table as `centraid_year_days` must ALSO be rejected.
    let spoofed_alias = ReadDecl {
        name: "t.spoofed_cte_alias",
        shape: Shape::Aggregate,
        sql: "SELECT COUNT(*) FROM entity AS centraid_year_days",
        params: &[],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    };
    let spoofed = reader
        .inspect(&spoofed_alias)
        .expect("spoofed alias prepares")
        .findings;
    assert!(
        spoofed
            .iter()
            .any(|finding| matches!(finding, Finding::Scan(_))),
        "expected aliased centraid_year_days rejection, got {spoofed:?}"
    );
}

#[test]
fn weight_mean_uses_both_complete_periods_and_half_open_boundaries() {
    let world = World::new("health-mean");
    for (day, kg) in [("2026-03-01", 60), ("2026-03-02", 80)] {
        for minute in 0..55 {
            world.ok(
                "reading.add",
                serde_json::json!({
                    "metric":"weight_kg","at":format!("{day}T00:{minute:02}:00Z"),"value": kg
                }),
            );
        }
    }
    let person = world
        .vault
        .read(|c| {
            Ok(c.query_row("SELECT self_id FROM vault", [], |r| {
                centraid_vault::id::get_id(r, 0)
            })?)
        })
        .expect("owner");
    let reader = world.reader();
    let mean = |day: i64| {
        let low =
            centraid_vault::clock::parse_iso_ms("2026-03-01T00:00:00Z").unwrap() + day * 86_400_000;
        reader
            .run(
                &apps::health::READING_MEAN,
                &Args::new()
                    .text("person", &person)
                    .text("metric", "weight_kg")
                    .int("low", low)
                    .int("high", low + 86_400_000),
            )
            .expect("aggregate")
            .rows[0]
    };
    assert_eq!(mean(0), Some(60.0));
    assert_eq!(mean(1), Some(80.0));
    assert_eq!(mean(2), None);
}
