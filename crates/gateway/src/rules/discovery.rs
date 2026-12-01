//! 24-words-only encrypted Pkarr discovery record (`CD1`).
//!
//! From a vault's backup key `k_backup` (derived solely from the member's
//! 24-word recovery phrase), the phone derives a deterministic Pkarr keypair
//! and symmetric encryption key. It publishes an encrypted list of its paired
//! gateways' public endpoints (never tokens or pairing secrets) so a new phone
//! with only the 24 words can rediscover every gateway without scanning a QR.

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};

use crate::rules::ids::GatewayId;

/// Wire prefix for a sealed discovery record.
pub const DISCOVERY_MAGIC: &[u8; 3] = b"CD1";

/// Current discovery record schema version.
pub const DISCOVERY_VERSION: u32 = 1;

const SIGN_CTX: &str = "centraid backup v1 discovery sign";
const ENC_CTX: &str = "centraid backup v1 discovery enc";

/// One paired gateway's public reachability metadata. Never carries bearer
/// tokens or pairing secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryGateway {
    pub gw: GatewayId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default)]
    pub addrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The encrypted discovery payload published to Pkarr under the vault's
/// `k_backup`-derived keypair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRecord {
    pub v: u32,
    pub updated_ms: i64,
    pub gateways: Vec<DiscoveryGateway>,
}

/// Why a sealed discovery record could not be opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    #[error("sealed discovery record is malformed or truncated")]
    MalformedEnvelope,
    #[error("sealed discovery record failed authentication")]
    DecryptionFailed,
    #[error("discovery record version {0}; this build reads {DISCOVERY_VERSION}")]
    Version(u32),
    #[error("discovery record JSON is invalid: {0}")]
    MalformedJson(String),
}

/// Derive the 32-byte Ed25519 signing seed whose public key is the Pkarr
/// discovery address for `k_backup`.
#[must_use]
pub fn discovery_sign_seed(k_backup: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key(SIGN_CTX, k_backup)
}

/// Derive the 32-byte Ed25519 verifying key (Pkarr public key) for `k_backup`.
#[must_use]
pub fn discovery_public_key(k_backup: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(&discovery_sign_seed(k_backup))
        .verifying_key()
        .to_bytes()
}

/// Derive the 32-byte XChaCha20-Poly1305 key protecting the discovery record.
#[must_use]
pub fn discovery_enc_key(k_backup: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key(ENC_CTX, k_backup)
}

/// Encrypt `record` into `"CD1" || nonce(24) || XChaCha20-Poly1305(enc_key, nonce, aad="CD1"||pub_key, json)`.
#[must_use]
pub fn seal_discovery(k_backup: &[u8; 32], nonce: [u8; 24], record: &DiscoveryRecord) -> Vec<u8> {
    let pub_key = discovery_public_key(k_backup);
    let enc_key = discovery_enc_key(k_backup);
    let aad = aad_bytes(&pub_key);
    let plaintext = serde_json::to_vec(record).unwrap_or_default();
    let cipher = XChaCha20Poly1305::new((&enc_key).into());
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plaintext,
                aad: &aad,
            },
        )
        .unwrap_or_default();
    let mut out = Vec::with_capacity(DISCOVERY_MAGIC.len() + nonce.len() + ciphertext.len());
    out.extend_from_slice(DISCOVERY_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    out
}

/// Decrypt and validate a sealed discovery record.
///
/// # Errors
///
/// [`DiscoveryError`] when the prefix, authentication tag, JSON or version is
/// invalid.
pub fn open_discovery(
    k_backup: &[u8; 32],
    sealed: &[u8],
) -> Result<DiscoveryRecord, DiscoveryError> {
    let Some(rest) = sealed.strip_prefix(DISCOVERY_MAGIC) else {
        return Err(DiscoveryError::MalformedEnvelope);
    };
    if rest.len() < 24 + 16 {
        return Err(DiscoveryError::MalformedEnvelope);
    }
    let (nonce_slice, ciphertext) = rest.split_at(24);
    let nonce: [u8; 24] = nonce_slice
        .try_into()
        .map_err(|_| DiscoveryError::MalformedEnvelope)?;
    let pub_key = discovery_public_key(k_backup);
    let enc_key = discovery_enc_key(k_backup);
    let aad = aad_bytes(&pub_key);
    let cipher = XChaCha20Poly1305::new((&enc_key).into());
    let plaintext = cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| DiscoveryError::DecryptionFailed)?;
    let record: DiscoveryRecord = serde_json::from_slice(&plaintext)
        .map_err(|error| DiscoveryError::MalformedJson(error.to_string()))?;
    if record.v != DISCOVERY_VERSION {
        return Err(DiscoveryError::Version(record.v));
    }
    Ok(record)
}

fn aad_bytes(pub_key: &[u8; 32]) -> [u8; 35] {
    let mut aad = [0_u8; 35];
    aad[..3].copy_from_slice(DISCOVERY_MAGIC);
    aad[3..].copy_from_slice(pub_key);
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record() -> DiscoveryRecord {
        DiscoveryRecord {
            v: DISCOVERY_VERSION,
            updated_ms: 1_800_000_000_000,
            gateways: vec![
                DiscoveryGateway {
                    gw: GatewayId::from_bytes([0x11; 32]),
                    relay: Some("https://relay.example.com/".to_owned()),
                    addrs: vec!["192.168.1.20:8443".to_owned()],
                    label: Some("Home NAS".to_owned()),
                },
                DiscoveryGateway {
                    gw: GatewayId::from_bytes([0x22; 32]),
                    relay: None,
                    addrs: vec!["10.0.0.5:8443".to_owned()],
                    label: None,
                },
            ],
        }
    }

    #[test]
    fn keys_are_deterministic_and_distinct() {
        let k1 = [0x10; 32];
        let k2 = [0x20; 32];
        assert_eq!(discovery_sign_seed(&k1), discovery_sign_seed(&k1));
        assert_eq!(discovery_enc_key(&k1), discovery_enc_key(&k1));
        assert_ne!(discovery_sign_seed(&k1), discovery_enc_key(&k1));
        assert_ne!(discovery_public_key(&k1), discovery_public_key(&k2));
    }

    #[test]
    fn seal_and_open_round_trip_and_reject_tamper_and_wrong_key() {
        let k_backup = [0x55; 32];
        let other_key = [0x66; 32];
        let nonce = [0x99; 24];
        let record = sample_record();

        let sealed = seal_discovery(&k_backup, nonce, &record);
        assert!(sealed.starts_with(b"CD1"));
        assert_eq!(open_discovery(&k_backup, &sealed), Ok(record));
        assert_eq!(
            open_discovery(&other_key, &sealed),
            Err(DiscoveryError::DecryptionFailed)
        );

        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x80;
        assert_eq!(
            open_discovery(&k_backup, &tampered),
            Err(DiscoveryError::DecryptionFailed)
        );

        let mut bad_nonce = sealed.clone();
        bad_nonce[5] ^= 0x01;
        assert_eq!(
            open_discovery(&k_backup, &bad_nonce),
            Err(DiscoveryError::DecryptionFailed)
        );

        assert_eq!(
            open_discovery(&k_backup, b"BAD"),
            Err(DiscoveryError::MalformedEnvelope)
        );
    }

    #[test]
    fn wrong_version_is_refused() {
        let k_backup = [0x55; 32];
        let nonce = [0x12; 24];
        let mut record = sample_record();
        record.v = 99;
        let sealed = seal_discovery(&k_backup, nonce, &record);
        assert_eq!(
            open_discovery(&k_backup, &sealed),
            Err(DiscoveryError::Version(99))
        );
    }
}
