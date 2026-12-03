//! THE PASSWORD GENERATOR (Locker's editor): a random password of a chosen length, with or without
//! symbols, drawn from the operating system's seeded CSPRNG on the phone. No strength is computed or
//! said anywhere: a generated password is random, and that is all this claims.

use rand::Rng;
use zeroize::Zeroizing;

/// The lengths the editor offers.
pub const LENGTHS: [u32; 5] = [12, 16, 20, 24, 32];

/// The length the editor starts on.
pub const DEFAULT_LENGTH: u32 = 20;

const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &[u8] = b"23456789";
const SYMBOLS: &[u8] = b"!@#$%^&*-_=+?";

/// A password of `length` characters (at least four): one of each class in use, the rest drawn
/// uniformly from every class together, then shuffled so the guaranteed ones have no fixed place.
pub fn generate<R: Rng + ?Sized>(rng: &mut R, length: usize, symbols: bool) -> Zeroizing<String> {
    let mut classes: Vec<&[u8]> = vec![LOWER, UPPER, DIGITS];
    if symbols {
        classes.push(SYMBOLS);
    }
    let all: Vec<u8> = classes
        .iter()
        .flat_map(|class| class.iter().copied())
        .collect();
    let length = length.max(classes.len());
    let mut bytes: Vec<u8> = classes
        .iter()
        .map(|class| class[rng.random_range(0..class.len())])
        .collect();
    while bytes.len() < length {
        bytes.push(all[rng.random_range(0..all.len())]);
    }
    for at in (1..bytes.len()).rev() {
        bytes.swap(at, rng.random_range(0..=at));
    }
    Zeroizing::new(bytes.into_iter().map(char::from).collect())
}

/// [`generate`] on the thread's CSPRNG, which is seeded from the operating system.
#[must_use]
pub fn generate_secure(length: u32, symbols: bool) -> Zeroizing<String> {
    generate(&mut rand::rng(), length as usize, symbols)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn has(password: &str, class: &[u8]) -> bool {
        password.bytes().any(|byte| class.contains(&byte))
    }

    #[test]
    fn every_length_comes_out_exact_with_each_class_present() {
        let mut rng = StdRng::seed_from_u64(7);
        for length in LENGTHS {
            for symbols in [true, false] {
                for _ in 0..50 {
                    let password = generate(&mut rng, length as usize, symbols);
                    assert_eq!(password.len(), length as usize);
                    assert!(
                        has(&password, LOWER) && has(&password, UPPER) && has(&password, DIGITS)
                    );
                    assert_eq!(has(&password, SYMBOLS), symbols, "{password:?}");
                }
            }
        }
    }

    #[test]
    fn a_short_request_is_raised_to_one_of_each_class() {
        let mut rng = StdRng::seed_from_u64(1);
        assert_eq!(generate(&mut rng, 1, true).len(), 4);
        assert_eq!(generate(&mut rng, 1, false).len(), 3);
    }

    #[test]
    fn characters_are_spread_across_the_alphabet_and_positions() {
        let mut rng = StdRng::seed_from_u64(42);
        let mut counts = std::collections::BTreeMap::<u8, u32>::new();
        let mut first_is_lower = 0_u32;
        let runs = 4_000_u32;
        for _ in 0..runs {
            let password = generate(&mut rng, 20, true);
            first_is_lower += u32::from(LOWER.contains(&password.as_bytes()[0]));
            for byte in password.bytes() {
                *counts.entry(byte).or_default() += 1;
            }
        }
        let alphabet = LOWER.len() + UPPER.len() + DIGITS.len() + SYMBOLS.len();
        assert_eq!(counts.len(), alphabet, "every character appears");
        let mean = f64::from(runs) * 20.0 / alphabet as f64;
        for (byte, count) in &counts {
            let ratio = f64::from(*count) / mean;
            assert!(
                (0.7..1.3).contains(&ratio),
                "{} drawn {ratio:.2}x the mean",
                *byte as char
            );
        }
        let share = f64::from(first_is_lower) / f64::from(runs);
        assert!(
            (0.3..0.5).contains(&share),
            "the first character is not always the same class: {share}"
        );
    }
}
