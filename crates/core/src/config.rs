//! What a core is opened as.
//!
//! ## THERE IS ONE KIND OF CORE (#1029 §1)
//!
//! `Role` is gone, and with it `SeatKind` and `PairingRecord`. The phone is the
//! vault: it is the only host that opens one, so a core over a file was the
//! authority in every branch that survived and a one-variant enum is dead
//! weight. What went with it is everything that only made sense on the other
//! side of a pairing — `Role::Seat{Replicated,Thin}`, the enrolment record the
//! shell kept, the relay decision read off it, and the `is_gateway` branches
//! that asked which of the three this core was.
//!
//! A shell now opens every vault the same way, and [`CoreConfig::create`] is
//! the only thing that differs between founding one and opening one that is
//! already there.

use std::path::PathBuf;

/// How to open a core.
pub struct CoreConfig {
    /// The vault file. The phone's authority, and the only copy.
    pub path: PathBuf,
    /// The name the shell gave its UI thread, when it named one.
    ///
    /// A debug assertion in [`crate::Handle::call`] fires when the calling
    /// thread is this one. `None` means the shell did not say, and then no
    /// assertion is possible — which is honest, and better than asserting
    /// against a guess like "the main thread", since a command-line caller's
    /// main thread is exactly where `call` belongs.
    pub ui_thread_name: Option<String>,
    /// Create the file when it is not there.
    ///
    /// The shell can **create** a vault on the phone (#1029 §1), so this is a
    /// true choice and not a property of a role: founding a new vault sets it,
    /// and opening one a restore just wrote does not, because a fresh empty
    /// file where the restored one should be is a silently empty product.
    pub create: bool,
    /// The clock this core's writes are stamped with. `None` is the system
    /// clock.
    ///
    /// Injectable because **a core on the real wall clock is not
    /// reproducible**, and a test that compares two runs of one seed needs it
    /// to be: identical rows with different timestamps hash differently, and a
    /// run that cannot be replayed byte for byte cannot be recorded (#1020).
    pub clock: Option<std::sync::Arc<dyn centraid_vault::Clock>>,
    /// The id source. `None` is the build's default.
    pub ids: Option<std::sync::Arc<dyn centraid_vault::Ids>>,
    /// THE DIGEST THE SHELL WAS BUILT AGAINST (#1020 Artifacts, D-1020-G2).
    ///
    /// A shell that links a prebuilt core cannot tell by construction that the
    /// core it loaded is the one its own build expects, and a stale core is the
    /// worst failure shape in the design: it starts, it answers, and it answers
    /// from a schema the shell stopped speaking. So a shell passes the digest
    /// ITS build recorded and [`crate::Core::open`] refuses a mismatch with
    /// [`crate::CoreError::StaleCore`] — before the handle exists.
    ///
    /// `None` means the caller claimed no expectation, which is a developer
    /// running the binary by hand. **It is not treated as a match**: it is
    /// treated as "not checked", and `crate::identity::require_digest` is what
    /// says so out loud when a `dev` build is on either side.
    pub expected_digest: Option<String>,
    /// THE VAULT'S OWN SEED, AND THE INDEX IT WAS MINTED AT (#1029 W15,
    /// `CONTRACT.md` §4b).
    ///
    /// Sealing, naming and claiming need this vault's keys, which are derived
    /// from the 24 words at this vault's index. **This library writes no key
    /// down**, so the secret arrives the way `CONTRACT.md` §4a already says a
    /// secret arrives: out of the platform's secure store, for the length of
    /// the call that opens the core.
    ///
    /// `None` is a core that reads and writes its vault perfectly well and
    /// cannot back up. That is an honest state a shell draws ("unlock to back
    /// up"), not a failure: the alternative is a core that invents a key file
    /// beside the vault it protects, in a place no shell asked for and no
    /// backup excludes.
    pub seed: Option<(centraid_identity::Seed, u32)>,
    /// Temporary exports use at most this many bytes and one tenth of free disk space.
    pub export_ceiling: Option<u64>,
    /// THIS CORE IS THE DOOR TO A DIRECTORY OF VAULTS, not to one (#1135, lane
    /// H2). The core opened here holds no vault; the shelf the screen runtime
    /// builds opens every vault under [`ShelfConfig::dir`] and the shell's calls
    /// reach whichever is in front. `None` is an ordinary single-vault core.
    pub shelf: Option<ShelfConfig>,
    /// Open NO vault at `path`, whether or not a file is there, and never read it (decision 35):
    /// the handle a shell asks for after `centraid_open` answered `VAULT_DAMAGED`, so a restore
    /// can run over the damaged file without touching it. The core holds no vault; the restore
    /// door replaces only that vault, by an atomic rename, after its snapshot checked.
    pub without_vault: bool,
    /// Optional Pkarr relay URLs for short-code pairing and 24-words-only
    /// discovery. `None` uses the default Pkarr client (Mainline DHT + public
    /// relays); `Some(vec![])` disables Pkarr network access; `Some(relays)`
    /// targets only those relay URLs (used for deterministic offline tests).
    pub pkarr_relays: Option<Vec<String>>,
    /// Test-only fast path: clone a cached schema image with `synchronous = OFF` instead of
    /// executing baseline DDL and `fsync` on every scratch vault.
    pub fast_test: bool,
    /// THIS PROCESS ONLY FILLS IN OTHER APPS (#1301): the iPhone's fill extension. The core opens no
    /// writer and changes no file of the vault's, answers only the fill desk and its rooms, and
    /// leaves what the member keeps for the app to write.
    pub fill_only: Option<StorageKey>,
}

/// The secret the phone keeps its storage under, or `None` where the storage is not sealed (a sample
/// vault). Wiped when dropped.
#[derive(Default)]
pub struct StorageKey(pub Option<zeroize::Zeroizing<[u8; 32]>>);

impl StorageKey {
    /// The secret written as 64 hex characters, or `None` for anything else.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let mut key = zeroize::Zeroizing::new([0; 32]);
        hex::decode_to_slice(text, key.as_mut_slice()).ok()?;
        Some(Self(Some(key)))
    }
}

/// The directory a shelf holds its vaults in, and the one debug hook it takes.
pub struct ShelfConfig {
    pub restoring: bool,
    /// Where every vault this phone holds lives: one directory per vault.
    pub dir: PathBuf,
    /// A debug build's demo seed (128 lowercase hex characters), stored where a
    /// real seed lives so the demo vault opens keyed through the ordinary path.
    /// Never `Debug`-printed: it is a key.
    pub dev_seed: Option<String>,
    /// [`CoreConfig::pkarr_relays`] of the door and of every vault it opens.
    pub pkarr_relays: Option<Vec<String>>,
}

impl ShelfConfig {
    /// A shelf over `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            restoring: false,
            dev_seed: None,
            pkarr_relays: None,
        }
    }

    /// The path of the core that holds no vault: the words and a restore are
    /// asked through it, and its directory is where a restore lays each vault
    /// down. The file is never made (`create` is false).
    #[must_use]
    pub fn front_path(&self) -> PathBuf {
        self.dir.join(FRONT_FILE)
    }
}

/// The name of the file the vault-less front core is opened at.
pub const FRONT_FILE: &str = "custody-probe.sqlite3";

impl CoreConfig {
    /// A core over `path`, creating the file when it is not there.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            ui_thread_name: None,
            create: true,
            clock: None,
            ids: None,
            expected_digest: None,
            seed: None,
            export_ceiling: None,
            shelf: None,
            without_vault: false,
            pkarr_relays: None,
            fast_test: false,
            fill_only: None,
        }
    }

    /// Use a cached template schema image with `synchronous = OFF` for fast isolated tests.
    #[must_use]
    pub fn for_fast_test(mut self) -> Self {
        self.fast_test = true;
        self
    }

    /// Override the Pkarr relay URLs used for short-code pairing and encrypted
    /// discovery.
    #[must_use]
    pub fn with_pkarr_relays(mut self, relays: Vec<String>) -> Self {
        self.pkarr_relays = Some(relays);
        self
    }

    /// A core that opens no vault at its path and never reads the file there (decision 35).
    #[must_use]
    pub fn without_vault(mut self) -> Self {
        self.without_vault = true;
        self
    }

    /// A core that is the door to the directory of vaults `shelf` names: it
    /// holds no vault of its own and is never created.
    #[must_use]
    pub fn fronting(shelf: ShelfConfig) -> Self {
        let mut config = Self::new(shelf.front_path()).opening_existing();
        config.pkarr_relays.clone_from(&shelf.pkarr_relays);
        config.shelf = Some(shelf);
        config
    }

    /// Open `path` only if it is already there.
    #[must_use]
    pub fn opening_existing(mut self) -> Self {
        self.create = false;
        self
    }

    /// Refuse to open unless this core's digest is `digest`.
    /// Derive this vault's object keys from `seed` at `index`.
    ///
    /// The index is the vault's own derivation index and is **never chosen by
    /// this library** (F2): it is what a found or a restore recorded.
    #[must_use]
    pub fn with_seed(mut self, seed: centraid_identity::Seed, index: u32) -> Self {
        self.seed = Some((seed, index));
        self
    }

    #[must_use]
    pub fn expecting_digest(mut self, digest: impl Into<String>) -> Self {
        self.expected_digest = Some(digest.into());
        self
    }

    /// Stamp this core's writes with a given clock and id source.
    ///
    /// What makes a run reproducible. A test and a fixture freezer both want
    /// it; a shipped build wants the system clock and passes neither.
    ///
    /// `Arc` rather than `Box` since #1025 S2: the core keeps this stamp and
    /// hands it to the file that replaces the vault after a restore, so a
    /// `FixedClock` a test advances is still the same object on the other side
    /// of the swap. A `Box` could only be given away once, and the second open
    /// silently took the build's default.
    #[must_use]
    pub fn with_clock(
        mut self,
        clock: std::sync::Arc<dyn centraid_vault::Clock>,
        ids: std::sync::Arc<dyn centraid_vault::Ids>,
    ) -> Self {
        self.clock = Some(clock);
        self.ids = Some(ids);
        self
    }

    /// Limit temporary exports for a test;
    /// see [`CoreConfig::export_ceiling`].
    #[must_use]
    pub fn with_export_ceiling(mut self, bytes: u64) -> Self {
        self.export_ceiling = Some(bytes);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_core_creates_its_file_unless_the_caller_says_otherwise() {
        assert!(CoreConfig::new("/tmp/v.db").create);
        assert!(!CoreConfig::new("/tmp/v.db").opening_existing().create);
    }
}
