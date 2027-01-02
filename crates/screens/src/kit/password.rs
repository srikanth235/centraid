//! WHAT LOCKER MAKES (its editor): a random password of a chosen length, with or without symbols, a few
//! words, or a PIN, drawn on the phone from the operating system's seeded CSPRNG. No strength is computed
//! or said anywhere: what is made is random, and that is all this claims.

use std::sync::LazyLock;

use rand::{CryptoRng, Rng};
use zeroize::Zeroizing;

/// The lengths the editor offers.
pub const LENGTHS: [u32; 5] = [12, 16, 20, 24, 32];

/// The length the editor starts on.
pub const DEFAULT_LENGTH: u32 = 20;

/// How many words, and how many digits, may be asked for.
pub const WORDS: std::ops::RangeInclusive<u32> = 3..=7;
pub const DEFAULT_WORDS: u32 = 4;
pub const PIN: std::ops::RangeInclusive<u32> = 4..=12;
pub const DEFAULT_PIN: u32 = 6;

/// What may stand between two words.
pub const BETWEEN: [char; 5] = ['-', ' ', '.', ',', '_'];

const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &[u8] = b"23456789";
const SYMBOLS: &[u8] = b"!@#$%^&*-_=+?";

/// Its source and licence are in `words/README.md`.
static ENGLISH: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("words/english.txt").lines().collect());

/// One of `n` with no bias: a draw past the last whole multiple of `n` is thrown away.
fn below<R: Rng + ?Sized>(rng: &mut R, n: usize) -> usize {
    let n = n as u64;
    let spare = (u64::MAX % n + 1) % n;
    loop {
        let drawn = rng.next_u64();
        if drawn <= u64::MAX - spare {
            return (drawn % n) as usize;
        }
    }
}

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
    let mut made = Zeroizing::new(Vec::with_capacity(length));
    made.extend(classes.iter().map(|class| class[below(rng, class.len())]));
    while made.len() < length {
        made.push(all[below(rng, all.len())]);
    }
    for at in (1..made.len()).rev() {
        let other = below(rng, at + 1);
        made.swap(at, other);
    }
    Zeroizing::new(made.iter().copied().map(char::from).collect())
}

/// How a few words are put together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words {
    pub count: u32,
    pub between: char,
    pub capitals: bool,
    pub number: bool,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            count: DEFAULT_WORDS,
            between: BETWEEN[0],
            capitals: false,
            number: true,
        }
    }
}

/// Words drawn uniformly from the list, each apart from the others, with one digit after them when asked.
pub fn words<R: Rng + ?Sized>(rng: &mut R, how: Words) -> Zeroizing<String> {
    let count = how.count.clamp(*WORDS.start(), *WORDS.end()) as usize;
    let longest = ENGLISH.iter().map(|word| word.len()).max().unwrap_or(0);
    let mut made = Zeroizing::new(String::with_capacity((longest + 1) * count + 1));
    for at in 0..count {
        if at > 0 {
            made.push(how.between);
        }
        let word = ENGLISH[below(rng, ENGLISH.len())];
        let (first, rest) = word.split_at(1);
        if how.capitals {
            made.push_str(&first.to_ascii_uppercase());
        } else {
            made.push_str(first);
        }
        made.push_str(rest);
    }
    if how.number {
        made.push(how.between);
        made.push(char::from(b'0' + below(rng, 10) as u8));
    }
    made
}

/// A PIN of `length` digits, drawn uniformly from those that are neither a run, up or down and past the
/// 9 or the 0, nor one digit repeated.
pub fn pin<R: Rng + ?Sized>(rng: &mut R, length: u32) -> Zeroizing<String> {
    let length = length.clamp(*PIN.start(), *PIN.end()) as usize;
    let mut digits = Zeroizing::new(vec![0_u8; length]);
    loop {
        for digit in digits.iter_mut() {
            *digit = below(rng, 10) as u8;
        }
        if !is_plain(&digits) {
            return Zeroizing::new(
                digits
                    .iter()
                    .map(|digit| char::from(b'0' + digit))
                    .collect(),
            );
        }
    }
}

/// The same step, of none or of one either way, from each digit to the next.
fn is_plain(digits: &[u8]) -> bool {
    [0, 1, 9].into_iter().any(|step| {
        digits
            .windows(2)
            .all(|pair| (pair[0] + step) % 10 == pair[1])
    })
}

/// The thread's CSPRNG, which is seeded from the operating system.
fn secure() -> impl CryptoRng {
    rand::rng()
}

/// [`generate`] on the phone's own randomness.
#[must_use]
pub fn generate_secure(length: u32, symbols: bool) -> Zeroizing<String> {
    generate(&mut secure(), length as usize, symbols)
}

/// [`words`] on the phone's own randomness.
#[must_use]
pub fn words_secure(how: Words) -> Zeroizing<String> {
    words(&mut secure(), how)
}

/// [`pin`] on the phone's own randomness.
#[must_use]
pub fn pin_secure(length: u32) -> Zeroizing<String> {
    pin(&mut secure(), length)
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

    /// How far counts of equally likely outcomes are from even: about one for each outcome when they are.
    fn chi_squared(counts: &[u32]) -> f64 {
        let total: u32 = counts.iter().sum();
        let even = f64::from(total) / counts.len() as f64;
        counts
            .iter()
            .map(|count| (f64::from(*count) - even).powi(2) / even)
            .sum()
    }

    fn is_even(counts: &[u32]) -> bool {
        let free = (counts.len() - 1) as f64;
        (chi_squared(counts) - free).abs() < 5.0 * (2.0 * free).sqrt()
    }

    #[test]
    fn a_draw_favours_nothing_and_throws_the_uneven_end_away() {
        let mut rng = StdRng::seed_from_u64(11);
        for n in [3_usize, 10, 8_144] {
            let mut counts = vec![0_u32; n];
            for _ in 0..n * 100 {
                counts[below(&mut rng, n)] += 1;
            }
            assert!(is_even(&counts), "{n}: {}", chi_squared(&counts));
        }
        assert!(!is_even(&[1_200, 1_000, 1_000]));

        struct Fixed(Vec<u64>);
        impl rand::RngCore for Fixed {
            fn next_u32(&mut self) -> u32 {
                unreachable!("draws are whole")
            }
            fn next_u64(&mut self) -> u64 {
                self.0.remove(0)
            }
            fn fill_bytes(&mut self, _: &mut [u8]) {
                unreachable!("draws are whole")
            }
        }
        let mut rng = Fixed(vec![u64::MAX, u64::MAX - 5, u64::MAX - 6]);
        assert_eq!(below(&mut rng, 10), 9);
        assert!(rng.0.is_empty(), "2^64 is 6 past a multiple of ten");
        let mut rng = Fixed(vec![u64::MAX]);
        assert_eq!(below(&mut rng, 8), 7);
    }

    #[test]
    fn the_word_list_is_long_plain_and_without_what_was_taken_out() {
        assert!(ENGLISH.len() >= 7_776, "{} words", ENGLISH.len());
        assert!(ENGLISH.is_sorted_by(|one, next| one < next));
        for word in ENGLISH.iter() {
            assert!((3..=10).contains(&word.len()), "{word}");
            assert!(word.bytes().all(|byte| byte.is_ascii_lowercase()), "{word}");
        }
        for gone in [
            "badass", "douche", "enslave", "eskimo", "fascism", "gonad", "imbecile", "morphine",
            "rectal", "skinhead", "twerp", "walmart",
        ] {
            assert!(ENGLISH.binary_search(&gone).is_err(), "{gone}");
        }
    }

    #[test]
    fn words_come_evenly_and_as_asked() {
        let mut rng = StdRng::seed_from_u64(23);
        let mut counts = vec![0_u32; ENGLISH.len()];
        let mut numbers = [0_u32; 10];
        for _ in 0..200_000 {
            let made = words(&mut rng, Words::default());
            let mut parts: Vec<&str> = made.split('-').collect();
            let number = parts.pop().expect("a number");
            assert_eq!((parts.len(), number.len()), (4, 1));
            numbers[number.parse::<usize>().expect("a digit")] += 1;
            for word in parts {
                counts[ENGLISH.binary_search(&word).expect("a listed word")] += 1;
            }
        }
        assert!(is_even(&counts), "{}", chi_squared(&counts));
        assert!(is_even(&numbers), "{}", chi_squared(&numbers));

        for count in WORDS {
            for between in BETWEEN {
                let made = words(
                    &mut rng,
                    Words {
                        count,
                        between,
                        capitals: true,
                        number: false,
                    },
                );
                let parts: Vec<&str> = made.split(between).collect();
                assert_eq!(parts.len(), count as usize);
                assert!(parts.iter().all(|word| {
                    word.starts_with(|first: char| first.is_ascii_uppercase())
                        && ENGLISH
                            .binary_search(&word.to_ascii_lowercase().as_str())
                            .is_ok()
                }));
            }
        }
    }

    #[test]
    fn a_pin_is_even_and_never_a_run_or_one_digit() {
        for plain in [
            "1234",
            "7890",
            "8901",
            "4321",
            "2109",
            "0000",
            "777777",
            "123456789012",
        ] {
            let digits: Vec<u8> = plain.bytes().map(|byte| byte - b'0').collect();
            assert!(is_plain(&digits), "{plain}");
        }
        for good in ["1235", "0010", "2468", "480271", "1212"] {
            let digits: Vec<u8> = good.bytes().map(|byte| byte - b'0').collect();
            assert!(!is_plain(&digits), "{good}");
        }
        let mut rng = StdRng::seed_from_u64(31);
        let mut counts = vec![0_u32; 10_000];
        for _ in 0..500_000 {
            counts[pin(&mut rng, 4).parse::<usize>().expect("digits")] += 1;
        }
        let plain: Vec<usize> = (0..10_000)
            .filter(|n| is_plain(&[n / 1_000, n / 100 % 10, n / 10 % 10, n % 10].map(|d| d as u8)))
            .collect();
        assert_eq!(plain.len(), 30);
        assert!(plain.iter().all(|n| counts[*n] == 0));
        let drawn: Vec<u32> = (0..10_000)
            .filter(|n| !plain.contains(n))
            .map(|n| counts[n])
            .collect();
        assert!(is_even(&drawn), "{}", chi_squared(&drawn));
        for length in PIN {
            assert_eq!(pin(&mut rng, length).len(), length as usize);
        }
        assert_eq!((pin(&mut rng, 1).len(), pin(&mut rng, 99).len()), (4, 12));
    }

    #[test]
    fn the_phones_own_randomness_repeats_nothing() {
        let draws = 2_000;
        let mut passwords = std::collections::BTreeSet::new();
        let mut phrases = std::collections::BTreeSet::new();
        let mut pins = std::collections::BTreeSet::new();
        for _ in 0..draws {
            passwords.insert(generate_secure(DEFAULT_LENGTH, true).to_string());
            phrases.insert(words_secure(Words::default()).to_string());
            pins.insert(pin_secure(12).to_string());
        }
        assert_eq!(passwords.len(), draws);
        assert_eq!(phrases.len(), draws);
        assert_eq!(pins.len(), draws);
    }
}
