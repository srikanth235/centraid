//! THE ONE STATUS CARD (boards `Backup*`): a title, one sentence and at most one button, the same
//! shape in every state. It says no more than a backup device acknowledged: new edits waiting win
//! over a device problem, and "Backing up" is said only of a pass that runs or a search for photos.

use centraid_api_proto::core_v1 as wire;
use wire::BackupCardAction as Act;
use wire::BackupMarkTone as Tone;
use wire::WaitReason as R;

use super::claim::bytes;
use super::line;
use super::reading::{Destination, Footing, Reading};
use crate::strings::{Locale, backup as words, backup_home, fill};

const HOUR_MS: i64 = 3_600_000;

fn card(title: String, sentence: String, mark: &str, tone: Tone, action: Act) -> wire::BackupCard {
    wire::BackupCard {
        title,
        sentence,
        mark: mark.to_owned(),
        tone: tone as i32,
        action: action as i32,
        ..wire::BackupCard::default()
    }
}

fn warning(title: String, sentence: String, action: Act) -> wire::BackupCard {
    card(title, sentence, "AlertCircle", Tone::Attention, action)
}

/// The label of the card's button; empty with none.
#[must_use]
pub fn action_label(locale: Locale, reading: &Reading, action: Act) -> String {
    match action {
        Act::Pair if reading.record_damaged => backup_home::card_record_damaged_action(locale),
        Act::BackUpNow if reading.restoring.as_ref().is_some_and(|r| r.needs_space) => {
            crate::strings::shared::kit_retry(locale)
        }
        Act::BackUpNow => words::backup_now(locale),
        Act::Pair => backup_home::unpaired_action(locale),
        Act::PairAgain => words::backup_card_pair_again(locale),
        Act::UsePhone => backup_home::use_phone_label(locale),
        Act::None | Act::Unspecified => String::new(),
    }
}

/// Where a "Back up now" has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    None,
    /// The backup device has not answered this run yet.
    Connecting,
    Going,
}

/// The card for a reading. `run` is whether a "Back up now" holds the screen.
#[must_use]
pub fn status(
    locale: Locale,
    zone: &str,
    reading: &Reading,
    frozen: bool,
    run: Run,
    now_ms: i64,
) -> wire::BackupCard {
    let device = reading.destinations.first();
    let name = device.map_or_else(
        || backup_home::use_phone_device(locale),
        |d| line::device_name(locale, d),
    );
    let named = [("name", name.as_str())];
    if frozen || device.is_some_and(|d| d.footing() == Footing::Moved) {
        let action = if frozen { Act::UsePhone } else { Act::None };
        return warning(
            backup_home::card_moved(locale),
            fill(&backup_home::device_moved_reason(locale), &named),
            action,
        );
    }
    if reading.damaged {
        return card(
            backup_home::card_damaged(locale),
            words::backup_line_damaged(locale),
            "AlertCircle",
            Tone::Urgent,
            Act::None,
        );
    }
    if reading.record_damaged {
        return warning(
            backup_home::card_record_damaged(locale),
            backup_home::card_record_damaged_reason(locale),
            Act::Pair,
        );
    }
    if let Some(progress) = &reading.restoring
        && let Some(sentence) = line::restore_sentence(locale, progress)
    {
        if progress.needs_space {
            return warning(words::restore_paused(locale), sentence, Act::BackUpNow);
        }
        return card(
            backup_home::card_restoring(locale),
            sentence,
            "Clock",
            Tone::Quiet,
            Act::None,
        );
    }
    if device.is_none()
        && let Some((name, at)) = line::kept_copy(reading)
    {
        return warning(
            backup_home::card_stopped(locale),
            fill(
                &backup_home::card_stopped_reason(locale),
                &[
                    ("name", name),
                    ("day", &super::stale::day_words(locale, zone, at, now_ms)),
                ],
            ),
            Act::Pair,
        );
    }
    let Some(device) = device else {
        return warning(
            backup_home::unpaired_title(locale),
            backup_home::unpaired_body(locale),
            Act::Pair,
        );
    };
    if reading.destinations.iter().all(|d| d.pair_again) {
        return warning(
            backup_home::card_pair_again(locale),
            fill(&backup_home::card_unknown_reason(locale), &named),
            Act::PairAgain,
        );
    }
    let when = reading.last_ack_ms.map(|at| line::ago(locale, at, now_ms));
    if run == Run::Connecting {
        return connecting(locale, reading, &name, when.as_deref());
    }
    if device.footing() == Footing::Unsettled {
        return warning(
            line::problem_title(locale, device),
            backup_home::card_unsettled_reason(locale),
            Act::BackUpNow,
        );
    }
    if run == Run::Going
        && let Some(progress) = reading.checking
    {
        return checking(locale, &name, progress);
    }
    let problem = problem(locale, zone, reading, device, now_ms);
    if run == Run::Going && problem.is_none() {
        return going(locale, reading, &name);
    }
    if reading.newest_damaged() {
        let sentence = match line::behind_reason(locale, zone, reading, now_ms) {
            Some(reason) => format!("{}. {reason}", line::problem_title(locale, device)),
            None => backup_home::card_newest_damaged_reason(locale),
        };
        return warning(
            backup_home::card_newest_damaged(locale),
            sentence,
            Act::BackUpNow,
        );
    }
    if reading.pending_writes > 0 {
        return edits(locale, zone, reading, device, when.as_deref(), now_ms);
    }
    if let Some(problem) = problem {
        return problem;
    }
    if reading.discovery_pending > 0 {
        return card(
            backup_home::card_backing_up(locale),
            finding(locale, reading),
            "Refresh",
            Tone::Quiet,
            Act::None,
        );
    }
    let Some(when) = when else {
        return warning(
            backup_home::unpaired_title(locale),
            fill(&backup_home::card_never(locale), &named),
            Act::BackUpNow,
        );
    };
    if reading.destinations.iter().any(|d| d.damage_found) {
        return card(
            backup_home::card_backing_up(locale),
            fill(&backup_home::card_resending(locale), &named),
            "Refresh",
            Tone::Quiet,
            Act::None,
        );
    }
    if reading.unconfirmed() > 0 || !reading.records_held() {
        return waiting(locale, reading, &when, now_ms);
    }
    if device.footing() != Footing::Current || line::needs_the_member(reading, now_ms, false) {
        return warning(
            backup_home::card_not_fully(locale),
            fill(&backup_home::card_last(locale), &[("when", &when)]),
            Act::BackUpNow,
        );
    }
    let sentence = if reading.total_bytes == 0 {
        fill(&backup_home::card_everything(locale), &[("when", &when)])
    } else if reading.left_out_bytes > 0 {
        fill(
            &backup_home::card_all_left_out(locale),
            &[
                ("total", &bytes(reading.total_bytes)),
                ("when", &when),
                ("size", &bytes(reading.left_out_bytes)),
            ],
        )
    } else {
        fill(
            &backup_home::card_all(locale),
            &[("total", &bytes(reading.total_bytes)), ("when", &when)],
        )
    };
    let mut built = card(
        backup_home::card_backed_up(locale),
        sentence,
        "Check",
        Tone::Good,
        Act::None,
    );
    built.note = absent(locale, reading);
    built
}

fn absent(locale: Locale, reading: &Reading) -> String {
    let words = match (
        reading.absent_photos,
        reading.absent_videos,
        reading.absent_files,
    ) {
        (0, 0, 0) => return String::new(),
        (photos, 0, 0) => backup_home::card_absent_photos(locale, photos),
        (0, videos, 0) => backup_home::card_absent_videos(locale, videos),
        (photos, videos, 0) => backup_home::card_absent_both(locale, photos + videos),
        (photos, videos, files) => backup_home::card_absent_files(locale, photos + videos + files),
    };
    let count = reading.absent_photos + reading.absent_videos + reading.absent_files;
    fill(&words, &[("count", &line::grouped(count))])
}

fn checking(locale: Locale, name: &str, (done, total): (u64, u64)) -> wire::BackupCard {
    let mut built = card(
        backup_home::card_checking(locale),
        fill(
            &backup_home::card_checking_reason(locale),
            &[("name", name)],
        ),
        "Refresh",
        Tone::Working,
        Act::None,
    );
    built.running = true;
    built.progress_known = total > 0;
    built.progress_fraction = fraction(done, total);
    built
}

/// Whole thousandths, so the figure is the same on every phone.
fn fraction(done: u64, total: u64) -> f32 {
    let thousandths = u128::from(done.min(total)) * 1000 / u128::from(total.max(1));
    u16::try_from(thousandths).map_or(1.0, |t| f32::from(t) / 1000.0)
}

fn going(locale: Locale, reading: &Reading, name: &str) -> wire::BackupCard {
    let size = bytes(reading.pending_bytes);
    let sentence = match line::photos(locale, reading) {
        _ if reading.pending_bytes == 0 && reading.discovery_pending == 0 => {
            fill(&backup_home::card_running(locale), &[("name", name)])
        }
        Some(photos) if reading.waiting_for(R::Wifi) > 0 => fill(
            &backup_home::card_running_photos_wifi(locale),
            &[("photos", &photos)],
        ),
        Some(photos) if reading.pending_bytes == 0 => {
            fill(&backup_home::card_photos(locale), &[("photos", &photos)])
        }
        Some(photos) => fill(
            &backup_home::card_running_photos(locale),
            &[("photos", &photos), ("size", &size)],
        ),
        None => fill(&backup_home::card_running_left(locale), &[("size", &size)]),
    };
    let mut built = card(
        backup_home::card_backing_up(locale),
        sentence,
        "Refresh",
        Tone::Working,
        Act::None,
    );
    built.running = true;
    if reading.total_bytes > 0 && reading.pending_bytes > 0 {
        built.progress_known = true;
        built.progress_fraction = fraction(reading.confirmed_bytes, reading.total_bytes);
    }
    built
}

fn connecting(
    locale: Locale,
    reading: &Reading,
    name: &str,
    when: Option<&str>,
) -> wire::BackupCard {
    let named = [("name", name)];
    let mut built = card(
        fill(&backup_home::card_connecting(locale), &named),
        match when {
            Some(when) => fill(&backup_home::card_last(locale), &[("when", when)]),
            None if reading.newest_damaged() => backup_home::row_damaged(locale),
            None => fill(&backup_home::card_never(locale), &named),
        },
        "Refresh",
        Tone::Working,
        Act::None,
    );
    built.running = true;
    built
}

/// New edits wait, and that leads; what keeps them waiting is named first in the sentence.
fn edits(
    locale: Locale,
    zone: &str,
    reading: &Reading,
    device: &Destination,
    when: Option<&str>,
    now_ms: i64,
) -> wire::BackupCard {
    let problem = line::behind_reason(locale, zone, reading, now_ms).map(|reason| {
        if device.footing() == Footing::RolledBack {
            reason
        } else {
            format!("{}. {reason}", line::problem_title(locale, device))
        }
    });
    let sentence = match (problem, when) {
        (Some(problem), _) => problem,
        (None, Some(when)) => fill(&backup_home::card_edits(locale), &[("when", when)]),
        (None, None) => fill(
            &backup_home::card_never(locale),
            &[("name", &line::device_name(locale, device))],
        ),
    };
    warning(
        backup_home::card_not_fully(locale),
        sentence,
        Act::BackUpNow,
    )
}

/// What the device itself needs, when it is more than a little behind.
fn problem(
    locale: Locale,
    zone: &str,
    reading: &Reading,
    device: &Destination,
    now_ms: i64,
) -> Option<wire::BackupCard> {
    let name = line::device_name(locale, device);
    let named = [("name", name.as_str())];
    let title = || line::problem_title(locale, device);
    let reason = || line::behind_reason(locale, zone, reading, now_ms).unwrap_or_default();
    Some(match device.footing() {
        Footing::Full | Footing::TooLarge | Footing::Refusing | Footing::TooOld => {
            warning(title(), reason(), Act::BackUpNow)
        }
        Footing::Paused => warning(
            fill(&backup_home::card_paused(locale), &named),
            reason(),
            Act::None,
        ),
        Footing::RolledBack => warning(
            backup_home::card_not_fully(locale),
            fill(&reason(), &named),
            Act::BackUpNow,
        ),
        Footing::PairAgain => warning(
            backup_home::card_pair_again(locale),
            fill(&backup_home::card_unknown_reason(locale), &named),
            Act::PairAgain,
        ),
        _ if device.reach != 0
            || reading.waiting_for(R::Untrusted) > 0
            || line::unreached(reading, now_ms) =>
        {
            warning(
                fill(&backup_home::card_unreachable(locale), &named),
                line::silence(locale, zone, device, now_ms),
                Act::BackUpNow,
            )
        }
        _ => return None,
    })
}

/// Records are held and items still wait.
fn waiting(locale: Locale, reading: &Reading, when: &str, now_ms: i64) -> wire::BackupCard {
    let rows = line::waiting_rows(locale, reading);
    let wifi_only = rows.len() == 1
        && rows[0].reason == wire::backup_waiting_row::Reason::Wifi as i32
        && reading.records_held();
    let old = line::backlog_old(reading, now_ms, false);
    let photos = line::photos(locale, reading);
    let (title, sentence) = if wifi_only {
        let oldest = reading
            .oldest_waiting_ms
            .filter(|at| now_ms - at >= HOUR_MS);
        let sentence = match (&photos, oldest) {
            (Some(photos), Some(at)) => fill(
                &backup_home::card_wifi_oldest(locale),
                &[
                    ("photos", photos),
                    ("age", &line::span(locale, now_ms - at)),
                    ("when", when),
                ],
            ),
            (Some(photos), None) => fill(
                &backup_home::card_wifi(locale),
                &[("photos", photos), ("when", when)],
            ),
            (None, _) => fill(&backup_home::card_wifi_files(locale), &[("when", when)]),
        };
        (backup_home::card_waiting_wifi(locale), sentence)
    } else {
        let said = photos
            .map(|photos| fill(&backup_home::card_photos(locale), &[("photos", &photos)]))
            .into_iter()
            .chain(rows.iter().map(|row| row.sentence.clone()))
            .collect::<Vec<_>>()
            .join(" ");
        let sentence = if said.is_empty() || !reading.records_held() {
            fill(&backup_home::card_last(locale), &[("when", when)])
        } else {
            fill(
                &backup_home::card_waits(locale),
                &[("waiting", &said), ("when", when)],
            )
        };
        (backup_home::card_not_fully(locale), sentence)
    };
    let (mark, tone) = if old {
        ("AlertCircle", Tone::Attention)
    } else {
        ("Clock", Tone::Quiet)
    };
    card(title, sentence, mark, tone, Act::BackUpNow)
}

fn finding(locale: Locale, reading: &Reading) -> String {
    let icloud = reading.waiting_for(R::Icloud);
    let unread = reading.waiting_for(R::LibraryUnreadable);
    let parts: Vec<String> = [
        (icloud > 0).then(|| {
            fill(
                &backup_home::card_finding_icloud(locale, icloud),
                &[("count", &line::grouped(icloud))],
            )
        }),
        (unread > 0).then(|| {
            fill(
                &backup_home::card_finding_unread(locale),
                &[("count", &line::grouped(unread))],
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    let photos = line::photos(locale, reading).unwrap_or_default();
    let named = [("photos", photos.as_str())];
    let why = match parts.as_slice() {
        _ if photos.is_empty() => return backup_home::card_finding(locale),
        [] => return fill(&backup_home::card_photos(locale), &named),
        [one] => one.clone(),
        [a, b, ..] => fill(&backup_home::card_and(locale), &[("a", a), ("b", b)]),
    };
    fill(
        &backup_home::card_photos_because(locale),
        &[("photos", &photos), ("why", &why)],
    )
}
