//! THE BACKUP SCREEN (#1135, wave 4, lane H2): where the vault's backup stands,
//! the gateways it goes to, where the recovery key is kept, the transfer rule
//! and the videos bit. Every word is made here.
//!
//! | Piece | What it decides |
//! |---|---|
//! | [`home`] | the screen `backup.home`: the line, the gateways, the controls, the key |
//! | [`check`] | the page `backup.check`, "Check my backup": each device's backup opened in a spare copy |
//! | [`classes`] | "In this backup": one row per class (records, photo previews, photos and files) |
//! | [`card`] | the page's one status card: a title, one sentence, at most one button |
//! | [`line`] | the one honest line Home draws too: never more than a gateway acknowledged |
//! | [`reading`] | the ledger's reading, and the `backup-status` query behind it |
//! | [`states`] | what a device says about itself when it is not just behind, a check's stated rate, the restore ask |
//! | [`rule`] | the member's transfer rule and the videos bit, as this phone keeps them |
//! | [`key`] | where the recovery key is, worded for the platform |
//! | [`freeze`] | what is only on this phone when the vault moved |
//! | [`claim`] | how a size is said, in decimal units rounded down |
//!
//! **"Free up space" is Photos'**: the count, the verb and its sentences are
//! `photos::keep_originals::FreeUpRow` over `photos::free_up`, so this
//! screen carries no second copy of them.
//!
//! **"Back up now" asks for a pass; it does not schedule one.** When a pass runs,
//! under which rule and on which link is the pass service's ([`crate::passes`]);
//! the screen's only decision is that the member tapped, and it passes the
//! rule and the videos bit it shows ([`doors`]).

use crate::Registry;
use crate::custody::secrets::VaultSecrets;

pub mod alerts;
pub mod card;
pub mod check;
pub mod claim;
pub mod classes;
mod doors;
pub mod freeze;
pub mod home;
pub mod key;
pub mod line;
pub mod reading;
pub mod rule;
pub mod stale;
pub mod states;

#[cfg(test)]
mod tests;

pub const HOME: &str = "backup.home";

/// The tab the Backup screen is the root of.
pub const TAB: &str = "backup";

/// Every backup screen, registered under its route name.
#[must_use]
pub fn registry(secrets: &VaultSecrets) -> Registry {
    let secrets = secrets.clone();
    let for_check = secrets.clone();
    Registry::default()
        .with(HOME, move |route| home::build(route, &secrets))
        .with(check::NAME, move |route| check::build(route, &for_check))
        .with(alerts::NAME, alerts::build)
}

/// The routes the backup screens hand to a shell inside a view state, and that
/// Home and Settings build to open them.
pub mod routes {
    use centraid_api_proto::core_v1 as wire;

    use super::HOME;

    fn page(args: wire::BackupHomeRoute) -> wire::Route {
        wire::Route {
            sheet: false,
            screen: HOME.to_owned(),
            args: Some(wire::route::Args::BackupHome(args)),
        }
    }

    /// The Backup screen.
    #[must_use]
    pub fn home() -> wire::Route {
        page(wire::BackupHomeRoute::default())
    }

    /// The Backup screen over Settings: Back returns there.
    #[must_use]
    pub fn from_settings() -> wire::Route {
        page(wire::BackupHomeRoute {
            from_settings: true,
            ..Default::default()
        })
    }

    /// One backup device's own page, where it is forgotten.
    #[must_use]
    pub fn device(gateway_id: &str, from_settings: bool) -> wire::Route {
        page(wire::BackupHomeRoute {
            gateway_id: gateway_id.to_owned(),
            from_settings,
            ..Default::default()
        })
    }

    /// Backup options: the Wi-Fi rule, videos and key storage.
    #[must_use]
    pub fn options() -> wire::Route {
        page(wire::BackupHomeRoute {
            options: true,
            ..Default::default()
        })
    }

    /// Check my backup (#1188, B6): pushed from Backup's Recovery section.
    #[must_use]
    pub fn check() -> wire::Route {
        wire::Route {
            sheet: false,
            screen: super::check::NAME.to_owned(),
            args: Some(wire::route::Args::BackupCheck(wire::BackupCheckRoute {})),
        }
    }

    /// Pairing a backup device.
    #[must_use]
    pub fn add_destination(from_settings: bool) -> wire::Route {
        pairing(wire::PairLaptopRoute {
            guide: false,
            from_settings,
        })
    }

    /// Pairing a backup device, open on the computer setup guide.
    #[must_use]
    pub fn setup_guide(from_settings: bool) -> wire::Route {
        pairing(wire::PairLaptopRoute {
            guide: true,
            from_settings,
        })
    }

    fn pairing(args: wire::PairLaptopRoute) -> wire::Route {
        wire::Route {
            sheet: true,
            screen: crate::pairing::LAPTOP.to_owned(),
            args: Some(wire::route::Args::PairLaptop(args)),
        }
    }

    /// The recovery key, shown behind the passcode: the custody lane's page.
    #[must_use]
    pub fn show_key() -> wire::Route {
        wire::Route {
            sheet: true,
            screen: "words.show".to_owned(),
            args: None,
        }
    }
}
