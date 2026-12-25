//! THE VAULT'S CUSTODY (#1135, wave 4, lane H2): the 24 words, the seed this
//! phone keeps beside them, and the screens that make, show, enter and restore
//! them. The shell keeps bytes (Keychain, Keystore, iCloud Keychain, Block
//! Store); every decision about them is here ([`secrets`]).
//!
//! | Screen | Route name | Machine |
//! |---|---|---|
//! | Make a vault, and its words | [`MAKE`] | [`make`] |
//! | Type the words back (restore or re-key) | [`ENTER`] | [`enter`] |
//! | Show the recovery key again | [`SHOW`] | [`show`] |
//!
//! **The order the words are kept in is [`enrollment`]'s**: each flow is a job
//! that asks the shell for one thing at a time and takes its answer as input, so
//! the order is a state machine and not a convention. The shelf (founding a
//! vault, holding what a restore laid down, re-keying) is [`keeper::Keeper`]'s.
//!
//! **A secret reaches a view only where the screen drew it before**: the shown
//! words (`secure`, shielded by the shell) and the cells the member typed. The
//! words and the seed are in no route, no log line and no `Debug`.

use centraid_api_proto::core_v1 as wire;

use crate::Registry;
use crate::strings::{Locale, custody as words};

pub mod door;
pub mod enrollment;
pub mod enter;
pub mod keeper;
pub mod make;
pub mod secrets;
pub mod show;

/// The 24 words as numbered cells, in order; each carries what a screen reader says.
pub(crate) fn word_cells(locale: Locale, phrase: &[String]) -> Vec<wire::WordCell> {
    phrase
        .iter()
        .enumerate()
        .map(|(at, word)| wire::WordCell {
            position: u32::try_from(at + 1).unwrap_or(u32::MAX),
            word: word.clone(),
            accessibility_label: crate::strings::fill(
                &words::word_spoken(locale),
                &[("n", &(at + 1).to_string()), ("word", word)],
            ),
        })
        .collect()
}

const GROUP: usize = 6;

/// The same cells in four groups of six, one per room of the mark, A to D.
pub(crate) fn word_groups(locale: Locale, phrase: &[String]) -> Vec<wire::WordsGroup> {
    use crate::room::blocks::{ROOM_A, courtyard};
    word_cells(locale, phrase)
        .chunks(GROUP)
        .enumerate()
        .map(|(at, cells)| wire::WordsGroup {
            mark: Some(courtyard(ROOM_A << at, 0)),
            label: crate::strings::fill(
                &words::words_group(locale),
                &[
                    ("from", &(at * GROUP + 1).to_string()),
                    ("to", &(at * GROUP + cells.len()).to_string()),
                ],
            ),
            words: cells.to_vec(),
        })
        .collect()
}

pub const MAKE: &str = "words.make";
pub const ENTER: &str = "words.enter";
pub const SHOW: &str = "words.show";

/// Every custody screen, registered under its route name, over an empty keeper
/// slot: a make says the session is still opening until a shelf is installed.
/// `secrets` is the one cache the whole runtime shares.
#[must_use]
pub fn registry(secrets: &secrets::VaultSecrets) -> Registry {
    registry_with(secrets, &keeper::KeeperSlot::new())
}

/// [`registry`] over the slot the shelf is installed in.
#[must_use]
pub fn registry_with(secrets: &secrets::VaultSecrets, keeper: &keeper::KeeperSlot) -> Registry {
    let (a, b) = (secrets.clone(), keeper.clone());
    let make = move |route: &wire::Route| make::build(&a, &b, route);
    let (a, b) = (secrets.clone(), keeper.clone());
    let enter = move |route: &wire::Route| enter::build(&a, &b, route);
    let (a, b) = (secrets.clone(), keeper.clone());
    let show = move |route: &wire::Route| show::build(&a, &b, route);
    Registry::default()
        .with(MAKE, make)
        .with(ENTER, enter)
        .with(SHOW, show)
}

/// The view-less screens custody runs for as long as the runtime does: none.
#[must_use]
pub fn services() -> Vec<wire::Route> {
    Vec::new()
}

/// The routes a caller outside custody pushes: Home's vault switcher, Settings
/// and Backup, Locker's wall and the pairing screen.
pub mod routes {
    use super::{ENTER, MAKE, SHOW, wire};

    fn route(screen: &str, args: wire::route::Args) -> wire::Route {
        let restores = matches!(
            &args,
            wire::route::Args::WordsEnter(enter)
                if enter.purpose == wire::WordsEnterPurpose::Restore as i32
        );
        wire::Route {
            sheet: screen == SHOW || restores,
            screen: screen.to_owned(),
            args: Some(args),
        }
    }

    /// Make a vault (and, on a phone with no key, its 24 words).
    #[must_use]
    pub fn make() -> wire::Route {
        route(MAKE, wire::route::Args::WordsMake(wire::WordsMakeRoute {}))
    }

    /// Type the words back for `purpose`; a re-key names the door it came from.
    #[must_use]
    pub fn enter(purpose: wire::WordsEnterPurpose, origin: wire::WordsEnterOrigin) -> wire::Route {
        route(
            ENTER,
            wire::route::Args::WordsEnter(wire::WordsEnterRoute {
                purpose: purpose as i32,
                origin: origin as i32,
            }),
        )
    }

    /// Restore onto this phone. A phone already holding a seed restores from it
    /// with no words typed.
    #[must_use]
    pub fn restore() -> wire::Route {
        enter(
            wire::WordsEnterPurpose::Restore,
            wire::WordsEnterOrigin::Unspecified,
        )
    }

    /// Restore with the seed this phone already holds.
    #[must_use]
    pub fn restore_held() -> wire::Route {
        wire::Route {
            sheet: true,
            ..enter(
                wire::WordsEnterPurpose::RestoreHeld,
                wire::WordsEnterOrigin::Unspecified,
            )
        }
    }

    /// Hand the words back to this phone's vaults: Locker's wall.
    #[must_use]
    pub fn rekey_for_locker() -> wire::Route {
        enter(
            wire::WordsEnterPurpose::Rekey,
            wire::WordsEnterOrigin::Locker,
        )
    }

    /// The same re-key from pair.laptop's NEEDS_WORDS (#1047 F5): the screen
    /// explains the words in pairing's terms.
    #[must_use]
    pub fn rekey_for_pairing() -> wire::Route {
        enter(
            wire::WordsEnterPurpose::Rekey,
            wire::WordsEnterOrigin::Pairing,
        )
    }

    /// Show the recovery key again, after the owner check.
    #[must_use]
    pub fn show() -> wire::Route {
        route(SHOW, wire::route::Args::WordsShow(wire::WordsShowRoute {}))
    }
}
