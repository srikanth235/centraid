//! THE ONE HONEST LINE, FROM THE CORE'S READING (#1080 ruling 7).
//!
//! A pure function of [`Reading`], so a test proves every sentence without a
//! core. Its one rule is the umbrella's UI invariant: **the line never says more
//! than a gateway acknowledged.** "Backed up" with no qualifier needs the
//! current records acknowledged AND every item confirmed; newer records lead
//! with the changes still waiting. Home draws the same value in
//! its lockup, so both read one set of words.

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_fill::backup::Backup;
use wire::backup_line::Tone;

use super::claim::bytes;
use super::reading::{Footing, Reading};
pub use crate::kit::quantity::grouped;
use crate::strings::{Locale, backup as words, backup_home as words_home, fill};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// An acknowledgement older than this, or a gateway unreached as long, earns
/// attention.
pub const STALE_MS: i64 = 3 * DAY_MS;

/// How far ahead of this phone's clock an acknowledgement may read before it is not believed:
/// two clocks differ by seconds, not by hours (#1188, B11).
pub const CLOCK_TOLERANCE_MS: i64 = 5 * MINUTE_MS;

/// A day: one night shift missed is ordinary, a whole day without an
/// acknowledgement is not.
pub const BACKLOG_STOOD_MS: i64 = DAY_MS;

/// Every reason that can hold items, in the order the line lists them.
const REASONS: [wire::WaitReason; 14] = [
    wire::WaitReason::Wifi,
    wire::WaitReason::Charger,
    wire::WaitReason::Gateway,
    wire::WaitReason::Icloud,
    wire::WaitReason::LibraryUnreadable,
    wire::WaitReason::Bytes,
    wire::WaitReason::Window,
    wire::WaitReason::Relayed,
    wire::WaitReason::Ask,
    wire::WaitReason::Untrusted,
    wire::WaitReason::Refused,
    wire::WaitReason::TooLarge,
    wire::WaitReason::RefusedOther,
    wire::WaitReason::PairAgain,
];

/// No paired backup device has answered within [`STALE_MS`] (or none ever has). One predicate for
/// the line's attention and the page's "not reached".
#[must_use]
pub fn unreached(reading: &Reading, now_ms: i64) -> bool {
    !reading
        .destinations
        .iter()
        .any(|d| d.last_seen_ms.is_some_and(|at| now_ms - at <= STALE_MS))
}

/// THE OLDEST ITEM STILL UNCONFIRMED HAS WAITED LONGER THAN [`STALE_MS`] (#1188): a backlog of
/// originals warns however recent the records' acknowledgement was. While a pass runs the
/// backlog is being worked on, so it does not warn. A time ahead of this phone's clock by more
/// than [`CLOCK_TOLERANCE_MS`] is not believed (a clock set ahead and corrected) and counts as
/// stood, like an acknowledgement dated in the future.
#[must_use]
pub fn backlog_old(reading: &Reading, now_ms: i64, running: bool) -> bool {
    !running
        && reading.unconfirmed() > 0
        && reading
            .oldest_waiting_ms
            .is_some_and(|at| now_ms - at > STALE_MS || at - now_ms > CLOCK_TOLERANCE_MS)
}

/// WHETHER ANYTHING ABOUT THIS BACKUP IS OWED A LOOK: the one reading the line's tone and the
/// status card's condition are both made from, so the card can never be green beside a warning
/// line. A vault that moved and one with no device are the callers' own cases.
#[must_use]
pub fn warns(reading: &Reading, now_ms: i64, running: bool) -> bool {
    needs_the_member(reading, now_ms, running) || still_waiting(reading)
}

/// WHETHER SOMEONE HAS TO ACT, not only wait: a damaged vault, no device or none that knows this
/// phone, nothing acknowledged yet, an acknowledgement or a device gone quiet for too long, the
/// wrong machine answering, a device that is full, paused, older or refusing, a backlog that has
/// stood. The status circle is amber for these and grey for [`still_waiting`] alone.
#[must_use]
pub fn needs_the_member(reading: &Reading, now_ms: i64, running: bool) -> bool {
    if reading.damaged
        || reading.newest_damaged()
        || reading.destinations.is_empty()
        || reading.destinations.iter().all(|d| d.pair_again)
    {
        return true;
    }
    let Some(acked) = reading.last_ack_ms else {
        return true;
    };
    // AN ACKNOWLEDGEMENT DATED IN THE FUTURE is a clock that was set ahead and corrected: it
    // says nothing of when the backup last ran, so it does not hold the stale warning off
    // until the real date catches up (#1188, B11).
    let from_the_future = acked - now_ms > CLOCK_TOLERANCE_MS;
    // A MACHINE THAT IS NOT THE GATEWAY answered at its address (#1080): the member is owed a
    // look, however recent the ack.
    now_ms - acked > STALE_MS
        || from_the_future
        || unreached(reading, now_ms)
        || reading.waiting_for(wire::WaitReason::Untrusted) > 0
        || reading
            .destinations
            .iter()
            .any(|d| !matches!(d.footing(), Footing::Current | Footing::Behind) || d.reach != 0)
        || backlog_old(reading, now_ms, running)
}

/// HOW LONG [`needs_the_member`] STAYS FALSE, for what must know it while Centraid is closed: until
/// something new is learned, only time turns it.
#[must_use]
pub fn holds(status: &wire::BackupStatusResponse, now_ms: i64) -> Backup {
    let reading = Reading::from_wire(status);
    if reading.destinations.is_empty() {
        return Backup::Off;
    }
    if needs_the_member(&reading, now_ms, false) {
        return Backup::Stopped;
    }
    let seen = reading.destinations.iter().filter_map(|d| d.last_seen_ms);
    let waiting = reading
        .oldest_waiting_ms
        .filter(|_| reading.unconfirmed() > 0);
    let from_ms = reading.last_ack_ms.max(waiting);
    let until_ms = [reading.last_ack_ms, seen.max(), waiting]
        .into_iter()
        .flatten()
        .min();
    match (from_ms, until_ms) {
        (Some(from_ms), Some(until_ms)) => Backup::Works {
            from_ms: from_ms - CLOCK_TOLERANCE_MS,
            until_ms: until_ms + STALE_MS,
        },
        _ => Backup::Stopped,
    }
}

/// THE PHONE IS SIMPLY WAITING ITS TURN: edits not yet sent, photos still being found, a device
/// catching up.
#[must_use]
pub fn still_waiting(reading: &Reading) -> bool {
    !reading.records_held()
        || reading.discovery_pending > 0
        || reading
            .destinations
            .iter()
            .any(|d| d.footing() != Footing::Current)
}

/// ABOUT A DAY AFTER THE MEMBER'S FIRST ITEM Home asks to pair (2026-11-17, `HomeBackupDayTwo`):
/// before that a vault with nothing to lose says nothing, and an unpaired vault with no item of the
/// member's says nothing at all. Pure over the reading and this phone's clock.
#[must_use]
pub fn pair_owed(reading: &Reading, now_ms: i64) -> bool {
    reading
        .first_item_ms
        .is_some_and(|first| now_ms - first >= DAY_MS)
}

/// The forgotten backup device that still keeps a copy, and when that copy was made.
#[must_use]
pub fn kept_copy(reading: &Reading) -> Option<(&str, i64)> {
    let (label, at) = reading.forgotten.as_ref()?;
    Some((label.as_str(), (*at)?))
}

/// THE ONE COUNT OF PHOTOS ("21 of 156 photos"), on Home, Backup and in Photos, for as long as the
/// backup device does not hold every one.
#[must_use]
pub fn photos(locale: Locale, reading: &Reading) -> Option<String> {
    photo_count(locale, reading.photos_held, reading.photos_total)
}

/// The same count for the Photos page while photos still come in from the camera roll. With nothing
/// paired, show the import count until the only items left have failed to read.
/// A failure to read a previously imported original is a separate backup issue.
#[must_use]
pub fn photos_coming(locale: Locale, reading: &Reading) -> Option<String> {
    if reading.discovery_pending == 0 {
        None
    } else if reading.destinations.is_empty() {
        if reading.discovery_pending == reading.discovery_unreadable {
            let count = reading.discovery_unreadable;
            return Some(fill(
                &words::backup_unreadable_photos(locale, count),
                &[("count", &grouped(count))],
            ));
        }
        let total = reading.photos_total;
        photo_count(
            locale,
            total.saturating_sub(reading.discovery_pending),
            total,
        )
    } else {
        photos(locale, reading)
    }
}

#[must_use]
pub fn photo_count(locale: Locale, held: u64, total: u64) -> Option<String> {
    (held < total).then(|| {
        fill(
            &words::backup_photos_part(locale),
            &[("held", &grouped(held)), ("total", &grouped(total))],
        )
    })
}

/// The line for one vault. `reading` `None` is "the core could not be asked" (a
/// resting vault): the line is empty and the view draws nothing. `running` is whether a pass is
/// going right now: "Backing up" is said only then. `now_ms` is this phone's clock, for
/// "2 minutes ago" only.
#[must_use]
pub fn line(
    locale: Locale,
    reading: Option<&Reading>,
    frozen: bool,
    running: bool,
    now_ms: i64,
) -> wire::BackupLine {
    if frozen {
        return finish(wire::BackupLine {
            sentence: words::backup_line_frozen(locale),
            detail: words::backup_detail_frozen(locale),
            status: words::backup_status_frozen(locale),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    let Some(reading) = reading else {
        return wire::BackupLine::default();
    };
    // A DAMAGED VAULT IS NOT BACKED UP, however recent the last backup: the quick check found it
    // before a head could be signed, so nothing new is made and the restore door is offered
    // (#1191, V21, B16).
    if reading.damaged {
        return finish(wire::BackupLine {
            sentence: words::backup_line_damaged(locale),
            status: words::backup_status_damaged(locale),
            detail: words::backup_detail_damaged(locale),
            tone: Tone::Urgent as i32,
            ..Default::default()
        });
    }
    if reading.record_damaged {
        let sentence = words_home::line_needs_attention(locale);
        return finish(wire::BackupLine {
            status: sentence.clone(),
            sentence,
            detail: words_home::card_record_damaged(locale),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    if let Some(device) = problem_device(reading).filter(|d| d.footing() == Footing::Unsettled) {
        let sentence = problem_title(locale, device);
        return finish(wire::BackupLine {
            status: sentence.clone(),
            sentence,
            detail: words::backup_detail_frozen(locale),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    // A RESTORE IS BRINGING THE PHOTOS BACK (#1209, R3): the vault is open, and the line says how
    // far, previews first, then the originals. Counts only, never a time.
    if let Some(progress) = &reading.restoring
        && let Some(sentence) = restore_sentence(locale, progress)
    {
        return finish(wire::BackupLine {
            status: sentence.clone(),
            sentence,
            tone: if progress.needs_space {
                Tone::Attention
            } else {
                Tone::Quiet
            } as i32,
            ..Default::default()
        });
    }
    let waiting = waiting_rows(locale, reading);
    if reading.destinations.is_empty() && kept_copy(reading).is_some() {
        return finish(wire::BackupLine {
            sentence: words::backup_line_stopped(locale),
            status: words::backup_line_stopped(locale),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    if reading.destinations.is_empty() {
        return finish(wire::BackupLine {
            detail: detail(locale, reading),
            sentence: words::backup_line_unpaired(locale),
            status: words::backup_status_unpaired(locale),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    // EVERY GATEWAY REFUSED THIS PHONE'S TOKEN (#1080, the sweep's F2): the
    // ledger may still say "all acknowledged", but no gateway will take anything
    // now, so the line says to pair again rather than that everything is backed
    // up. One gateway among several refusing is not that: the others carry the
    // backup, and only the tone earns a look.
    if reading.destinations.iter().all(|d| d.pair_again) {
        let name = problem_device(reading).map_or_else(String::new, |d| device_name(locale, d));
        return finish(wire::BackupLine {
            waiting,
            sentence: fill(&words_home::device_unknown(locale), &[("name", &name)]),
            status: words::backup_status_pair_again(locale),
            // NO "ALL 901 KB IS BACKED UP" BESIDE "PAIR IT AGAIN": a device that does not know this
            // phone confirms nothing, so the line says only when it last did.
            detail: last_backup(locale, reading.last_ack_ms, now_ms),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    // DAMAGE WITHDRAWS THE CLAIM: no time and no "Backed up" until a later check opens the backup.
    if reading.newest_damaged() {
        let sentence = words_home::line_needs_attention(locale);
        return finish(wire::BackupLine {
            status: sentence.clone(),
            sentence,
            detail: words_home::card_newest_damaged(locale),
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    // "17.8 MB, none of it backed up yet" beside records that are held reads as no backup at all.
    let detail = if reading.records_held()
        && reading.total_bytes > 0
        && reading.confirmed_bytes == 0
        && !waiting.is_empty()
    {
        String::new()
    } else {
        detail(locale, reading)
    };
    let Some(acked) = reading.last_ack_ms else {
        let never = wire::BackupLine {
            waiting,
            sentence: words::backup_line_never(locale),
            status: words::backup_status_never(locale),
            detail,
            tone: Tone::Attention as i32,
            ..Default::default()
        };
        // A rollback takes the acknowledgements with it, yet a backup exists there: say whose.
        return finish(
            if problem_device(reading).is_some_and(|d| d.footing() == Footing::RolledBack) {
                name_device(locale, reading, never)
            } else {
                never
            },
        );
    };
    if !running && (reading.pending_writes > 0 || reading.discovery_pending > 0) {
        let when = ago(locale, acked, now_ms);
        let acked_line = fill(&words::backup_card_acked(locale), &[("when", &when)]);
        let (sentence, detail, waiting) = if reading.pending_writes > 0 {
            let detail = format!("{acked_line}\n{}", words::backup_pending_edits_note(locale));
            (words::backup_pending_edits(locale), detail, waiting)
        } else {
            let found = said(&waiting);
            let detail = if found.is_empty() {
                acked_line
            } else {
                format!("{found}.\n{acked_line}")
            };
            let photos = photos(locale, reading).unwrap_or_default();
            let sentence = fill(&words::backup_line_photos(locale), &[("photos", &photos)]);
            (sentence, detail, Vec::new())
        };
        let sentence = problem_device(reading).map_or_else(
            || sentence.clone(),
            |device| format!("{}. {sentence}", problem_title(locale, device)),
        );
        return finish(wire::BackupLine {
            status: sentence.clone(),
            sentence,
            waiting,
            detail,
            tone: Tone::Attention as i32,
            ..Default::default()
        });
    }
    let whole = reading.unconfirmed() == 0 && reading.records_held();
    let when = ago(locale, acked, now_ms);
    let photos = photos(locale, reading);
    let stood = backlog_old(reading, now_ms, running);
    let mut backlog = false;
    let sentence = if whole {
        fill(&words::backup_line_done(locale), &[("when", &when)])
    } else if let (Some(photos), Some(oldest)) = (
        &photos,
        reading
            .oldest_waiting_ms
            .filter(|at| stood && now_ms - *at > STALE_MS),
    ) {
        backlog = true;
        fill(
            &words::backup_line_backlog(locale),
            &[("photos", photos), ("age", &span(locale, now_ms - oldest))],
        )
    } else if running || reading.unconfirmed() == 0 || !reading.records_held() {
        fill(&words::backup_line_records(locale), &[("when", &when)])
    } else {
        // RECORDS ARE BACKED UP and photos wait: said as it is, the waiting rows under it say
        // what and why.
        fill(&words::backup_line_done(locale), &[("when", &when)])
    };
    // A pass is busy only while it runs; a vault whose records or photos wait never reads whole.
    let status = if whole {
        fill(&words::backup_status_done(locale), &[("when", &when)])
    } else if running && let Some(photos) = &photos {
        fill(
            &words::backup_status_photos_running(locale),
            &[("photos", photos)],
        )
    } else if running {
        fill(
            &words::backup_status_catching_up(locale),
            &[("when", &when)],
        )
    } else if waiting.is_empty() || !reading.records_held() {
        // NOTHING NAMED WAITS or the records are not held yet: only the records are claimed.
        fill(&words::backup_status_records(locale), &[("when", &when)])
    } else {
        let reasons = said(&waiting);
        match &photos {
            Some(photos) => fill(
                &words::backup_status_photos_waiting(locale),
                &[("photos", photos), ("waiting", &reasons)],
            ),
            None => fill(
                &words::backup_status_waiting(locale),
                &[("when", &when), ("waiting", &reasons)],
            ),
        }
    };
    let waits = !running
        && waiting
            .iter()
            .any(|row| row.reason != wire::backup_waiting_row::Reason::Ask as i32);
    let shows_waiting = !waiting.is_empty();
    let detail = if backlog && reading.records_held() {
        fill(&words::backup_detail_records(locale), &[("when", &when)])
    } else if shows_waiting && !running {
        String::new()
    } else {
        detail
    };
    let built = wire::BackupLine {
        waiting,
        sentence,
        status,
        detail,
        tone: if waits || warns(reading, now_ms, running) {
            Tone::Attention
        } else {
            Tone::Quiet
        } as i32,
        ..Default::default()
    };
    if names_a_device(reading, running) {
        let mut built = built;
        built.detail = last_backup(locale, reading.last_ack_ms, now_ms);
        finish(name_device(locale, reading, built))
    } else {
        finish(built)
    }
}

/// What waits and why, as one run of sentences with no last full stop.
fn said(waiting: &[wire::BackupWaitingRow]) -> String {
    waiting
        .iter()
        .map(|row| row.sentence.trim_end_matches('.'))
        .collect::<Vec<_>>()
        .join(". ")
}

fn last_backup(locale: Locale, acked: Option<i64>, now_ms: i64) -> String {
    acked.map_or_else(String::new, |at| {
        fill(
            &words::backup_dest_acked(locale),
            &[("when", &ago(locale, at, now_ms))],
        )
    })
}

/// Report previews first, then every remaining original file. A vault can
/// include documents and videos in addition to the photos shown in its grid.
#[must_use]
pub fn restore_sentence(locale: Locale, restoring: &wire::RestoreProgress) -> Option<String> {
    if restoring.needs_space {
        return Some(words::restore_needs_space(locale));
    }
    let (template, back, total) = if restoring.previews_back < restoring.previews_total {
        (
            words::backup_restoring_previews(locale),
            restoring.previews_back,
            restoring.previews_total,
        )
    } else if restoring.originals_back < restoring.originals_total {
        (
            words::backup_restoring_originals(locale),
            restoring.originals_back,
            restoring.originals_total,
        )
    } else {
        return None;
    };
    Some(fill(
        &template,
        &[("back", &grouped(back)), ("total", &grouped(total))],
    ))
}

/// The name the member gave a backup device, or the plain word for one with none.
#[must_use]
pub fn device_name(locale: Locale, destination: &super::reading::Destination) -> String {
    if destination.label.trim().is_empty() {
        words::backup_unnamed(locale)
    } else {
        destination.label.clone()
    }
}

/// Whether the card names its paired device. A device that is only behind is not named while a pass
/// runs: the pass is what catches it up, and the card says the pass.
#[must_use]
pub fn names_a_device(reading: &Reading, running: bool) -> bool {
    problem_device(reading).is_some_and(|d| !(running && d.footing() == Footing::Behind))
}

/// Ordinary transfer delays already have waiting rows.
#[must_use]
pub fn problem_device(reading: &Reading) -> Option<&super::reading::Destination> {
    reading.destinations.first().filter(|d| match d.footing() {
        Footing::Current => false,
        Footing::Behind => d.reach != 0,
        _ => true,
    })
}

fn name_device(locale: Locale, reading: &Reading, mut line: wire::BackupLine) -> wire::BackupLine {
    let Some(device) = problem_device(reading) else {
        return line;
    };
    line.status = problem_title(locale, device);
    line.sentence = line.status.clone();
    line.tone = Tone::Attention as i32;
    line
}

/// What is wrong with a backup device, named: the title of its card and Home's line.
#[must_use]
pub fn problem_title(locale: Locale, device: &super::reading::Destination) -> String {
    let title = match device.footing() {
        Footing::RolledBack => words_home::device_older(locale),
        Footing::Full => words_home::device_full(locale),
        Footing::TooLarge => words_home::device_too_large(locale),
        Footing::Refusing => words_home::device_refusing(locale),
        Footing::PairAgain => words_home::device_unknown(locale),
        Footing::Paused => words_home::device_paused(locale),
        Footing::TooOld => words_home::device_too_old(locale),
        Footing::Moved => words_home::device_moved(locale),
        Footing::Unsettled => words_home::device_waiting(locale),
        _ => words_home::card_unreachable(locale),
    };
    fill(&title, &[("name", &device_name(locale, device))])
}

/// How long a backup device has not answered, in the largest unit that is true: minutes and hours
/// on the same day, then the day.
#[must_use]
pub fn silence(
    locale: Locale,
    zone: &str,
    device: &super::reading::Destination,
    now_ms: i64,
) -> String {
    let Some(at) = device.last_seen_ms else {
        return fill(
            &words::backup_unreachable(locale),
            &[("name", &device_name(locale, device))],
        );
    };
    let elapsed = now_ms - at;
    if elapsed < MINUTE_MS {
        words_home::device_silent_now(locale)
    } else if same_day(zone, at, now_ms) {
        fill(
            &words_home::device_silent_for(locale),
            &[("time", &span(locale, elapsed))],
        )
    } else {
        fill(
            &words_home::device_silent_since(locale),
            &[("day", &super::stale::day_words(locale, zone, at, now_ms))],
        )
    }
}

/// "12 minutes", "3 hours", "2 days".
pub(super) fn span(locale: Locale, ms: i64) -> String {
    let count = |of: i64| u64::try_from(ms / of).unwrap_or(0);
    let (template, n) = if ms >= DAY_MS {
        let n = count(DAY_MS);
        (words_home::card_age_days(locale, n), n)
    } else if ms >= HOUR_MS {
        let n = count(HOUR_MS);
        (words_home::card_age_hours(locale, n), n)
    } else {
        let n = count(MINUTE_MS);
        (words_home::card_age_minutes(locale, n), n)
    };
    fill(&template, &[("count", &grouped(n))])
}

/// The one sentence under the card for the device that is behind: why, in words a member can act
/// on. No sentence names a command.
#[must_use]
pub fn behind_reason(locale: Locale, zone: &str, reading: &Reading, now_ms: i64) -> Option<String> {
    let device = problem_device(reading)?;
    let name = device_name(locale, device);
    Some(match device.footing() {
        Footing::RolledBack => fill(&words_home::device_older_reason(locale), &[("name", &name)]),
        Footing::Paused => fill(
            &words_home::device_paused_reason(locale),
            &[("name", &name)],
        ),
        Footing::TooOld => fill(
            &words_home::device_too_old_reason(locale),
            &[("name", &name)],
        ),
        Footing::Moved => fill(&words_home::device_moved_reason(locale), &[("name", &name)]),
        Footing::Unsettled => words_home::card_unsettled_reason(locale),
        Footing::Full => words_home::device_full_reason(locale),
        Footing::TooLarge => fill(
            &words_home::device_too_large_reason(locale),
            &[("name", &name)],
        ),
        Footing::Refusing => fill(
            &words_home::device_refusing_reason(locale),
            &[("name", &name)],
        ),
        Footing::PairAgain => words::backup_line_pair_again(locale),
        _ if device.reach != 0 => silence(locale, zone, device, now_ms),
        _ => fill(&words_home::device_catching_up(locale), &[("name", &name)]),
    })
}

fn same_day(zone: &str, at_ms: i64, now_ms: i64) -> bool {
    super::stale::local_day(zone, at_ms) == super::stale::local_day(zone, now_ms)
}

/// THE LINE'S SECOND CLAUSE, IN BYTES (#1144): "All 5.0 GB is backed up.",
/// "4.6 of 5.0 GB is backed up.", and when the member left videos out, what that
/// left out: "8.4 GB of videos is left out."
#[must_use]
pub fn detail(locale: Locale, reading: &Reading) -> String {
    if reading.total_bytes == 0 {
        return String::new();
    }
    let total = bytes(reading.total_bytes);
    let backed = if reading.confirmed_bytes == 0 {
        fill(&words::backup_bytes_none(locale), &[("total", &total)])
    } else if reading.confirmed_bytes >= reading.total_bytes {
        fill(&words::backup_bytes_all(locale), &[("total", &total)])
    } else {
        fill(
            &words::backup_bytes_some(locale),
            &[(
                "part",
                &of_bytes(locale, reading.confirmed_bytes, reading.total_bytes),
            )],
        )
    };
    if reading.left_out_bytes == 0 {
        return backed;
    }
    let left = fill(
        &words::backup_bytes_left_out(locale),
        &[("size", &bytes(reading.left_out_bytes))],
    );
    format!("{backed} {left}")
}

/// "4.6 of 5.0 GB" when both are in one unit, "380 MB of 5.0 GB" when not.
#[must_use]
pub fn of_bytes(locale: Locale, part: u64, whole: u64) -> String {
    let (part, whole) = (bytes(part), bytes(whole));
    let unit = |said: &str| said.rsplit_once(' ').map(|(_, unit)| unit.to_owned());
    match (part.rsplit_once(' '), unit(&whole)) {
        (Some((number, part_unit)), Some(whole_unit)) if part_unit == whole_unit => fill(
            &words::backup_bytes_of(locale),
            &[("part", number), ("whole", &whole)],
        ),
        _ => fill(
            &words::backup_bytes_of(locale),
            &[("part", &part), ("whole", &whole)],
        ),
    }
}

/// One row per reason that holds items, in the order of [`REASONS`].
#[must_use]
pub fn waiting_rows(locale: Locale, reading: &Reading) -> Vec<wire::BackupWaitingRow> {
    let rolled_back = problem_device(reading).is_some_and(|d| d.footing() == Footing::RolledBack);
    REASONS
        .iter()
        .filter(|reason| {
            !(rolled_back
                && matches!(
                    reason,
                    wire::WaitReason::Refused | wire::WaitReason::RefusedOther
                ))
        })
        .filter_map(|reason| {
            let count = photos_waiting(reading, *reason);
            (count > 0).then(|| wire::BackupWaitingRow {
                reason: row_reason(*reason) as i32,
                count,
                sentence: stopped(fill(
                    &waiting_words(locale, *reason as i32, count),
                    &[("count", &grouped(count))],
                )),
            })
        })
        .collect()
}

/// A card line that is a sentence ends in a full stop (the boards' rule); a title or a fragment
/// does not.
fn stopped(mut sentence: String) -> String {
    if !sentence.ends_with('.') {
        sentence.push('.');
    }
    sentence
}

/// A preview is not a second photo: they are counted only when nothing else waits for `reason`.
fn photos_waiting(reading: &Reading, reason: wire::WaitReason) -> u64 {
    let all = reading.waiting_for(reason);
    let previews: u64 = reading
        .classes
        .iter()
        .filter(|row| row.class == wire::BackupClass::Thumbnails as i32)
        .flat_map(|row| &row.waiting)
        .filter(|(why, _)| *why == reason as i32)
        .map(|(_, count)| count)
        .sum();
    match all.saturating_sub(previews) {
        0 => all,
        photos => photos,
    }
}

/// Why items wait: "Waiting for Wi-Fi". How many is the one photo count's to say ([`photos`]), so
/// only a reason that holds a few photos back on its own carries a number. A number this build does
/// not know reads as the Wi-Fi wait.
#[must_use]
pub fn waiting_words(locale: Locale, reason: i32, count: u64) -> String {
    use wire::WaitReason as R;
    match R::try_from(reason).unwrap_or(R::Unspecified) {
        R::Wifi | R::Unspecified => words::backup_wait_wifi(locale),
        R::Charger => words::backup_wait_charger(locale),
        R::Gateway => words::backup_wait_gateway(locale),
        R::Icloud => words::backup_wait_icloud(locale),
        R::LibraryUnreadable => words::backup_unreadable_photos(locale, count),
        R::Bytes => words::backup_wait_bytes(locale),
        R::Window => words::backup_wait_window(locale),
        R::Relayed => words::backup_wait_relayed(locale),
        R::Ask => words::backup_wait_ask(locale),
        R::Untrusted => words::backup_wait_untrusted(locale),
        R::Refused => words::backup_wait_refused(locale),
        R::TooLarge => words::backup_wait_too_large(locale),
        R::RefusedOther => words::backup_wait_refused_other(locale),
        R::PairAgain => words::backup_wait_pair_again(locale),
    }
}

/// Where a reason stands in the order the line lists them.
#[must_use]
pub fn reason_rank(reason: i32) -> usize {
    REASONS
        .iter()
        .position(|known| *known as i32 == reason)
        .unwrap_or(REASONS.len())
}

/// The row's reason carries the core's own number, so a shell reading either
/// sees one value.
fn row_reason(reason: wire::WaitReason) -> wire::backup_waiting_row::Reason {
    use wire::WaitReason as R;
    use wire::backup_waiting_row::Reason as W;
    match reason {
        R::Unspecified => W::Unspecified,
        R::Wifi => W::Wifi,
        R::Charger => W::Charger,
        R::Gateway => W::Gateway,
        R::Icloud => W::Icloud,
        R::LibraryUnreadable => W::LibraryUnreadable,
        R::Bytes => W::Bytes,
        R::Window => W::Window,
        R::Relayed => W::Relayed,
        R::Ask => W::Ask,
        R::Untrusted => W::Untrusted,
        R::Refused => W::Refused,
        R::TooLarge => W::TooLarge,
        R::RefusedOther => W::RefusedOther,
        R::PairAgain => W::PairAgain,
    }
}

/// The accessibility label is the line read aloud: sentence, detail, then what
/// waits.
///
/// `status` is a line beside a name, not prose, so it ends without a full stop.
fn finish(mut line: wire::BackupLine) -> wire::BackupLine {
    line.status
        .truncate(line.status.trim_end_matches('.').len());
    let mut parts = vec![line.sentence.trim_end_matches('.').to_owned()];
    parts.extend(
        line.detail
            .split('\n')
            .map(|part| part.trim_end_matches('.').to_owned()),
    );
    parts.extend(
        line.waiting
            .iter()
            .map(|row| row.sentence.trim_end_matches('.').to_owned()),
    );
    line.accessibility_label = parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(". ");
    line
}

/// A BACKLOG THAT HAS STOOD FOR A DAY: something is still to move and no gateway
/// has acknowledged anything for [`BACKLOG_STOOD_MS`]. Only then is battery
/// saving worth a sentence; whether it APPLIES is the shell's to read
/// (Android's optimisation list), so the screen never says it is on. A vault
/// never acknowledged is not counted: its first pass runs in the foreground,
/// where battery saving holds nothing back.
#[must_use]
pub fn backlog_stood(reading: Option<&Reading>, frozen: bool, now_ms: i64) -> bool {
    let Some(reading) = reading else {
        return false;
    };
    if frozen || reading.destinations.is_empty() {
        return false;
    }
    let Some(acked) = reading.last_ack_ms else {
        return false;
    };
    let behind = reading.unconfirmed() > 0 || !reading.records_held() || reading.pending_bytes > 0;
    behind && now_ms - acked >= BACKLOG_STOOD_MS
}

/// HOW LONG AGO, BY ELAPSED TIME ONLY. A day here is 24 hours (there is no
/// calendar in a reading). A `then_ms` ahead of `now_ms` — two clocks that
/// disagree — reads as "just now" rather than as a time in the future.
#[must_use]
pub fn ago(locale: Locale, then_ms: i64, now_ms: i64) -> String {
    let elapsed = (now_ms - then_ms).max(0);
    let minutes = elapsed / MINUTE_MS;
    let hours = elapsed / HOUR_MS;
    let days = elapsed / DAY_MS;
    let n = |value: i64| value.to_string();
    if minutes < 1 {
        words::backup_ago_now(locale)
    } else if minutes == 1 {
        words::backup_ago_minute(locale)
    } else if hours < 1 {
        fill(&words::backup_ago_minutes(locale), &[("n", &n(minutes))])
    } else if hours == 1 {
        words::backup_ago_hour(locale)
    } else if days < 1 {
        fill(&words::backup_ago_hours(locale), &[("n", &n(hours))])
    } else if days == 1 {
        words::backup_ago_day(locale)
    } else {
        fill(&words::backup_ago_days(locale), &[("n", &n(days))])
    }
}

#[cfg(test)]
mod pair_tests {
    use super::*;

    #[test]
    fn pairing_is_asked_about_a_day_after_the_first_item_and_never_before_one() {
        const HOUR: i64 = 60 * 60 * 1000;
        let at = 1_700_000_000_000_i64;
        let none = Reading::default();
        assert!(!pair_owed(&none, at + 100 * HOUR), "no item, no ask");
        let reading = Reading {
            first_item_ms: Some(at),
            ..Reading::default()
        };
        assert!(!pair_owed(&reading, at + 23 * HOUR));
        assert!(pair_owed(&reading, at + 25 * HOUR));
    }
}
