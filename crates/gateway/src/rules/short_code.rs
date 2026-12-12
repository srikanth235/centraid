//! Universal 8-character Crockford Base32 short pairing codes (`XXXX-XXXX`).
//!
//! A 40-bit random secret encodes as 8 Crockford Base32 symbols (`ABCD-EFGH`).
//! The 5 bytes are first stretched with Argon2id (`STRETCH_*`): a 40-bit secret is otherwise
//! guessable offline by anyone who sees the published packet. From the stretched key both ends
//! deterministically derive:
//! - an Ed25519 signing seed whose public key is the Pkarr rendezvous address,
//! - an XChaCha20-Poly1305 encryption key, and
//! - a deterministic 24-byte nonce bound to the rendezvous public key (each
//!   short code is single-use and freshly drawn).

use core::fmt;
use core::str::FromStr;
use std::sync::{Mutex, PoisonError};

use argon2::{Algorithm, Argon2, Params, Version};

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::SigningKey;

use crate::rules::payload::{PairPayload, PayloadError};

/// Wire prefix for a sealed short-code pairing payload.
pub const SHORT_CODE_MAGIC: &[u8; 3] = b"CP1";

const STRETCH_SALT: &[u8; 30] = b"centraid pair v3 argon2id hour";

/// Length of one salt epoch. A code lives one hour, so the phone tries this hour and the last.
pub const SALT_HOUR_MS: i64 = 3_600_000;

/// The UTC hour number a code issued at `now_ms` is salted with.
#[must_use]
pub const fn hour_of(now_ms: i64) -> u64 {
    if now_ms < 0 {
        0
    } else {
        (now_ms / SALT_HOUR_MS) as u64
    }
}

/// Argon2id memory in KiB (64 MiB), passes and lanes. About 0.3 s on a mid-range phone.
pub const STRETCH_MEMORY_KIB: u32 = 65_536;
pub const STRETCH_PASSES: u32 = 3;
pub const STRETCH_LANES: u32 = 1;

type Stretched = ([u8; 5], u64, [u8; 32]);

static LAST_STRETCH: Mutex<Option<Stretched>> = Mutex::new(None);

fn stretch(code: &[u8; 5], hour: u64) -> [u8; 32] {
    let mut last = LAST_STRETCH.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((cached, at, key)) = *last
        && cached == *code
        && at == hour
    {
        return key;
    }
    let params = Params::new(STRETCH_MEMORY_KIB, STRETCH_PASSES, STRETCH_LANES, Some(32))
        .expect("fixed Argon2id parameters are valid");
    let mut salt = [0_u8; 38];
    salt[..30].copy_from_slice(STRETCH_SALT);
    salt[30..].copy_from_slice(&hour.to_be_bytes());
    let mut key = [0_u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(code, &salt, &mut key)
        .expect("fixed Argon2id parameters and a 5-byte input never fail");
    *last = Some((*code, hour, key));
    key
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SIGN_CTX: &str = "centraid pair v1 rendezvous sign";
const ENC_CTX: &str = "centraid pair v1 rendezvous enc";
const NONCE_CTX: &str = "centraid pair v1 rendezvous nonce";

/// Why a short pairing code or its sealed payload was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShortCodeError {
    #[error("short pairing code must be 8 Crockford Base32 characters")]
    InvalidCode,
    #[error("sealed pairing payload is malformed or truncated")]
    MalformedEnvelope,
    #[error("sealed pairing payload failed authentication")]
    DecryptionFailed,
    #[error(transparent)]
    Payload(#[from] PayloadError),
}

/// An 8-character Crockford Base32 short pairing code (40 bits of entropy).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShortCode([u8; 5]);

impl fmt::Debug for ShortCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ShortCode(…)")
    }
}

impl ShortCode {
    /// Wrap 5 random bytes as a short pairing code.
    #[must_use]
    pub const fn generate(bytes: [u8; 5]) -> Self {
        Self(bytes)
    }

    /// The raw 5-byte secret.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 5] {
        &self.0
    }

    /// Parse an 8-character Crockford Base32 code. Case-insensitive; forgives
    /// spaces, hyphens, `O`/`0`, and `I`/`L`/`1`.
    ///
    /// # Errors
    ///
    /// [`ShortCodeError::InvalidCode`] when the cleaned string is not 8 valid
    /// Crockford Base32 symbols.
    pub fn parse(text: &str) -> Result<Self, ShortCodeError> {
        let mut digits = [0_u8; 8];
        let mut count = 0usize;
        for byte in text.bytes() {
            if byte == b'-' || byte.is_ascii_whitespace() {
                continue;
            }
            if count >= 8 {
                return Err(ShortCodeError::InvalidCode);
            }
            let value = decode_crockford(byte).ok_or(ShortCodeError::InvalidCode)?;
            digits[count] = value;
            count += 1;
        }
        if count != 8 {
            return Err(ShortCodeError::InvalidCode);
        }
        let mut acc: u64 = 0;
        for digit in digits {
            acc = (acc << 5) | u64::from(digit);
        }
        let bytes = acc.to_be_bytes();
        Ok(Self([bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]]))
    }

    /// Format as `XXXX-XXXX` in uppercase Crockford Base32.
    #[must_use]
    pub fn format(&self) -> String {
        let acc = u64::from_be_bytes([
            0, 0, 0, self.0[0], self.0[1], self.0[2], self.0[3], self.0[4],
        ]);
        let mut out = String::with_capacity(9);
        for index in 0..8 {
            if index == 4 {
                out.push('-');
            }
            let shift = (7 - index) * 5;
            let idx = ((acc >> shift) & 0x1f) as usize;
            out.push(char::from(CROCKFORD[idx]));
        }
        out
    }

    /// The 32-byte Ed25519 signing seed whose public key is the Pkarr lookup
    /// address for this short code.
    #[must_use]
    pub fn rendezvous_sign_seed(&self, hour: u64) -> [u8; 32] {
        blake3::derive_key(SIGN_CTX, &stretch(&self.0, hour))
    }

    /// The 32-byte Ed25519 verifying key (Pkarr public key) for this code.
    #[must_use]
    pub fn rendezvous_public_key(&self, hour: u64) -> [u8; 32] {
        SigningKey::from_bytes(&self.rendezvous_sign_seed(hour))
            .verifying_key()
            .to_bytes()
    }

    /// The 32-byte XChaCha20-Poly1305 key protecting the rendezvous payload.
    #[must_use]
    pub fn rendezvous_enc_key(&self, hour: u64) -> [u8; 32] {
        blake3::derive_key(ENC_CTX, &stretch(&self.0, hour))
    }

    /// Deterministic 24-byte XChaCha20-Poly1305 nonce derived from the
    /// rendezvous public key.
    #[must_use]
    pub fn rendezvous_nonce(pub_key: &[u8; 32]) -> [u8; 24] {
        let derived = blake3::derive_key(NONCE_CTX, pub_key);
        let mut nonce = [0_u8; 24];
        nonce.copy_from_slice(&derived[..24]);
        nonce
    }

    /// Encrypt `payload` into `"CP1" || XChaCha20-Poly1305(enc_key, nonce, aad="CP1"||pub_key, json)`.
    #[must_use]
    pub fn seal_pair_payload(&self, payload: &PairPayload, hour: u64) -> Vec<u8> {
        let pub_key = self.rendezvous_public_key(hour);
        let enc_key = self.rendezvous_enc_key(hour);
        let nonce_bytes = Self::rendezvous_nonce(&pub_key);
        let aad = aad_bytes(&pub_key);
        let plaintext = payload.to_json();
        let cipher = XChaCha20Poly1305::new((&enc_key).into());
        // XChaCha20-Poly1305 encryption of a small JSON payload never fails.
        let ciphertext = cipher
            .encrypt(
                &XNonce::from(nonce_bytes),
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: &aad,
                },
            )
            .unwrap_or_default();
        let mut out = Vec::with_capacity(SHORT_CODE_MAGIC.len() + ciphertext.len());
        out.extend_from_slice(SHORT_CODE_MAGIC);
        out.extend_from_slice(&ciphertext);
        out
    }

    /// Decrypt and validate a sealed rendezvous payload.
    ///
    /// # Errors
    ///
    /// [`ShortCodeError`] if the prefix, authentication tag, UTF-8 or
    /// [`PairPayload`] validation fails.
    pub fn open_pair_payload(
        &self,
        sealed: &[u8],
        hour: u64,
    ) -> Result<PairPayload, ShortCodeError> {
        let Some(ciphertext) = sealed.strip_prefix(SHORT_CODE_MAGIC) else {
            return Err(ShortCodeError::MalformedEnvelope);
        };
        if ciphertext.len() < 16 {
            return Err(ShortCodeError::MalformedEnvelope);
        }
        let pub_key = self.rendezvous_public_key(hour);
        let enc_key = self.rendezvous_enc_key(hour);
        let nonce_bytes = Self::rendezvous_nonce(&pub_key);
        let aad = aad_bytes(&pub_key);
        let cipher = XChaCha20Poly1305::new((&enc_key).into());
        let plaintext = cipher
            .decrypt(
                &XNonce::from(nonce_bytes),
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| ShortCodeError::DecryptionFailed)?;
        let text =
            core::str::from_utf8(&plaintext).map_err(|_| ShortCodeError::MalformedEnvelope)?;
        Ok(PairPayload::parse(text)?)
    }
}

impl fmt::Display for ShortCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.format())
    }
}

impl FromStr for ShortCode {
    type Err = ShortCodeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

fn aad_bytes(pub_key: &[u8; 32]) -> [u8; 35] {
    let mut aad = [0_u8; 35];
    aad[..3].copy_from_slice(SHORT_CODE_MAGIC);
    aad[3..].copy_from_slice(pub_key);
    aad
}

const fn decode_crockford(byte: u8) -> Option<u8> {
    match byte.to_ascii_uppercase() {
        b'0' | b'O' => Some(0),
        b'1' | b'I' | b'L' => Some(1),
        b'2' => Some(2),
        b'3' => Some(3),
        b'4' => Some(4),
        b'5' => Some(5),
        b'6' => Some(6),
        b'7' => Some(7),
        b'8' => Some(8),
        b'9' => Some(9),
        b'A' => Some(10),
        b'B' => Some(11),
        b'C' => Some(12),
        b'D' => Some(13),
        b'E' => Some(14),
        b'F' => Some(15),
        b'G' => Some(16),
        b'H' => Some(17),
        b'J' => Some(18),
        b'K' => Some(19),
        b'M' => Some(20),
        b'N' => Some(21),
        b'P' => Some(22),
        b'Q' => Some(23),
        b'R' => Some(24),
        b'S' => Some(25),
        b'T' => Some(26),
        b'V' => Some(27),
        b'W' => Some(28),
        b'X' => Some(29),
        b'Y' => Some(30),
        b'Z' => Some(31),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::ids::{GatewayId, Secret};
    use crate::rules::payload::PAYLOAD_VERSION;

    fn sample_payload() -> PairPayload {
        PairPayload {
            relay_custom: None,
            v: PAYLOAD_VERSION,
            gw: GatewayId::from_bytes([0x42; 32]),
            relay: Some("https://relay.example.com/".to_owned()),
            addrs: vec!["192.168.1.10:8443".to_owned()],
            secret: Secret::from_bytes([0x77; 16]),
            exp_ms: 1_800_000_000_000,
            label: Some("Home Box".to_owned()),
        }
    }

    #[test]
    fn crockford_format_and_forgiving_parse_round_trip() {
        let code = ShortCode::generate([0x01, 0x23, 0x45, 0x67, 0x89]);
        let formatted = code.format();
        assert_eq!(formatted.len(), 9);
        assert_eq!(formatted.as_bytes()[4], b'-');
        assert_eq!(ShortCode::parse(&formatted), Ok(code));
        assert_eq!(ShortCode::parse(&formatted.to_lowercase()), Ok(code));
        assert_eq!(ShortCode::parse(&formatted.replace('-', " ")), Ok(code));
        // O -> 0, I/L -> 1
        assert_eq!(ShortCode::parse("o0i1-l10o"), ShortCode::parse("0011-1100"));
        // Rejects U, too short, too long
        assert_eq!(
            ShortCode::parse("UUUU-UUUU"),
            Err(ShortCodeError::InvalidCode)
        );
        assert_eq!(
            ShortCode::parse("ABCD-EFG"),
            Err(ShortCodeError::InvalidCode)
        );
        assert_eq!(
            ShortCode::parse("ABCD-EFGHJ"),
            Err(ShortCodeError::InvalidCode)
        );
    }

    #[test]
    fn seal_and_open_round_trip_and_reject_tamper_or_wrong_code() {
        let code = ShortCode::generate([0xde, 0xad, 0xbe, 0xef, 0x01]);
        let other = ShortCode::generate([0xde, 0xad, 0xbe, 0xef, 0x02]);
        let payload = sample_payload();
        let sealed = code.seal_pair_payload(&payload, 7);
        assert!(sealed.starts_with(b"CP1"));
        assert_eq!(code.open_pair_payload(&sealed, 7), Ok(payload));
        assert_eq!(
            other.open_pair_payload(&sealed, 7),
            Err(ShortCodeError::DecryptionFailed)
        );
        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert_eq!(
            code.open_pair_payload(&tampered, 7),
            Err(ShortCodeError::DecryptionFailed)
        );
        assert_eq!(
            code.open_pair_payload(b"XX1short", 7),
            Err(ShortCodeError::MalformedEnvelope)
        );
    }

    #[test]
    fn the_stretch_is_deterministic_and_matches_its_known_answer() {
        let code = ShortCode::generate([0x01, 0x23, 0x45, 0x67, 0x89]);
        let again = ShortCode::generate([0x01, 0x23, 0x45, 0x67, 0x89]);
        assert_eq!(
            code.rendezvous_public_key(492_000),
            again.rendezvous_public_key(492_000)
        );
        assert_eq!(
            code.rendezvous_enc_key(492_000),
            again.rendezvous_enc_key(492_000)
        );
        assert_ne!(
            code.rendezvous_public_key(492_000),
            ShortCode::generate([0x01, 0x23, 0x45, 0x67, 0x8a]).rendezvous_public_key(492_000)
        );
        assert_eq!(
            hex::encode(code.rendezvous_public_key(492_000)),
            "8df3a739a9b253223bec5e37da9cee6344937d3ceb5b93527bf236dfc90f817c"
        );
        assert_eq!(
            hex::encode(code.rendezvous_enc_key(492_000)),
            "eb0b55b726a691edea0385a5a8e958c3882428e71315c42a09d10ef882c91999"
        );
    }

    #[test]
    fn a_different_hour_is_a_different_rendezvous_and_the_phone_reads_this_hour_and_the_last() {
        let code = ShortCode::generate([0x01, 0x23, 0x45, 0x67, 0x89]);
        assert_ne!(
            code.rendezvous_public_key(492_000),
            code.rendezvous_public_key(492_001)
        );
        assert_ne!(
            code.rendezvous_enc_key(492_000),
            code.rendezvous_enc_key(492_001)
        );
        assert_eq!(hour_of(1_800_000_000_000), 500_000);
        assert_eq!(hour_of(1_799_999_999_999), 499_999);
        let sealed = code.seal_pair_payload(&sample_payload(), 499_999);
        assert_eq!(
            code.open_pair_payload(&sealed, 499_999),
            Ok(sample_payload())
        );
        assert_eq!(
            code.open_pair_payload(&sealed, 500_000),
            Err(ShortCodeError::DecryptionFailed)
        );
    }

    #[test]
    fn a_code_is_good_for_no_longer_than_an_hour_because_its_forty_bits_can_be_guessed_offline() {
        const { assert!(crate::rules::limits::SECRET_TTL_MS <= 3_600_000) };
    }

    #[test]
    fn debug_hides_short_code_bytes() {
        let code = ShortCode::generate([0xaa, 0xbb, 0xcc, 0xdd, 0xee]);
        let debug = format!("{code:?}");
        assert!(!debug.contains(&code.format()), "{debug}");
    }
}
