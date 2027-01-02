//! PLACE ALERTS: the open reminders that ring at a place, in the order a phone that can watch only
//! so many takes them: the soonest due first, then the ones with no
//! date. Of equals the newest is first.
//!
//! The phone's own system watches the place, so nothing here has a moment and the index holds no
//! row for one, except while it is snoozed: a snoozed place alert is a firing like any other, kept
//! under the reminder's own id (no `reminder` row has it).

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::Result;

/// How near is near when the member never said, in metres.
pub const DEFAULT_RADIUS_M: f64 = 150.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PlaceAlert {
    pub task_id: String,
    pub title: String,
    pub name: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub radius_m: f64,
    /// Rings on the way out instead of on arrival.
    pub leave: bool,
    /// When its last snooze rings, or rang.
    pub snoozed_until: Option<i64>,
}

impl PlaceAlert {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            task_id: crate::id::get_id(row, 0)?,
            title: row.get(1)?,
            name: row.get(2)?,
            lat: row.get(3)?,
            lon: row.get(4)?,
            radius_m: row.get::<_, Option<f64>>(5)?.unwrap_or(DEFAULT_RADIUS_M),
            leave: row.get::<_, String>(6)? == "leave",
            snoozed_until: row.get(7)?,
        })
    }
}

/// Every open reminder with a place to ring at, in the order they take their turns. `phones` says
/// that the phone's own Reminders app rings at this very place, as [`super::phone_holds`] decides
/// it for a time.
const RINGING: &str = "
SELECT t.id, e.title, t.location_name, t.location_lat, t.location_lon, t.location_radius_m,
       t.location_proximity, t.place_snoozed_until,
       EXISTS (SELECT 1 FROM source s INDEXED BY source_by_entity
                 JOIN origin o ON o.id = s.origin_id JOIN origin_system y ON y.code = o.system
                WHERE s.entity_id = t.id AND y.on_device = 1 AND s.gone_at IS NULL
                  AND s.stated ->> 'location_lat' IS t.location_lat
                  AND s.stated ->> 'location_lon' IS t.location_lon
                  AND s.stated ->> 'location_radius_m' IS t.location_radius_m
                  AND s.stated ->> 'location_proximity' IS t.location_proximity) AS phones
  FROM task t INDEXED BY task_rings_at_a_place CROSS JOIN entity e ON e.id = t.id
 WHERE t.status = 'open' AND t.location_proximity IS NOT NULL AND e.deleted_at IS NULL
 ORDER BY t.due IS NULL, t.due, t.id DESC";

/// The first `most` of them that are ours to ring.
///
/// # Errors
/// SQLite's refusal.
pub fn watched(connection: &Connection, most: usize) -> Result<Vec<PlaceAlert>> {
    let mut query = connection.prepare_cached(RINGING)?;
    let mut rows = query.query([])?;
    let mut found = Vec::new();
    while found.len() < most
        && let Some(row) = rows.next()?
    {
        if !row.get::<_, bool>("phones")? {
            found.push(PlaceAlert::of(row)?);
        }
    }
    Ok(found)
}

/// Who rings for one reminder's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Centraid, which has the phone watch for it.
    Ours,
    /// Centraid, once one of the `most` places the phone watches now is done.
    Waits(usize),
    /// The app on the phone that the reminder came from.
    Phones,
}

/// Who rings for the open reminder `task_id`, on a phone that watches `most` places.
///
/// # Errors
/// A malformed id, or SQLite's refusal.
pub fn turn(connection: &Connection, task_id: &str, most: usize) -> Result<Turn> {
    let mut query = connection.prepare_cached(RINGING)?;
    let mut rows = query.query([])?;
    let mut ahead = 0;
    while let Some(row) = rows.next()? {
        let phones = row.get::<_, bool>("phones")?;
        if crate::id::get_id(row, 0)? == task_id {
            return Ok(match phones {
                true => Turn::Phones,
                false if ahead < most => Turn::Ours,
                false => Turn::Waits(most),
            });
        }
        ahead += usize::from(!phones);
    }
    Ok(Turn::Ours)
}

/// Whether the task rings at a place, and until when that is snoozed.
///
/// # Errors
/// A malformed id, or SQLite's refusal.
pub(crate) fn snoozed_until(connection: &Connection, task_id: &str) -> Result<Option<Option<i64>>> {
    connection
        .prepare_cached(
            "SELECT place_snoozed_until FROM task
              WHERE id = ?1 AND status = 'open' AND location_proximity IS NOT NULL",
        )?
        .query_row(params![crate::id::parse_id_bytes(task_id)?], |row| {
            row.get(0)
        })
        .optional()
        .map_err(Into::into)
}
