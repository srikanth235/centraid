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
const DAY_MS: i64 = 24 * HOUR_MS;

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
pub fn action_label(locale: Locale, action: Act) -> String {
    match action {
        Act::BackUpNow => words::backup_now(locale),
        Act::Pair => backup_home::unpaired_action(locale),
        Act::PairAgain => words::backup_card_pair_again(locale),
        Act::UsePhone => backup_home::use_phone_label(locale),
        Act::None | Act::Unspecified => String::new(),
    }
}

/// The card for a reading. `running` is whether a "Back up now" holds the screen.
#[must_use]
pub fn status(
    locale: Locale,
    zone: &str,
    reading: &Reading,
    frozen: bool,
    running: bool,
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
    if let Some(sentence) = reading
        .restoring
        .as_ref()
        .and_then(|r| line::restore_sentence(locale, r))
    {
        return card(
            backup_home::card_restoring(locale),
            sentence,
            "Clock",
            Tone::Quiet,
            Act::None,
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
    if running {
        return run(locale, reading, &name);
    }
    let when = reading.last_ack_ms.map(|at| line::ago(locale, at, now_ms));
    if reading.pending_writes > 0 {
        return edits(locale, zone, reading, device, when.as_deref(), now_ms);
    }
    if let Some(problem) = problem(locale, zone, reading, device, now_ms) {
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
    card(
        backup_home::card_backed_up(locale),
        sentence,
        "Check",
        Tone::Good,
        Act::None,
    )
}

fn run(locale: Locale, reading: &Reading, name: &str) -> wire::BackupCard {
    let sentence = if reading.pending_bytes == 0 {
        fill(&backup_home::card_running(locale), &[("name", name)])
    } else {
        let size = bytes(reading.pending_bytes);
        match reading.waiting_for(R::Wifi) {
            0 => fill(&backup_home::card_running_left(locale), &[("size", &size)]),
            photos => fill(
                &backup_home::card_running_wifi(locale, photos),
                &[("size", &size), ("count", &line::grouped(photos))],
            ),
        }
    };
    let mut built = card(
        backup_home::card_backing_up(locale),
        sentence,
        "Refresh",
        Tone::Working,
        Act::None,
    );
    built.running = true;
    if reading.total_bytes > 0 {
        let done = reading.confirmed_bytes.min(reading.total_bytes);
        // Whole thousandths, so the figure is the same on every phone.
        let thousandths = u128::from(done) * 1000 / u128::from(reading.total_bytes);
        built.progress_known = true;
        built.progress_fraction = u16::try_from(thousandths).map_or(1.0, |t| f32::from(t) / 1000.0);
    }
    built
}

fn edits(
    locale: Locale,
    zone: &str,
    reading: &Reading,
    device: &Destination,
    when: Option<&str>,
    now_ms: i64,
) -> wire::BackupCard {
    let name = line::device_name(locale, device);
    // A SILENT DEVICE IS ONE CLAUSE; any other problem is its own sentence.
    let silent = (device.footing() == Footing::Behind && device.reach == R::Gateway as i32)
        .then_some(device.last_seen_ms)
        .flatten()
        .map(|at| {
            let day = line::since(locale, zone, at, now_ms);
            let clause = fill(
                &backup_home::card_edits_silent(locale),
                &[("name", &name), ("day", &day)],
            );
            fill(
                &backup_home::card_edits_and(locale),
                &[("problem", &clause)],
            )
        });
    let problem = silent.or_else(|| {
        let quiet = device.footing() == Footing::Current
            || (device.footing() == Footing::Behind && device.reach == 0);
        (!quiet)
            .then(|| line::behind_reason(locale, zone, reading, now_ms))
            .flatten()
            .map(|reason| {
                fill(
                    &backup_home::card_edits_then(locale),
                    &[("problem", &reason)],
                )
            })
    });
    let sentence = match (problem, when) {
        (Some(problem), _) => problem,
        (None, Some(when)) => fill(&backup_home::card_edits(locale), &[("when", when)]),
        (None, None) => fill(&backup_home::card_never(locale), &[("name", &name)]),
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
    let reason = || line::behind_reason(locale, zone, reading, now_ms).unwrap_or_default();
    Some(match device.footing() {
        Footing::Full | Footing::TooLarge | Footing::Refusing | Footing::TooOld => warning(
            fill(&backup_home::card_cannot_take(locale), &named),
            reason(),
            Act::BackUpNow,
        ),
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
        _ if device.reach == R::Untrusted as i32
            || reading.waiting_for(R::Untrusted) > 0
            || line::unreached(reading, now_ms)
            || device.reach == R::Gateway as i32 =>
        {
            let sentence = if device.reach == R::Gateway as i32 {
                reason()
            } else {
                match device.last_seen_ms {
                    Some(at) => fill(
                        &backup_home::device_silent_since(locale),
                        &[("day", &line::since(locale, zone, at, now_ms))],
                    ),
                    None => fill(&words::backup_unreachable(locale), &named),
                }
            };
            warning(
                fill(&backup_home::card_unreachable(locale), &named),
                sentence,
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
    let (title, sentence) = if wifi_only {
        let photos = rows[0].count;
        let count = line::grouped(photos);
        let sentence = match reading
            .oldest_waiting_ms
            .filter(|at| now_ms - at >= HOUR_MS)
        {
            Some(at) => {
                let age = age(locale, now_ms - at);
                fill(
                    &backup_home::card_wifi_oldest(locale, photos),
                    &[("count", &count), ("age", &age), ("when", when)],
                )
            }
            None => fill(
                &backup_home::card_wifi(locale, photos),
                &[("count", &count), ("when", when)],
            ),
        };
        (backup_home::card_waiting_wifi(locale), sentence)
    } else {
        let said = rows
            .iter()
            .map(|row| row.sentence.as_str())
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

fn age(locale: Locale, ms: i64) -> String {
    let (days, hours) = (ms / DAY_MS, ms / HOUR_MS);
    let (template, n) = if days > 0 {
        let n = u64::try_from(days).unwrap_or(0);
        (backup_home::card_age_days(locale, n), n)
    } else {
        let n = u64::try_from(hours).unwrap_or(0);
        (backup_home::card_age_hours(locale, n), n)
    };
    fill(&template, &[("count", &line::grouped(n))])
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
    let why = match parts.as_slice() {
        [] => return backup_home::card_finding(locale),
        [one] => one.clone(),
        [a, b, ..] => fill(&backup_home::card_and(locale), &[("a", a), ("b", b)]),
    };
    fill(&backup_home::card_finding_because(locale), &[("why", &why)])
}
