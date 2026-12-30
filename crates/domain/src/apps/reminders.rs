//! Reminders: tasks, and the lists that hold them.

use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, asc_real, desc_id,
    desc_int, param, read,
};

use super::calendar::{AlertRow, SnoozeRow};
use super::{Item, Trashed, id, instant, instant_or_text, opt_id, opt_instant, trash};

#[derive(Debug, Clone, PartialEq)]
pub struct TaskSummary {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub status: String,
    pub priority: i64,
    pub due: Option<String>,
    pub due_timing: Option<String>,
    pub zone: Option<String>,
    pub scheduled_on: Option<String>,
    pub done_at: Option<String>,
    pub cancelled_at: Option<String>,
    pub rule: Option<String>,
    pub anchor: String,
    pub series_id: Option<String>,
    pub section_id: Option<String>,
    pub starred_at: Option<String>,
    pub position: f64,
    pub at: String,
}

impl TaskSummary {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            status: row.get("status")?,
            priority: row.get("priority")?,
            due: row.get("due")?,
            due_timing: row.get("due_timing")?,
            zone: row.get("zone")?,
            scheduled_on: row.get("scheduled_on")?,
            done_at: opt_instant(row, "done_at")?,
            cancelled_at: opt_instant(row, "cancelled_at")?,
            rule: row.get("rule")?,
            anchor: row.get("anchor")?,
            series_id: opt_id(row, "series_id")?,
            section_id: opt_id(row, "section_id")?,
            starred_at: opt_instant(row, "starred_at")?,
            position: row.get("position")?,
            at: instant_or_text(row, "at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskDetail {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub status: String,
    pub priority: i64,
    pub due: Option<String>,
    pub due_timing: Option<String>,
    pub zone: Option<String>,
    pub scheduled_on: Option<String>,
    pub done_at: Option<String>,
    pub cancelled_at: Option<String>,
    pub rule: Option<String>,
    pub anchor: String,
    pub series_id: Option<String>,
    pub section_id: Option<String>,
    pub url: Option<String>,
    pub location_name: Option<String>,
    pub location_lat: Option<f64>,
    pub location_lon: Option<f64>,
    pub location_radius_m: Option<f64>,
    pub location_proximity: Option<String>,
    pub description: Option<String>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub created_at: String,
}

impl TaskDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            status: row.get("status")?,
            priority: row.get("priority")?,
            due: row.get("due")?,
            due_timing: row.get("due_timing")?,
            zone: row.get("zone")?,
            scheduled_on: row.get("scheduled_on")?,
            done_at: opt_instant(row, "done_at")?,
            cancelled_at: opt_instant(row, "cancelled_at")?,
            rule: row.get("rule")?,
            anchor: row.get("anchor")?,
            series_id: opt_id(row, "series_id")?,
            section_id: opt_id(row, "section_id")?,
            url: row.get("url")?,
            location_name: row.get("location_name")?,
            location_lat: row.get("location_lat")?,
            location_lon: row.get("location_lon")?,
            location_radius_m: row.get("location_radius_m")?,
            location_proximity: row.get("location_proximity")?,
            description: row.get("description")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            created_at: instant(row, "created_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskListRow {
    pub id: String,
    pub title: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

pub const INBOX: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.inbox",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, \
                coalesce(t.due, t.scheduled_on, '') AS at \
              FROM entity e INDEXED BY entity_by_title \
                CROSS JOIN task t ON t.id = e.id \
              WHERE e.kind = 'task' AND t.status = 'open' \
                AND e.deleted_at IS NULL AND e.parent_id IS NULL \
                AND (e.title, e.id) > (:a, :b) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n",
        params: &[],
        reads: &["task", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "a"), asc_id("id", "b")],
    },
    TaskSummary::of,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SmartCounts {
    pub inbox: i64,
    pub today: i64,
    pub scheduled: i64,
    pub all: i64,
    pub starred: i64,
    pub overdue: i64,
    /// Whether any reminder is finished.
    pub done: bool,
}

/// The member's day for [`SMART_COUNTS`]: its civil days, and the instants it starts and ends at.
#[must_use]
pub fn day_args(zone: &centraid_vault::time::FireZone, today: &str) -> Option<crate::read::Args> {
    let tomorrow = crate::civil::shift_day(today, 1)?;
    Some(
        crate::read::Args::new()
            .day("today", today)
            .day("tomorrow", &tomorrow)
            .text("day_start", &crate::civil::day_start(zone, today)?)
            .text("day_end", &crate::civil::day_start(zone, &tomorrow)?),
    )
}

pub const SMART_COUNTS: Read<SmartCounts> = read(
    ReadDecl {
        name: "reminders.smart_counts",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS all_open, \
                ifnull(sum(e.parent_id IS NULL \
                  OR (p.kind = 'task' AND p.parent_id IS NULL)), 0) AS inbox, \
                ifnull(sum(t.due IS NOT NULL), 0) AS scheduled, \
                ifnull(sum(e.starred_at IS NOT NULL), 0) AS starred, \
                ifnull(sum(t.due < iif(t.due_timing = 'zoned', :day_start, :today)), 0) AS overdue, \
                ifnull(sum(t.due < iif(t.due_timing = 'zoned', :day_end, :tomorrow) \
                  OR t.scheduled_on = :today), 0) AS today, \
                EXISTS (SELECT 1 FROM task d INDEXED BY task_by_done \
                  CROSS JOIN entity f ON f.id = d.id \
                  WHERE d.status = 'done' AND d.done_at IS NOT NULL \
                    AND f.deleted_at IS NULL) AS done \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id = t.id \
                LEFT JOIN entity p ON p.id = e.parent_id \
              WHERE t.status = 'open' AND e.deleted_at IS NULL",
        params: &[
            param("today", ParamTy::Day),
            param("tomorrow", ParamTy::Day),
            param("day_start", ParamTy::Text),
            param("day_end", ParamTy::Text),
        ],
        reads: &["task"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(SmartCounts {
            inbox: row.get("inbox")?,
            today: row.get("today")?,
            scheduled: row.get("scheduled")?,
            all: row.get("all_open")?,
            starred: row.get("starred")?,
            overdue: row.get("overdue")?,
            done: row.get("done")?,
        })
    },
);

/// Open tasks and subtasks in one list: what its page has to do.
pub const LIST_OPEN_COUNT: Read<i64> = read(
    ReadDecl {
        name: "reminders.list_open_count",
        shape: Shape::Aggregate,
        sql: "SELECT \
                (SELECT count(*) FROM entity e INDEXED BY entity_by_home \
                   CROSS JOIN task t ON t.id = e.id \
                  WHERE e.parent_id = :list_id AND e.kind = 'task' AND e.deleted_at IS NULL \
                    AND t.status = 'open') + \
                (SELECT count(*) FROM entity p INDEXED BY entity_by_home \
                   CROSS JOIN entity e INDEXED BY entity_by_home \
                     ON e.parent_id = p.id AND e.kind = 'task' \
                   CROSS JOIN task t ON t.id = e.id \
                  WHERE p.parent_id = :list_id AND p.kind = 'task' AND p.deleted_at IS NULL \
                    AND e.deleted_at IS NULL AND t.status = 'open') AS count",
        params: &[param("list_id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

pub const TASK_DUE: Read<Option<String>> = read(
    ReadDecl {
        name: "reminders.task_due",
        shape: Shape::ByKey,
        sql: "SELECT due FROM task WHERE id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["task"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("due"),
);

impl TaskListRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
        })
    }
}

pub const TRASH: Read<Trashed> = trash!("reminders.trash", "'task', 'task_list', 'task_filter'");

pub const TODAY_DUE: Read<Item> = read(
    ReadDecl {
        name: "reminders.today_due",
        shape: Shape::PagedList,
        sql: "SELECT t.id, n.title, t.due AS at \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity n ON n.id = t.id \
              WHERE n.deleted_at IS NULL AND t.status = 'open' \
                AND t.due >= :low AND t.due <= :high \
                AND (t.due, t.id) > (:a, :b) \
                AND ((t.due_timing = 'zoned' AND t.due >= :from AND t.due < :to) \
                  OR (t.due_timing = 'floating' AND t.due >= :floating_from AND t.due <= :floating_to) \
                  OR (t.due_timing = 'all-day' AND t.due = :day)) \
              ORDER BY t.due ASC, t.id ASC LIMIT :n",
        params: &[
            param("day", ParamTy::Day),
            param("from", ParamTy::Text),
            param("to", ParamTy::Text),
            param("floating_from", ParamTy::Text),
            param("floating_to", ParamTy::Text),
            param("low", ParamTy::Text),
            param("high", ParamTy::Text),
        ],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    Item::of,
);

pub const TODAY_SCHEDULED: Read<Item> = read(
    ReadDecl {
        name: "reminders.today_scheduled",
        shape: Shape::PagedList,
        sql: "SELECT t.id, n.title, ifnull(t.due, '') AS at \
              FROM task t INDEXED BY task_by_scheduled CROSS JOIN entity n ON n.id = t.id \
              WHERE n.deleted_at IS NULL AND t.status = 'open' \
                AND t.scheduled_on = :day AND t.id > :a \
              ORDER BY t.id ASC LIMIT :n",
        params: &[param("day", ParamTy::Day)],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "a")],
    },
    Item::of,
);

pub const TODAY_OPEN_DUE: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.today_open_due",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, t.due AS at \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'open' AND t.due < max(:day_end, :tomorrow) AND e.deleted_at IS NULL \
                AND t.due < iif(t.due_timing = 'zoned', :day_end, :tomorrow) \
                AND (t.due, t.id) > (:a, :b) \
              ORDER BY t.due ASC, t.id ASC LIMIT :n",
        params: &[
            param("tomorrow", ParamTy::Day),
            param("day_end", ParamTy::Text),
        ],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const TODAY_PLANNED: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.today_planned",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, ifnull(t.due, '') AS at \
              FROM task t INDEXED BY task_by_scheduled CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'open' AND t.scheduled_on = :day AND e.deleted_at IS NULL \
                AND (t.due IS NULL OR t.due >= iif(t.due_timing = 'zoned', :day_end, :tomorrow)) \
                AND t.id > :a \
              ORDER BY t.id ASC LIMIT :n",
        params: &[
            param("day", ParamTy::Day),
            param("tomorrow", ParamTy::Day),
            param("day_end", ParamTy::Text),
        ],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "a")],
    },
    TaskSummary::of,
);

/// Money shows open reminders bearing the member-visible #bill tag. Walk the tag,
/// not the entire reminder collection, then order the resulting bills by due date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bill {
    pub id: String,
    pub title: String,
    pub due: Option<String>,
    pub description: Option<String>,
    pub alert: bool,
}

pub const OPEN_BILLS: Read<Bill> = read(
    ReadDecl {
        name: "reminders.open_bills",
        shape: Shape::PagedList,
        sql: "SELECT x.from_id AS id, e.title, t.due, t.description, \
                     EXISTS (SELECT 1 FROM reminder r WHERE r.entity_id = x.from_id) AS alert \
                FROM edge x INDEXED BY edge_reverse \
                CROSS JOIN task t ON t.id = x.from_id CROSS JOIN entity e ON e.id = t.id \
               WHERE x.to_id = (SELECT g.id FROM grouping g JOIN entity label ON label.id = g.id \
                    WHERE g.kind = 'tag' AND g.key = 'bill' AND label.deleted_at IS NULL) \
                 AND x.rel = 'tagged' AND x.from_id < :before_id \
                 AND e.deleted_at IS NULL AND t.status = 'open' \
               ORDER BY x.from_id DESC LIMIT :n",
        params: &[],
        reads: &["edge", "task", "reminder"],
        across: &["grouping", "entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "before_id")],
    },
    |row| {
        Ok(Bill {
            id: id(row, "id")?,
            title: row.get("title")?,
            due: row.get("due")?,
            description: row.get("description")?,
            alert: row.get::<_, i64>("alert")? != 0,
        })
    },
);

pub const OPEN_BY_DUE: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.open_by_due",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, t.due AS at \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'open' AND t.due IS NOT NULL AND e.deleted_at IS NULL \
                AND (t.due, t.id) > (:a, :b) \
              ORDER BY t.due ASC, t.id ASC LIMIT :n",
        params: &[],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const DONE_WINDOW: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.done_window",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, t.due AS at \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'done' AND t.due >= :low AND t.due < :high AND e.deleted_at IS NULL \
                AND (t.due, t.id) > (:a, :b) \
              ORDER BY t.due ASC, t.id ASC LIMIT :n",
        params: &[param("low", ParamTy::Text), param("high", ParamTy::Text)],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const OPEN_WINDOW: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.open_window",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, t.due AS at \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'open' AND t.rule IS NULL AND t.due >= :low AND t.due < :high AND e.deleted_at IS NULL \
                AND (t.due, t.id) > (:a, :b) \
              ORDER BY t.due ASC, t.id ASC LIMIT :n",
        params: &[param("low", ParamTy::Text), param("high", ParamTy::Text)],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const OPEN_RULES: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.open_rules",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, t.due AS at \
              FROM task t INDEXED BY task_open_rules CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'open' AND t.due IS NOT NULL AND t.rule IS NOT NULL AND e.deleted_at IS NULL \
                AND (t.due, t.id) > (:a, :b) \
              ORDER BY t.due ASC, t.id ASC LIMIT :n",
        params: &[],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const OPEN_UNDATED: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.open_undated",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, '' AS at \
              FROM task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'open' AND t.due IS NULL AND e.deleted_at IS NULL \
                AND t.id > :a \
              ORDER BY t.id ASC LIMIT :n",
        params: &[],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "a")],
    },
    TaskSummary::of,
);

pub const COMPLETED: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.completed",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, t.done_at AS at \
              FROM task t INDEXED BY task_by_done CROSS JOIN entity e ON e.id = t.id \
              WHERE t.status = 'done' AND t.done_at IS NOT NULL AND e.deleted_at IS NULL \
                AND (t.done_at, t.id) < (:a, :b) \
              ORDER BY t.done_at DESC, t.id DESC LIMIT :n",
        params: &[],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const STARRED: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.starred",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, e.starred_at AS at \
              FROM entity e INDEXED BY entity_starred JOIN task t ON t.id = e.id \
              WHERE e.kind = 'task' AND e.starred_at IS NOT NULL AND e.deleted_at IS NULL \
                AND (e.starred_at, e.id) < (:a, :b) \
              ORDER BY e.starred_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    TaskSummary::of,
);

pub const IN_LIST: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.in_list",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, e.updated_at AS at \
              FROM entity e INDEXED BY entity_by_home JOIN task t ON t.id = e.id \
              WHERE e.parent_id = :list_id AND e.kind = 'task' AND e.deleted_at IS NULL \
                AND t.status = 'open' AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("list_id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    TaskSummary::of,
);

/// A list's completed tasks, apart from its open ones (the "N completed · Show · Clear" foot).
pub const IN_LIST_DONE: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.in_list_done",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, e.updated_at AS at \
              FROM entity e INDEXED BY entity_by_home JOIN task t ON t.id = e.id \
              WHERE e.parent_id = :list_id AND e.kind = 'task' AND e.deleted_at IS NULL \
                AND t.status = 'done' AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("list_id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    TaskSummary::of,
);

/// Completed tasks in one list: the count at its foot.
pub const LIST_DONE_COUNT: Read<i64> = read(
    ReadDecl {
        name: "reminders.list_done_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM entity e INDEXED BY entity_by_home \
                CROSS JOIN task t ON t.id = e.id \
              WHERE e.parent_id = :list_id AND e.kind = 'task' AND e.deleted_at IS NULL \
                AND t.status = 'done'",
        params: &[param("list_id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

/// The subtasks of the parents already loaded on a list, grouped by parent.
pub const LIST_SUBTASKS: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.list_subtasks",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, e.updated_at AS at \
              FROM entity e INDEXED BY entity_by_home CROSS JOIN task t ON t.id = e.id \
              WHERE e.parent_id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) \
                AND e.kind = 'task' AND e.deleted_at IS NULL \
                AND (e.parent_id, e.updated_at, e.id) > (:after_task, :after_at, :after_id) \
              ORDER BY e.parent_id, e.updated_at, e.id LIMIT :n",
        params: super::cards::IDS,
        reads: &["task"],
        across: &["entity"],
        bound: 200,
        cursor: &[
            asc_id("parent_id", "after_task"),
            asc_int("at", "after_at"),
            asc_id("id", "after_id"),
        ],
    },
    TaskSummary::of,
);

/// What a task is about and tagged with: the "@ person" and "#tag" of its meta line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskMark {
    pub task: String,
    pub kind: String,
    pub title: String,
}

impl TaskMark {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            task: id(row, "task")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    }
}

/// The marks of up to [`super::cards::BATCH`] tasks, for [`super::cards::args`].
pub const TASK_MARKS: Read<TaskMark> = read(
    ReadDecl {
        name: "reminders.task_marks",
        shape: Shape::PagedList,
        sql: "SELECT x.from_id AS task, x.rel, x.to_id, e.kind AS kind, e.title AS title FROM edge x \
                JOIN entity e ON e.id = x.to_id \
              WHERE x.from_id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) \
                AND x.rel IN ('about', 'tagged') \
                AND e.kind IN ('person', 'tag') AND e.deleted_at IS NULL \
              AND (x.from_id, x.rel, x.to_id) > (:after_task, :after_rel, :after_id) \
              ORDER BY x.from_id, x.rel, x.to_id LIMIT :n",
        params: super::cards::IDS,
        reads: &["edge"],
        across: &["entity"],
        bound: 100,
        cursor: &[
            asc_id("task", "after_task"),
            asc("rel", "after_rel"),
            asc_id("to_id", "after_id"),
        ],
    },
    TaskMark::of,
);

pub const SUBTASKS: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.subtasks",
        shape: Shape::PagedList,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, e.updated_at AS at \
              FROM entity e INDEXED BY entity_by_home JOIN task t ON t.id = e.id \
              WHERE e.parent_id = :task_id AND e.kind = 'task' AND e.deleted_at IS NULL \
              AND (e.updated_at, e.id) < (:before_at, :before_id) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("task_id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: 100,
        cursor: &[desc_int("at", "before_at"), desc_id("id", "before_id")],
    },
    TaskSummary::of,
);

pub const SERIES: Read<TaskSummary> = read(
    ReadDecl {
        name: "reminders.series",
        shape: Shape::BoundedChild,
        sql: "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, \
                t.zone, t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, t.position, e.starred_at, ifnull(t.due, '') AS at \
              FROM task t INDEXED BY task_by_series JOIN entity e ON e.id = t.id \
              WHERE t.series_id = :series_id AND e.deleted_at IS NULL \
              ORDER BY t.due ASC, t.id ASC LIMIT 51",
        params: &[param("series_id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    TaskSummary::of,
);

pub const BY_ID: Read<TaskDetail> = read(
    ReadDecl {
        name: "reminders.by_id",
        shape: Shape::ByKey,
        sql: "SELECT task.id AS id, entity.title AS title, entity.parent_id AS parent_id, \
                task.status AS status, task.priority AS priority, task.due AS due, \
                task.due_timing AS due_timing, task.zone AS zone, \
                task.scheduled_on AS scheduled_on, task.done_at AS done_at, \
                task.cancelled_at AS cancelled_at, \
                task.rule AS rule, task.anchor AS anchor, task.series_id AS series_id, \
                task.section_id AS section_id, \
                task.url AS url, task.location_name AS location_name, \
                task.location_lat AS location_lat, task.location_lon AS location_lon, \
                task.location_radius_m AS location_radius_m, \
                task.location_proximity AS location_proximity, task.description AS description, \
                entity.starred_at AS starred_at, entity.arrived_via AS arrived_via, \
                entity.arrived_label AS arrived_label, entity.created_at AS created_at \
              FROM task JOIN entity ON entity.id = task.id \
              WHERE task.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["task"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    TaskDetail::of,
);

/// A heading inside a task list (O-13).
#[derive(Debug, Clone, PartialEq)]
pub struct SectionRow {
    pub id: String,
    pub title: String,
    pub position: f64,
}

impl SectionRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            position: row.get("position")?,
        })
    }
}

/// A list's sections, in their order.
pub const SECTIONS: Read<SectionRow> = read(
    ReadDecl {
        name: "reminders.sections",
        shape: Shape::PagedList,
        sql: "SELECT id, title, position FROM task_section INDEXED BY task_section_by_list \
              WHERE list_id = :list_id AND (position, id) > (:after_position, :after_id) \
              ORDER BY position ASC, id ASC LIMIT :n",
        params: &[param("list_id", ParamTy::Id)],
        reads: &["task_section"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc_real("position", "after_position"),
            asc_id("id", "after_id"),
        ],
    },
    SectionRow::of,
);

pub const LISTS: Read<TaskListRow> = read(
    ReadDecl {
        name: "reminders.lists",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.color, c.icon \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'task_list' AND e.deleted_at IS NULL AND c.id > :a \
              ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &[],
        across: &["grouping", "entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "a")],
    },
    TaskListRow::of,
);

/// A list and how many open reminders and subtasks it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskListOpen {
    pub list: TaskListRow,
    pub open: i64,
}

pub const LISTS_OPEN: Read<TaskListOpen> = read(
    ReadDecl {
        name: "reminders.lists_open",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.color, c.icon, \
                (SELECT count(*) FROM entity h INDEXED BY entity_by_home \
                   CROSS JOIN task t ON t.id = h.id \
                  WHERE h.parent_id = c.id AND h.kind = 'task' AND h.deleted_at IS NULL \
                    AND t.status = 'open') + \
                (SELECT count(*) FROM entity p INDEXED BY entity_by_home \
                   CROSS JOIN entity h INDEXED BY entity_by_home \
                     ON h.parent_id = p.id AND h.kind = 'task' \
                   CROSS JOIN task t ON t.id = h.id \
                  WHERE p.parent_id = c.id AND p.kind = 'task' AND p.deleted_at IS NULL \
                    AND h.deleted_at IS NULL AND t.status = 'open') AS open \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'task_list' AND e.deleted_at IS NULL AND c.id > :a \
              ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &["task"],
        across: &["grouping", "entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "a")],
    },
    |row| {
        Ok(TaskListOpen {
            list: TaskListRow::of(row)?,
            open: row.get("open")?,
        })
    },
);

pub const LIST_BY_ID: Read<TaskListRow> = read(
    ReadDecl {
        name: "reminders.list_by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id AS id, entity.title AS title, grouping.color AS color, \
                grouping.icon AS icon \
              FROM entity CROSS JOIN grouping INDEXED BY sqlite_autoindex_grouping_1 \
                ON grouping.id = entity.id \
              WHERE entity.id = :id AND entity.kind = 'task_list' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &[],
        across: &["grouping", "entity"],
        bound: 1,
        cursor: &[],
    },
    TaskListRow::of,
);

pub const REMINDERS: Read<AlertRow> = read(
    ReadDecl {
        name: "reminders.reminders",
        shape: Shape::BoundedChild,
        sql: "SELECT id, offset_min FROM reminder \
              WHERE entity_id = :task_id AND ifnull(date_id, x'') = x'' AND ifnull(field_id, x'') = x'' \
              ORDER BY offset_min ASC LIMIT 21",
        params: &[param("task_id", ParamTy::Id)],
        reads: &["reminder"],
        across: &[],
        bound: 20,
        cursor: &[],
    },
    AlertRow::of,
);

pub const SNOOZE: Read<SnoozeRow> = read(
    ReadDecl {
        name: "reminders.snooze",
        shape: Shape::BoundedChild,
        sql: "SELECT snoozed_until AS until FROM reminder \
              WHERE entity_id = :id AND ifnull(date_id, x'') = x'' AND ifnull(field_id, x'') = x'' \
                AND snoozed_until IS NOT NULL LIMIT 17",
        params: &[param("id", ParamTy::Id)],
        reads: &["reminder"],
        across: &[],
        bound: 16,
        cursor: &[],
    },
    SnoozeRow::of,
);

pub const READS: &[ReadDecl] = &[
    TRASH.decl,
    TODAY_DUE.decl,
    TODAY_SCHEDULED.decl,
    TODAY_OPEN_DUE.decl,
    TODAY_PLANNED.decl,
    OPEN_BY_DUE.decl,
    OPEN_BILLS.decl,
    DONE_WINDOW.decl,
    OPEN_WINDOW.decl,
    OPEN_RULES.decl,
    OPEN_UNDATED.decl,
    INBOX.decl,
    SMART_COUNTS.decl,
    LIST_OPEN_COUNT.decl,
    COMPLETED.decl,
    STARRED.decl,
    IN_LIST.decl,
    IN_LIST_DONE.decl,
    LIST_DONE_COUNT.decl,
    LIST_SUBTASKS.decl,
    TASK_MARKS.decl,
    SUBTASKS.decl,
    SERIES.decl,
    BY_ID.decl,
    LISTS.decl,
    LISTS_OPEN.decl,
    LIST_BY_ID.decl,
    SECTIONS.decl,
    REMINDERS.decl,
    SNOOZE.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        "task",
        "reminders",
        "task",
        "tasks",
        Trash::Listed("reminders.trash"),
    )
    .sits_in(&["task_list", "task"])
    .takes_captures()
    .holds(&["task", "photo", "document"], &["entity.held_counts"])
    .footers(&[
        Footer::Attachments,
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
        Footer::Says,
    ])
    .exports(Export::File {
        header: "centraid.tasks.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        "task_list",
        "reminders",
        "task list",
        "task lists",
        Trash::Listed("reminders.trash"),
    )
    .holds(&["task"], &["entity.held_counts"])
    .exports(Export::Within("task")),
    KindDecl::new(
        "task_filter",
        "reminders",
        "filter",
        "filters",
        Trash::Listed("reminders.trash"),
    ),
];
