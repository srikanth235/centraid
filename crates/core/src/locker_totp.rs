//! RFC 6238 one-time codes for Locker. A seed is opened only here, turned into the current
//! six-digit code, and dropped; no reveal path answers the seed itself.

const PERIOD_SECONDS: u64 = 30;
const DIGITS: u32 = 6;
const MIN_SEED_BYTES: usize = 8;
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Decode a base32 seed; whitespace, `=` padding and `-` grouping are ignored, case is folded.
#[must_use]
pub fn base32_decode(seed: &str) -> Option<Vec<u8>> {
    let mut bits = 0_u32;
    let mut value = 0_u32;
    let mut out = Vec::new();
    let mut seen = false;
    for character in seed.chars() {
        if character.is_whitespace() || character == '=' || character == '-' {
            continue;
        }
        let upper = character.to_ascii_uppercase();
        let index = ALPHABET.iter().position(|known| *known as char == upper)?;
        seen = true;
        value = (value << 5) | u32::try_from(index).ok()?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((value >> bits) & 0xff).ok()?);
        }
    }
    if !seen || out.is_empty() {
        return None;
    }
    Some(out)
}

fn step_at(epoch_ms: i64) -> u64 {
    let seconds = epoch_ms.div_euclid(1_000).max(0);
    u64::try_from(seconds).unwrap_or(0) / PERIOD_SECONDS
}

fn counter_bytes(step: u64) -> [u8; 8] {
    step.to_be_bytes()
}

fn truncate(digest: &[u8]) -> Option<String> {
    let last = *digest.last()?;
    let offset = usize::from(last & 0x0f);
    let window = digest.get(offset..offset + 4)?;
    let binary = (u32::from(window[0] & 0x7f) << 24)
        | (u32::from(window[1]) << 16)
        | (u32::from(window[2]) << 8)
        | u32::from(window[3]);
    let modulus = 10_u32.pow(DIGITS);
    Some(format!(
        "{:0width$}",
        binary % modulus,
        width = DIGITS as usize
    ))
}

fn remaining_seconds(epoch_ms: i64) -> u64 {
    let seconds = u64::try_from(epoch_ms.div_euclid(1_000).max(0)).unwrap_or(0);
    PERIOD_SECONDS - (seconds % PERIOD_SECONDS)
}

/// One code, and how many seconds it has left.
#[derive(Clone, PartialEq, Eq)]
pub struct Code {
    pub code: String,
    pub period: u64,
    pub remaining: u64,
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Code")
            .field("period", &self.period)
            .field("remaining", &self.remaining)
            .finish_non_exhaustive()
    }
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> Vec<u8> {
    use hmac::{Hmac, KeyInit as _, Mac as _};
    let Ok(mut mac) = Hmac::<sha1::Sha1>::new_from_slice(key) else {
        return Vec::new();
    };
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

/// The code `seed` makes at `epoch_ms`. `None` when the seed is not base32.
#[must_use]
pub fn code_at(seed: &str, epoch_ms: i64) -> Option<Code> {
    code_with(seed, epoch_ms, hmac_sha1)
}

fn code_with(
    seed: &str,
    epoch_ms: i64,
    hmac: impl FnOnce(&[u8], &[u8]) -> Vec<u8>,
) -> Option<Code> {
    let key = zeroize::Zeroizing::new(base32_decode(seed)?);
    let digest = hmac(&key, &counter_bytes(step_at(epoch_ms)));
    Some(Code {
        code: truncate(&digest)?,
        period: PERIOD_SECONDS,
        remaining: remaining_seconds(epoch_ms),
    })
}

/// Why what a member typed is not a one-time-code seed. None carries the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedRefusal {
    NotASeed,
    TooShort,
    CounterBased,
    Unsupported,
}

impl SeedRefusal {
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::NotASeed => {
                "That isn’t a one-time-code setup key. Paste the key or the otpauth:// link the site showed."
            }
            Self::TooShort => "That key is too short.",
            Self::CounterBased => {
                "Locker can’t make counter-based codes. Ask the site for a time-based code."
            }
            Self::Unsupported => {
                "Locker can’t make that kind of code. Ask the site for six digits every thirty seconds, with SHA-1."
            }
        }
    }
}

/// The seed a member entered, as a bare base32 key or an `otpauth://totp/` link, in the one
/// spelling that is sealed: upper-case base32 with no separators.
///
/// # Errors
/// A [`SeedRefusal`] saying why; never the value.
pub fn seed_of(entry: &str) -> Result<String, SeedRefusal> {
    let entry = entry.trim();
    let secret = if entry.len() >= 10
        && entry.is_char_boundary(10)
        && entry[..10].eq_ignore_ascii_case("otpauth://")
    {
        secret_of_uri(&entry[10..])?
    } else {
        entry.to_owned()
    };
    if base32_decode(&secret).ok_or(SeedRefusal::NotASeed)?.len() < MIN_SEED_BYTES {
        return Err(SeedRefusal::TooShort);
    }
    Ok(secret
        .chars()
        .filter(|character| !(character.is_whitespace() || *character == '=' || *character == '-'))
        .map(|character| character.to_ascii_uppercase())
        .collect())
}

/// Why the text of a QR code is not a one-time-code seed. None carries the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanRefusal {
    /// The picture holds no code, or an empty one.
    Nothing,
    Website,
    Wifi,
    /// A passkey sign-in from another screen.
    Passkey,
    /// One app moving many keys at once.
    Several,
    /// Text of another kind.
    Other,
    Seed(SeedRefusal),
}

/// The seed in the text of a scanned QR code. Only an `otpauth://` link is one: loose text that happens
/// to be base32 may be anything, and a member who means it types it.
///
/// # Errors
/// A [`ScanRefusal`] saying what the code is instead; never its text.
pub fn seed_in_code(text: &str) -> Result<String, ScanRefusal> {
    let text = text.trim();
    let starts = |scheme: &str| {
        text.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    if text.is_empty() {
        Err(ScanRefusal::Nothing)
    } else if starts("otpauth://") {
        seed_of(text).map_err(ScanRefusal::Seed)
    } else if starts("otpauth-migration:") {
        Err(ScanRefusal::Several)
    } else if starts("http://") || starts("https://") {
        Err(ScanRefusal::Website)
    } else if starts("wifi:") {
        Err(ScanRefusal::Wifi)
    } else if starts("fido:/") {
        Err(ScanRefusal::Passkey)
    } else {
        Err(ScanRefusal::Other)
    }
}

fn secret_of_uri(rest: &str) -> Result<String, SeedRefusal> {
    let (kind, after) = rest.split_once('/').ok_or(SeedRefusal::NotASeed)?;
    if kind.eq_ignore_ascii_case("hotp") {
        return Err(SeedRefusal::CounterBased);
    }
    if !kind.eq_ignore_ascii_case("totp") {
        return Err(SeedRefusal::NotASeed);
    }
    let query = after.split_once('?').map_or("", |(_, query)| query);
    let mut secret = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decoded(value).ok_or(SeedRefusal::NotASeed)?;
        match key.to_ascii_lowercase().as_str() {
            "secret" => secret = Some(value),
            "algorithm" if !value.eq_ignore_ascii_case("SHA1") => {
                return Err(SeedRefusal::Unsupported);
            }
            "digits" if value != DIGITS.to_string() => return Err(SeedRefusal::Unsupported),
            "period" if value != PERIOD_SECONDS.to_string() => {
                return Err(SeedRefusal::Unsupported);
            }
            _ => {}
        }
    }
    secret
        .filter(|secret| !secret.is_empty())
        .ok_or(SeedRefusal::NotASeed)
}

fn percent_decoded(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = value.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_appendix_b_sha1_vectors() {
        let seed = seed_of("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").expect("the RFC's seed");
        assert_eq!(
            base32_decode(&seed).as_deref(),
            Some(&b"12345678901234567890"[..])
        );
        for (seconds, eight_digits) in [
            (59_i64, "94287082"),
            (1_111_111_109, "07081804"),
            (1_111_111_111, "14050471"),
            (1_234_567_890, "89005924"),
            (2_000_000_000, "69279037"),
            (20_000_000_000, "65353130"),
        ] {
            let code = code_at(&seed, seconds * 1_000).expect("a code");
            assert_eq!(code.code, eight_digits[2..], "T = {seconds}");
            assert_eq!(code.period, 30);
            assert!(!format!("{code:?}").contains(&code.code));
            let shown = crate::rooms::LockerCode {
                code: code.code,
                remaining_seconds: code.remaining.try_into().expect("at most one period"),
            };
            assert!(!format!("{shown:?}").contains(&shown.code));
        }
    }

    #[test]
    fn rfc_2202_hmac_sha1_case_one() {
        let digest = hmac_sha1(&[0x0b; 20], b"Hi There");
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, "b617318655057264e28bc0b6fb378c8ef146be00");
    }

    #[test]
    fn base32_accepts_both_v0_spellings_and_refuses_a_non_seed() {
        // `JBSWY3DPEHPK3PXP` is the canonical `Hello!\xDE\xAD\xBE\xEF`.
        assert_eq!(
            base32_decode("JBSWY3DPEHPK3PXP"),
            Some(vec![
                0x48, 0x65, 0x6c, 0x6c, 0x6f, 0x21, 0xde, 0xad, 0xbe, 0xef
            ])
        );
        // Whitespace, padding and hyphen grouping are all ignored, and the
        // three spellings decode to the same bytes.
        let plain = base32_decode("JBSWY3DPEHPK3PXP").expect("decodes");
        assert_eq!(base32_decode("jbswy3dp ehpk3pxp").as_ref(), Some(&plain));
        assert_eq!(base32_decode("JBSW-Y3DP-EHPK-3PXP").as_ref(), Some(&plain));
        assert_eq!(base32_decode("JBSWY3DPEHPK3PXP====").as_ref(), Some(&plain));
        // Not base32: `1`, `8`, `9` and `0` are not in the alphabet.
        assert_eq!(base32_decode("JBSWY3DP1"), None);
        assert_eq!(base32_decode(""), None);
        assert_eq!(base32_decode("   "), None);
        assert_eq!(base32_decode("===="), None);
    }

    /// THE DYNAMIC TRUNCATION, against RFC 4226's own worked example
    /// (appendix D): the HMAC-SHA-1 digest for counter 0 with the RFC's key
    /// truncates to `755224`.
    #[test]
    fn truncation_matches_rfc_4226s_worked_example() {
        let digest = [
            0xcc_u8, 0x93, 0xcf, 0x18, 0x50, 0x8d, 0x94, 0x93, 0x4c, 0x64, 0xb6, 0x5d, 0x8b, 0xa7,
            0x66, 0x7f, 0xb7, 0xcd, 0xe4, 0xb0,
        ];
        assert_eq!(truncate(&digest).as_deref(), Some("755224"));
        // Counter 1's digest from the same appendix → `287082`.
        let digest = [
            0x75_u8, 0xa4, 0x8a, 0x19, 0xd4, 0xcb, 0xe1, 0x00, 0x64, 0x4e, 0x8a, 0xc1, 0x39, 0x7e,
            0xea, 0x74, 0x7a, 0x2d, 0x33, 0xab,
        ];
        assert_eq!(truncate(&digest).as_deref(), Some("287082"));
        // Counter 2's digest from the same appendix → `359152`.
        let digest = [
            0x0b_u8, 0xac, 0xb7, 0xfa, 0x08, 0x2f, 0xef, 0x30, 0x78, 0x22, 0x11, 0x93, 0x8b, 0xc1,
            0xc5, 0xe7, 0x04, 0x16, 0xff, 0x44,
        ];
        assert_eq!(truncate(&digest).as_deref(), Some("359152"));
    }

    #[test]
    fn a_truncated_digest_is_refused_rather_than_panicking() {
        assert_eq!(truncate(&[]), None);
        // The offset nibble points past the end.
        assert_eq!(truncate(&[0x0f, 0x00, 0x0f]), None);
    }

    /// The step and the countdown, over the boundary where both change.
    #[test]
    fn the_step_and_the_countdown_agree_at_the_boundary() {
        assert_eq!(step_at(0), 0);
        assert_eq!(remaining_seconds(0), 30);
        assert_eq!(step_at(29_999), 0);
        assert_eq!(remaining_seconds(29_000), 1);
        assert_eq!(step_at(30_000), 1);
        assert_eq!(remaining_seconds(30_000), 30);
        // RFC 6238's own test time.
        assert_eq!(step_at(59_000), 1);
        // RFC 6238's own first test time, 1970-01-01T00:00:59Z, is step 1;
        // its second, 2005-03-18T01:58:29Z, is step 37,037,036.
        assert_eq!(step_at(1_111_111_109_000), 37_037_036);
    }

    #[test]
    fn the_counter_is_eight_bytes_big_endian() {
        assert_eq!(counter_bytes(1), [0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(
            counter_bytes(0x0102_0304_0506_0708),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    /// WHAT A MEMBER PASTES: a bare key in any of its spellings, or the
    /// `otpauth://` link a QR code carries — one stored spelling either way.
    #[test]
    fn a_seed_is_read_from_a_key_or_an_otpauth_link() {
        let canonical = Ok("JBSWY3DPEHPK3PXP".to_owned());
        assert_eq!(seed_of("JBSWY3DPEHPK3PXP"), canonical);
        assert_eq!(seed_of("  jbsw y3dp ehpk 3pxp  "), canonical);
        assert_eq!(seed_of("JBSW-Y3DP-EHPK-3PXP===="), canonical);
        assert_eq!(
            seed_of("otpauth://totp/Bank:ada%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=Bank"),
            canonical
        );
        assert_eq!(
            seed_of(
                "OTPAUTH://TOTP/Bank?issuer=Bank&secret=jbswy3dpehpk3pxp&algorithm=SHA1&digits=6&period=30"
            ),
            canonical
        );
        // Percent-encoded padding is still padding.
        assert_eq!(
            seed_of("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP%3D%3D"),
            canonical
        );
    }

    /// A link that asks for a different code is refused rather than
    /// mis-read, and a counter-based link says so.
    #[test]
    fn a_seed_that_would_make_wrong_codes_is_refused_with_its_reason() {
        assert_eq!(seed_of("not a seed!"), Err(SeedRefusal::NotASeed));
        assert_eq!(seed_of(""), Err(SeedRefusal::NotASeed));
        assert_eq!(seed_of("ABCD EFGH"), Err(SeedRefusal::TooShort));
        assert_eq!(
            seed_of("otpauth://totp/Bank?secret=JBSWY3DP"),
            Err(SeedRefusal::TooShort)
        );
        assert_eq!(
            seed_of("otpauth://totp/Bank?issuer=Bank"),
            Err(SeedRefusal::NotASeed)
        );
        assert_eq!(
            seed_of("otpauth://totp/Bank?secret=%ZZ"),
            Err(SeedRefusal::NotASeed)
        );
        assert_eq!(
            seed_of("otpauth://hotp/Bank?secret=JBSWY3DPEHPK3PXP&counter=1"),
            Err(SeedRefusal::CounterBased)
        );
        for asks in ["algorithm=SHA512", "digits=8", "period=60"] {
            assert_eq!(
                seed_of(&format!(
                    "otpauth://totp/Bank?secret=JBSWY3DPEHPK3PXP&{asks}"
                )),
                Err(SeedRefusal::Unsupported),
                "{asks}"
            );
        }
        // No sentence carries the value it refused.
        for refusal in [
            SeedRefusal::NotASeed,
            SeedRefusal::CounterBased,
            SeedRefusal::Unsupported,
        ] {
            assert!(!refusal.sentence().contains("JBSW"));
        }
    }

    #[test]
    fn a_scanned_code_is_taken_only_when_it_is_for_one_time_codes() {
        for link in [
            "otpauth://totp/Harbour%20Rail:alex?secret=JBSWY3DPEHPK3PXP",
            " OTPAUTH://totp/x?secret=jbsw-y3dp-ehpk-3pxp&digits=6\n",
        ] {
            assert_eq!(seed_in_code(link), Ok("JBSWY3DPEHPK3PXP".to_owned()));
        }
        for (text, why) in [
            ("", ScanRefusal::Nothing),
            (" \n", ScanRefusal::Nothing),
            (
                "https://harbour-rail.example/otpauth://totp/x?secret=JBSWY3DPEHPK3PXP",
                ScanRefusal::Website,
            ),
            ("HTTP://harbour-rail.example", ScanRefusal::Website),
            ("WIFI:T:WPA;S:Cabin;P:not-a-real-one;;", ScanRefusal::Wifi),
            ("FIDO:/0123456789", ScanRefusal::Passkey),
            (
                "otpauth-migration://offline?data=CgA%3D",
                ScanRefusal::Several,
            ),
            ("JBSWY3DPEHPK3PXP", ScanRefusal::Other),
            ("otpauth", ScanRefusal::Other),
            ("BEGIN:VCARD", ScanRefusal::Other),
            ("ключ", ScanRefusal::Other),
            (
                "otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP&counter=1",
                ScanRefusal::Seed(SeedRefusal::CounterBased),
            ),
            (
                "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=8",
                ScanRefusal::Seed(SeedRefusal::Unsupported),
            ),
            (
                "otpauth://totp/x?secret=JBSWY3DP",
                ScanRefusal::Seed(SeedRefusal::TooShort),
            ),
            (
                "otpauth://totp/x?secret=not!base32",
                ScanRefusal::Seed(SeedRefusal::NotASeed),
            ),
            (
                "otpauth://steam/x?secret=JBSWY3DPEHPK3PXP",
                ScanRefusal::Seed(SeedRefusal::NotASeed),
            ),
        ] {
            assert_eq!(seed_in_code(text), Err(why), "{text}");
        }
    }

    #[test]
    fn code_at_refuses_a_seed_that_is_not_base32() {
        assert_eq!(code_with("not a seed!", 0, |_, _| vec![0; 20]), None);
    }

    #[test]
    fn code_at_threads_the_counter_through_the_injected_hmac() {
        let code = code_with("JBSWY3DPEHPK3PXP", 59_000, |key, message| {
            assert_eq!(key.len(), 10);
            assert_eq!(message, [0, 0, 0, 0, 0, 0, 0, 1]);
            vec![
                0x75, 0xa4, 0x8a, 0x19, 0xd4, 0xcb, 0xe1, 0x00, 0x64, 0x4e, 0x8a, 0xc1, 0x39, 0x7e,
                0xea, 0x74, 0x7a, 0x2d, 0x33, 0xab,
            ]
        })
        .expect("a code");
        assert_eq!(code.code, "287082");
        assert_eq!(code.period, 30);
        assert_eq!(code.remaining, 1);
    }
}
