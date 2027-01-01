//! A day's totals from a health store: the one writer of `measurement.origin_id`.
//!
//! A day's total is not an item (no trash, no title): one figure per person, day and metric, a
//! correction by the store overwrites it unless the member overrode it, and `origin_id` says which
//! store it came from (F1, A12). The column
//! is a plain foreign key into `origin` (amendment 7), so **that the origin is a health store is
//! this writer's rule**, and it reads it from the file: a health store is an origin whose system
//! yields readings (`source_shape`), not one the code names.

use rusqlite::{Connection, OptionalExtension};

use crate::commands::measurement::STATE_SQL;
use crate::error::{Result, VaultError};

/// A metric the file does not know, one whose cadence is not a daily total (a reading), and a
/// value below zero or a day that is not a date are refused by the table's own keys; what only
/// this writer can say is refused here first, with a sentence: the origin is not a store the
/// member follows now, or does not yield readings.
///
/// # Errors
///
/// [`VaultError::InvalidInput`] with a sentence for the refusals above; a database error.
pub fn write_day_totals<'a>(
    connection: &Connection,
    origin: &str,
    person: &str,
    totals: impl IntoIterator<Item = (&'a str, &'a str, f64)>,
) -> Result<usize> {
    let invalid = |name: &str, detail: String| VaultError::InvalidInput {
        name: name.to_owned(),
        detail,
    };
    let Some(origin_bytes) = crate::id::try_parse_id_bytes(origin) else {
        return Err(invalid("origin", format!("there is no store `{origin}`")));
    };
    let held: Option<(String, bool)> = connection
        .query_row(
            "SELECT system, retired_at IS NOT NULL FROM origin WHERE id = ?1",
            [origin_bytes],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((system, retired)) = held else {
        return Err(invalid("origin", format!("there is no store `{origin}`")));
    };
    let health: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM source_shape WHERE system = ?1 AND entity_kind = 'reading')",
        [&system],
        |row| row.get(0),
    )?;
    if !health {
        return Err(invalid(
            "origin",
            format!("`{system}` is not a health store: it states no readings"),
        ));
    }
    if retired {
        return Err(invalid(
            "origin",
            "that health store is not followed now".to_owned(),
        ));
    }
    let person_bytes = crate::id::parse_id_bytes(person)?;
    let mut previous = connection.prepare_cached(STATE_SQL)?;
    let mut statement = connection.prepare_cached(
        "INSERT INTO measurement (person_id, day, metric, value, stated_value, origin_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (person_id, day, metric) DO UPDATE SET
           value = excluded.value, stated_value = excluded.stated_value, origin_id = excluded.origin_id",
    )?;
    let mut written = 0;
    for (day, metric, reported) in totals {
        let prior = previous
            .query_row(
                rusqlite::named_params! {":person":person_bytes, ":day":day, ":metric":metric},
                |row| {
                    Ok((
                        row.get::<_, f64>("value")?,
                        row.get::<_, Option<f64>>("stated_value")?,
                        row.get::<_, Option<[u8; 16]>>("origin_id")?,
                    ))
                },
            )
            .optional()?;
        let value = if let Some((held, stated, source)) = prior {
            if stated == Some(reported) && source == Some(origin_bytes) {
                continue;
            }
            super::merge::scalar_update(Some(held), stated, reported, |a, b| a == b).unwrap_or(held)
        } else {
            reported
        };
        written += statement.execute(rusqlite::params![
            person_bytes,
            day,
            metric,
            value,
            reported,
            origin_bytes
        ])?;
    }
    Ok(written)
}
