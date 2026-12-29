use rusqlite::{Connection, OptionalExtension, params};

use super::{GONE, INVALID_DAY, money};
use crate::Result;
use crate::id::parse_id_bytes;

pub(in crate::commands) fn is_repeat(connection: &Connection, id: &str) -> Result<bool> {
    let Ok(id) = parse_id_bytes(id) else {
        return Ok(false);
    };
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM money_repeat WHERE id=?1)",
        [id],
        |row| row.get(0),
    )?)
}

pub(in crate::commands) fn snooze_refusal(
    connection: &Connection,
    id: &str,
    day: &str,
) -> Result<Option<String>> {
    if !money::is_day(connection, day)? {
        return Ok(Some(INVALID_DAY.to_owned()));
    }
    let handled: Option<bool> = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM money_repeat_day d WHERE d.repeat_id=r.id AND d.day=?2)
               FROM money_repeat r JOIN entity e ON e.id=r.account_id
               LEFT JOIN entity dest ON dest.id=r.to_account_id
              WHERE r.id=?1 AND e.deleted_at IS NULL AND dest.deleted_at IS NULL
                AND (r.stopped_on IS NULL OR r.stopped_on>?2)",
            params![parse_id_bytes(id)?, day],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match handled {
        None => Some(GONE.to_owned()),
        Some(true) => Some("This payment has already been handled.".to_owned()),
        Some(false) => None,
    })
}

pub(in crate::commands) fn snooze(
    connection: &Connection,
    id: &str,
    day: &str,
    until_ms: i64,
) -> Result<()> {
    connection.execute(
        "UPDATE money_repeat SET snoozed_day=?2, snoozed_until=?3 WHERE id=?1",
        params![parse_id_bytes(id)?, day, until_ms],
    )?;
    Ok(())
}
