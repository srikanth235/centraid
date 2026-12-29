//! Reminders' saved filters: what each one asks for, the open reminders that answer it, and how
//! many answer each of several in one pass over the open reminders.

pub use centraid_vault::lookups::{FilterDue as Due, FilterSort as Sort};
use rusqlite::Row;

use crate::read::{
    Args, DEFAULT_PAGE, Param, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, param, read,
};

use super::cards;
use super::id;
use super::reminders::TaskSummary;

/// The reminders that match, in this order.
#[must_use]
pub const fn in_order(sort: Sort) -> &'static Read<TaskSummary> {
    match sort {
        Sort::Date => &BY_DATE,
        Sort::Priority => &BY_PRIORITY,
        Sort::Name => &BY_NAME,
    }
}

/// What a filter asks for. No list and no Inbox is any list; no tag is any tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub inbox: bool,
    pub lists: Vec<String>,
    pub due: Due,
    pub tags: Vec<String>,
    pub starred: bool,
    pub placed: bool,
}

impl Default for Wanted {
    fn default() -> Self {
        Self {
            inbox: false,
            lists: Vec::new(),
            due: Due::Any,
            tags: Vec::new(),
            starred: false,
            placed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterRow {
    pub id: String,
    pub title: String,
    pub inbox: bool,
    pub due: Due,
    pub starred: bool,
    pub placed: bool,
    pub sort: Sort,
    /// How many lists and tags the member chose, live or not.
    pub lists: i64,
    pub tags: i64,
}

/// A list or a tag a filter names, while it is not in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterPick {
    pub filter: String,
    pub id: String,
    pub title: String,
    pub tag: bool,
}

impl FilterRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            inbox: row.get("inbox")?,
            due: Due::parse(&row.get::<_, String>("due")?).unwrap_or(Due::Any),
            starred: row.get("starred")?,
            placed: row.get("placed")?,
            sort: Sort::parse(&row.get::<_, String>("sort")?).unwrap_or(Sort::Date),
            lists: row.get("lists")?,
            tags: row.get("tags")?,
        })
    }
}

/// How many filters [`COUNTS`] answers for at once.
pub const SLOTS: usize = cards::BATCH;

const DUES: [&str; SLOTS] = ["d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9", "d10"];
const LISTS: [&str; SLOTS] = ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10"];
const TAGS: [&str; SLOTS] = ["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8", "t9", "t10"];
const FLAGS: [&str; SLOTS] = ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10"];

const DAYS: [Param; 8] = [
    param("today", ParamTy::Day),
    param("tomorrow", ParamTy::Day),
    param("week_day", ParamTy::Day),
    param("month_day", ParamTy::Day),
    param("day_start", ParamTy::Text),
    param("day_end", ParamTy::Text),
    param("week_end", ParamTy::Text),
    param("month_end", ParamTy::Text),
];

const fn params<const N: usize, const SLOTS_USED: usize>() -> [Param; N] {
    let mut all = [DAYS[0]; N];
    let mut at = 0;
    while at < DAYS.len() {
        all[at] = DAYS[at];
        at += 1;
    }
    let mut slot = 0;
    while slot < SLOTS_USED {
        all[at] = param(DUES[slot], ParamTy::Text);
        all[at + 1] = param(LISTS[slot], ParamTy::Ids);
        all[at + 2] = param(TAGS[slot], ParamTy::Ids);
        all[at + 3] = param(FLAGS[slot], ParamTy::Int);
        at += 4;
        slot += 1;
    }
    all
}

const ONE: &[Param] = &params::<12, 1>();
const EVERY: &[Param] = &params::<48, SLOTS>();

/// The arguments that ask for `wanted`, by the member's day: one filter for a list of its
/// reminders, up to [`SLOTS`] for [`COUNTS`].
fn args(
    zone: &centraid_vault::time::FireZone,
    today: &str,
    wanted: &[&Wanted],
    slots: usize,
) -> Option<Args> {
    let day = |days: i64| crate::civil::shift_day(today, days);
    let start = |day: &str| crate::civil::day_start(zone, day);
    let (tomorrow, week, month) = (day(1)?, day(8)?, day(31)?);
    let mut args = Args::new()
        .day("today", today)
        .day("tomorrow", &tomorrow)
        .day("week_day", &week)
        .day("month_day", &month)
        .text("day_start", start(today)?)
        .text("day_end", start(&tomorrow)?)
        .text("week_end", start(&week)?)
        .text("month_end", start(&month)?);
    for at in 0..slots {
        let one = wanted.get(at);
        let flags = one.map_or(0, |one| {
            i64::from(one.inbox) | i64::from(one.starred) << 1 | i64::from(one.placed) << 2
        });
        args = args
            .text(DUES[at], one.map_or("", |one| one.due.as_str()))
            .ids(LISTS[at], one.map_or(&[][..], |one| &one.lists))
            .ids(TAGS[at], one.map_or(&[][..], |one| &one.tags))
            .int(FLAGS[at], flags);
    }
    Some(args)
}

#[must_use]
pub fn list_args(
    zone: &centraid_vault::time::FireZone,
    today: &str,
    wanted: &Wanted,
) -> Option<Args> {
    args(zone, today, &[wanted], 1)
}

#[must_use]
pub fn count_args(
    zone: &centraid_vault::time::FireZone,
    today: &str,
    wanted: &[&Wanted],
) -> Option<Args> {
    args(zone, today, wanted, SLOTS)
}

/// Whether the open reminder `t` (row `e`, home `p`) answers the filter in slot `$n`. A subtask
/// is in the list of the reminder it sits under.
macro_rules! answers {
    ($n:literal) => {
        concat!(
            "(:d",
            $n,
            " <> '' \
              AND ((:f",
            $n,
            " & 2) = 0 OR e.starred_at IS NOT NULL) \
              AND ((:f",
            $n,
            " & 4) = 0 OR t.location_name IS NOT NULL OR t.location_lat IS NOT NULL) \
              AND (:d",
            $n,
            " = 'any' OR (:d",
            $n,
            " = 'none' AND t.due IS NULL) \
                OR (:d",
            $n,
            " NOT IN ('any', 'none') \
                  AND t.due < iif(t.due_timing = 'zoned', \
                    CASE :d",
            $n,
            " WHEN 'overdue' THEN :day_start WHEN 'today' THEN :day_end \
                      WHEN 'week' THEN :week_end ELSE :month_end END, \
                    CASE :d",
            $n,
            " WHEN 'overdue' THEN :today WHEN 'today' THEN :tomorrow \
                      WHEN 'week' THEN :week_day ELSE :month_day END) \
                  AND (:d",
            $n,
            " = 'overdue' \
                    OR t.due >= iif(t.due_timing = 'zoned', :day_start, :today)))) \
              AND ((:l",
            $n,
            " = x'' AND (:f",
            $n,
            " & 1) = 0) \
                OR ((:f",
            $n,
            " & 1) = 1 AND iif(p.kind = 'task', p.parent_id, e.parent_id) IS NULL) \
                OR instr(:l",
            $n,
            ", iif(p.kind = 'task', p.parent_id, e.parent_id)) > 0) \
              AND (:t",
            $n,
            " = x'' OR EXISTS (SELECT 1 FROM edge g \
                WHERE g.from_id = t.id AND g.rel = 'tagged' AND instr(:t",
            $n,
            ", g.to_id) > 0)))"
        )
    };
}

macro_rules! tasks {
    ($name:literal, $extra:literal, $from:literal, $order:literal, $cursor:expr) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::PagedList,
                sql: concat!(
                    "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                       t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, \
                       t.series_id, t.section_id, t.position, e.starred_at, ",
                    $extra,
                    " FROM ",
                    $from,
                    " LEFT JOIN entity p ON p.id = e.parent_id \
                      WHERE t.status = 'open' AND e.kind = 'task' AND e.deleted_at IS NULL AND ",
                    answers!("1"),
                    $order,
                    " LIMIT :n"
                ),
                params: ONE,
                reads: &["task"],
                across: &["entity", "edge"],
                bound: DEFAULT_PAGE,
                cursor: $cursor,
            },
            TaskSummary::of,
        )
    };
}

pub const BY_DATE: Read<TaskSummary> = tasks!(
    "reminder_filters.by_date",
    "t.due_order AS at",
    "task t INDEXED BY task_open_by_date CROSS JOIN entity e ON e.id = t.id",
    " AND (t.due_order, t.id) > (:a, :b) ORDER BY t.due_order, t.id",
    &[asc("at", "a"), asc_id("id", "b")]
);

pub const BY_PRIORITY: Read<TaskSummary> = tasks!(
    "reminder_filters.by_priority",
    "t.priority_order AS rank, t.due_order AS at",
    "task t INDEXED BY task_open_by_priority CROSS JOIN entity e ON e.id = t.id",
    " AND (t.priority_order, t.due_order, t.id) > (:a, :b, :c) \
      ORDER BY t.priority_order, t.due_order, t.id",
    &[asc_int("rank", "a"), asc("at", "b"), asc_id("id", "c")]
);

pub const BY_NAME: Read<TaskSummary> = tasks!(
    "reminder_filters.by_name",
    "e.title AS name, e.created_at AS at",
    "entity e INDEXED BY entity_by_title_nocase CROSS JOIN task t ON t.id = e.id",
    " AND ((e.title COLLATE NOCASE), e.created_at, e.id) > (:a COLLATE NOCASE, :b, :c) \
      ORDER BY e.title COLLATE NOCASE, e.created_at, e.id",
    &[asc("name", "a"), asc_int("at", "b"), asc_id("id", "c")]
);

/// How many open reminders answer each of up to [`SLOTS`] filters.
pub const COUNTS: Read<[i64; SLOTS]> = read(
    ReadDecl {
        name: "reminder_filters.counts",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT ifnull(sum(",
            answers!("1"),
            "), 0) AS c1, \
              ifnull(sum(",
            answers!("2"),
            "), 0) AS c2, \
              ifnull(sum(",
            answers!("3"),
            "), 0) AS c3, \
              ifnull(sum(",
            answers!("4"),
            "), 0) AS c4, \
              ifnull(sum(",
            answers!("5"),
            "), 0) AS c5, \
              ifnull(sum(",
            answers!("6"),
            "), 0) AS c6, \
              ifnull(sum(",
            answers!("7"),
            "), 0) AS c7, \
              ifnull(sum(",
            answers!("8"),
            "), 0) AS c8, \
              ifnull(sum(",
            answers!("9"),
            "), 0) AS c9, \
              ifnull(sum(",
            answers!("10"),
            "), 0) AS c10 \
            FROM task t INDEXED BY task_open_by_date CROSS JOIN entity e ON e.id = t.id \
              LEFT JOIN entity p ON p.id = e.parent_id \
            WHERE t.status = 'open' AND t.due_order >= '' AND e.deleted_at IS NULL"
        ),
        params: EVERY,
        reads: &["task"],
        across: &["entity", "edge"],
        bound: 1,
        cursor: &[],
    },
    |row| {
        let mut counts = [0; SLOTS];
        for (at, count) in counts.iter_mut().enumerate() {
            *count = row.get(at)?;
        }
        Ok(counts)
    },
);

pub const FILTERS: Read<FilterRow> = read(
    ReadDecl {
        name: "reminder_filters.filters",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.created_at AS at, f.inbox, f.due, f.starred, f.placed, \
                f.sort, f.lists, f.tags \
              FROM entity e INDEXED BY entity_by_title_nocase \
                CROSS JOIN task_filter f ON f.id = e.id \
              WHERE e.kind = 'task_filter' AND e.deleted_at IS NULL \
                AND ((e.title COLLATE NOCASE), e.created_at, e.id) > (:a COLLATE NOCASE, :b, :c) \
              ORDER BY e.title COLLATE NOCASE, e.created_at, e.id LIMIT :n",
        params: &[],
        reads: &["task_filter"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "a"), asc_int("at", "b"), asc_id("id", "c")],
    },
    FilterRow::of,
);

pub const FILTER: Read<FilterRow> = read(
    ReadDecl {
        name: "reminder_filters.filter",
        shape: Shape::ByKey,
        sql: "SELECT entity.id AS id, entity.title AS title, inbox, due, starred, placed, sort, \
                lists, tags \
              FROM entity CROSS JOIN task_filter ON task_filter.id = entity.id \
              WHERE entity.id = :id AND entity.kind = 'task_filter' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["task_filter"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    FilterRow::of,
);

/// What up to ten filters name.
pub const PICKS: Read<FilterPick> = read(
    ReadDecl {
        name: "reminder_filters.picks",
        shape: Shape::PagedList,
        sql: "SELECT k.filter_id, k.pick_id, e.title, k.pick_kind = 'tag' AS tag \
              FROM task_filter_pick k CROSS JOIN entity e ON e.id = k.pick_id \
              WHERE k.filter_id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) \
                AND e.deleted_at IS NULL AND (k.filter_id, k.pick_id) > (:a, :b) \
              ORDER BY k.filter_id, k.pick_id LIMIT :n",
        params: cards::IDS,
        reads: &["task_filter_pick"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("filter_id", "a"), asc_id("pick_id", "b")],
    },
    |row| {
        Ok(FilterPick {
            filter: id(row, "filter_id")?,
            id: id(row, "pick_id")?,
            title: row.get("title")?,
            tag: row.get("tag")?,
        })
    },
);

pub const READS: &[ReadDecl] = &[
    BY_DATE.decl,
    BY_PRIORITY.decl,
    BY_NAME.decl,
    COUNTS.decl,
    FILTERS.decl,
    FILTER.decl,
    PICKS.decl,
];
