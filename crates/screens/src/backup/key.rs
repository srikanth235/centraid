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
use crate::strings::{Locale, backup_home as words};

/// Where this phone's recovery key is.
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
        let saved = secrets.words_saved();
        let synced = secrets.seed_synced();
        let sentence = if secrets.seed().is_none() || (synced && probe.is_none()) {
            words::key_saved_unknown(locale)
        } else if synced && accepts {
            let syncs = if android {
                words::key_syncs_android(locale)
            } else {
                words::key_syncs_ios(locale)
            };
            let copy = if saved {
                words::key_syncs_saved(locale)
            } else {
                words::key_syncs_unsaved(locale)
            };
            format!("{syncs} {copy}")
        } else if saved {
            crate::strings::backup::backup_key_phone_only_saved(locale)
        } else {
            crate::strings::backup::backup_key_phone_only(locale)
        };
        Self {
            held: secrets.seed().is_some(),
            synced,
            saved,
            words_here: secrets.words().is_some(),
            sentence,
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

    #[test]
    fn a_sync_capability_is_not_evidence_that_the_key_was_saved() {
        let secrets = VaultSecrets::new();
        let ops = VaultSecrets::remember_seed(&"a".repeat(128), false).first();
        let answers = vec![
            wire::SecretAnswer {
                ok: true,
                ..Default::default()
            };
            ops.len()
        ];
        secrets.absorb(&ops, &answers);
        let probe = wire::SyncedSecretsStatus { accepts: true };
        let key = KeyCustody::read(Locale::En, &secrets, "ios", Some(&probe));
        assert!(key.held && !key.synced);
        assert_eq!(
            key.sentence,
            crate::strings::backup::backup_key_phone_only(Locale::En)
        );
        assert!(!key.place.is_empty(), "saving a copy remains available");
    }
}
