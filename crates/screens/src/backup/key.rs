//! WHERE THE RECOVERY KEY IS (R-ONBOARD-10), read from the stores each time —
//! never remembered by the screen.
//!
//! The key is the vault's seed. This module reads what [`VaultSecrets`] last
//! heard from the shell and whether the platform's synchronised store takes a
//! key, and words it. **A synchronised key is never called saved**: no phone says
//! whether that store leaves it, so only the member's own copy counts. It never sees the
//! 24 words themselves: showing them is `words.show`'s, behind the passcode, and
//! what crosses into a view is whether they are here, never what they are.

use centraid_api_proto::core_v1 as wire;

use crate::custody::secrets::VaultSecrets;
use crate::strings::{Locale, backup, backup_home as words, custody};

/// Where the recovery key of the vault in front is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyCustody {
    /// This phone holds a key at all.
    pub held: bool,
    /// The synchronised store holds this phone's key.
    pub synced: bool,
    /// The member said they saved a copy.
    pub saved: bool,
    /// This phone keeps the words, so it can show them.
    pub words_here: bool,
    /// Where the key is, in one or two sentences.
    pub sentence: String,
    /// Where else the key is, for the page that shows its words; empty while that is not known.
    pub beside_words: String,
    /// What would synchronise the key ("iCloud Keychain", "Google backup"); empty when the
    /// platform's store does not take one.
    pub place: String,
    /// The same, short enough for a key ("iCloud").
    pub place_short: String,
}

impl KeyCustody {
    /// The key as the stores last said it. `probe` is the platform's answer to
    /// whether it synchronises, `None` when it would not say.
    #[must_use]
    pub fn read(
        locale: Locale,
        secrets: &VaultSecrets,
        platform: &str,
        probe: Option<&wire::SyncedSecretsStatus>,
    ) -> Self {
        let android = platform == "android";
        let accepts = probe.is_some_and(|status| status.accepts);
        let saved = secrets.key_saved();
        let synced = secrets.key_synced();
        let (sentence, beside_words) = if !secrets.key_held() || (synced && probe.is_none()) {
            (words::key_saved_unknown(locale), String::new())
        } else if synced && accepts {
            let (syncs, beside) = if android {
                (
                    words::key_syncs_android(locale),
                    custody::show_also_syncs_android(locale),
                )
            } else {
                (
                    words::key_syncs_ios(locale),
                    custody::show_also_syncs_ios(locale),
                )
            };
            let copy = if saved {
                words::key_syncs_saved(locale)
            } else {
                words::key_syncs_unsaved(locale)
            };
            (format!("{syncs} {copy}"), beside)
        } else {
            let sentence = if saved {
                backup::backup_key_phone_only_saved(locale)
            } else {
                backup::backup_key_phone_only(locale)
            };
            let beside = match (android, saved) {
                (true, true) => custody::show_also_here_saved_android(locale),
                (true, false) => custody::show_also_here_android(locale),
                (false, true) => custody::show_also_here_saved_ios(locale),
                (false, false) => custody::show_also_here_ios(locale),
            };
            (sentence, beside)
        };
        Self {
            held: secrets.key_held(),
            synced,
            saved,
            words_here: secrets.key_words_here(),
            sentence,
            beside_words,
            place: if !accepts {
                String::new()
            } else if android {
                words::key_place_android(locale)
            } else {
                words::key_place_ios(locale)
            },
            place_short: if android {
                words::key_short_android(locale)
            } else {
                words::key_short_ios(locale)
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: &str = "aa";

    fn holding(synced: bool, saved: bool) -> VaultSecrets {
        let secrets = VaultSecrets::new();
        let mut ops = VaultSecrets::remember_seed(&SEED.repeat(64), synced).first();
        if saved {
            ops.push(VaultSecrets::mark_words_saved());
        }
        let stored = wire::SecretAnswer {
            ok: true,
            ..Default::default()
        };
        secrets.absorb(&ops, &vec![stored; ops.len()]);
        secrets
    }

    fn read(secrets: &VaultSecrets, platform: &str, accepts: Option<bool>) -> KeyCustody {
        let probe = accepts.map(|accepts| wire::SyncedSecretsStatus { accepts });
        KeyCustody::read(Locale::En, secrets, platform, probe.as_ref())
    }

    #[test]
    fn a_sync_capability_is_not_evidence_that_the_key_was_saved() {
        let key = read(&holding(false, false), "ios", Some(true));
        assert!(key.held && !key.synced);
        assert_eq!(key.sentence, backup::backup_key_phone_only(Locale::En));
        assert!(!key.place.is_empty(), "saving a copy remains available");
    }

    #[test]
    fn the_line_beside_the_words_says_where_else_the_key_is_only_once_that_is_known() {
        let syncs = [
            "Also in your Keychain. Syncs if iCloud Keychain is on.",
            "Also in this phone’s secure storage, and Google backup if on.",
        ];
        let here = [
            "Also in this iPhone’s Keychain only. Save a copy.",
            "Also in this phone’s secure storage only. Save a copy.",
        ];
        let here_saved = [
            "Also in this iPhone’s Keychain only.",
            "Also in this phone’s secure storage only.",
        ];
        let unknown = ["", ""];
        for (synced, saved, accepts, said) in [
            (true, false, Some(true), syncs),
            (true, true, Some(true), syncs),
            (true, false, Some(false), here),
            (true, true, Some(false), here_saved),
            (true, false, None, unknown),
            (true, true, None, unknown),
            (false, false, Some(true), here),
            (false, false, Some(false), here),
            (false, false, None, here),
            (false, true, Some(true), here_saved),
            (false, true, None, here_saved),
        ] {
            let secrets = holding(synced, saved);
            for (platform, said) in ["ios", "android"].into_iter().zip(said) {
                assert_eq!(
                    read(&secrets, platform, accepts).beside_words,
                    said,
                    "{platform}: synced {synced}, saved {saved}, accepts {accepts:?}"
                );
            }
        }
        for platform in ["ios", "android"] {
            let key = read(&VaultSecrets::new(), platform, Some(true));
            assert_eq!(key.beside_words, "", "{platform}: no key held");
        }
    }
}
