#![forbid(unsafe_code)]
//! KEYS ARE THE IDENTITY MODEL (#1029 §0). No email addresses, no phone
//! numbers: one 24-word phrase generates every key a person has, and a vault's
//! identity public key **is** its address and its `vault_id`.
//!
//! | Module | What it holds |
//! | --- | --- |
//! | [`phrase`] | the BIP39 24-word phrase and the 64-byte [`phrase::Seed`] it derives |
//! | [`derive`] | SLIP-0010 hardened derivation: each vault's identity, root and Locker keys |
//! | [`safety_number`] | the digits two peers read to confirm a pairing key |
//!
//! The network half that stood beside these — device certificates, the signed
//! pkarr record, discovery against a DNS server and the pair ticket — left with
//! the iroh plane ([#1080](https://github.com/srikanth235/centraid/issues/1080)):
//! a phone pairs with its gateway from a QR naming addresses and a certificate
//! pin, and a gateway's writer epoch is the gateway's to keep
//! (`crates/gateway`).
//!
//! ## WHY TWO HASH FAMILIES LIVE IN THIS CRATE AND NOWHERE ELSE (W0.5-R1)
//!
//! `blake3` is this repository's ONE HASH (D-1025-S4-2/-3), and it stays that
//! way for everything this repository defines itself. What this crate adds is
//! hashes it does not get to choose: BIP39's seed is PBKDF2-HMAC-SHA512 and
//! SLIP-0010's child derivation is HMAC-SHA512. Respelling either in BLAKE3
//! produces a phrase no other implementation reads or a tree no other
//! implementation reproduces.
//!
//! **Do not spend this carve-out on anything else.** A digest inside this crate
//! that is not pinned by a published specification is `blake3`.

pub mod derive;
pub mod keybag;
pub mod phrase;
pub mod safety_number;

pub use derive::{DeriveError, LockerKey, VaultIdentityKey, VaultKeys, VaultMint, VaultRootKey};
pub use keybag::{EpochKeyEntry, KeyBag, KeyBagError, KeySlot, KeySlotKind, VaultMaster};
pub use phrase::{PhraseError, RecoveryPhrase, Seed};
pub use safety_number::{
    SAFETY_NUMBER_DIGITS, SAFETY_NUMBER_GROUP, SafetyNumber, safety_number, safety_number_of_bytes,
};
