use centraid_vault::time::{
    FireZone,
    recurrence::{Occurrence, parse_instant_ms},
    zone::{WallTime, parse_wall_iso},
};
use rusqlite::Connection;

use crate::{
    apps::entity,
    read::{Args, door::run_on},
};

fn glance_error(message: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(message.to_owned())))
}

/// The instant `at` falls on in `zone`: a bare date is its local midnight, a wall time is resolved
/// forward through the zone.
///
/// # Errors
/// When `at` is not a date, a wall time or an instant.
pub fn instant_ms(at: &str, zone: &FireZone) -> rusqlite::Result<i64> {
    let has_offset = at
        .get(10..)
        .is_some_and(|tail| tail.ends_with('Z') || tail.contains('+') || tail.contains('-'));
    if has_offset {
        return parse_instant_ms(at).ok_or_else(|| glance_error("an event has an invalid instant"));
    }
    let wall =
        parse_wall_iso(at).ok_or_else(|| glance_error("an event has an invalid wall time"))?;
    parse_instant_ms(&zone.resolve_wall_time_forward(wall).instant)
        .ok_or_else(|| glance_error("an event wall time could not be resolved"))
}

/// The member's day at `now_ms`, and the instants it starts and ends at.
#[must_use]
pub fn day_parts(zone: &FireZone, now_ms: i64) -> (String, i64, i64) {
    let wall = zone.zoned_parts(now_ms);
    let day = crate::civil::civil_day(wall);
    let start = WallTime {
        hour: 0,
        minute: 0,
        second: 0,
        millisecond: 0,
        ..wall
    };
    let from = parse_instant_ms(&zone.resolve_wall_time_forward(start).instant).unwrap_or(now_ms);
    let to = crate::civil::shift_day(&day, 1)
        .and_then(|next| crate::civil::day_start(zone, &next))
        .and_then(|instant| parse_instant_ms(&instant))
        .unwrap_or_else(|| from.saturating_add(86_400_000));
    (day, from, to)
}

pub(crate) fn recurrence_key(timing: &str, occurrence: &Occurrence) -> String {
    match timing {
        "zoned" => occurrence.wall_start.clone(),
        "floating" => occurrence.wall_start.chars().take(16).collect(),
        _ => occurrence.wall_start.chars().take(10).collect(),
    }
}

pub fn entity_held(connection: &Connection, id: &str) -> rusqlite::Result<bool> {
    if id.is_empty() || id.contains(char::is_whitespace) {
        return Ok(false);
    }
    let answer = run_on(connection, &entity::HELD, &Args::new().text("id", id))
        .map_err(|error| glance_error(&error.to_string()))?;
    Ok(!answer.rows.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_ends_at_the_next_local_midnight_across_a_clock_change() {
        let zone = FireZone::named("America/New_York").expect("zone");
        let now = parse_instant_ms("2026-03-08T12:00:00.000Z").expect("instant");
        let (day, from, to) = day_parts(&zone, now);
        assert_eq!(day, "2026-03-08");
        assert_eq!(to - from, 23 * 60 * 60 * 1000);
    }
}
