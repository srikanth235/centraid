//! WHAT A MEMBER READS OF THE NEW BACKUP (#1191, lane B, row B16): how each backup device stands
//! when it is not simply behind, the notes under its row, the rate a check reads at, and the ask a
//! restore makes when it cannot prove it holds the newest backup.
//!
//! Pure functions of a [`Destination`] and the clock: the screens draw what these return, and
//! `contracts/backup/states.json` pins every sentence for both shells. A device's footing is its
//! worst state ([`Destination::footing`]); the notes below are the things that do not change it
//! (a damaged piece being sent again, an old backup that cannot be read, deletes held for a week).

use super::line;
use super::reading::{Destination, Footing};
use crate::strings::{Locale, backup as words, backup_home, custody, fill};

/// How a device stands, for its row: its worst state in a few words ("Full", "Up to date").
#[must_use]
pub fn standing_words(locale: Locale, destination: &Destination) -> String {
    match destination.footing() {
        Footing::Current | Footing::Behind if destination.newest_damaged => {
            backup_home::row_damaged(locale)
        }
        // A DEVICE THAT HAS NEVER ACKNOWLEDGED A BACKUP IS NOT "UP TO DATE": the row's second line says
        // "Not backed up yet", and the two must not disagree.
        Footing::Current if destination.last_ack_ms.is_none() => {
            backup_home::row_catching_up(locale)
        }
        Footing::Current => backup_home::row_up_to_date(locale),
        Footing::Full => backup_home::row_full(locale),
        Footing::TooLarge => backup_home::row_too_large(locale),
        Footing::Refusing => backup_home::row_refusing(locale),
        Footing::RolledBack => backup_home::row_older(locale),
        Footing::Paused => backup_home::row_paused(locale),
        Footing::TooOld => backup_home::row_too_old(locale),
        Footing::Moved => backup_home::row_moved(locale),
        Footing::Unsettled => backup_home::row_unsettled(locale),
        Footing::PairAgain => words::backup_dest_pair_again(locale),
        Footing::Behind if destination.behind_files == 0 && destination.records_behind => {
            backup_home::row_records_waiting(locale)
        }
        Footing::Behind => {
            photos_of(locale, destination).unwrap_or_else(|| backup_home::row_catching_up(locale))
        }
    }
}

/// Whether a device's standing is something someone has to act on (drawn amber): anything but
/// up to date or merely behind.
#[must_use]
pub fn standing_warns(destination: &Destination) -> bool {
    destination.newest_damaged
        || !matches!(destination.footing(), Footing::Current | Footing::Behind)
}

/// What a device that refuses what it is sent has of the photos ("1,056 of 1,240 photos"), said in
/// grey before its amber standing ("Full"). `None` for any other device, or one missing none.
#[must_use]
pub fn refused_photos(locale: Locale, destination: &Destination) -> Option<String> {
    (matches!(
        destination.footing(),
        Footing::Full | Footing::TooLarge | Footing::Refusing
    ))
    .then(|| photos_of(locale, destination))
    .flatten()
}

fn photos_of(locale: Locale, destination: &Destination) -> Option<String> {
    line::photo_count(locale, destination.photos_held, destination.photos_total)
}

/// "3 old files go Fri 20 Nov": deletes this phone made on a device that it holds for a
/// week. The date is the earliest any of them goes, on the device's clock, in the member's zone.
/// A paused device is not counting: its row says the files are kept while it is paused and shows
/// no date. `None` with none held.
#[must_use]
pub fn held_words(
    locale: Locale,
    zone: &str,
    destination: &Destination,
    now_ms: i64,
) -> Option<String> {
    if destination.held_files == 0 {
        return None;
    }
    if destination.paused {
        return Some(fill(
            &backup_home::row_held_paused(locale, destination.held_files),
            &[("count", &line::grouped(destination.held_files))],
        ));
    }
    let at = destination.held_until_ms?;
    Some(fill(
        &backup_home::row_held(locale, destination.held_files),
        &[
            ("count", &line::grouped(destination.held_files)),
            ("date", &super::stale::day_words(locale, zone, at, now_ms)),
        ],
    ))
}

/// The notes under a device's row, in the order a member should meet them: an old backup that
/// cannot be read, a piece found damaged and on its way again, deletes held for a week.
#[must_use]
pub fn notes(locale: Locale, zone: &str, destination: &Destination, now_ms: i64) -> Vec<String> {
    [
        destination
            .unreadable_backup
            .then(|| backup_home::row_unreadable(locale)),
        destination
            .damage_found
            .then(|| backup_home::row_damage_resent(locale)),
        held_words(locale, zone, destination, now_ms),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether the row offers Undo: this phone has deletes held there, and the device is not one that
/// refuses writes (an undo is a signed write, so a paused or moved device cannot take it).
#[must_use]
pub fn can_undo(destination: &Destination) -> bool {
    destination.held_undoable > 0
        && destination.held_until_ms.is_some()
        && !matches!(
            destination.footing(),
            Footing::Paused | Footing::Unsettled | Footing::Moved
        )
}

/// What a restore found before it claims anything: `label` holds the backup, `replaces` a vault on
/// this phone goes, and `elsewhere` are the other known devices, with the date of a newer backup or
/// empty for one that was silent. A newer backup is never spoken of without one of those.
#[must_use]
pub fn restore_ask(
    locale: Locale,
    label: &str,
    replaces: bool,
    elsewhere: &[(String, String)],
) -> String {
    let mut said = vec![fill(&custody::ask_body(locale), &[("label", label)])];
    if replaces {
        said.push(custody::restore_replaces(locale));
    }
    said.extend(elsewhere_said(locale, elsewhere));
    said.join(" ")
}

/// What each other known backup device was not asked or answered with, by `(name, when its newer
/// backup was taken)`: a newer backup may exist there.
#[must_use]
pub fn elsewhere_said(locale: Locale, elsewhere: &[(String, String)]) -> Vec<String> {
    let mut said = Vec::new();
    for (name, newer) in elsewhere {
        let name = if name.is_empty() {
            custody::ask_other(locale)
        } else {
            name.clone()
        };
        said.push(if newer.is_empty() {
            fill(&custody::ask_silent(locale), &[("name", &name)])
        } else {
            fill(
                &custody::ask_newer(locale),
                &[("name", &name), ("date", newer)],
            )
        });
    }
    said
}
