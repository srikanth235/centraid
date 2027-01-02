use centraid_domain::apps::reminder_filters::{
    BY_DATE, BY_NAME, BY_PRIORITY, COUNTS, Due, SLOTS, Sort, Wanted, count_args, in_order,
    list_args,
};
use centraid_vault::time::FireZone;

use crate::common::World;

#[test]
fn one_statement_counts_ten_filters_over_three_years_of_reminders_as_their_lists_do() {
    let world = World::new("filters-year3");
    world.seed_year3();
    let connection = rusqlite::Connection::open(world.vault.path()).expect("the vault");
    connection
        .execute_batch(
            "UPDATE task SET priority = rowid % 10;
             UPDATE task SET due = date('2026-06-15', printf('%+d days', rowid % 90 - 45)),
               due_timing = 'all-day' WHERE rowid % 11 > 0;
             UPDATE entity SET starred_at = 1 WHERE kind = 'task' AND rowid % 3 = 0;",
        )
        .expect("reminders spread over ninety days");
    let wanted: Vec<Wanted> = Due::ALL
        .into_iter()
        .map(|due| Wanted {
            due,
            ..Wanted::default()
        })
        .chain([
            Wanted {
                starred: true,
                due: Due::Overdue,
                ..Wanted::default()
            },
            Wanted {
                starred: true,
                ..Wanted::default()
            },
            Wanted {
                inbox: true,
                ..Wanted::default()
            },
            Wanted {
                placed: true,
                ..Wanted::default()
            },
        ])
        .collect();
    assert_eq!(wanted.len(), SLOTS);
    let zone = FireZone::named("UTC").expect("a zone");
    let today = "2026-06-15";
    let reader = world.reader();
    let asked: Vec<&Wanted> = wanted.iter().collect();
    let counts = reader
        .run(&COUNTS, &count_args(&zone, today, &asked).expect("days"))
        .expect("the counts")
        .rows;
    let [counts] = counts.as_slice() else {
        panic!("one row holds every count");
    };
    for (wanted, count) in wanted.iter().zip(counts) {
        for sort in Sort::ALL {
            let found = reader
                .all(
                    in_order(sort),
                    &list_args(&zone, today, wanted).expect("days"),
                )
                .expect("the matches");
            assert_eq!(
                i64::try_from(found.len()).expect("a count"),
                *count,
                "{wanted:?} by {}",
                sort.as_str()
            );
        }
    }
    assert!(counts[0] > 1_000, "three years of reminders: {counts:?}");
    assert!(
        counts[1] > 0
            && counts[2] > 0
            && counts[3] > counts[2]
            && counts[4] > counts[3]
            && counts[5] > 0,
        "{counts:?}"
    );
    for (read, index) in [
        (&COUNTS.decl, "task_open_by_date"),
        (&BY_DATE.decl, "task_open_by_date"),
        (&BY_PRIORITY.decl, "task_open_by_priority"),
        (&BY_NAME.decl, "entity_by_title_nocase"),
    ] {
        let inspection = reader.inspect(read).expect("a plan");
        assert!(
            inspection.findings.is_empty(),
            "{}: {:?}",
            read.name,
            inspection.findings
        );
        assert!(
            inspection
                .plan
                .iter()
                .any(|line| line.detail.contains(index) && line.detail.starts_with("SEARCH")),
            "{}: {:?}",
            read.name,
            inspection.plan
        );
    }
}
