//! How a room words a stored instant for a member: never the raw ISO stamp.

use super::door::Door;
use crate::strings::Locale;

/// `Today`, `Yesterday`, `Tomorrow`, else `Wed 11 March`, in the vault's own time zone. A value
/// that is not an instant or a day is answered as it is.
#[must_use]
pub fn day(locale: Locale, door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    let Some(local_day) = local.get(..10) else {
        return instant.to_owned();
    };
    crate::kit::civil::relative_day(locale, local_day, &door.today())
}

/// [`day`] for the middle of a sentence ("Edited today", "Last used yesterday"): the relative
/// words lower-cased, a named day as it is.
#[must_use]
pub fn day_in_line(locale: Locale, door: &dyn Door, instant: &str) -> String {
    let day = day(locale, door, instant);
    let shared = crate::strings::shared::today(locale) == day
        || crate::strings::shared::yesterday(locale) == day
        || crate::strings::shared::tomorrow(locale) == day;
    if shared { day.to_lowercase() } else { day }
}

/// `Wed 11 March` in the vault's own time zone, never relative: a date a list lines up.
#[must_use]
pub fn date(locale: Locale, door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    match local.get(..10) {
        Some(local_day) => crate::kit::civil::day_month(locale, local_day),
        None => instant.to_owned(),
    }
}

/// A trashed row's line, the same in every app: `Deleted Mon 2 November · Erased Wed 2 December`.
#[must_use]
pub fn trash_line(locale: Locale, door: &dyn Door, deleted_at: &str, purge_at: &str) -> String {
    use crate::strings::shared;
    format!(
        "{} {} · {} {}",
        shared::trash_deleted(locale),
        date(locale, door, deleted_at),
        shared::trash_erased(locale),
        date(locale, door, purge_at)
    )
}

/// `Today · 08:30`, `Wed 11 March · 08:30`: a moment in the vault's own time zone. A day with no
/// time is just the day; a value that is not a moment is answered as it is.
#[must_use]
pub fn moment(locale: Locale, door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    let Some(local_day) = local.get(..10) else {
        return instant.to_owned();
    };
    let day = crate::kit::civil::relative_day(locale, local_day, &door.today());
    let time = crate::kit::civil::clock_for(locale, &local, crate::kit::civil::HourCycle::H24);
    if time.is_empty() {
        return day;
    }
    crate::strings::fill(
        &crate::strings::shared::version_when(locale),
        &[("day", &day), ("time", &time)],
    )
}
