//! WHETHER A PASSKEY MADE NOW WOULD OUTLIVE THIS PHONE (#1301), for the iPhone. iOS takes no passkey that
//! does not say it is backed up, so one is made there only while the vault's backup is on and working.
//!
//! The extension cannot ask the backup's record, and the app may stay closed for days, so the copy carries
//! the answer with the time it holds for. The rule is the Backup page's own, given as a [`Judge`].

use centraid_api_proto::core_v1 as wire;

/// Reads a backup's standing at a moment of this phone's clock.
pub type Judge = fn(&wire::BackupStatusResponse, i64) -> Backup;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Backup {
    /// No gateway is paired.
    #[default]
    Off,
    /// One is, and the backup needs the member.
    Stopped,
    /// It needs nobody between these two moments, unless something new is learned.
    Works { from_ms: i64, until_ms: i64 },
}

pub(super) const BYTES: usize = 17;
/// How much later a copy's end may be before it is worth writing the copy again.
const SOON_MS: i64 = 60 * 60 * 1000;

impl Backup {
    #[must_use]
    pub fn at(self, now_ms: i64) -> Self {
        match self {
            Self::Works { from_ms, until_ms } if !(from_ms..=until_ms).contains(&now_ms) => {
                Self::Stopped
            }
            standing => standing,
        }
    }

    #[must_use]
    pub const fn works(self) -> bool {
        matches!(self, Self::Works { .. })
    }

    /// Whether a copy that says this can stay when `now` is true.
    pub(super) fn serves_for(self, now: Self) -> bool {
        match (self, now) {
            (
                Self::Works { until_ms: said, .. },
                Self::Works {
                    until_ms: known, ..
                },
            ) => (said..said.saturating_add(SOON_MS)).contains(&known),
            _ => self == now,
        }
    }

    pub(super) fn bytes(self) -> [u8; BYTES] {
        let (kind, from_ms, until_ms) = match self {
            Self::Off => (0, 0, 0),
            Self::Stopped => (1, 0, 0),
            Self::Works { from_ms, until_ms } => (2, from_ms, until_ms),
        };
        let mut bytes = [0; BYTES];
        bytes[0] = kind;
        bytes[1..9].copy_from_slice(&from_ms.to_le_bytes());
        bytes[9..].copy_from_slice(&until_ms.to_le_bytes());
        bytes
    }

    pub(super) fn of(bytes: &[u8]) -> Self {
        let time = |at: std::ops::Range<usize>| {
            bytes
                .get(at)
                .and_then(|part| part.try_into().ok())
                .map(i64::from_le_bytes)
        };
        match (bytes.first(), time(1..9), time(9..BYTES)) {
            (Some(1), ..) => Self::Stopped,
            (Some(2), Some(from_ms), Some(until_ms)) => Self::Works { from_ms, until_ms },
            _ => Self::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKS: Backup = Backup::Works {
        from_ms: 100,
        until_ms: 200,
    };

    #[test]
    fn a_working_backup_is_believed_only_for_the_time_it_was_judged_for() {
        for (now_ms, works) in [(99, false), (100, true), (200, true), (201, false)] {
            assert_eq!(WORKS.at(now_ms).works(), works, "at {now_ms}");
        }
        assert_eq!(Backup::Off.at(150), Backup::Off);
        assert_eq!(Backup::Stopped.at(150), Backup::Stopped);
    }

    #[test]
    fn what_the_copy_says_reads_back_and_what_it_cannot_read_is_off() {
        for standing in [Backup::Off, Backup::Stopped, WORKS] {
            assert_eq!(Backup::of(&standing.bytes()), standing);
        }
        assert_eq!(Backup::of(&[]), Backup::Off);
        assert_eq!(Backup::of(&[2, 1]), Backup::Off);
        assert_eq!(Backup::of(&[9; BYTES]), Backup::Off);
    }

    #[test]
    fn a_copy_is_written_again_for_news_and_not_for_every_pass() {
        let later = |by: i64| Backup::Works {
            from_ms: 100,
            until_ms: 200 + by,
        };
        assert!(WORKS.serves_for(WORKS) && WORKS.serves_for(later(SOON_MS - 1)));
        assert!(!WORKS.serves_for(later(SOON_MS)) && !WORKS.serves_for(later(-1)));
        assert!(!WORKS.serves_for(Backup::Stopped) && !Backup::Off.serves_for(WORKS));
    }
}
