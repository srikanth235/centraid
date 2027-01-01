//! Health: workouts and readings.

pub mod cycle;
pub mod food;
pub mod gym;
pub mod medicine;
pub mod water;

use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, desc_id, desc_int, param, read};

use super::{Trashed, id, instant, opt_id, opt_instant, trash};

#[derive(Debug, Clone, PartialEq)]
pub struct DayTotalRow {
    pub day: String,
    pub metric: String,
    pub value: f64,
    pub origin_id: Option<String>,
    pub stated: Option<f64>,
    /// True only when the displayed figure comes from the store, not a manual override.
    pub from_store: bool,
    pub unit: String,
}

impl DayTotalRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            day: row.get("day")?,
            metric: row.get("metric")?,
            value: row.get("value")?,
            origin_id: opt_id(row, "origin_id")?,
            stated: row.get("stated")?,
            from_store: row.get("from_store")?,
            unit: row.get("unit")?,
        })
    }
}

/// The middle half of a person's observed daily values over the prior 28 completed local days.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypicalRange {
    pub lower: f64,
    pub upper: f64,
    /// The middle day, for a single-value "Typical 520".
    pub median: f64,
    pub observed_days: usize,
}

/// Calculate a local-day typical range. `today` and the observation days must already be in the
/// person's local `YYYY-MM-DD` calendar. No-data days are absent and do not count toward the
/// seven-day minimum. The current day and observations outside the prior 28-day window are ignored.
#[must_use]
pub fn typical_range(today: &str, observations: &[(String, f64)]) -> Option<TypicalRange> {
    let first_day = crate::civil::shift_day(today, -28)?;
    let mut by_day = std::collections::BTreeMap::new();
    for (day, value) in observations
        .iter()
        .filter(|(day, _value)| day.as_str() >= first_day.as_str() && day.as_str() < today)
        .filter(|(_, value)| value.is_finite())
    {
        by_day.entry(day.as_str()).or_insert(*value);
    }
    let mut values: Vec<f64> = by_day.into_values().collect();
    if values.len() < 7 {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(TypicalRange {
        lower: percentile(&values, 0.25),
        upper: percentile(&values, 0.75),
        median: percentile(&values, 0.5),
        observed_days: values.len(),
    })
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let index = (sorted.len() - 1) as f64 * fraction;
    let lower = index.floor() as usize;
    let upper = index.ceil() as usize;
    let weight = index - lower as f64;
    sorted[lower] * (1.0 - weight) + sorted[upper] * weight
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkoutSummary {
    pub id: String,
    pub title: String,
    pub type_id: String,
    pub kind: String,
    pub starts: String,
    pub ends: Option<String>,
    pub offset_min: Option<i64>,
    pub moving_s: Option<i64>,
    pub distance_m: Option<f64>,
    pub energy_kcal: Option<f64>,
    pub heart_bpm: Option<i64>,
    pub climb_m: Option<f64>,
    pub starred_at: Option<String>,
}

impl WorkoutSummary {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            type_id: id(row, "type_id")?,
            kind: row.get("kind")?,
            starts: instant(row, "starts")?,
            ends: opt_instant(row, "ends")?,
            offset_min: row.get("offset_min")?,
            moving_s: row.get("moving_s")?,
            distance_m: row.get("distance_m")?,
            energy_kcal: row.get("energy_kcal")?,
            heart_bpm: row.get("heart_bpm")?,
            climb_m: row.get("climb_m")?,
            starred_at: opt_instant(row, "starred_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkoutDetail {
    pub id: String,
    pub title: String,
    pub type_id: String,
    pub kind: String,
    pub starts: String,
    pub ends: Option<String>,
    pub offset_min: Option<i64>,
    pub place_id: Option<String>,
    pub recorded_by: Option<String>,
    pub moving_s: Option<i64>,
    pub distance_m: Option<f64>,
    pub energy_kcal: Option<f64>,
    pub heart_bpm: Option<i64>,
    pub climb_m: Option<f64>,
    pub notes: Option<String>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub updated_at: String,
}

impl WorkoutDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            type_id: id(row, "type_id")?,
            kind: row.get("kind")?,
            starts: instant(row, "starts")?,
            ends: opt_instant(row, "ends")?,
            offset_min: row.get("offset_min")?,
            place_id: opt_id(row, "place_id")?,
            recorded_by: row.get("recorded_by")?,
            moving_s: row.get("moving_s")?,
            distance_m: row.get("distance_m")?,
            energy_kcal: row.get("energy_kcal")?,
            heart_bpm: row.get("heart_bpm")?,
            climb_m: row.get("climb_m")?,
            notes: row.get("notes")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            updated_at: instant(row, "updated_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadingRow {
    pub id: String,
    pub metric: String,
    pub at: String,
    pub offset_min: Option<i64>,
    pub sleep_on: Option<String>,
    pub value: f64,
    pub value2: Option<f64>,
    pub context: Option<String>,
    pub unit: String,
}

impl ReadingRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            metric: row.get("metric")?,
            at: instant(row, "at")?,
            offset_min: row.get("offset_min")?,
            sleep_on: row.get("sleep_on")?,
            value: row.get("value")?,
            value2: row.get("value2")?,
            context: row.get("context")?,
            unit: row.get("unit")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadingDetail {
    pub id: String,
    pub person_id: String,
    pub metric: String,
    pub at: String,
    pub offset_min: Option<i64>,
    pub sleep_on: Option<String>,
    pub value: f64,
    pub value2: Option<f64>,
    pub context: Option<String>,
    pub unit: String,
    pub has_value2: bool,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub updated_at: String,
}

impl ReadingDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            person_id: id(row, "person_id")?,
            metric: row.get("metric")?,
            at: instant(row, "at")?,
            offset_min: row.get("offset_min")?,
            sleep_on: row.get("sleep_on")?,
            value: row.get("value")?,
            value2: row.get("value2")?,
            context: row.get("context")?,
            unit: row.get("unit")?,
            has_value2: row.get::<_, i64>("has_value2")? != 0,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            updated_at: instant(row, "updated_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkoutKindRow {
    pub id: String,
    pub key: String,
    pub title: String,
}

impl WorkoutKindRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            key: row.get("key")?,
            title: row.get("title")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkoutKindUse {
    pub id: String,
    pub title: String,
    pub workouts: i64,
    pub used: i64,
}

impl WorkoutKindUse {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            workouts: row.get("workouts")?,
            used: row.get("used")?,
        })
    }
}

pub const DAY_TOTALS: Read<DayTotalRow> = read(
    ReadDecl {
        name: "health.day_totals",
        shape: Shape::BoundedChild,
        sql: "SELECT m.day, m.metric, m.value, m.origin_id, m.stated_value AS stated, hm.unit, \
                     m.manual_value IS NULL AND m.stated_value IS NOT NULL AS from_store \
              FROM measurement m JOIN health_metric hm ON hm.code = m.metric \
              WHERE m.person_id = :person AND m.day = :day \
              ORDER BY m.metric ASC LIMIT 21",
        params: &[param("person", ParamTy::Id), param("day", ParamTy::Day)],
        reads: &["measurement", "health_metric"],
        across: &[],
        bound: 20,
        cursor: &[],
    },
    DayTotalRow::of,
);

pub const METRIC_TREND: Read<DayTotalRow> = read(
    ReadDecl {
        name: "health.metric_trend",
        shape: Shape::BoundedChild,
        sql: "SELECT m.day, m.metric, m.value, m.origin_id, m.stated_value AS stated, hm.unit, \
                     m.manual_value IS NULL AND m.stated_value IS NOT NULL AS from_store \
              FROM measurement m INDEXED BY measurement_by_metric \
              JOIN health_metric hm ON hm.code = m.metric \
              WHERE m.metric = :metric AND m.person_id = :person \
                AND m.day >= :from_day AND m.day <= :to_day \
              ORDER BY m.day ASC LIMIT 91",
        params: &[
            param("metric", ParamTy::Text),
            param("person", ParamTy::Id),
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
        ],
        reads: &["measurement", "health_metric"],
        across: &[],
        bound: 90,
        cursor: &[],
    },
    DayTotalRow::of,
);

/// One metric's days between two civil days, inclusive: their sum and how many there were.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricSpan {
    pub total: f64,
    pub days: i64,
    /// At least one day's figure depends on the store.
    pub includes_store: bool,
}

pub const METRIC_SPAN: Read<MetricSpan> = read(
    ReadDecl {
        name: "health.metric_span",
        shape: Shape::Aggregate,
        sql: "SELECT coalesce(sum(m.value), 0.0) AS total, count(*) AS days, \
                     coalesce(max(m.manual_value IS NULL AND m.stated_value IS NOT NULL), 0) AS includes_store \
              FROM measurement m INDEXED BY measurement_by_metric \
              WHERE m.metric = :metric AND m.person_id = :person \
                AND m.day >= :from_day AND m.day <= :to_day",
        params: &[
            param("metric", ParamTy::Text),
            param("person", ParamTy::Id),
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
        ],
        reads: &["measurement"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(MetricSpan {
            total: row.get("total")?,
            days: row.get("days")?,
            includes_store: row.get("includes_store")?,
        })
    },
);

/// One metric over the twelve months up to `to_day`'s, the newest first: each month's sum and how
/// many days it has.
pub type MetricMonths = [(f64, i64); 12];

macro_rules! metric_months {
    ($($back:literal),+) => {
        concat!($(
            ", SUM(m.value) FILTER (WHERE m.day >= date(:to_day,'start of month','-", $back,
            " months') AND m.day < date(:to_day,'start of month','-", $back,
            " months','+1 month')), COUNT(*) FILTER (WHERE m.day >= date(:to_day,'start of month','-",
            $back, " months') AND m.day < date(:to_day,'start of month','-", $back,
            " months','+1 month'))"
        ),+)
    };
}

pub const METRIC_MONTHS: Read<MetricMonths> = read(
    ReadDecl {
        name: "health.metric_months",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT COUNT(*)",
            metric_months!(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11),
            " FROM measurement m INDEXED BY measurement_by_metric \
              WHERE m.metric = :metric AND m.person_id = :person \
                AND m.day >= date(:to_day,'start of month','-11 months') AND m.day <= :to_day"
        ),
        params: &[
            param("metric", ParamTy::Text),
            param("person", ParamTy::Id),
            param("to_day", ParamTy::Day),
        ],
        reads: &["measurement"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        let mut months = [(0.0, 0); 12];
        for (back, month) in months.iter_mut().enumerate() {
            let sum: Option<f64> = row.get(1 + 2 * back)?;
            *month = (sum.unwrap_or(0.0), row.get(2 + 2 * back)?);
        }
        Ok(months)
    },
);

pub const WORKOUTS: Read<WorkoutSummary> = read(
    ReadDecl {
        name: "health.workouts",
        shape: Shape::PagedList,
        sql: "SELECT w.id, e.title, w.type_id, te.title AS kind, w.starts, w.ends, w.offset_min, \
                     w.moving_s, w.distance_m, w.energy_kcal, w.heart_bpm, w.climb_m, e.starred_at \
              FROM activity w INDEXED BY activity_by_start \
              JOIN entity e ON e.id = w.id \
              JOIN entity te ON te.id = w.type_id \
              WHERE w.kind = 'workout' AND e.deleted_at IS NULL AND (w.starts, w.id) < (:a, :b) \
              ORDER BY w.starts DESC, w.id DESC LIMIT :n",
        params: &[],
        reads: &["activity"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("starts", "a"), desc_id("id", "b")],
    },
    WorkoutSummary::of,
);

/// [`WORKOUTS`] of the kinds in `kinds` (their keys, a line break around each; empty for every
/// kind), only the starred ones when `starred_only` is 1.
pub const WORKOUTS_FILTERED: Read<WorkoutSummary> = read(
    ReadDecl {
        name: "health.workouts_filtered",
        shape: Shape::PagedList,
        sql: "SELECT w.id, e.title, w.type_id, te.title AS kind, w.starts, w.ends, w.offset_min, \
                     w.moving_s, w.distance_m, w.energy_kcal, w.heart_bpm, w.climb_m, e.starred_at \
              FROM activity w INDEXED BY activity_by_start \
              JOIN entity e ON e.id = w.id \
              JOIN entity te ON te.id = w.type_id \
              JOIN grouping k ON k.id = w.type_id \
              WHERE w.kind = 'workout' AND e.deleted_at IS NULL \
                AND (:kinds = '' OR instr(:kinds, char(10) || k.key || char(10)) > 0) \
                AND (:starred_only = 0 OR e.starred_at IS NOT NULL) \
                AND (w.starts, w.id) < (:a, :b) \
              ORDER BY w.starts DESC, w.id DESC LIMIT :n",
        params: &[
            param("kinds", ParamTy::Text),
            param("starred_only", ParamTy::Int),
        ],
        reads: &["activity"],
        across: &["entity", "grouping"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("starts", "a"), desc_id("id", "b")],
    },
    WorkoutSummary::of,
);

pub const WORKOUTS_IN_RANGE: Read<WorkoutSummary> = read(
    ReadDecl {
        name: "health.workouts_in_range",
        shape: Shape::PagedList,
        sql: "SELECT w.id, e.title, w.type_id, te.title AS kind, w.starts, w.ends, w.offset_min, \
                     w.moving_s, w.distance_m, w.energy_kcal, w.heart_bpm, w.climb_m, e.starred_at \
              FROM activity w INDEXED BY activity_by_start \
              JOIN entity e ON e.id = w.id \
              JOIN entity te ON te.id = w.type_id \
              WHERE w.kind = 'workout' AND e.deleted_at IS NULL AND w.starts >= :from_iso AND w.starts < :to_iso \
                AND (w.starts, w.id) < (:a, :b) \
              ORDER BY w.starts DESC, w.id DESC LIMIT :n",
        params: &[
            param("from_iso", ParamTy::Int),
            param("to_iso", ParamTy::Int),
        ],
        reads: &["activity"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("starts", "a"), desc_id("id", "b")],
    },
    WorkoutSummary::of,
);

pub const WORKOUT_BY_ID: Read<WorkoutDetail> = read(
    ReadDecl {
        name: "health.workout_by_id",
        shape: Shape::ByKey,
        sql: "SELECT activity.id, entity.title, activity.type_id, (SELECT title FROM entity WHERE id = activity.type_id) AS kind, activity.starts, activity.ends, activity.offset_min, \
                     activity.place_id, activity.recorded_by, activity.moving_s, activity.distance_m, \
                     activity.energy_kcal, activity.heart_bpm, activity.climb_m, activity.notes, \
                     entity.starred_at, entity.arrived_via, entity.arrived_label, entity.updated_at \
              FROM activity JOIN entity ON entity.id = activity.id \
              WHERE activity.kind = 'workout' AND activity.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["activity"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    WorkoutDetail::of,
);

/// What a workout is named from, trashed or not.
pub const WORKOUT_NAMING: Read<WorkoutNaming> = read(
    ReadDecl {
        name: "health.workout_naming",
        shape: Shape::ByKey,
        sql: "SELECT entity.title AS title, (SELECT title FROM entity WHERE id = activity.type_id) AS kind, activity.starts AS starts, \
                     activity.offset_min AS offset_min \
              FROM activity JOIN entity ON entity.id = activity.id \
              WHERE activity.kind = 'workout' AND activity.id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["activity"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    WorkoutNaming::of,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkoutNaming {
    pub title: String,
    pub kind: String,
    pub starts: String,
    pub offset_min: Option<i64>,
}

impl WorkoutNaming {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            title: row.get("title")?,
            kind: row.get("kind")?,
            starts: instant(row, "starts")?,
            offset_min: row.get("offset_min")?,
        })
    }
}

pub const READINGS_BY_METRIC: Read<ReadingRow> = read(
    ReadDecl {
        name: "health.readings_by_metric",
        shape: Shape::PagedList,
        sql: "SELECT r.id, r.metric, r.at, r.offset_min, r.sleep_on, r.value, r.value2, r.context, hm.unit \
              FROM reading r INDEXED BY reading_by_person \
              JOIN entity e ON e.id = r.id \
              JOIN health_metric hm ON hm.code = r.metric \
              WHERE r.person_id = :person AND r.metric = :metric \
                AND e.deleted_at IS NULL AND (r.at, r.id) < (:a, :b) \
              ORDER BY r.at DESC, r.id DESC LIMIT :n",
        params: &[param("person", ParamTy::Id), param("metric", ParamTy::Text)],
        reads: &["reading", "health_metric"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    ReadingRow::of,
);

pub const LATEST_READING: Read<ReadingRow> = read(
    ReadDecl {
        name: "health.latest_reading",
        shape: Shape::PagedList,
        sql: "SELECT r.id, r.metric, r.at, r.offset_min, r.sleep_on, r.value, r.value2, r.context, hm.unit \
              FROM reading r INDEXED BY reading_by_person \
              JOIN entity e ON e.id = r.id \
              JOIN health_metric hm ON hm.code = r.metric \
              WHERE r.person_id = :person AND r.metric = :metric \
                AND e.deleted_at IS NULL AND (r.at, r.id) < (:a, :b) \
              ORDER BY r.at DESC, r.id DESC LIMIT :n",
        params: &[param("person", ParamTy::Id), param("metric", ParamTy::Text)],
        reads: &["reading", "health_metric"],
        across: &["entity"],
        bound: 1,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    ReadingRow::of,
);

pub const READING_MEAN: Read<Option<f64>> = read(
    ReadDecl {
        name: "health.reading_mean",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS observations, avg(r.value) AS mean \
              FROM reading r INDEXED BY reading_by_person CROSS JOIN entity e ON e.id = r.id \
              WHERE r.person_id = :person AND r.metric = :metric AND e.deleted_at IS NULL \
                AND r.at >= :low AND r.at < :high",
        params: &[
            param("person", ParamTy::Id),
            param("metric", ParamTy::Text),
            param("low", ParamTy::Int),
            param("high", ParamTy::Int),
        ],
        reads: &["reading"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("mean"),
);

pub const READING_BY_ID: Read<ReadingDetail> = read(
    ReadDecl {
        name: "health.reading_by_id",
        shape: Shape::ByKey,
        sql: "SELECT reading.id, reading.person_id, reading.metric, reading.at, reading.offset_min, reading.sleep_on, \
                     reading.value, reading.value2, reading.context, health_metric.unit, health_metric.has_value2, \
                     entity.arrived_via, entity.arrived_label, entity.updated_at \
              FROM reading \
              JOIN entity ON entity.id = reading.id \
              JOIN health_metric ON health_metric.code = reading.metric \
              WHERE reading.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["reading", "health_metric"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    ReadingDetail::of,
);

/// What a trashed reading or workout is called by: its value, or its kind and time of day.
#[derive(Debug, Clone, PartialEq)]
pub struct TrashedHealth {
    pub id: String,
    pub entity_kind: String,
    pub title: String,
    pub metric: Option<String>,
    pub value: Option<f64>,
    pub value2: Option<f64>,
    pub unit: Option<String>,
    pub kind: Option<String>,
    pub starts: Option<String>,
    pub offset_min: Option<i64>,
    pub deleted_at: String,
    pub n: i64,
}

impl TrashedHealth {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            entity_kind: row.get("entity_kind")?,
            title: row.get("title")?,
            metric: row.get("metric")?,
            value: row.get("value")?,
            value2: row.get("value2")?,
            unit: row.get("unit")?,
            kind: row.get("kind")?,
            starts: opt_instant(row, "starts")?,
            offset_min: row.get("offset_min")?,
            deleted_at: instant(row, "deleted_at")?,
            n: row.get("n")?,
        })
    }
}

/// Health's trash in its own order, so one read names a page of it.
pub const TRASH_NAMES: Read<TrashedHealth> = read(
    ReadDecl {
        name: "health.trash_names",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.kind AS entity_kind, coalesce(c.day, e.title) AS title, r.metric, r.value, r.value2, m.unit, k.title AS kind, \
                     a.starts, a.offset_min, e.deleted_at, e.n \
              FROM entity e INDEXED BY entity_trashed \
              LEFT JOIN reading r ON r.id = e.id LEFT JOIN health_metric m ON m.code = r.metric \
              LEFT JOIN cycle_day c INDEXED BY sqlite_autoindex_cycle_day_1 ON c.id = e.id \
              LEFT JOIN activity a ON a.id = e.id LEFT JOIN entity k ON k.id = a.type_id \
              WHERE e.deleted_at IS NOT NULL AND e.trashed_by IS NULL \
                AND e.kind IN ('reading', 'food_entry', 'cycle_day', 'medicine', 'workout') AND (e.deleted_at, e.n) < (:a, :b) \
              ORDER BY e.deleted_at DESC, e.n DESC LIMIT :n",
        params: &[],
        reads: &["reading", "health_metric", "activity", "cycle_day"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("deleted_at", "a"), desc_int("n", "b")],
    },
    TrashedHealth::of,
);

pub const TRASHED_NAME: Read<TrashedHealth> = read(
    ReadDecl {
        name: "health.trashed_name",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id, e.kind AS entity_kind, coalesce(c.day, e.title) AS title, r.metric, r.value, r.value2, m.unit, k.title AS kind, \
                     a.starts, a.offset_min, e.deleted_at, e.n \
              FROM entity e \
              LEFT JOIN reading r ON r.id = e.id LEFT JOIN health_metric m ON m.code = r.metric \
              LEFT JOIN cycle_day c INDEXED BY sqlite_autoindex_cycle_day_1 ON c.id = e.id \
              LEFT JOIN activity a ON a.id = e.id LEFT JOIN entity k ON k.id = a.type_id \
              WHERE e.id = :id AND +e.deleted_at IS NOT NULL ORDER BY e.n LIMIT 2",
        params: &[param("id", ParamTy::Id)],
        reads: &["reading", "health_metric", "activity", "cycle_day"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    TrashedHealth::of,
);

pub const WORKOUT_KINDS: Read<WorkoutKindRow> = read(
    ReadDecl {
        name: "health.workout_kinds",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, c.key, e.title \
              FROM grouping c JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'workout_kind' AND e.deleted_at IS NULL \
              ORDER BY c.key ASC LIMIT 101",
        params: &[],
        reads: &["grouping"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    WorkoutKindRow::of,
);

/// Every workout kind with the workouts it names; `used` counts the ones in the trash too.
pub const WORKOUT_KIND_USE: Read<WorkoutKindUse> = read(
    ReadDecl {
        name: "health.workout_kind_use",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, e.title, \
                     (SELECT count(*) FROM activity w JOIN entity we ON we.id = w.id \
                       WHERE w.type_id = c.id AND w.kind = 'workout' AND we.deleted_at IS NULL) AS workouts, \
                     (SELECT count(*) FROM activity w WHERE w.type_id = c.id) AS used \
              FROM grouping c JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'workout_kind' AND e.deleted_at IS NULL \
              ORDER BY c.key ASC LIMIT 101",
        params: &[],
        reads: &["grouping", "activity"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    WorkoutKindUse::of,
);

pub const TRASH: Read<Trashed> = trash!(
    "health.trash",
    "'workout', 'food_entry', 'cycle_day', 'medicine', 'reading'"
);

/// One day's figure of one metric as an assistant preview keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasurementState {
    pub value: Option<f64>,
    pub manual_value: Option<f64>,
    pub stated_value: Option<f64>,
    pub origin_id: Option<String>,
}

impl MeasurementState {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            value: row.get("value")?,
            manual_value: row.get("manual_value")?,
            stated_value: row.get("stated_value")?,
            origin_id: opt_id(row, "origin_id")?,
        })
    }
}

pub const MEASUREMENT_STATE: Read<MeasurementState> = read(
    ReadDecl {
        name: "health.measurement_state",
        shape: Shape::ByKey,
        sql: "SELECT value, manual_value, stated_value, origin_id FROM measurement \
              WHERE person_id = :person AND day = :day AND metric = :metric",
        params: &[
            param("person", ParamTy::Id),
            param("day", ParamTy::Day),
            param("metric", ParamTy::Text),
        ],
        reads: &["measurement"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    MeasurementState::of,
);

/// Where a figure the phone's health store stated came from: the name of that source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatedSource {
    pub label: String,
}

impl StatedSource {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            label: row.get("label")?,
        })
    }
}

pub const STATED_SOURCE: Read<StatedSource> = read(
    ReadDecl {
        name: "health.stated_source",
        shape: Shape::ByKey,
        sql: "SELECT coalesce((SELECT nullif(label, ref) FROM origin WHERE id = measurement.origin_id), \
                              'Health') AS label \
              FROM measurement \
              WHERE person_id = :person AND day = :day AND metric = :metric \
                AND stated_value IS NOT NULL",
        params: &[
            param("person", ParamTy::Id),
            param("day", ParamTy::Day),
            param("metric", ParamTy::Text),
        ],
        reads: &["measurement"],
        across: &["origin"],
        bound: 1,
        cursor: &[],
    },
    StatedSource::of,
);

pub const READS: &[ReadDecl] = &[
    MEASUREMENT_STATE.decl,
    STATED_SOURCE.decl,
    DAY_TOTALS.decl,
    METRIC_TREND.decl,
    METRIC_SPAN.decl,
    METRIC_MONTHS.decl,
    medicine::DAY.decl,
    medicine::MEDICINE.decl,
    cycle::DAYS.decl,
    cycle::PERIODS.decl,
    water::DAY.decl,
    water::WEEK.decl,
    water::SIZES.decl,
    food::DAY.decl,
    food::MEALS.decl,
    food::ENTRY.decl,
    food::HISTORY.decl,
    gym::SESSION.decl,
    gym::RUNNING.decl,
    gym::USED.decl,
    WORKOUTS.decl,
    WORKOUTS_FILTERED.decl,
    WORKOUTS_IN_RANGE.decl,
    WORKOUT_BY_ID.decl,
    WORKOUT_NAMING.decl,
    READINGS_BY_METRIC.decl,
    LATEST_READING.decl,
    READING_MEAN.decl,
    READING_BY_ID.decl,
    TRASH_NAMES.decl,
    TRASHED_NAME.decl,
    WORKOUT_KINDS.decl,
    WORKOUT_KIND_USE.decl,
    TRASH.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        centraid_vault::model::Kind::Workout,
        "health",
        "workout",
        "workouts",
        Trash::Listed("health.trash"),
    )
    .takes_captures()
    .holds(&["photo", "document"], &["entity.held_counts"])
    .footers(&[
        Footer::Attachments,
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
        Footer::Says,
    ])
    .exports(Export::File {
        header: "centraid.health.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        centraid_vault::model::Kind::Medicine,
        "health",
        "medicine",
        "medicines",
        Trash::Listed("health.trash"),
    )
    .exports(Export::Within("workout")),
    KindDecl::new(
        centraid_vault::model::Kind::CycleDay,
        "health",
        "cycle day",
        "cycle days",
        Trash::Listed("health.trash"),
    )
    .exports(Export::Within("workout")),
    KindDecl::new(
        centraid_vault::model::Kind::FoodEntry,
        "health",
        "food entry",
        "food entries",
        Trash::Listed("health.trash"),
    )
    .exports(Export::Within("workout")),
    KindDecl::new(
        centraid_vault::model::Kind::Reading,
        "health",
        "reading",
        "readings",
        Trash::Listed("health.trash"),
    )
    .footers(&[Footer::Origin, Footer::Says])
    .exports(Export::Within("workout")),
    KindDecl::new(
        centraid_vault::model::Kind::WorkoutKind,
        "health",
        "workout type",
        "workout types",
        Trash::Purged("a type is purged outright; no workout can sit on one that is gone"),
    ),
];

#[cfg(test)]
mod typical_range_tests {
    use super::*;

    #[test]
    fn typical_range_uses_prior_completed_local_days_and_ignores_an_outlier() {
        let mut rows: Vec<(String, f64)> = (1..=8)
            .map(|day| (format!("2026-03-{day:02}"), 100.0))
            .collect();
        rows.push(("2026-03-09".to_owned(), 10_000.0));
        rows.push(("2026-03-10".to_owned(), 999.0)); // today, excluded
        rows.push(("2026-02-09".to_owned(), -500.0)); // outside 28 days
        let range = typical_range("2026-03-10", &rows).expect("nine prior observed days");
        assert_eq!(range.observed_days, 9);
        assert_eq!(range.lower, 100.0);
        assert_eq!(range.upper, 100.0);
    }

    #[test]
    fn typical_range_requires_seven_observed_whole_days() {
        let six: Vec<_> = (1..=6)
            .map(|day| (format!("2026-06-{day:02}"), f64::from(day)))
            .collect();
        assert_eq!(typical_range("2026-06-07", &six), None);
        let seven: Vec<_> = (1..=7)
            .map(|day| (format!("2026-06-{day:02}"), f64::from(day)))
            .collect();
        assert_eq!(
            typical_range("2026-06-08", &seven).unwrap().observed_days,
            7
        );
        let mut repeated = six.clone();
        repeated.extend((0..3).map(|_| ("2026-06-01".to_owned(), 99.0)));
        assert_eq!(typical_range("2026-06-07", &repeated), None);
    }

    #[test]
    fn typical_range_keeps_local_calendar_dates_across_month_boundaries() {
        let rows: Vec<_> = (1..=7)
            .map(|day| (format!("2026-10-{day:02}"), 42.0))
            .collect();
        let range = typical_range("2026-10-08", &rows).unwrap();
        assert_eq!(range.lower, 42.0);
        assert_eq!(range.upper, 42.0);
    }

    #[test]
    fn typical_range_uses_the_member_local_day_not_the_utc_date() {
        let zone =
            centraid_vault::time::zone::FireZone::named("America/Los_Angeles").expect("IANA zone");
        let today = crate::civil::today(&zone, "2026-08-01T02:00:00.000Z").unwrap();
        assert_eq!(today, "2026-07-31");
        let observations: Vec<_> = (24..=30)
            .map(|day| (format!("2026-07-{day:02}"), 3.0))
            .collect();
        let range = typical_range(&today, &observations).unwrap();
        assert_eq!(range.observed_days, 7);
        assert_eq!(range.lower, 3.0);
        assert_eq!(range.upper, 3.0);
    }
}
