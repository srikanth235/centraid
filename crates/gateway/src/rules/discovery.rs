//! Per-gateway 24-words-only encrypted Pkarr discovery slots (`CD2`).
//!
//! From a vault's backup key `k_backup` (derived solely from the member's
//! 24-word recovery phrase) and a slot index `0..MAX_DISCOVERY_SLOTS`, the
//! phone derives a deterministic Ed25519 Pkarr keypair and symmetric
//! XChaCha20-Poly1305 key. Each paired gateway occupies one compact binary
//! slot (never carrying bearer tokens or pairing secrets) so a new phone with
//! only the 24 words can rediscover every gateway without scanning a QR, and
//! each gateway can re-announce its own opaque `SignedPacket` hourly without
//! holding any signing or decryption key.

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};

use crate::rules::ids::GatewayId;

/// Wire prefix for a sealed `CD2` discovery slot envelope.
pub const DISCOVERY_MAGIC: &[u8; 3] = b"CD2";

/// Current discovery slot schema version.
pub const DISCOVERY_VERSION: u8 = 2;

/// Number of independent per-gateway discovery slots (`0..8`).
pub const MAX_DISCOVERY_SLOTS: u8 = 8;

/// Strict `< 1,000`-byte Pkarr `SignedPacket` wire budget.
pub const MAX_DISCOVERY_PACKET_BYTES: usize = 1_000;

const SIGN_CTX: &str = "centraid backup v2 discovery slot sign";
const SEAL_CTX: &str = "centraid backup v2 discovery slot seal";

const FLAG_ACTIVE: u8 = 1 << 0;
const FLAG_RELAY_CUSTOM: u8 = 1 << 1;
const KNOWN_FLAGS: u8 = FLAG_ACTIVE | FLAG_RELAY_CUSTOM;

/// One paired gateway's public reachability metadata in a `CD2` slot.
/// Never carries bearer tokens or pairing secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverySlot {
    pub v: u8,
    pub slot: u8,
    pub updated_ms: i64,
    pub active: bool,
    pub gw: GatewayId,
    pub relay_custom: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default)]
    pub addrs: Vec<String>,
}

/// Why a sealed discovery slot could not be sealed or opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    #[error("discovery slot {0} is out of range (must be < {MAX_DISCOVERY_SLOTS})")]
    InvalidSlot(u8),
    #[error("sealed discovery slot is malformed or truncated")]
    MalformedEnvelope,
    #[error("sealed discovery slot failed authentication")]
    DecryptionFailed,
    #[error("discovery slot version {0}; this build reads {DISCOVERY_VERSION}")]
    Version(u8),
    #[error("discovery slot binary payload is invalid: {0}")]
    MalformedPayload(&'static str),
    #[error("discovery slot exceeds maximum field length: {0}")]
    FieldTooLarge(&'static str),
    #[error("invalid base64url encoding")]
    InvalidBase64,
}

/// Derive the 32-byte Ed25519 signing seed for discovery `slot` (`0..8`).
#[must_use]
pub fn slot_sign_seed(k_backup: &[u8; 32], slot: u8) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key(SIGN_CTX);
    hasher.update(k_backup);
    hasher.update(&[slot]);
    *hasher.finalize().as_bytes()
}

/// Derive the 32-byte Ed25519 verifying key (Pkarr public key) for `slot`.
#[must_use]
pub fn slot_public_key(k_backup: &[u8; 32], slot: u8) -> [u8; 32] {
    SigningKey::from_bytes(&slot_sign_seed(k_backup, slot))
        .verifying_key()
        .to_bytes()
}

/// Derive the 32-byte XChaCha20-Poly1305 key protecting discovery `slot`.
#[must_use]
pub fn slot_seal_key(k_backup: &[u8; 32], slot: u8) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key(SEAL_CTX);
    hasher.update(k_backup);
    hasher.update(&[slot]);
    *hasher.finalize().as_bytes()
}

/// Encode `slot` into compact binary form:
/// `v(1) || slot(1) || flags(1) || updated_ms(8be) || gw(32) || relay_len(2be) || relay || addr_count(1) || [addr_len(2be) || addr]*`.
///
/// # Errors
///
/// [`DiscoveryError`] if the slot index, version, or string/vector lengths are out of bounds.
pub fn encode_slot(slot: &DiscoverySlot) -> Result<Vec<u8>, DiscoveryError> {
    if slot.slot >= MAX_DISCOVERY_SLOTS {
        return Err(DiscoveryError::InvalidSlot(slot.slot));
    }
    if slot.v != DISCOVERY_VERSION {
        return Err(DiscoveryError::Version(slot.v));
    }
    let relay_bytes = slot.relay.as_deref().map_or(&[][..], str::as_bytes);
    let relay_len =
        u16::try_from(relay_bytes.len()).map_err(|_| DiscoveryError::FieldTooLarge("relay"))?;
    let addr_count =
        u8::try_from(slot.addrs.len()).map_err(|_| DiscoveryError::FieldTooLarge("addrs"))?;
    let mut flags = 0_u8;
    if slot.active {
        flags |= FLAG_ACTIVE;
    }
    if slot.relay_custom {
        flags |= FLAG_RELAY_CUSTOM;
    }

    let mut out = Vec::with_capacity(46 + relay_bytes.len() + slot.addrs.len() * 32);
    out.push(slot.v);
    out.push(slot.slot);
    out.push(flags);
    out.extend_from_slice(&slot.updated_ms.to_be_bytes());
    out.extend_from_slice(slot.gw.as_bytes());
    out.extend_from_slice(&relay_len.to_be_bytes());
    out.extend_from_slice(relay_bytes);
    out.push(addr_count);
    for addr in &slot.addrs {
        let bytes = addr.as_bytes();
        let len = u16::try_from(bytes.len()).map_err(|_| DiscoveryError::FieldTooLarge("addr"))?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

/// Decode compact binary bytes produced by [`encode_slot`].
///
/// # Errors
///
/// [`DiscoveryError`] if truncated, trailing bytes remain, or fields are invalid.
pub fn decode_slot(bytes: &[u8]) -> Result<DiscoverySlot, DiscoveryError> {
    if bytes.len() < 46 {
        return Err(DiscoveryError::MalformedPayload("truncated header"));
    }
    let v = bytes[0];
    if v != DISCOVERY_VERSION {
        return Err(DiscoveryError::Version(v));
    }
    let slot = bytes[1];
    if slot >= MAX_DISCOVERY_SLOTS {
        return Err(DiscoveryError::InvalidSlot(slot));
    }
    let flags = bytes[2];
    if flags & !KNOWN_FLAGS != 0 {
        return Err(DiscoveryError::MalformedPayload("unknown flags"));
    }
    let active = (flags & FLAG_ACTIVE) != 0;
    let relay_custom = (flags & FLAG_RELAY_CUSTOM) != 0;
    let updated_ms = i64::from_be_bytes(
        bytes[3..11]
            .try_into()
            .map_err(|_| DiscoveryError::MalformedPayload("updated_ms"))?,
    );
    let gw = GatewayId::from_slice(&bytes[11..43])
        .ok_or(DiscoveryError::MalformedPayload("gateway_id"))?;
    let relay_len = u16::from_be_bytes([bytes[43], bytes[44]]) as usize;
    let mut pos = 45;
    if pos + relay_len + 1 > bytes.len() {
        return Err(DiscoveryError::MalformedPayload("truncated relay"));
    }
    let relay = if relay_len == 0 {
        None
    } else {
        let text = std::str::from_utf8(&bytes[pos..pos + relay_len])
            .map_err(|_| DiscoveryError::MalformedPayload("relay utf8"))?;
        Some(text.to_owned())
    };
    pos += relay_len;
    let addr_count = bytes[pos] as usize;
    pos += 1;
    let mut addrs = Vec::with_capacity(addr_count);
    for _ in 0..addr_count {
        if pos + 2 > bytes.len() {
            return Err(DiscoveryError::MalformedPayload("truncated addr len"));
        }
        let len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        if pos + len > bytes.len() {
            return Err(DiscoveryError::MalformedPayload("truncated addr"));
        }
        let text = std::str::from_utf8(&bytes[pos..pos + len])
            .map_err(|_| DiscoveryError::MalformedPayload("addr utf8"))?;
        addrs.push(text.to_owned());
        pos += len;
    }
    if pos != bytes.len() {
        return Err(DiscoveryError::MalformedPayload("trailing bytes"));
    }
    Ok(DiscoverySlot {
        v,
        slot,
        updated_ms,
        active,
        gw,
        relay_custom,
        relay,
        addrs,
    })
}

/// Encrypt `slot` into `"CD2" || slot(1) || nonce(24) || XChaCha20-Poly1305(seal_key, nonce, aad="CD2"||slot||pub_key, binary)`.
///
/// # Errors
///
/// [`DiscoveryError`] if `slot` is invalid.
pub fn seal_discovery_slot(
    k_backup: &[u8; 32],
    nonce: [u8; 24],
    slot: &DiscoverySlot,
) -> Result<Vec<u8>, DiscoveryError> {
    let plaintext = encode_slot(slot)?;
    let pub_key = slot_public_key(k_backup, slot.slot);
    let seal_key = slot_seal_key(k_backup, slot.slot);
    let aad = aad_bytes(slot.slot, &pub_key);
    let cipher = XChaCha20Poly1305::new((&seal_key).into());
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| DiscoveryError::MalformedEnvelope)?;
    let mut out = Vec::with_capacity(DISCOVERY_MAGIC.len() + 1 + nonce.len() + ciphertext.len());
    out.extend_from_slice(DISCOVERY_MAGIC);
    out.push(slot.slot);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypt and validate a sealed `CD2` discovery slot for `expected_slot`.
///
/// # Errors
///
/// [`DiscoveryError`] when the slot index, prefix, authentication tag, binary
/// encoding, or version is invalid.
pub fn open_discovery_slot(
    k_backup: &[u8; 32],
    expected_slot: u8,
    sealed: &[u8],
) -> Result<DiscoverySlot, DiscoveryError> {
    if expected_slot >= MAX_DISCOVERY_SLOTS {
        return Err(DiscoveryError::InvalidSlot(expected_slot));
    }
    let Some(rest) = sealed.strip_prefix(DISCOVERY_MAGIC) else {
        return Err(DiscoveryError::MalformedEnvelope);
    };
    if rest.len() < 1 + 24 + 16 {
        return Err(DiscoveryError::MalformedEnvelope);
    }
    let wire_slot = rest[0];
    if wire_slot != expected_slot {
        return Err(DiscoveryError::DecryptionFailed);
    }
    let nonce: [u8; 24] = rest[1..25]
        .try_into()
        .map_err(|_| DiscoveryError::MalformedEnvelope)?;
    let ciphertext = &rest[25..];
    let pub_key = slot_public_key(k_backup, expected_slot);
    let seal_key = slot_seal_key(k_backup, expected_slot);
    let aad = aad_bytes(expected_slot, &pub_key);
    let cipher = XChaCha20Poly1305::new((&seal_key).into());
    let plaintext = cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| DiscoveryError::DecryptionFailed)?;
    let decoded = decode_slot(&plaintext)?;
    if decoded.slot != expected_slot {
        return Err(DiscoveryError::DecryptionFailed);
    }
    Ok(decoded)
}

fn aad_bytes(slot: u8, pub_key: &[u8; 32]) -> [u8; 36] {
    let mut aad = [0_u8; 36];
    aad[..3].copy_from_slice(DISCOVERY_MAGIC);
    aad[3] = slot;
    aad[4..].copy_from_slice(pub_key);
    aad
}

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Encode raw bytes as unpadded RFC 4648 base64url.
#[must_use]
pub fn encode_base64url(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(B64URL[((triple >> 18) & 0x3f) as usize]));
        out.push(char::from(B64URL[((triple >> 12) & 0x3f) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(B64URL[((triple >> 6) & 0x3f) as usize]));
        }
        if chunk.len() > 2 {
            out.push(char::from(B64URL[(triple & 0x3f) as usize]));
        }
    }
    out
}

/// Decode unpadded RFC 4648 base64url text.
///
/// # Errors
///
/// [`DiscoveryError::InvalidBase64`] if the length or any character is invalid.
pub fn decode_base64url(input: &str) -> Result<Vec<u8>, DiscoveryError> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 == 1 {
        return Err(DiscoveryError::InvalidBase64);
    }
    let val = |b: u8| -> Result<u32, DiscoveryError> {
        match b {
            b'A'..=b'Z' => Ok(u32::from(b - b'A')),
            b'a'..=b'z' => Ok(u32::from(b - b'a' + 26)),
            b'0'..=b'9' => Ok(u32::from(b - b'0' + 52)),
            b'-' => Ok(62),
            b'_' => Ok(63),
            _ => Err(DiscoveryError::InvalidBase64),
        }
    };
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    for chunk in bytes.chunks(4) {
        let v0 = val(chunk[0])?;
        let v1 = val(chunk[1])?;
        out.push(((v0 << 2) | (v1 >> 4)) as u8);
        if chunk.len() >= 3 {
            let v2 = val(chunk[2])?;
            out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            if chunk.len() == 4 {
                let v3 = val(chunk[3])?;
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            } else if (v2 & 0x03) != 0 {
                return Err(DiscoveryError::InvalidBase64);
            }
        } else if (v1 & 0x0f) != 0 {
            return Err(DiscoveryError::InvalidBase64);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_slot(slot: u8) -> DiscoverySlot {
        DiscoverySlot {
            v: DISCOVERY_VERSION,
            slot,
            updated_ms: 1_800_000_000_000,
            active: true,
            gw: GatewayId::from_bytes([0x11; 32]),
            relay_custom: true,
            relay: Some("https://relay.example.com/".to_owned()),
            addrs: vec![
                "192.168.1.20:8443".to_owned(),
                "[2001:db8::1]:8443".to_owned(),
            ],
        }
    }

    #[test]
    fn slot_keys_are_deterministic_and_distinct_per_slot_and_vault() {
        let k1 = [0x10; 32];
        let k2 = [0x20; 32];
        assert_eq!(slot_sign_seed(&k1, 0), slot_sign_seed(&k1, 0));
        assert_eq!(slot_seal_key(&k1, 0), slot_seal_key(&k1, 0));
        assert_ne!(slot_sign_seed(&k1, 0), slot_seal_key(&k1, 0));
        assert_ne!(slot_public_key(&k1, 0), slot_public_key(&k1, 1));
        assert_ne!(slot_seal_key(&k1, 0), slot_seal_key(&k1, 1));
        assert_ne!(slot_public_key(&k1, 0), slot_public_key(&k2, 0));
    }

    #[test]
    fn seal_and_open_slot_round_trip_and_reject_tamper_wrong_slot_and_wrong_key() {
        let k_backup = [0x55; 32];
        let other_key = [0x66; 32];
        let nonce = [0x99; 24];
        let slot = sample_slot(3);

        let sealed = seal_discovery_slot(&k_backup, nonce, &slot).expect("seals");
        assert!(sealed.starts_with(b"CD2"));
        assert_eq!(open_discovery_slot(&k_backup, 3, &sealed), Ok(slot));
        assert_eq!(
            open_discovery_slot(&k_backup, 4, &sealed),
            Err(DiscoveryError::DecryptionFailed)
        );
        assert_eq!(
            open_discovery_slot(&other_key, 3, &sealed),
            Err(DiscoveryError::DecryptionFailed)
        );

        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x80;
        assert_eq!(
            open_discovery_slot(&k_backup, 3, &tampered),
            Err(DiscoveryError::DecryptionFailed)
        );

        assert_eq!(
            open_discovery_slot(&k_backup, 3, b"BAD"),
            Err(DiscoveryError::MalformedEnvelope)
        );
    }

    #[test]
    fn invalid_slot_and_version_are_refused() {
        let k_backup = [0x55; 32];
        let mut bad_slot = sample_slot(8);
        assert_eq!(
            seal_discovery_slot(&k_backup, [0x11; 24], &bad_slot),
            Err(DiscoveryError::InvalidSlot(8))
        );
        bad_slot.slot = 0;
        bad_slot.v = 99;
        assert_eq!(
            seal_discovery_slot(&k_backup, [0x11; 24], &bad_slot),
            Err(DiscoveryError::Version(99))
        );
    }

    #[test]
    fn base64url_round_trips_all_mod_lengths() {
        for len in 0..=32 {
            let input: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let encoded = encode_base64url(&input);
            assert!(!encoded.contains('='));
            assert_eq!(decode_base64url(&encoded), Ok(input));
        }
        assert_eq!(decode_base64url("A"), Err(DiscoveryError::InvalidBase64));
        assert_eq!(decode_base64url("AB+C"), Err(DiscoveryError::InvalidBase64));
    }
}
