use centraid_api_proto::core_v1 as wire;
use wire::BackupClass as Class;

use super::claim::bytes;
use super::line::grouped;
use super::reading::{ClassRow, Destination, Reading};
use crate::strings::{Locale, backup as words, backup_home, fill};

/// The rows, or none while nothing is paired, the vault moved or the core named no classes.
#[must_use]
pub fn rows(locale: Locale, reading: &Reading, now_ms: i64) -> Vec<wire::BackupAppRow> {
    if reading.classes.is_empty() {
        return Vec::new();
    }
    let fed: Vec<&Destination> = reading
        .destinations
        .iter()
        .take(1)
        .filter(|device| !device.moved)
        .collect();
    if fed.is_empty() {
        return Vec::new();
    }
    [Class::Records, Class::Thumbnails, Class::Originals]
        .into_iter()
        .map(|class| row(locale, reading, &fed, class, now_ms))
        .collect()
}

/// What one device holds of a class: its own row, absent when the core sent none.
fn theirs(device: &Destination, class: Class) -> Option<&ClassRow> {
    device.classes.iter().find(|row| row.class == class as i32)
}

/// Whether `device` holds `class` whole: the core says so, or it acknowledged every file of a media
/// class, counted against the larger of its own total and the class's (a device's own total can
/// lag the vault's; the snapshot naming them may be newer, which is the Records row's to say). A device that
/// no longer knows this phone holds nothing this phone can count on.
fn holds_whole(device: &Destination, class: Class, total: u64) -> bool {
    !device.pair_again
        && !device.rolled_back
        && theirs(device, class).is_some_and(|row| {
            let whole = row.total.max(total);
            row.backed_up || (class != Class::Records && whole > 0 && row.held >= whole)
        })
}

fn row(
    locale: Locale,
    reading: &Reading,
    fed: &[&Destination],
    class: Class,
    now_ms: i64,
) -> wire::BackupAppRow {
    let media = class != Class::Records;
    let aggregate = reading.class(class).cloned().unwrap_or_default();
    // A device holds a class whole when the core says so; none of them says it of a class it
    // has never been fed.
    let holders: Vec<&&Destination> = fed
        .iter()
        .filter(|device| holds_whole(device, class, aggregate.total))
        .collect();
    let all = holders.len() == fed.len()
        && if media {
            reading.discovery_pending == 0
        } else {
            reading.pending_writes == 0
        };
    let (name, icon_key, key) = match class {
        Class::Records => (words::backup_class_records(locale), "FileText", "records"),
        Class::Thumbnails => (words::backup_class_previews(locale), "Grid", "previews"),
        _ => (words::backup_class_originals(locale), "Image", "originals"),
    };
    let rolled_back = fed.iter().any(|device| device.rolled_back);
    let damaged = fed.iter().any(|device| device.newest_damaged);
    let withdrawn = rolled_back || damaged;
    let detail = if !media && rolled_back {
        backup_home::class_older_copy(locale)
    } else if !media && damaged {
        backup_home::row_damaged(locale)
    } else if !media {
        match reading.last_ack_ms {
            Some(at) => fill(
                &words::backup_dest_acked(locale),
                &[("when", &super::line::ago(locale, at, now_ms))],
            ),
            None => words::backup_dest_acked_never(locale),
        }
    } else if aggregate.total == 0 && (class != Class::Originals || reading.photos_total == 0) {
        String::new()
    } else if class == Class::Originals && reading.photos_total > 0 {
        super::line::photos(locale, reading)
            .filter(|_| !withdrawn)
            .unwrap_or_else(|| {
                fill(
                    &words::backup_photos_all(locale, reading.photos_total),
                    &[("count", &grouped(reading.photos_total))],
                )
            })
    } else if all || withdrawn || aggregate.held == aggregate.total {
        counted(locale, class, aggregate.total)
    } else {
        // NO DEVICE HOLDS IT WHOLE: the most any holds.
        let best = fed
            .iter()
            .filter(|device| !device.pair_again)
            .filter_map(|device| theirs(device, class))
            .map(|row| row.held)
            .max()
            .unwrap_or(0);
        let template = if class == Class::Thumbnails {
            words::backup_class_previews_part(locale)
        } else {
            words::backup_class_files_part(locale)
        };
        fill(
            &template,
            &[
                ("held", &grouped(best.min(aggregate.total))),
                ("total", &grouped(aggregate.total)),
            ],
        )
    };
    let card_says_so = reading.discovery_pending > 0 && reading.pending_writes == 0;
    let mut notes = if media && !all && !withdrawn && !card_says_so {
        waiting_notes(locale, &aggregate, fed)
    } else {
        Vec::new()
    };
    if class == Class::Originals && reading.left_out_items > 0 {
        notes.push(if reading.left_out_bytes == 0 {
            fill(
                &words::backup_class_left_out_count(locale, reading.left_out_items),
                &[("count", &grouped(reading.left_out_items))],
            )
        } else {
            fill(
                &words::backup_class_left_out(locale, reading.left_out_items),
                &[
                    ("count", &grouped(reading.left_out_items)),
                    ("size", &bytes(reading.left_out_bytes)),
                ],
            )
        });
    }
    if class == Class::Records && reading.pending_writes > 0 && !withdrawn {
        notes.push(words::backup_pending_edits_note(locale));
    }
    let unconfirmed = withdrawn
        || fed
            .iter()
            .any(|device| device.pair_again && class == Class::Records);
    let (status, attention) = if unconfirmed {
        (backup_home::class_not_confirmed(locale), true)
    } else if all {
        (words::backup_class_backed_up(locale), false)
    } else if media && reading.discovery_pending > 0 {
        (words::backup_discovery_status(locale), false)
    } else {
        (words::backup_class_waiting(locale), true)
    };
    let note = notes.join("\n");
    let accessibility_label = [name.as_str(), &detail, &note, &status]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(". ");
    wire::BackupAppRow {
        app_id: key.to_owned(),
        name,
        detail,
        note,
        status,
        attention,
        accessibility_label,
        icon_key: icon_key.to_owned(),
    }
}

/// "1,240 previews", "12 files".
fn counted(locale: Locale, class: Class, count: u64) -> String {
    let template = if class == Class::Thumbnails {
        words::backup_class_previews_count(locale, count)
    } else {
        words::backup_class_files(locale, count)
    };
    fill(&template, &[("count", &grouped(count))])
}

/// What waits and why. A wait on the backup device, or on its refusal, names the device the member
/// gave it ("Waiting for Office Mac"); the card's callout says what to do about it.
fn waiting_notes(locale: Locale, aggregate: &ClassRow, fed: &[&Destination]) -> Vec<String> {
    use wire::WaitReason as R;
    let mut reasons: Vec<&(i32, u64)> = aggregate
        .waiting
        .iter()
        .filter(|(_, count)| *count > 0)
        .collect();
    reasons.sort_by_key(|(reason, _)| super::line::reason_rank(*reason));
    reasons
        .into_iter()
        .map(
            |(reason, count)| match (R::try_from(*reason), fed.first()) {
                (Ok(R::Gateway | R::Refused | R::RefusedOther | R::TooLarge), Some(device)) => {
                    fill(
                        &backup_home::device_waiting(locale),
                        &[("name", &super::line::device_name(locale, device))],
                    )
                }
                _ => fill(
                    &super::line::waiting_words(locale, *reason, *count),
                    &[("count", &grouped(*count))],
                ),
            },
        )
        .collect()
}
