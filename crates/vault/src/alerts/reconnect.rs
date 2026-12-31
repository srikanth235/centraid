//! One keep-in-touch alert per consented cadence, moved by the same activity as People.
use super::{DAY_ALERT_MS, DAY_MS, Fire, KEEP_PAST_MS, Refs, Timing};
use crate::error::Result;
use crate::time::recurrence::parse_instant_ms;
use crate::time::zone::{FireZone, parse_wall_iso, wall_epoch, wall_from_epoch, wall_iso};
use rusqlite::{Connection, named_params};

/// The contact sources behind People’s last-contact day and keep-in-touch reminders.
/// `e` is the person’s entity. Both readers bind the same wall and instant cutoffs.
#[macro_export]
macro_rules! contact_dates {
    ($timing:literal) => {
        concat!(
            "(SELECT MAX(v.starts) \
                        FROM event_guest g INDEXED BY event_guest_by_person \
                        CROSS JOIN event v ON v.id = g.event_id \
                        JOIN entity ve ON ve.id = v.id AND ve.deleted_at IS NULL \
                       WHERE g.person_id = e.id AND g.role <> 'non-participant' \
                         AND g.status <> 'declined' AND v.status <> 'cancelled' AND ",
            $timing,
            ")"
        )
    };
    () => {
        concat!(
            $crate::contact_dates!("v.timing <> 'zoned' AND v.starts <= :now_text"),
            " AS event_at, ",
            $crate::contact_dates!("v.timing = 'zoned' AND v.starts <= :now_utc"),
            " AS zoned_event_at, \
                     (SELECT MAX(t.posted_on) \
                        FROM edge x INDEXED BY edge_reverse CROSS JOIN txn t ON t.id = x.from_id \
                        JOIN entity te ON te.id = t.id AND te.deleted_at IS NULL \
                       WHERE x.to_id = e.id AND x.rel = 'with' AND t.posted_on <= :today) AS payment_on, \
                     (SELECT MAX(h.effective_at) \
                        FROM edge x INDEXED BY edge_reverse CROSS JOIN photo h ON h.id = x.from_id \
                        JOIN entity he ON he.id = h.id AND he.deleted_at IS NULL \
                       WHERE x.to_id = e.id AND x.rel = 'depicts' \
                         AND h.effective_at <= :now) AS photo_at, \
                     (SELECT MAX(ne.created_at) FILTER (WHERE ne.kind = 'note') \
                        FROM edge x INDEXED BY edge_reverse CROSS JOIN entity ne ON ne.id = x.from_id \
                       WHERE x.to_id = e.id AND x.rel = 'about' \
                         AND ne.deleted_at IS NULL AND ne.created_at <= :now) AS note_at"
        )
    };
}

/// Next local 09:00 after the last contact plus the cadence. If already overdue
/// at opt-in, use the first 09:00 after opt-in. An old due date never slides
/// with the clock, so dismissing a notification does not create another.
#[must_use]
pub fn contact_due_day(enabled: i64, last: Option<i64>, days: i64) -> Option<String> {
    let at = due(enabled, last, days)?;
    Some(wall_iso(wall_from_epoch(at), false))
}

fn due(enabled: i64, last: Option<i64>, days: i64) -> Option<i64> {
    let day = |at: i64| at.div_euclid(DAY_MS);
    let earliest = day(enabled) + i64::from(enabled.rem_euclid(DAY_MS) >= DAY_ALERT_MS);
    let next = day(last.unwrap_or(enabled))
        .checked_add(days)?
        .max(earliest);
    next.checked_mul(DAY_MS)?.checked_add(DAY_ALERT_MS)
}

/// What a single person's alert has next, or a check for alerts moved by changes
/// outside a person (such as a linked note or an event that has just started).
/// Seek only the opted-in subset. The optional cap bounds the write pass.
pub(super) fn changes(
    connection: &Connection,
    person: Option<[u8; 16]>,
    refs: Refs,
    cap: usize,
) -> Result<Vec<(i64, String, Option<Fire>)>> {
    let mut query = connection.prepare_cached(concat!(
        "SELECT e.n, r.id, r.cadence_from, ",
        crate::last_touch_at!("p", ":now"),
        ", p.cadence_days, r.snoozed_until,
                a.fire_key, v.zone, e.created_at, ",
        contact_dates!(),
        " FROM reminder r INDEXED BY reminder_by_cadence
          CROSS JOIN entity e ON e.id = r.entity_id
          JOIN person p ON p.id = e.id
          JOIN vault v ON v.id = 1
          LEFT JOIN alert a ON a.reminder_id = r.id
          WHERE r.cadence_from IS NOT NULL AND r.entity_id BETWEEN :start AND :end
            AND e.deleted_at IS NULL AND p.cadence_days IS NOT NULL AND e.id IS NOT v.self_id"
    ))?;
    let now_wall = wall_from_epoch(refs.floating);
    let mut rows = query.query(named_params! {
        ":now": refs.fixed,
        ":now_utc": crate::clock::format_iso_ms(refs.fixed),
        ":today": wall_iso(now_wall, false),
        ":now_text": wall_iso(now_wall, true),
        ":start": person.unwrap_or([0u8; 16]),
        ":end": person.unwrap_or([u8::MAX; 16]),
    })?;
    let mut moved = Vec::new();
    while let Some(row) = rows.next()? {
        let zone = row
            .get::<_, Option<String>>(7)?
            .and_then(|name| FireZone::named(&name).ok());
        let local = |at| zone.as_ref().map_or(at, |z| wall_epoch(z.zoned_parts(at)));
        let wall = |name: &str| -> rusqlite::Result<Option<i64>> {
            Ok(row
                .get::<_, Option<String>>(name)?
                .as_deref()
                .and_then(parse_wall_iso)
                .map(wall_epoch))
        };
        let last = [
            row.get::<_, Option<i64>>(3)?.map(local),
            row.get::<_, Option<i64>>("photo_at")?.map(local),
            row.get::<_, Option<i64>>("note_at")?.map(local),
            row.get::<_, Option<String>>("zoned_event_at")?
                .as_deref()
                .and_then(parse_instant_ms)
                .map(local),
            wall("event_at")?,
            wall("payment_on")?,
        ]
        .into_iter()
        .flatten()
        .max()
        .or(Some(local(row.get(8)?)));
        let Some(at) = due(local(row.get(2)?), last, row.get(4)?) else {
            continue;
        };
        // Contact since a snooze can move the next due date past that snooze.
        let (space, at) = match row.get::<_, Option<i64>>(5)? {
            Some(held) if local(held) >= at => (Timing::Fixed, held),
            _ => (Timing::Floating, at),
        };
        let fire = (at >= refs.of(space) - KEEP_PAST_MS).then_some(Fire {
            space,
            at,
            repeats: false,
            until: None,
        });
        let held = row.get::<_, Option<String>>(6)?;
        if person.is_some() || held != fire.map(|f| f.space.key_of(f.at)) {
            moved.push((row.get(0)?, crate::id::get_id(row, 1)?, fire));
            if moved.len() >= cap {
                break;
            }
        }
    }
    Ok(moved)
}
