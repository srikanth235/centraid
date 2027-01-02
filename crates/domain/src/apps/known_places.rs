//! The places the vault already knows with coordinates, for a reminder that rings at one: where
//! other reminders are, where events are, and the places the member named.

use rusqlite::Row;

use crate::read::{Args, ParamTy, Read, ReadDecl, Shape, asc, asc_id, param, read};

/// The most rows one source answers with; the member's search narrows them.
const MOST: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct KnownPlace {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// Open reminders there, or events; for a named place, 1 when a photo is at it.
    pub held: i64,
}

impl KnownPlace {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            name: row.get("name")?,
            lat: row.get("lat")?,
            lon: row.get("lon")?,
            held: row.get("held")?,
        })
    }
}

/// What a search box holds, as the three reads take it.
#[must_use]
pub fn args(search: &str) -> Args {
    Args::new().text("q", search.trim().to_ascii_lowercase())
}

pub const OF_REMINDERS: Read<KnownPlace> = read(
    ReadDecl {
        name: "known_places.of_reminders",
        shape: Shape::Aggregate,
        sql: "SELECT t.location_name AS name, t.location_lat AS lat, t.location_lon AS lon, \
                sum(t.status = 'open') AS held \
              FROM task t INDEXED BY task_by_location \
                CROSS JOIN entity e ON e.id = t.id AND e.deleted_at IS NULL \
              WHERE t.location_lat IS NOT NULL AND t.location_name > '' \
                AND (:q = '' OR instr(lower(t.location_name), :q) > 0) \
              GROUP BY t.location_name, t.location_lat, t.location_lon \
              ORDER BY t.location_name, t.location_lat, t.location_lon LIMIT 40",
        params: &[param("q", ParamTy::Text)],
        reads: &["task"],
        across: &["entity"],
        bound: MOST,
        cursor: &[],
    },
    KnownPlace::of,
);

pub const OF_EVENTS: Read<KnownPlace> = read(
    ReadDecl {
        name: "known_places.of_events",
        shape: Shape::Aggregate,
        sql: "SELECT v.location AS name, v.lat AS lat, v.lon AS lon, count(*) AS held \
              FROM event v INDEXED BY event_by_location \
                CROSS JOIN entity e ON e.id = v.id AND e.deleted_at IS NULL \
              WHERE v.lat IS NOT NULL AND v.location > '' \
                AND (:q = '' OR instr(lower(v.location), :q) > 0) \
              GROUP BY v.location, v.lat, v.lon \
              ORDER BY v.location, v.lat, v.lon LIMIT 40",
        params: &[param("q", ParamTy::Text)],
        reads: &["event"],
        across: &["entity"],
        bound: MOST,
        cursor: &[],
    },
    KnownPlace::of,
);

pub const NAMED: Read<KnownPlace> = read(
    ReadDecl {
        name: "known_places.named",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title AS name, pl.lat AS lat, pl.lon AS lon, \
                EXISTS (SELECT 1 FROM photo p INDEXED BY photo_by_place \
                          JOIN entity pe ON pe.id = p.id AND pe.deleted_at IS NULL \
                         WHERE p.place_id = e.id) AS held \
              FROM entity e INDEXED BY entity_by_title CROSS JOIN place pl ON pl.id = e.id \
              WHERE e.kind = 'place' AND e.deleted_at IS NULL AND pl.lat IS NOT NULL \
                AND (:q = '' OR instr(lower(e.title), :q) > 0) \
                AND (e.title, e.id) > (:a, :b) \
              ORDER BY e.title, e.id LIMIT :n",
        params: &[param("q", ParamTy::Text)],
        reads: &["place"],
        across: &["entity", "photo"],
        bound: MOST,
        cursor: &[asc("name", "a"), asc_id("id", "b")],
    },
    KnownPlace::of,
);

pub const READS: &[ReadDecl] = &[OF_REMINDERS.decl, OF_EVENTS.decl, NAMED.decl];
