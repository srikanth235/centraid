//! How a room words a stored instant for a member: never the raw ISO stamp.

use super::door::Door;
use crate::kit::civil;
use crate::strings::{Locale, fill, shared};

#[must_use]
pub fn day(locale: Locale, door: &dyn Door, instant: &str) -> String {
    civil::short(locale, &door.local_day(instant), &door.today())
}

#[must_use]
pub fn day_in_line(locale: Locale, door: &dyn Door, instant: &str) -> String {
    civil::short_in_line(locale, &door.local_day(instant), &door.today())
}

#[must_use]
pub fn trash_line(locale: Locale, door: &dyn Door, purge_at: &str) -> String {
    fill(
        &shared::trash_erases(locale),
        &[("date", &day_in_line(locale, door, purge_at))],
    )
}

/// `Today · 08:30`: a moment in the vault's own time zone. A day with no time is just the day.
#[must_use]
pub fn moment(locale: Locale, door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    wall(locale, door, &local)
}

/// [`moment`] as a page's own title.
#[must_use]
pub fn titled(locale: Locale, door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    let day = civil::heading(locale, local.get(..10).unwrap_or(&local), &door.today());
    with_time(locale, day, door.clock_at(&local))
}

/// [`moment`] for a value that is already a local `YYYY-MM-DDTHH:MM`.
#[must_use]
pub fn wall(locale: Locale, door: &dyn Door, local: &str) -> String {
    let Some(day) = local.get(..10) else {
        return local.to_owned();
    };
    let day = civil::short(locale, day, &door.today());
    with_time(locale, day, door.clock_at(local))
}

/// What a typed date was read as, beside the words it was read from. `local` is a day or a wall time.
#[must_use]
pub fn read_from(locale: Locale, door: &dyn Door, local: &str, typed: &str) -> String {
    let day = civil::short(locale, local.get(..10).unwrap_or(local), &door.today());
    let time = door.clock_at(local);
    let when = if time.is_empty() {
        day
    } else {
        format!("{day} {time}")
    };
    fill(
        &shared::typed_date_read(locale),
        &[("when", &when), ("typed", typed)],
    )
}

pub(super) fn with_time(locale: Locale, day: String, time: String) -> String {
    if time.is_empty() {
        return day;
    }
    fill(
        &shared::version_when(locale),
        &[("day", &day), ("time", &time)],
    )
}
