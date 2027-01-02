//! The vault's zone, and civil time under it (#1020, D-1020-S2, D-1020-S8).
//!
//! ## One zone source, moved here so there is only one
//!
//! [`FireZone`] and [`ZoneUnset`] are the one resolution of a zone name:
//! recurrence, the task lifecycle and Calendar and Reminders (`crates/apps/calendar`, `crates/apps/reminders`) all read
//! it, and a second reader would be exactly the drift one zone source
//! prevents. It lives at the bottom of the crate graph so every app above the
//! vault can reach it.
//!
//! Two tiers, and a refusal where v0's third was: the caller's own zone (a
//! series' `start_tz`, a task's `tz`), then **the vault's** —
//! `core_vault.settings_json`'s zone —
//! and then nothing. v0's tier 3 read the HOST's clock, which on a VPS is UTC,
//! so "every morning at seven" silently became seven in a place nobody lives.
//!
//! **The host's clock zone is unreachable from this crate by construction**:
//! `jiff` is depended on with `default-features = false` and without
//! `tz-system`, so no code path — ours or the library's — can read `TZ` or
//! `/etc/localtime`. The database is `tzdb-bundle-always`, compiled in.
//!
//! ## The DST policy
//!
//! Three sentences, and this module is where they are enforced:
//!
//! - a **nonexistent** wall time (the spring-forward gap) moves FORWARD by the
//!   gap, as RFC 5545 section 3.3.5 reads it (owner decision on #1173):
//!   [`FireZone::resolve_wall_time_forward`]. ([`FireZone::resolve_wall_time`]
//!   is the strict reading, `None`, that v0 captured and the one-off write
//!   boundary still uses to refuse a time the clocks skip.);
//! - an **overlapping** wall time (the autumn fold) occurs ONCE, at the
//!   EARLIER instant;
//! - a per-instance exception keys off the **unmodified original**
//!   occurrence, even when an override moves what the member sees
//!   ([`super::occurrence`]).

use std::fmt;

use jiff::Timestamp;
use jiff::civil::Weekday;
use jiff::tz::TimeZone;

/// The wall-clock fields a cron expression is matched against.
///
/// Cron's reading of a civil instant: whole minutes, plus the weekday cron
/// counts from Sunday. [`WallTime`] is recurrence's reading of the same thing
/// and carries milliseconds; the two are separate because a cron field is
/// never sub-minute and an occurrence always is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WallClock {
    pub year: i16,
    pub month: i8,
    pub day: i8,
    pub hour: i8,
    pub minute: i8,
    /// 0 = Sunday … 6 = Saturday, as cron counts.
    pub weekday: i8,
}

/// A CIVIL CLOCK VALUE — never an instant.
///
/// A rule expands in wall clock, so this is what identifies an occurrence,
/// and re-anchoring a series must not orphan its exceptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WallTime {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub millisecond: i64,
}

/// A civil clock value resolved into an instant, and whether the wall clock it
/// came from happens twice that day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWallTime {
    /// `YYYY-MM-DDTHH:MM:SS.mmmZ`, the one instant spelling this tree writes.
    pub instant: String,
    /// The autumn fold: the same wall clock exists at two instants and this is
    /// the EARLIER of them.
    pub overlap: bool,
}

/// A zone that resolved. The newtype exists so a resolved zone cannot be
/// confused with a name a manifest happened to carry.
#[derive(Debug, Clone)]
pub struct FireZone {
    name: String,
    zone: TimeZone,
}

/// The civil day `instant` falls on in the zone `name` says, else in UTC.
#[must_use]
pub fn day_in(name: Option<&str>, instant: &str) -> Option<String> {
    let millis = super::recurrence::parse_instant_ms(instant)?;
    let zone = FireZone::resolve(name, Some("UTC")).ok()?;
    let wall = zone.wall_clock(millis);
    Some(format!(
        "{:04}-{:02}-{:02}",
        wall.year, wall.month, wall.day
    ))
}

/// Every name in the bundled database, the older ones too.
pub fn names() -> impl Iterator<Item = String> {
    jiff::tz::db()
        .available()
        .map(|name| name.as_str().to_owned())
}

impl FireZone {
    /// Look up an IANA name in the **bundled** zone database.
    pub fn named(name: &str) -> Result<Self, ZoneUnset> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(ZoneUnset::Missing);
        }
        TimeZone::get(trimmed)
            .map(|zone| Self {
                name: trimmed.to_owned(),
                zone,
            })
            .map_err(|_| ZoneUnset::Unknown {
                name: trimmed.to_owned(),
            })
    }

    /// The two tiers, in order. `trigger_tz` is the caller's — a cron
    /// trigger's `tz`, an event's `start_tz`, a task's `tz`; `vault_zone` is
    /// `core_vault.settings_json`'s. **There is no third argument** — that is
    /// the deletion, expressed in the signature.
    ///
    /// An INVALID caller zone is not silently demoted to the vault's: a
    /// manifest that names `Asia/Calcutta/2` meant something, and firing it in
    /// another zone would be answering a question nobody asked. Manifest
    /// validation refuses it first; this refusal is the backstop for a row
    /// that predates the check.
    pub fn resolve(trigger_tz: Option<&str>, vault_zone: Option<&str>) -> Result<Self, ZoneUnset> {
        if let Some(name) = trigger_tz.map(str::trim).filter(|name| !name.is_empty()) {
            return Self::named(name);
        }
        match vault_zone.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => Self::named(name),
            None => Err(ZoneUnset::Missing),
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The resolved `jiff` zone.
    ///
    /// Exposed for a caller that walks civil DATES through it (a day's own
    /// span is 23, 24 or 25 hours, and that is how both copies of a fall-back
    /// minute land in one walk). It is not a hole in the two-tier
    /// rule: a `TimeZone` can only be obtained by resolving one, and the
    /// bundled database is the only source this build links.
    #[must_use]
    pub const fn time_zone(&self) -> &TimeZone {
        &self.zone
    }

    /// The wall-clock fields at an instant, in this zone.
    #[must_use]
    pub fn wall_clock(&self, millis: i64) -> WallClock {
        let stamp = Timestamp::from_millisecond(millis).unwrap_or(Timestamp::UNIX_EPOCH);
        let civil = self.zone.to_datetime(stamp);
        WallClock {
            year: civil.year(),
            month: civil.month(),
            day: civil.day(),
            hour: civil.hour(),
            minute: civil.minute(),
            weekday: sunday_zero(civil.weekday()),
        }
    }

    /// The full civil reading of an instant in this zone — v0's `zonedParts`
    /// (`timezone.ts:43`). Milliseconds come from the INSTANT rather than the
    /// zone, exactly as v0's `date.getUTCMilliseconds()` does: no zone on
    /// earth has a sub-second offset.
    #[must_use]
    pub fn zoned_parts(&self, millis: i64) -> WallTime {
        let stamp = Timestamp::from_millisecond(millis).unwrap_or(Timestamp::UNIX_EPOCH);
        let civil = self.zone.to_datetime(stamp);
        WallTime {
            year: i64::from(civil.year()),
            month: i64::from(civil.month()),
            day: i64::from(civil.day()),
            hour: i64::from(civil.hour()),
            minute: i64::from(civil.minute()),
            second: i64::from(civil.second()),
            millisecond: millis.rem_euclid(1_000),
        }
    }

    /// The zone's offset from UTC in minutes at an instant. The DST detector's
    /// input: a fall-back is an offset that decreased.
    #[must_use]
    pub fn offset_minutes(&self, millis: i64) -> i32 {
        let stamp = Timestamp::from_millisecond(millis).unwrap_or(Timestamp::UNIX_EPOCH);
        self.zone.to_offset(stamp).seconds() / 60
    }

    /// The zone's offset from UTC in milliseconds at an instant.
    fn offset_ms(&self, millis: i64) -> i64 {
        wall_epoch(self.zoned_parts(millis)) - millis
    }

    #[must_use]
    pub fn resolve_datetime(&self, value: &str) -> Option<String> {
        if !value.contains('T') {
            return None;
        }
        if let Ok(instant) = value.parse::<Timestamp>() {
            return Some(crate::clock::format_iso_ms(instant.as_millisecond()));
        }
        value.parse::<jiff::civil::DateTime>().ok()?;
        self.resolve_wall_time(parse_wall_iso(value)?)
            .map(|resolved| resolved.instant)
    }

    /// RESOLVE A CIVIL CLOCK VALUE INTO AN INSTANT — the DST policy, in one
    /// function (v0's `resolveWallTime`, `timezone.ts:96`).
    ///
    /// A **gap** returns `None`: the wall time exists at no instant. (A SERIES
    /// does not skip it: [`Self::resolve_wall_time_forward`] is RFC 5545's
    /// reading, which moves it forward by the gap.) An **overlap** returns
    /// the EARLIER of the two instants with `overlap: true`, so a caller can
    /// explain it and a window cannot emit the occurrence twice.
    ///
    /// The three probes are v0's, kept rather than swapped for `jiff`'s own
    /// ambiguity API, because the parity corpus is generated from v0 and the
    /// two must answer identically on every case in it — including the ones a
    /// library's "compatible" disambiguation would round the other way.
    #[must_use]
    pub fn resolve_wall_time(&self, value: WallTime) -> Option<ResolvedWallTime> {
        let naive = wall_epoch(value);
        let mut offsets = [
            self.offset_ms(naive.saturating_sub(86_400_000)),
            self.offset_ms(naive),
            self.offset_ms(naive.saturating_add(86_400_000)),
        ];
        offsets.sort_unstable();
        let mut candidates: Vec<i64> = offsets
            .into_iter()
            .map(|offset| naive - offset)
            .filter(|candidate| self.zoned_parts(*candidate) == value)
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let first = *candidates.first()?;
        Some(ResolvedWallTime {
            instant: crate::clock::format_iso_ms(first),
            overlap: candidates.len() > 1,
        })
    }

    /// RESOLVE A SERIES' WALL CLOCK THE WAY RFC 5545 SECTION 3.3.5 READS IT
    /// (owner decision on #1173, so a calendar followed from EventKit and
    /// CalendarContract expands exactly the phone's occurrences).
    ///
    /// An existing wall time and a fold are [`Self::resolve_wall_time`]'s: an
    /// overlap is the EARLIER instant. A wall time in a spring-forward **gap**
    /// moves FORWARD by the gap: it is read with the offset in force before
    /// the change, so 02:30 New York on the gap day is 03:30 EDT. Never `None`
    /// for a real zone.
    #[must_use]
    pub fn resolve_wall_time_forward(&self, value: WallTime) -> ResolvedWallTime {
        if let Some(resolved) = self.resolve_wall_time(value) {
            return resolved;
        }
        // THE GAP: no instant carries this wall clock. The offset a day
        // earlier is the one in force before the change.
        let naive = wall_epoch(value);
        let before = i64::from(self.offset_minutes(naive.saturating_sub(86_400_000))) * 60_000;
        ResolvedWallTime {
            instant: crate::clock::format_iso_ms(naive - before),
            overlap: false,
        }
    }

    /// The dedupe key a fall-back's two absolute minutes share.
    ///
    /// v0's `wallClockMinuteKey`, with one difference: the zone name is always
    /// present, because there is no `"local"` case left to spell.
    #[must_use]
    pub fn wall_minute_key(&self, millis: i64) -> String {
        let wall = self.wall_clock(millis);
        format!(
            "{}:{}:{}:{}:{}:{}",
            wall.year, wall.month, wall.day, wall.hour, wall.minute, self.name
        )
    }
}

impl PartialEq for FireZone {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for FireZone {}

impl fmt::Display for FireZone {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.name)
    }
}

/// Where v0's tier 3 was. **A typed refusal, surfaced as a system signal** —
/// never a fallback, and never a log line.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ZoneUnset {
    /// Neither the trigger nor the vault names a zone.
    #[error(
        "this schedule cannot be set until this vault has a time zone: the trigger names none and \
         this vault's settings name none, and the machine's own clock is not an answer — a \
         gateway on a server runs in UTC, so \"every morning at seven\" would mean seven in a \
         place nobody lives"
    )]
    Missing,
    /// A name that is not in the bundled zone database.
    #[error(
        "\"{name}\" is not a time zone this build knows; schedules are resolved against a zone \
         database compiled into the binary, so the answer does not change when a host is \
         reinstalled"
    )]
    Unknown { name: String },
}

/// THE SECOND TIER'S NAME, read off `core_vault.settings_json` — the one
/// place its spellings are listed, so the command plane and the app-query arm
/// cannot disagree about which key names a vault's zone.
///
/// `timeZone` is v0's spelling; `timezone` and `time_zone` are read because a
/// settings blob is owner-edited JSON and all three have been written. An
/// empty name, a settings value that does not parse and a blob that names no
/// zone are all `None`: "this vault names no zone", which [`FireZone::resolve`]
/// turns into [`ZoneUnset::Missing`] rather than into anybody's clock.
#[must_use]
pub fn zone_of_settings(settings_json: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(settings_json).ok()?;
    parsed
        .get("timeZone")
        .or_else(|| parsed.get("timezone"))
        .or_else(|| parsed.get("time_zone"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// Cron's weekday numbering (0 = Sunday), from `jiff`'s.
#[must_use]
pub const fn sunday_zero(weekday: Weekday) -> i8 {
    match weekday {
        Weekday::Sunday => 0,
        Weekday::Monday => 1,
        Weekday::Tuesday => 2,
        Weekday::Wednesday => 3,
        Weekday::Thursday => 4,
        Weekday::Friday => 5,
        Weekday::Saturday => 6,
    }
}

// ---------------------------------------------------------------------------
// Civil arithmetic. All of it in wall clock, none of it through an instant.
// ---------------------------------------------------------------------------

/// The wall clock's own epoch: what `Date.UTC(y, m-1, d, …)` returns.
///
/// **This is not an instant.** It is a total order over civil clock values,
/// which is all the expander needs to step, compare and sort them; converting
/// to an instant is [`FireZone::resolve_wall_time`]'s job and happens once,
/// at the end.
#[must_use]
pub fn wall_epoch(value: WallTime) -> i64 {
    crate::clock::days_from_civil(value.year, value.month, value.day) * 86_400_000
        + value.hour * 3_600_000
        + value.minute * 60_000
        + value.second * 1_000
        + value.millisecond
}

/// The inverse: the civil fields of a wall epoch.
#[must_use]
pub fn wall_from_epoch(millis: i64) -> WallTime {
    let days = millis.div_euclid(86_400_000);
    let rest = millis.rem_euclid(86_400_000);
    let (year, month, day) = crate::clock::civil_from_days(days);
    WallTime {
        year,
        month,
        day,
        hour: rest / 3_600_000,
        minute: (rest % 3_600_000) / 60_000,
        second: (rest % 60_000) / 1_000,
        millisecond: rest % 1_000,
    }
}

/// v0's `parseWallIso` (`timezone.ts:119`): `YYYY-MM-DD` with an optional
/// `THH:MM(:SS(.mmm)?)?` tail, and **a round-trip check** so `2026-02-31` is
/// refused rather than normalised into March.
///
/// A trailing `Z` or offset is IGNORED, exactly as v0's regex ignores it: the
/// caller that wants an instant parses one, and the caller that wants the
/// series' wall clock wants these fields.
#[must_use]
pub fn parse_wall_iso(value: &str) -> Option<WallTime> {
    let bytes = value.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = digits(value.get(0..4)?)?;
    let month: i64 = digits(value.get(5..7)?)?;
    let day: i64 = digits(value.get(8..10)?)?;
    let (hour, minute, second, millisecond) = if bytes.get(10) == Some(&b'T') {
        if bytes.len() < 16 || bytes[13] != b':' {
            return None;
        }
        let hour: i64 = digits(value.get(11..13)?)?;
        let minute: i64 = digits(value.get(14..16)?)?;
        let (second, millisecond) = if bytes.get(16) == Some(&b':') {
            let second: i64 = digits(value.get(17..19)?)?;
            let millisecond = if bytes.get(19) == Some(&b'.') {
                let mut taken = String::new();
                for byte in bytes.iter().skip(20).take(3) {
                    if !byte.is_ascii_digit() {
                        break;
                    }
                    taken.push(char::from(*byte));
                }
                if taken.is_empty() {
                    return None;
                }
                // `.5` is 500 ms, as `padEnd(3, "0")` reads it.
                while taken.len() < 3 {
                    taken.push('0');
                }
                digits(&taken)?
            } else {
                0
            };
            (second, millisecond)
        } else {
            (0, 0)
        };
        (hour, minute, second, millisecond)
    } else {
        (0, 0, 0, 0)
    };
    let parsed = WallTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond,
    };
    // THE ROUND TRIP IS THE CALENDAR CHECK. `Date.UTC` normalises February 31
    // into March 3 and only the comparison notices.
    let round_trip = wall_from_epoch(wall_epoch(parsed));
    if round_trip.year != parsed.year
        || round_trip.month != parsed.month
        || round_trip.day != parsed.day
    {
        return None;
    }
    Some(parsed)
}

fn digits(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// v0's `wallIso` (`timezone.ts:145`). Milliseconds appear only when non-zero,
/// which is the spelling every stored occurrence key already carries.
#[must_use]
pub fn wall_iso(value: WallTime, include_time: bool) -> String {
    let date = format!("{:04}-{:02}-{:02}", value.year, value.month, value.day);
    if !include_time {
        return date;
    }
    let milliseconds = if value.millisecond > 0 {
        format!(".{:03}", value.millisecond)
    } else {
        String::new()
    };
    format!(
        "{date}T{:02}:{:02}:{:02}{milliseconds}",
        value.hour, value.minute, value.second
    )
}

/// Add whole days in wall clock. Never through an instant, so a DST day is
/// still one day long here — which is the whole point: a 09:00 series stays a
/// 09:00 series across the change.
#[must_use]
pub fn add_wall_days(value: WallTime, days: i64) -> WallTime {
    wall_from_epoch(wall_epoch(value) + days * 86_400_000)
}

/// 0 = Sunday … 6 = Saturday, for a civil date.
#[must_use]
pub fn wall_weekday(value: WallTime) -> i64 {
    // 1970-01-01 was a Thursday (4).
    (wall_epoch(value).div_euclid(86_400_000) + 4).rem_euclid(7)
}

const fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub(super) const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vaults_zone_is_read_under_each_spelling_and_nothing_is_none() {
        for blob in [
            r#"{"timeZone":"Asia/Kolkata"}"#,
            r#"{"timezone":"Asia/Kolkata"}"#,
            r#"{"time_zone":" Asia/Kolkata "}"#,
        ] {
            assert_eq!(zone_of_settings(blob).as_deref(), Some("Asia/Kolkata"));
        }
        // Founding writes `{}`: no zone, and no guess at one.
        for blob in ["{}", r#"{"timeZone":""}"#, r#"{"timeZone":5}"#, "not json"] {
            assert_eq!(zone_of_settings(blob), None, "{blob}");
        }
    }

    #[test]
    fn a_gap_wall_time_resolves_to_nothing() {
        // 2026-03-08 02:30 does not exist in New York: the clock jumps 02:00
        // to 03:00.
        let zone = FireZone::named("America/New_York").expect("a real zone");
        let gap = parse_wall_iso("2026-03-08T02:30:00").expect("a wall clock");
        assert_eq!(zone.resolve_wall_time(gap), None);
    }

    #[test]
    fn an_overlapping_wall_time_resolves_once_at_the_earlier_instant() {
        // 2026-11-01 01:30 happens twice in New York.
        let zone = FireZone::named("America/New_York").expect("a real zone");
        let fold = parse_wall_iso("2026-11-01T01:30:00").expect("a wall clock");
        let resolved = zone.resolve_wall_time(fold).expect("a fold still occurs");
        assert!(resolved.overlap, "the fold is marked");
        // EDT is UTC-4, EST is UTC-5; the earlier instant is the EDT one.
        assert_eq!(resolved.instant, "2026-11-01T05:30:00.000Z");
    }

    #[test]
    fn an_explicit_offset_resolves_a_fold_and_an_incomplete_datetime_never_picks_a_time() {
        let zone = FireZone::named("America/New_York").unwrap();
        for (value, utc) in [
            ("2026-11-01T01:30", "2026-11-01T05:30:00.000Z"),
            ("2026-11-01T01:30:00-05:00", "2026-11-01T06:30:00.000Z"),
            ("2026-11-01T06:30:00.123Z", "2026-11-01T06:30:00.123Z"),
        ] {
            assert_eq!(zone.resolve_datetime(value).as_deref(), Some(utc));
        }
        for value in [
            "2026-11-01",
            "2026-03-08T02:30",
            "2026-02-29T12:00",
            "2026-11-01T02:30oops",
        ] {
            assert_eq!(zone.resolve_datetime(value), None);
        }
    }

    #[test]
    fn an_ordinary_wall_time_resolves_unambiguously() {
        let zone = FireZone::named("Asia/Kolkata").expect("a real zone");
        let wall = parse_wall_iso("2026-06-01T09:00:00").expect("a wall clock");
        let resolved = zone.resolve_wall_time(wall).expect("an ordinary day");
        assert!(!resolved.overlap);
        assert_eq!(resolved.instant, "2026-06-01T03:30:00.000Z");
    }

    #[test]
    fn february_thirty_first_is_refused_rather_than_normalised() {
        assert_eq!(parse_wall_iso("2026-02-31"), None);
        assert!(parse_wall_iso("2028-02-29").is_some(), "a leap day is real");
        assert_eq!(parse_wall_iso("2027-02-29"), None);
    }

    #[test]
    fn the_weekday_is_sunday_zero() {
        // 2026-01-04 is a Sunday.
        let sunday = parse_wall_iso("2026-01-04").expect("a date");
        assert_eq!(wall_weekday(sunday), 0);
        assert_eq!(wall_weekday(add_wall_days(sunday, 5)), 5);
    }

    #[test]
    fn there_is_no_third_tier() {
        assert_eq!(FireZone::resolve(None, None), Err(ZoneUnset::Missing));
        assert_eq!(
            FireZone::resolve(Some("Mars/Olympus"), Some("Asia/Kolkata")),
            Err(ZoneUnset::Unknown {
                name: "Mars/Olympus".to_owned()
            }),
            "an invalid caller zone is refused, never demoted to the vault's"
        );
        assert_eq!(
            FireZone::resolve(None, Some("Asia/Kolkata"))
                .expect("the vault's zone")
                .name(),
            "Asia/Kolkata"
        );
    }

    #[test]
    fn a_wall_clock_round_trips_through_its_epoch() {
        for text in [
            "2026-03-01T09:00:00.500",
            "2026-12-31T23:59:59",
            "1970-01-01T00:00:00",
            "2026-03-01",
        ] {
            let wall = parse_wall_iso(text).expect(text);
            assert_eq!(wall_from_epoch(wall_epoch(wall)), wall, "{text}");
        }
    }
}
