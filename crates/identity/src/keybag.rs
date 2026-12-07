//! 3-tier key hierarchy (#1254 D2): `KeyBag` (replaceable slots) -> `VRK` -> epoch data keys.
//!
//! A recovery phrase never derives data keys directly. Instead, a random 32-byte Vault Root Key
//! (`VRK`) is generated once, derives the vault's Ed25519 identity and SQLite DB encryption key,
//! and wraps epoch-versioned data key seeds (`gen: u32`) in `key_ring`. Recoverable credentials
//! (24-word phrase, Shamir family shares, hardware keys / passkeys) sit as independent slots in
//! the signed `KeyBag`, wrapping `VRK` so slots can be added or revoked and epochs rotated without
//! re-deriving `vault_id`.

use std::collections::BTreeMap;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize as _;

use crate::derive::{KEY_BYTES, LockerKey, VaultIdentityKey, VaultRootKey};
use crate::phrase::Seed;

const NONCE_BYTES: usize = 24;
const SLOT_ID_BYTES: usize = 16;

const KEYSLOT_PHRASE_KEK_DOMAIN: &str = "centraid keyslot v1 phrase kek";
const KEYSLOT_PHRASE_DISCOVERY_DOMAIN: &str = "centraid keyslot v1 discovery";
const KEYSLOT_SHAMIR_KEK_DOMAIN: &str = "centraid keyslot v1 shamir kek";
const KEYSLOT_HARDWARE_KEK_DOMAIN: &str = "centraid keyslot v1 hardware kek";

const VRK_IDENTITY_DOMAIN: &str = "centraid vrk v1 identity";
const VRK_DB_KEY_DOMAIN: &str = "centraid vrk v1 dbkey";

const EPOCH_BACKUP_DOMAIN: &str = "centraid epoch v1 backup";
const EPOCH_LOCKER_DOMAIN: &str = "centraid epoch v1 locker";

const KEYSLOT_AAD_PREFIX: &[u8] = b"centraid-keyslot-v1\x1f";
const EPOCH_AAD_PREFIX: &[u8] = b"centraid-epoch-v1\x1f";
const KEYBAG_SIGN_DOMAIN: &[u8] = b"centraid-keybag-v1\x1f";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeyBagError {
    #[error("keybag signature is missing or invalid")]
    InvalidSignature,
    #[error("keybag payload is malformed: {0}")]
    Malformed(String),
    #[error("no slot in this keybag matches the supplied credential")]
    NoMatchingSlot,
    #[error("cannot revoke the last remaining key slot")]
    LastSlot,
    #[error("key slot was not found")]
    SlotNotFound,
    #[error("cannot drop the active epoch {0}")]
    ActiveEpoch(u32),
    #[error("epoch {0} was not found in the key ring")]
    EpochNotFound(u32),
    #[error("vault root key mismatch")]
    MasterMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeySlotKind {
    Phrase { discovery_tag: [u8; KEY_BYTES] },
    Shamir { threshold: u8, shares: u8 },
    HardwareKey { credential_id: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySlot {
    pub slot_id: [u8; SLOT_ID_BYTES],
    pub created_bag_version: u64,
    pub kind: KeySlotKind,
    pub wrapped_vrk: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochKeyEntry {
    pub epoch: u32,
    pub created_at_ms: u64,
    pub retired_at_ms: Option<u64>,
    pub wrapped_epoch_seed: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBag {
    pub bag_version: u64,
    pub vault_id: [u8; KEY_BYTES],
    pub slots: Vec<KeySlot>,
    pub active_gen: u32,
    pub key_ring: Vec<EpochKeyEntry>,
    pub signature: Vec<u8>,
}

/// Unwrapped key material held in memory only while the vault is unlocked.
#[derive(Clone)]
pub struct VaultMaster {
    vrk: [u8; KEY_BYTES],
    identity: VaultIdentityKey,
    epochs: BTreeMap<u32, [u8; KEY_BYTES]>,
}

impl Drop for VaultMaster {
    fn drop(&mut self) {
        self.vrk.zeroize();
        for seed in self.epochs.values_mut() {
            seed.zeroize();
        }
    }
}

impl core::fmt::Debug for VaultMaster {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VaultMaster")
            .field("vault_id", &hex::encode(self.vault_id()))
            .field("epochs", &self.epochs.keys().copied().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl VaultMaster {
    fn from_vrk(vrk: [u8; KEY_BYTES], epochs: BTreeMap<u32, [u8; KEY_BYTES]>) -> Self {
        let mut id_seed = blake3::derive_key(VRK_IDENTITY_DOMAIN, &vrk);
        let identity = VaultIdentityKey::from_seed_bytes(&id_seed);
        id_seed.zeroize();
        Self {
            vrk,
            identity,
            epochs,
        }
    }

    #[must_use]
    pub fn vault_id(&self) -> [u8; KEY_BYTES] {
        self.identity.public().to_bytes()
    }

    #[must_use]
    pub const fn identity(&self) -> &VaultIdentityKey {
        &self.identity
    }

    #[must_use]
    pub fn db_key(&self) -> [u8; KEY_BYTES] {
        blake3::derive_key(VRK_DB_KEY_DOMAIN, &self.vrk)
    }

    #[must_use]
    pub fn backup_root_key(&self, epoch: u32) -> Option<VaultRootKey> {
        self.epochs
            .get(&epoch)
            .map(|seed| VaultRootKey::from_bytes(blake3::derive_key(EPOCH_BACKUP_DOMAIN, seed)))
    }

    #[must_use]
    pub fn locker_key(&self, epoch: u32) -> Option<LockerKey> {
        self.epochs
            .get(&epoch)
            .map(|seed| LockerKey::from_bytes(blake3::derive_key(EPOCH_LOCKER_DOMAIN, seed)))
    }
}

#[derive(Serialize)]
struct KeyBagSignBody<'a> {
    bag_version: u64,
    vault_id: &'a [u8; KEY_BYTES],
    slots: &'a [KeySlot],
    active_gen: u32,
    key_ring: &'a [EpochKeyEntry],
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0_u8; N];
    rand::rng().fill_bytes(&mut out);
    out
}

fn phrase_kek(seed: &Seed) -> [u8; KEY_BYTES] {
    blake3::derive_key(KEYSLOT_PHRASE_KEK_DOMAIN, seed.as_bytes())
}

#[must_use]
pub fn phrase_discovery_tag(seed: &Seed) -> [u8; KEY_BYTES] {
    blake3::derive_key(KEYSLOT_PHRASE_DISCOVERY_DOMAIN, seed.as_bytes())
}

fn shamir_kek(secret: &[u8]) -> [u8; KEY_BYTES] {
    blake3::derive_key(KEYSLOT_SHAMIR_KEK_DOMAIN, secret)
}

fn hardware_kek(secret: &[u8]) -> [u8; KEY_BYTES] {
    blake3::derive_key(KEYSLOT_HARDWARE_KEK_DOMAIN, secret)
}

fn keyslot_aad(
    vault_id: &[u8; KEY_BYTES],
    slot_id: &[u8; SLOT_ID_BYTES],
    bag_version: u64,
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(KEYSLOT_AAD_PREFIX.len() + KEY_BYTES + SLOT_ID_BYTES + 8);
    aad.extend_from_slice(KEYSLOT_AAD_PREFIX);
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(slot_id);
    aad.extend_from_slice(&bag_version.to_be_bytes());
    aad
}

fn epoch_aad(vault_id: &[u8; KEY_BYTES], epoch: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(EPOCH_AAD_PREFIX.len() + KEY_BYTES + 4);
    aad.extend_from_slice(EPOCH_AAD_PREFIX);
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(&epoch.to_be_bytes());
    aad
}

fn seal_32(
    key: &[u8; KEY_BYTES],
    aad: &[u8],
    secret: &[u8; KEY_BYTES],
) -> Result<Vec<u8>, KeyBagError> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = random_bytes::<NONCE_BYTES>();
    let ct = cipher
        .encrypt((&nonce).into(), Payload { msg: secret, aad })
        .map_err(|_| KeyBagError::Malformed("AEAD seal failed".to_owned()))?;
    let mut out = Vec::with_capacity(NONCE_BYTES + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open_32(key: &[u8; KEY_BYTES], aad: &[u8], blob: &[u8]) -> Option<[u8; KEY_BYTES]> {
    if blob.len() < NONCE_BYTES + 16 {
        return None;
    }
    let nonce: [u8; NONCE_BYTES] = blob[..NONCE_BYTES].try_into().ok()?;
    let cipher = XChaCha20Poly1305::new(key.into());
    let plain = cipher
        .decrypt(
            (&nonce).into(),
            Payload {
                msg: &blob[NONCE_BYTES..],
                aad,
            },
        )
        .ok()?;
    let bytes: [u8; KEY_BYTES] = plain.try_into().ok()?;
    Some(bytes)
}

impl KeyBag {
    fn sign_preimage(&self) -> Result<Vec<u8>, KeyBagError> {
        let body = serde_json::to_vec(&KeyBagSignBody {
            bag_version: self.bag_version,
            vault_id: &self.vault_id,
            slots: &self.slots,
            active_gen: self.active_gen,
            key_ring: &self.key_ring,
        })
        .map_err(|error| KeyBagError::Malformed(error.to_string()))?;
        let mut preimage = Vec::with_capacity(KEYBAG_SIGN_DOMAIN.len() + body.len());
        preimage.extend_from_slice(KEYBAG_SIGN_DOMAIN);
        preimage.extend_from_slice(&body);
        Ok(preimage)
    }

    fn sign(&mut self, master: &VaultMaster) -> Result<(), KeyBagError> {
        if master.vault_id() != self.vault_id {
            return Err(KeyBagError::MasterMismatch);
        }
        let preimage = self.sign_preimage()?;
        self.signature = master
            .identity()
            .signing()
            .sign(&preimage)
            .to_bytes()
            .to_vec();
        Ok(())
    }

    pub fn verify(&self) -> Result<(), KeyBagError> {
        let verifying =
            VerifyingKey::from_bytes(&self.vault_id).map_err(|_| KeyBagError::InvalidSignature)?;
        let sig_bytes: [u8; 64] = self
            .signature
            .as_slice()
            .try_into()
            .map_err(|_| KeyBagError::InvalidSignature)?;
        let sig = Signature::from_bytes(&sig_bytes);
        let preimage = self.sign_preimage()?;
        verifying
            .verify_strict(&preimage, &sig)
            .map_err(|_| KeyBagError::InvalidSignature)
    }

    pub fn found_with_phrase(seed: &Seed, now_ms: u64) -> Result<(Self, VaultMaster), KeyBagError> {
        let vrk = random_bytes::<KEY_BYTES>();
        let epoch0_seed = random_bytes::<KEY_BYTES>();
        let mut epochs = BTreeMap::new();
        epochs.insert(0, epoch0_seed);
        let master = VaultMaster::from_vrk(vrk, epochs);
        let vault_id = master.vault_id();

        let slot_id = random_bytes::<SLOT_ID_BYTES>();
        let bag_version = 1;
        let mut kek = phrase_kek(seed);
        let wrapped_vrk = seal_32(&kek, &keyslot_aad(&vault_id, &slot_id, bag_version), &vrk)?;
        kek.zeroize();

        let wrapped_epoch_seed = seal_32(&vrk, &epoch_aad(&vault_id, 0), &epoch0_seed)?;

        let mut bag = Self {
            bag_version,
            vault_id,
            slots: vec![KeySlot {
                slot_id,
                created_bag_version: bag_version,
                kind: KeySlotKind::Phrase {
                    discovery_tag: phrase_discovery_tag(seed),
                },
                wrapped_vrk,
            }],
            active_gen: 0,
            key_ring: vec![EpochKeyEntry {
                epoch: 0,
                created_at_ms: now_ms,
                retired_at_ms: None,
                wrapped_epoch_seed,
            }],
            signature: Vec::new(),
        };
        bag.sign(&master)?;
        Ok((bag, master))
    }

    pub fn open_with_phrase(&self, seed: &Seed) -> Result<VaultMaster, KeyBagError> {
        let mut kek = phrase_kek(seed);
        let result = self.open_with_kek(&kek, |kind| matches!(kind, KeySlotKind::Phrase { .. }));
        kek.zeroize();
        result
    }

    pub fn open_with_shamir_secret(&self, secret: &[u8]) -> Result<VaultMaster, KeyBagError> {
        let mut kek = shamir_kek(secret);
        let result = self.open_with_kek(&kek, |kind| matches!(kind, KeySlotKind::Shamir { .. }));
        kek.zeroize();
        result
    }

    pub fn open_with_hardware_secret(
        &self,
        credential_id: &[u8],
        secret: &[u8],
    ) -> Result<VaultMaster, KeyBagError> {
        let mut kek = hardware_kek(secret);
        let result = self.open_with_kek(&kek, |kind| {
            matches!(kind, KeySlotKind::HardwareKey { credential_id: cid } if cid == credential_id)
        });
        kek.zeroize();
        result
    }

    fn open_with_kek(
        &self,
        kek: &[u8; KEY_BYTES],
        matches_kind: impl Fn(&KeySlotKind) -> bool,
    ) -> Result<VaultMaster, KeyBagError> {
        self.verify()?;
        let vrk = self
            .slots
            .iter()
            .filter(|slot| matches_kind(&slot.kind))
            .find_map(|slot| {
                let aad = keyslot_aad(&self.vault_id, &slot.slot_id, slot.created_bag_version);
                open_32(kek, &aad, &slot.wrapped_vrk)
            })
            .ok_or(KeyBagError::NoMatchingSlot)?;

        let mut epochs = BTreeMap::new();
        for entry in &self.key_ring {
            let aad = epoch_aad(&self.vault_id, entry.epoch);
            let seed = open_32(&vrk, &aad, &entry.wrapped_epoch_seed).ok_or_else(|| {
                KeyBagError::Malformed(format!("epoch {} failed to open", entry.epoch))
            })?;
            epochs.insert(entry.epoch, seed);
        }
        Ok(VaultMaster::from_vrk(vrk, epochs))
    }

    pub fn add_phrase_slot(
        &mut self,
        master: &VaultMaster,
        new_seed: &Seed,
    ) -> Result<[u8; SLOT_ID_BYTES], KeyBagError> {
        let mut kek = phrase_kek(new_seed);
        let res = self.add_slot_with_kek(
            master,
            &kek,
            KeySlotKind::Phrase {
                discovery_tag: phrase_discovery_tag(new_seed),
            },
        );
        kek.zeroize();
        res
    }

    pub fn add_shamir_slot(
        &mut self,
        master: &VaultMaster,
        threshold: u8,
        shares: u8,
        secret: &[u8],
    ) -> Result<[u8; SLOT_ID_BYTES], KeyBagError> {
        let mut kek = shamir_kek(secret);
        let res = self.add_slot_with_kek(master, &kek, KeySlotKind::Shamir { threshold, shares });
        kek.zeroize();
        res
    }

    pub fn add_hardware_slot(
        &mut self,
        master: &VaultMaster,
        credential_id: Vec<u8>,
        secret: &[u8],
    ) -> Result<[u8; SLOT_ID_BYTES], KeyBagError> {
        let mut kek = hardware_kek(secret);
        let res = self.add_slot_with_kek(master, &kek, KeySlotKind::HardwareKey { credential_id });
        kek.zeroize();
        res
    }

    fn add_slot_with_kek(
        &mut self,
        master: &VaultMaster,
        kek: &[u8; KEY_BYTES],
        kind: KeySlotKind,
    ) -> Result<[u8; SLOT_ID_BYTES], KeyBagError> {
        self.verify()?;
        if master.vault_id() != self.vault_id {
            return Err(KeyBagError::MasterMismatch);
        }
        let next_version = self.bag_version + 1;
        let slot_id = random_bytes::<SLOT_ID_BYTES>();
        let wrapped_vrk = seal_32(
            kek,
            &keyslot_aad(&self.vault_id, &slot_id, next_version),
            &master.vrk,
        )?;
        self.bag_version = next_version;
        self.slots.push(KeySlot {
            slot_id,
            created_bag_version: next_version,
            kind,
            wrapped_vrk,
        });
        self.sign(master)?;
        Ok(slot_id)
    }

    pub fn revoke_slot(
        &mut self,
        master: &VaultMaster,
        slot_id: [u8; SLOT_ID_BYTES],
    ) -> Result<(), KeyBagError> {
        self.verify()?;
        if master.vault_id() != self.vault_id {
            return Err(KeyBagError::MasterMismatch);
        }
        if !self.slots.iter().any(|s| s.slot_id == slot_id) {
            return Err(KeyBagError::SlotNotFound);
        }
        if self.slots.len() <= 1 {
            return Err(KeyBagError::LastSlot);
        }
        self.slots.retain(|s| s.slot_id != slot_id);
        self.bag_version += 1;
        self.sign(master)?;
        Ok(())
    }

    pub fn rotate_epoch(
        &mut self,
        master: &mut VaultMaster,
        now_ms: u64,
    ) -> Result<u32, KeyBagError> {
        self.verify()?;
        if master.vault_id() != self.vault_id {
            return Err(KeyBagError::MasterMismatch);
        }
        let prev = self.active_gen;
        let next_gen = prev
            .checked_add(1)
            .ok_or_else(|| KeyBagError::Malformed("epoch generation overflow".to_owned()))?;
        for entry in &mut self.key_ring {
            if entry.epoch == prev && entry.retired_at_ms.is_none() {
                entry.retired_at_ms = Some(now_ms);
            }
        }
        let epoch_seed = random_bytes::<KEY_BYTES>();
        let wrapped_epoch_seed = seal_32(
            &master.vrk,
            &epoch_aad(&self.vault_id, next_gen),
            &epoch_seed,
        )?;
        master.epochs.insert(next_gen, epoch_seed);
        self.active_gen = next_gen;
        self.key_ring.push(EpochKeyEntry {
            epoch: next_gen,
            created_at_ms: now_ms,
            retired_at_ms: None,
            wrapped_epoch_seed,
        });
        self.bag_version += 1;
        self.sign(master)?;
        Ok(next_gen)
    }

    pub fn drop_retired_epoch(
        &mut self,
        master: &mut VaultMaster,
        epoch: u32,
    ) -> Result<(), KeyBagError> {
        self.verify()?;
        if master.vault_id() != self.vault_id {
            return Err(KeyBagError::MasterMismatch);
        }
        if epoch == self.active_gen {
            return Err(KeyBagError::ActiveEpoch(epoch));
        }
        if !self.key_ring.iter().any(|entry| entry.epoch == epoch) {
            return Err(KeyBagError::EpochNotFound(epoch));
        }
        self.key_ring.retain(|entry| entry.epoch != epoch);
        if let Some(mut seed) = master.epochs.remove(&epoch) {
            seed.zeroize();
        }
        self.bag_version += 1;
        self.sign(master)?;
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, KeyBagError> {
        serde_json::to_vec(self).map_err(|error| KeyBagError::Malformed(error.to_string()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, KeyBagError> {
        let bag: Self = serde_json::from_slice(bytes)
            .map_err(|error| KeyBagError::Malformed(error.to_string()))?;
        bag.verify()?;
        Ok(bag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phrase::RecoveryPhrase;

    fn phrase_seed(words: &str) -> Seed {
        RecoveryPhrase::parse(words).expect("valid phrase").seed()
    }

    const PHRASE_A: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
    const PHRASE_B: &str = "legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth title";

    #[test]
    fn found_open_and_serialize_round_trip() {
        let seed_a = phrase_seed(PHRASE_A);
        let seed_b = phrase_seed(PHRASE_B);
        let (bag, master) = KeyBag::found_with_phrase(&seed_a, 1_700_000_000_000).unwrap();
        let raw = bag.to_bytes().unwrap();
        let decoded = KeyBag::from_bytes(&raw).unwrap();
        assert_eq!(decoded, bag);

        let opened = decoded.open_with_phrase(&seed_a).unwrap();
        assert_eq!(opened.vault_id(), master.vault_id());
        assert_eq!(opened.db_key(), master.db_key());
        assert_eq!(
            opened.backup_root_key(0).unwrap().as_bytes(),
            master.backup_root_key(0).unwrap().as_bytes()
        );
        assert_eq!(
            opened.locker_key(0).unwrap().as_bytes(),
            master.locker_key(0).unwrap().as_bytes()
        );
        assert_eq!(
            decoded.open_with_phrase(&seed_b).unwrap_err(),
            KeyBagError::NoMatchingSlot
        );
    }

    #[test]
    fn tampered_bag_fails_verification() {
        let seed_a = phrase_seed(PHRASE_A);
        let (mut bag, _) = KeyBag::found_with_phrase(&seed_a, 1_700_000_000_000).unwrap();
        bag.active_gen = 99;
        assert_eq!(bag.verify().unwrap_err(), KeyBagError::InvalidSignature);
        assert_eq!(
            bag.open_with_phrase(&seed_a).unwrap_err(),
            KeyBagError::InvalidSignature
        );
    }

    #[test]
    fn slot_addition_and_revocation_preserve_vault_identity() {
        let seed_a = phrase_seed(PHRASE_A);
        let seed_b = phrase_seed(PHRASE_B);
        let (mut bag, master) = KeyBag::found_with_phrase(&seed_a, 1_700_000_000_000).unwrap();
        let first_slot = bag.slots[0].slot_id;
        let second_slot = bag.add_phrase_slot(&master, &seed_b).unwrap();
        assert_ne!(first_slot, second_slot);

        let opened_b = bag.open_with_phrase(&seed_b).unwrap();
        assert_eq!(opened_b.vault_id(), master.vault_id());

        bag.revoke_slot(&master, first_slot).unwrap();
        assert_eq!(
            bag.open_with_phrase(&seed_a).unwrap_err(),
            KeyBagError::NoMatchingSlot
        );
        assert_eq!(
            bag.open_with_phrase(&seed_b).unwrap().vault_id(),
            master.vault_id()
        );
        assert_eq!(
            bag.revoke_slot(&master, second_slot).unwrap_err(),
            KeyBagError::LastSlot
        );
    }

    #[test]
    fn epoch_rotation_and_retired_epoch_drop() {
        let seed_a = phrase_seed(PHRASE_A);
        let (mut bag, mut master) = KeyBag::found_with_phrase(&seed_a, 1_700_000_000_000).unwrap();
        let locker0 = master.locker_key(0).unwrap().as_bytes().to_owned();
        let backup0 = master.backup_root_key(0).unwrap().as_bytes().to_owned();

        let gen1 = bag.rotate_epoch(&mut master, 1_700_000_100_000).unwrap();
        assert_eq!(gen1, 1);
        assert_eq!(bag.active_gen, 1);
        assert_ne!(master.locker_key(1).unwrap().as_bytes(), locker0.as_slice());
        assert_ne!(
            master.backup_root_key(1).unwrap().as_bytes(),
            backup0.as_slice()
        );

        let reopened = bag.open_with_phrase(&seed_a).unwrap();
        assert_eq!(
            reopened.locker_key(0).unwrap().as_bytes(),
            locker0.as_slice()
        );
        assert_eq!(
            reopened.locker_key(1).unwrap().as_bytes(),
            master.locker_key(1).unwrap().as_bytes()
        );

        assert_eq!(
            bag.drop_retired_epoch(&mut master, 1).unwrap_err(),
            KeyBagError::ActiveEpoch(1)
        );
        bag.drop_retired_epoch(&mut master, 0).unwrap();
        assert!(master.locker_key(0).is_none());
        assert!(
            bag.open_with_phrase(&seed_a)
                .unwrap()
                .locker_key(0)
                .is_none()
        );
    }
}
