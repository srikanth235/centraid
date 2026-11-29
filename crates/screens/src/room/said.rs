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
