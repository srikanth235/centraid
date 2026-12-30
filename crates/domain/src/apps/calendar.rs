//! Calendar: events, and the calendars that hold them.

use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, param, read,
};

use super::{Item, Trashed, id, instant, opt_id, opt_instant, photos, trash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSummary {
    pub id: String,
    pub title: String,
    pub calendar_id: Option<String>,
    pub starts: String,
    pub ends: Option<String>,
    pub timing: String,
    pub zone: Option<String>,
    pub rule: Option<String>,
    pub status: String,
    pub busy: bool,
    pub location: Option<String>,
    pub starred_at: Option<String>,
}

impl EventSummary {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            calendar_id: opt_id(row, "calendar_id")?,
            starts: row.get("starts")?,
            ends: row.get("ends")?,
            timing: row.get("timing")?,
            zone: row.get("zone")?,
            rule: row.get("rule")?,
            status: row.get("status")?,
            busy: row.get::<_, i64>("busy")? != 0,
            location: row.get("location")?,
            starred_at: opt_instant(row, "starred_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventDetail {
    pub id: String,
    pub title: String,
    pub calendar_id: Option<String>,
    pub starts: String,
    pub ends: Option<String>,
    pub timing: String,
    pub zone: Option<String>,
    pub rule: Option<String>,
    pub status: String,
    pub busy: bool,
    pub location: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub url: Option<String>,
    pub conference_url: Option<String>,
    pub travel_min: Option<i64>,
    pub description: Option<String>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub created_at: String,
}

/// One stored exception to a recurring event. Nullable fields stay nullable: a null here means
/// the series value was not overridden, while the occurrence's stored title/location preserve an
/// explicit empty value when the member cleared one.
#[derive(Debug, Clone, PartialEq)]
pub struct OccurrenceOverride {
    pub series_id: String,
    pub original_start: String,
    pub series_timing: String,
    pub cancelled: bool,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub timing: Option<String>,
    pub zone: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    pub conference_url: Option<String>,
    pub location: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub place_id: Option<String>,
}

impl OccurrenceOverride {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            series_id: id(row, "series_id")?,
            original_start: row.get("original_start")?,
            series_timing: row.get("series_timing")?,
            cancelled: row.get::<_, i64>("cancelled")? != 0,
            starts: row.get("starts")?,
            ends: row.get("ends")?,
            timing: row.get("timing")?,
            zone: row.get("zone")?,
            title: row.get("title")?,
            description: row.get("description")?,
            url: row.get("url")?,
            conference_url: row.get("conference_url")?,
            location: row.get("location")?,
            lat: row.get("lat")?,
            lon: row.get("lon")?,
            place_id: opt_id(row, "place_id")?,
        })
    }
}

impl EventDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            calendar_id: opt_id(row, "calendar_id")?,
            starts: row.get("starts")?,
            ends: row.get("ends")?,
            timing: row.get("timing")?,
            zone: row.get("zone")?,
            rule: row.get("rule")?,
            status: row.get("status")?,
            busy: row.get::<_, i64>("busy")? != 0,
            location: row.get("location")?,
            lat: row.get("lat")?,
            lon: row.get("lon")?,
            url: row.get("url")?,
            conference_url: row.get("conference_url")?,
            travel_min: row.get("travel_min")?,
            description: row.get("description")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            created_at: instant(row, "created_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttachmentRow {
    pub id: String,
    pub url: String,
    pub title: Option<String>,
    pub media_type: Option<String>,
    pub position: f64,
}

impl AttachmentRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            url: row.get("url")?,
            title: row.get("title")?,
            media_type: row.get("media_type")?,
            position: row.get("position")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestRow {
    pub id: String,
    pub address: Option<String>,
    pub person_id: Option<String>,
    pub name: Option<String>,
    pub role: String,
    pub status: String,
    pub organizer: bool,
}

impl GuestRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            address: row.get("address")?,
            person_id: opt_id(row, "person_id")?,
            name: row.get("name")?,
            role: row.get("role")?,
            status: row.get("status")?,
            organizer: row.get::<_, i64>("organizer")? != 0,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertRow {
    pub id: String,
    pub offset_min: i64,
}

impl AlertRow {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            offset_min: row.get("offset_min")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAlertRow {
    /// Which kind of event the row is for; empty on a calendar's own row.
    pub all_day: Option<bool>,
    pub calendar_id: Option<String>,
    pub offset_min: Option<i64>,
}

impl NewAlertRow {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            all_day: row.get("all_day")?,
            calendar_id: opt_id(row, "calendar_id")?,
            offset_min: row.get("offset_min")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnoozeRow {
    pub until: String,
}

impl SnoozeRow {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            until: instant(row, "until")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonDateOnDay {
    pub id: String,
    pub person_id: String,
    pub person_name: String,
    pub kind: String,
    pub label: Option<String>,
    pub date: String,
}

impl PersonDateOnDay {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            person_id: id(row, "person_id")?,
            person_name: row.get("person_name")?,
            kind: row.get("kind")?,
            label: row.get("label")?,
            date: row.get("date")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonDateCount {
    pub day: String,
    pub count: i64,
}

impl PersonDateCount {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            day: row.get("day")?,
            count: row.get("count")?,
        })
    }
}

/// Expand month-day counts for one visible year, moving February 29 to February 28 only in a
/// common year. The caller can pass the bounded result directly to the calendar marks.
#[must_use]
pub fn person_date_counts_for_year(rows: Vec<PersonDateCount>, year: i32) -> Vec<PersonDateCount> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let feb29 = rows
        .iter()
        .find(|row| row.day == "02-29")
        .map_or(0, |row| row.count);
    rows.into_iter()
        .filter_map(|mut row| {
            if row.day == "02-29" && !leap {
                return None;
            }
            if row.day == "02-28" && !leap {
                row.count += feb29;
            }
            row.day = format!("{year}-{}", row.day);
            Some(row)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarRow {
    pub id: String,
    pub title: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

impl CalendarRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
        })
    }
}

pub const TRASH: Read<Trashed> = trash!("calendar.trash", "'event', 'calendar'");

/// Whether an imported file's event was already taken in, by its retry key.
pub const ICS_SEEN: Read<i64> = read(
    ReadDecl {
        name: "calendar.ics_seen",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM action_key WHERE key = :key",
        params: &[param("key", ParamTy::Text)],
        reads: &["action_key"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

pub const EVENT_START: Read<String> = read(
    ReadDecl {
        name: "calendar.event_start",
        shape: Shape::ByKey,
        sql: "SELECT starts FROM event WHERE id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["event"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("starts"),
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodayEvent {
    pub item: Item,
    pub calendar_id: Option<String>,
}

impl TodayEvent {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            item: Item::of(row)?,
            calendar_id: opt_id(row, "calendar_id")?,
        })
    }
}

pub const TODAY_SHORT: Read<TodayEvent> = read(
    ReadDecl {
        name: "calendar.today_short",
        shape: Shape::PagedList,
        sql: "SELECT e.id, n.title, e.starts AS at, n.parent_id AS calendar_id \
              FROM event e INDEXED BY event_by_start CROSS JOIN entity n ON n.id = e.id \
              WHERE n.deleted_at IS NULL AND e.status <> 'cancelled' AND e.rule IS NULL \
                AND e.starts >= :low AND e.starts <= :high \
                AND (e.starts, e.id) > (:a, :b) \
                AND ((e.timing = 'zoned' AND e.starts < :to AND (e.starts >= :from OR e.ends > :from)) \
                  OR (e.timing = 'floating' AND e.starts <= :floating_to AND (e.starts >= :floating_from OR e.ends > :floating_from)) \
                  OR (e.timing = 'all-day' AND e.starts <= :day AND ifnull(e.ends, e.starts) >= :day)) \
              ORDER BY e.starts ASC, e.id ASC LIMIT :n",
        params: &[
            param("day", ParamTy::Day),
            param("from", ParamTy::Text),
            param("to", ParamTy::Text),
            param("floating_from", ParamTy::Text),
            param("floating_to", ParamTy::Text),
            param("low", ParamTy::Text),
            param("high", ParamTy::Text),
        ],
        reads: &["event"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TodayEvent::of,
);

pub const TODAY_LONG: Read<TodayEvent> = read(
    ReadDecl {
        name: "calendar.today_long",
        shape: Shape::PagedList,
        sql: "SELECT e.id, n.title, e.starts AS at, n.parent_id AS calendar_id \
              FROM event e INDEXED BY event_long CROSS JOIN entity n ON n.id = e.id \
              WHERE e.long = 1 AND n.deleted_at IS NULL AND e.status <> 'cancelled' AND e.rule IS NULL \
                AND e.starts <= :day \
                AND ((e.timing = 'zoned' AND e.ends > :from) \
                  OR (e.timing = 'floating' AND e.ends > :floating_from) \
                  OR (e.timing = 'all-day' AND e.ends >= :day)) \
                AND (e.starts, e.id) > (:a, :b) \
              ORDER BY e.starts ASC, e.id ASC LIMIT :n",
        params: &[
            param("day", ParamTy::Day),
            param("from", ParamTy::Text),
            param("floating_from", ParamTy::Text),
        ],
        reads: &["event"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("at", "a"), asc_id("id", "b")],
    },
    TodayEvent::of,
);

pub const RANGE_SHORT: Read<EventSummary> = read(
    ReadDecl {
        name: "calendar.range_short",
        shape: Shape::PagedList,
        sql: "SELECT e.id, n.title, n.parent_id AS calendar_id, e.starts, e.ends, e.timing, \
                e.zone, e.rule, e.status, e.busy, e.location, n.starred_at \
              FROM event e INDEXED BY event_by_start CROSS JOIN entity n ON n.id = e.id \
              WHERE n.deleted_at IS NULL AND e.status <> 'cancelled' AND e.rule IS NULL \
                AND e.starts >= :low AND e.starts <= :high \
                AND (e.starts, e.id) > (:a, :b) \
              ORDER BY e.starts ASC, e.id ASC LIMIT :n",
        params: &[param("low", ParamTy::Text), param("high", ParamTy::Text)],
        reads: &["event"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("starts", "a"), asc_id("id", "b")],
    },
    EventSummary::of,
);

pub const RANGE_LONG: Read<EventSummary> = read(
    ReadDecl {
        name: "calendar.range_long",
        shape: Shape::PagedList,
        sql: "SELECT e.id, n.title, n.parent_id AS calendar_id, e.starts, e.ends, e.timing, \
                e.zone, e.rule, e.status, e.busy, e.location, n.starred_at \
              FROM event e INDEXED BY event_long CROSS JOIN entity n ON n.id = e.id \
              WHERE e.long = 1 AND n.deleted_at IS NULL AND e.status <> 'cancelled' AND e.rule IS NULL \
                AND e.starts <= :high AND ifnull(e.ends, e.starts) >= :low \
                AND (e.starts, e.id) > (:a, :b) \
              ORDER BY e.starts ASC, e.id ASC LIMIT :n",
        params: &[param("low", ParamTy::Text), param("high", ParamTy::Text)],
        reads: &["event"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("starts", "a"), asc_id("id", "b")],
    },
    EventSummary::of,
);

pub const RECURRING: Read<EventSummary> = read(
    ReadDecl {
        name: "calendar.recurring",
        shape: Shape::PagedList,
        sql: "SELECT e.id, n.title, n.parent_id AS calendar_id, e.starts, e.ends, e.timing, \
                e.zone, e.rule, e.status, e.busy, e.location, n.starred_at \
              FROM event e INDEXED BY event_by_rule CROSS JOIN entity n ON n.id = e.id \
              WHERE e.rule IS NOT NULL AND n.deleted_at IS NULL AND e.status <> 'cancelled' \
                AND e.starts <= :high AND (e.starts, e.id) > (:a, :b) \
              ORDER BY e.starts ASC, e.id ASC LIMIT :n",
        params: &[param("high", ParamTy::Text)],
        reads: &["event"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("starts", "a"), asc_id("id", "b")],
    },
    EventSummary::of,
);

/// All exceptions whose original wall-clock occurrence is in one series' visible window.
/// Moved-out and cancelled occurrences are retained so the caller can replace/remove their
/// original expanded occurrence. The composite primary key supplies this walk and cursor.
pub const OCCURRENCES_BY_SERIES: Read<OccurrenceOverride> = read(
    ReadDecl {
        name: "calendar.occurrences_by_series",
        shape: Shape::PagedList,
        sql: "SELECT o.series_id, o.original_start, e.timing AS series_timing, o.cancelled, \
                     o.starts, o.ends, o.timing, o.zone, o.title, o.description, o.url, \
                     o.conference_url, o.location, o.lat, o.lon, o.place_id \
              FROM occurrence o INDEXED BY sqlite_autoindex_occurrence_1 \
              JOIN event e ON e.id = o.series_id \
              WHERE o.series_id = :series_id AND o.original_start >= :low AND o.original_start < :high \
                AND o.original_start > :a \
              ORDER BY o.original_start ASC LIMIT :n",
        params: &[
            param("series_id", ParamTy::Id),
            param("low", ParamTy::Text),
            param("high", ParamTy::Text),
        ],
        reads: &["occurrence", "event"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("original_start", "a")],
    },
    OccurrenceOverride::of,
);

/// The exact saved exception (if any) for one occurrence key. The empty result is the
/// authoritative snapshot for an occurrence that currently inherits all values from its series.
pub const OCCURRENCE_BY_KEY: Read<OccurrenceOverride> = read(
    ReadDecl {
        name: "calendar.occurrence_by_key",
        shape: Shape::ByKey,
        sql: "SELECT occurrence.series_id, occurrence.original_start, event.timing AS series_timing, \
                     occurrence.cancelled, occurrence.starts, occurrence.ends, occurrence.timing, \
                     occurrence.zone, occurrence.title, occurrence.description, occurrence.url, \
                     occurrence.conference_url, occurrence.location, occurrence.lat, \
                     occurrence.lon, occurrence.place_id \
              FROM occurrence INDEXED BY sqlite_autoindex_occurrence_1 \
              JOIN event ON event.id = occurrence.series_id \
              WHERE occurrence.series_id = :series_id AND occurrence.original_start = :original_start",
        params: &[
            param("series_id", ParamTy::Id),
            param("original_start", ParamTy::Text),
        ],
        reads: &["occurrence", "event"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    OccurrenceOverride::of,
);

/// Exceptions moved into a visible instant/wall window, irrespective of their original date.
/// The final original-start key makes the page cursor unique when a series has same-start moves.
pub const MOVED_OCCURRENCES: Read<OccurrenceOverride> = read(
    ReadDecl {
        name: "calendar.moved_occurrences",
        shape: Shape::PagedList,
        sql: "SELECT o.series_id, o.original_start, e.timing AS series_timing, o.cancelled, \
                     o.starts, o.ends, o.timing, o.zone, o.title, o.description, o.url, \
                     o.conference_url, o.location, o.lat, o.lon, o.place_id \
              FROM occurrence o INDEXED BY occurrence_by_moved \
              JOIN event e ON e.id = o.series_id \
              WHERE o.starts >= :low AND o.starts < :high AND o.cancelled = 0 \
                AND (o.starts, o.series_id, o.original_start) > (:a, :b, :c) \
              ORDER BY o.starts ASC, o.series_id ASC, o.original_start ASC LIMIT :n",
        params: &[param("low", ParamTy::Text), param("high", ParamTy::Text)],
        reads: &["occurrence", "event"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("starts", "a"),
            asc_id("series_id", "b"),
            asc("original_start", "c"),
        ],
    },
    OccurrenceOverride::of,
);

/// Use the write guard directly so an event's available actions reflect its origin.
pub const INLINE_ELIGIBLE: Read<bool> = read(
    ReadDecl {
        name: "calendar.inline_eligible",
        shape: Shape::Aggregate,
        sql: centraid_vault::commands::event::INLINE_ELIGIBLE,
        params: &[param("id", ParamTy::Id)],
        reads: &["event", "event_guest"],
        across: &["entity", "source", "origin", "vault"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

/// Which of up to 50 events a drag leaves where they are: one the phone's calendar fills, which
/// Centraid never writes back to, and an invitation from someone else.
pub const HELD_IN_PLACE: Read<String> = read(
    ReadDecl {
        name: "calendar.held_in_place",
        sql: concat!(
            "SELECT e.id FROM event e CROSS JOIN entity n ON n.id = e.id WHERE e.id IN (",
            photos::requested_ids!(),
            ") AND (EXISTS (SELECT 1 FROM origin o WHERE o.fills = n.parent_id AND o.retired_at IS NULL) \
                 OR EXISTS (SELECT 1 FROM source s JOIN origin o ON o.id = s.origin_id \
                             WHERE s.entity_id = e.id AND o.system = 'calendar' AND o.retired_at IS NULL) \
                 OR EXISTS (SELECT 1 FROM event_guest g WHERE g.event_id = e.id AND g.organizer = 1 \
                              AND (g.person_id IS NULL OR g.person_id IS NOT (SELECT self_id FROM vault WHERE id = 1)))) \
              LIMIT 51"
        ),
        reads: &["event", "event_guest"],
        across: &["entity", "source", "origin", "vault"],
        ..photos::TILES.decl
    },
    |row| id(row, "id"),
);

pub const BY_ID: Read<EventDetail> = read(
    ReadDecl {
        name: "calendar.by_id",
        shape: Shape::ByKey,
        sql: "SELECT event.id AS id, entity.title AS title, entity.parent_id AS calendar_id, \
                event.starts AS starts, event.ends AS ends, event.timing AS timing, \
                event.zone AS zone, event.rule AS rule, event.status AS status, \
                event.busy AS busy, event.location AS location, event.lat AS lat, \
                event.lon AS lon, event.url AS url, event.conference_url AS conference_url, \
                event.travel_min AS travel_min, \
                event.description AS description, entity.starred_at AS starred_at, \
                entity.arrived_via AS arrived_via, entity.arrived_label AS arrived_label, \
                entity.created_at AS created_at \
              FROM event JOIN entity ON entity.id = event.id \
              WHERE event.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["event"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    EventDetail::of,
);

pub const ATTACHMENTS: Read<AttachmentRow> = read(
    ReadDecl {
        name: "calendar.attachments",
        shape: Shape::BoundedChild,
        sql: "SELECT id, url, title, media_type, position \
              FROM event_attachment INDEXED BY event_attachment_by_event \
              WHERE event_id = :event_id \
              ORDER BY position ASC, id ASC LIMIT 101",
        params: &[param("event_id", ParamTy::Id)],
        reads: &["event_attachment"],
        across: &[],
        bound: 100,
        cursor: &[],
    },
    AttachmentRow::of,
);

pub const GUESTS: Read<GuestRow> = read(
    ReadDecl {
        name: "calendar.guests",
        shape: Shape::BoundedChild,
        sql: "SELECT g.id, g.address, g.person_id, coalesce(p.title, g.name, g.address) AS name, \
                    g.role, g.status, g.organizer \
              FROM event_guest g LEFT JOIN entity p ON p.id = g.person_id \
             WHERE g.event_id = :event_id \
              ORDER BY g.id ASC LIMIT 101",
        params: &[param("event_id", ParamTy::Id)],
        reads: &["event_guest"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    GuestRow::of,
);

pub const REMINDERS: Read<AlertRow> = read(
    ReadDecl {
        name: "calendar.reminders",
        shape: Shape::BoundedChild,
        sql: "SELECT id, offset_min FROM reminder \
              WHERE entity_id = :event_id AND ifnull(date_id, x'') = x'' AND ifnull(field_id, x'') = x'' \
              ORDER BY offset_min ASC LIMIT 21",
        params: &[param("event_id", ParamTy::Id)],
        reads: &["reminder"],
        across: &[],
        bound: 20,
        cursor: &[],
    },
    AlertRow::of,
);

/// The alerts new events start with: one row per kind of event that has one (`all_day`), and one per
/// calendar with its own (`calendar_id`), whose empty `offset_min` is none.
pub const NEW_ALERTS: Read<NewAlertRow> = read(
    ReadDecl {
        name: "calendar.new_alerts",
        shape: Shape::BoundedChild,
        sql: "SELECT all_day, NULL AS calendar_id, offset_min FROM event_alert \
                WHERE all_day IN (0, 1) \
              UNION ALL \
              SELECT NULL AS all_day, calendar_id, offset_min FROM calendar_alert \
                WHERE calendar_id > x'' LIMIT 201",
        params: &[],
        reads: &["event_alert", "calendar_alert"],
        across: &[],
        bound: 200,
        cursor: &[],
    },
    NewAlertRow::of,
);

/// The next zone, by name, that an event uses, and when its latest event starts. A walk over the zones
/// seeks once for each, however many events there are.
pub const ZONE_AFTER: Read<Option<(String, String)>> = read(
    ReadDecl {
        name: "calendar.zone_after",
        shape: Shape::Aggregate,
        sql: "SELECT zone, max(starts) FROM event \
              WHERE zone = (SELECT min(zone) FROM event WHERE zone > :after)",
        params: &[param("after", ParamTy::Text)],
        reads: &["event"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| Ok(row.get::<_, Option<String>>(0)?.zip(row.get(1)?)),
);

pub const SNOOZE: Read<SnoozeRow> = read(
    ReadDecl {
        name: "calendar.snooze",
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

pub const PERSON_DATES_ON_MD: Read<PersonDateOnDay> = read(
    ReadDecl {
        name: "calendar.person_dates_on_md",
        shape: Shape::PagedList,
        sql: "SELECT d.id, d.person_id, e.title AS person_name, d.kind, d.label, d.date, d.rowid AS date_row \
              FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id \
              WHERE substr(d.date, -5) = :md \
                AND (d.person_id, d.rowid) > (:after_person, :after_row) \
                AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) \
                AND e.deleted_at IS NULL \
              ORDER BY d.person_id, d.rowid LIMIT :n",
        params: &[param("md", ParamTy::Text), param("year", ParamTy::Int)],
        reads: &[],
        across: &["person_date", "entity"],
        bound: 200,
        cursor: &[
            asc_id("person_id", "after_person"),
            asc_int("date_row", "after_row"),
        ],
    },
    PersonDateOnDay::of,
);

pub const PERSON_DATES_FEB29: Read<PersonDateOnDay> = read(
    ReadDecl {
        name: "calendar.person_dates_feb29",
        shape: Shape::PagedList,
        sql: "SELECT d.id, d.person_id, e.title AS person_name, d.kind, d.label, d.date, d.rowid AS date_row \
              FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id \
              WHERE substr(d.date, -5) = '02-29' \
                AND (d.person_id, d.rowid) > (:after_person, :after_row) \
                AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) \
                AND e.deleted_at IS NULL \
              ORDER BY d.person_id, d.rowid LIMIT :n",
        params: &[param("year", ParamTy::Int)],
        reads: &[],
        across: &["person_date", "entity"],
        bound: 200,
        cursor: &[
            asc_id("person_id", "after_person"),
            asc_int("date_row", "after_row"),
        ],
    },
    PersonDateOnDay::of,
);

pub const PERSON_DATE_COUNTS_BY_MD: Read<PersonDateCount> = read(
    ReadDecl {
        name: "calendar.person_date_counts_by_md",
        shape: Shape::Aggregate,
        sql: include_str!("calendar_person_date_counts.sql"),
        params: &[param("year", ParamTy::Int)],
        reads: &[],
        across: &["person_date", "entity"],
        bound: 366,
        cursor: &[],
    },
    PersonDateCount::of,
);

pub const CALENDARS: Read<CalendarRow> = read(
    ReadDecl {
        name: "calendar.calendars",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.color, c.icon \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'calendar' AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &[],
        across: &["grouping", "entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    CalendarRow::of,
);

pub const CALENDAR_BY_ID: Read<CalendarRow> = read(
    ReadDecl {
        name: "calendar.calendar_by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id AS id, entity.title AS title, grouping.color AS color, \
                grouping.icon AS icon \
              FROM entity CROSS JOIN grouping INDEXED BY sqlite_autoindex_grouping_1 \
                ON grouping.id = entity.id \
              WHERE entity.id = :id AND entity.kind = 'calendar' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &[],
        across: &["grouping", "entity"],
        bound: 1,
        cursor: &[],
    },
    CalendarRow::of,
);

pub const READS: &[ReadDecl] = &[
    EVENT_START.decl,
    TRASH.decl,
    ICS_SEEN.decl,
    TODAY_SHORT.decl,
    TODAY_LONG.decl,
    RANGE_SHORT.decl,
    RANGE_LONG.decl,
    RECURRING.decl,
    OCCURRENCES_BY_SERIES.decl,
    OCCURRENCE_BY_KEY.decl,
    MOVED_OCCURRENCES.decl,
    BY_ID.decl,
    INLINE_ELIGIBLE.decl,
    HELD_IN_PLACE.decl,
    ATTACHMENTS.decl,
    GUESTS.decl,
    REMINDERS.decl,
    NEW_ALERTS.decl,
    ZONE_AFTER.decl,
    SNOOZE.decl,
    PERSON_DATES_ON_MD.decl,
    PERSON_DATES_FEB29.decl,
    PERSON_DATE_COUNTS_BY_MD.decl,
    CALENDARS.decl,
    CALENDAR_BY_ID.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        "event",
        "calendar",
        "event",
        "events",
        Trash::Listed("calendar.trash"),
    )
    .sits_in(&["calendar"])
    .not_top()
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
        header: "centraid.events.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        "calendar",
        "calendar",
        "calendar",
        "calendars",
        Trash::Listed("calendar.trash"),
    )
    .holds(&["event"], &["entity.held_counts"])
    .exports(Export::Within("event")),
];
