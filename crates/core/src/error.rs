//! The core's typed refusals, and their wire codes.
//!
//! Every variant maps to exactly one [`ErrorCode`], because a shell branches on
//! the code and a code that could mean two things is a branch that guesses.
//! The mapping is a function rather than a `#[repr]` so a new variant has to
//! choose, and so the choice is visible in one place.

use centraid_api_proto::core_v1::ErrorCode;

/// What the core refuses.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// The handle is closed. Every call after [`crate::Handle::close`] is this,
    /// and not a hang and not a panic.
    #[error("this core is closed")]
    Closed,

    /// The handle was poisoned by a caught panic. The shell restarts the core
    /// **deliberately** rather than carrying on over state nobody can vouch
    /// for. Carries the diagnostic id so a crash report and a log line name
    /// the same event.
    #[error("this core is poisoned by a caught panic ({diagnostic_id}); restart it")]
    Poisoned { diagnostic_id: String },

    /// THERE IS NO VAULT AT THIS PATH YET (#1025 S1, restated by #1029 §1).
    ///
    /// A state and not a fault: it is where a phone sits between installing
    /// the app and founding or restoring its first vault. The remedy is the
    /// one `ErrorCode::REBOOTSTRAP_REQUIRED` already names — get a copy — which
    /// is why it carries that code rather than a new one nothing on any shell
    /// would branch on differently.
    #[error("there is no vault at this path yet; create one, or restore one")]
    Unpaired,

    /// A vault is on this phone, but it is not open yet or cannot be read. Unlike
    /// [`Self::Unpaired`], what belongs to it must be kept.
    #[error("a vault is on this phone, but it is not open")]
    VaultNotOpen,

    /// THIS FILE ALREADY HOLDS A VAULT, AND FOUNDING WOULD LAY A SECOND OVER IT
    /// (#1025 S7-9, re-homed by #1029 W5).
    ///
    /// It guarded `Handle::pair`, which bootstrapped a first copy into the file
    /// this core was open on. There is no pairing plane and no copy to take
    /// (#1029 §1), and the hazard moved intact to the door that replaced it:
    /// `crate::api::found` writes the `vault` row, and `Vault::found` mints a
    /// fresh self person and inserts unconditionally — so a second found would
    /// fail on the one-row `vault` after minting a second person, in a file the
    /// shell had taken for founded. A double tap must not reach that.
    ///
    /// Refused BEFORE anything is written, and the vault that is here is left
    /// exactly as it was. The remedy is a fresh file, which a shell always has:
    /// `Shelf.freshVaultFile` names one no vault in the directory is using.
    #[error("this file already holds vault {vault_id}; found into a fresh file")]
    VaultAlreadyHeld { vault_id: String },

    /// A pairing code whose hour ran out, by the phone's clock.
    #[error("that pairing code has expired; show a new one with `centraid-gateway pair`")]
    PairingCodeExpired,

    /// No gateway answered to a pairing code over Pkarr or the local network.
    #[error("that pairing code was not found; check that `centraid-gateway pair` is running")]
    PairingCodeNotFound,

    /// A thin seat could not reach its gateway.
    #[error("the gateway is unreachable: {reason}")]
    Unavailable { reason: String },

    /// THE GATEWAY ANSWERED AND SAID NO (#1047 E5).
    ///
    /// Distinct from [`Self::Unavailable`] because the remedy is different: a
    /// gateway that did not answer wants waking, and one that answered and
    /// refused a pairing code — spent, expired, unknown, or a claim it will
    /// not admit — wants a new code. Folding the two into `PEER_UNREACHABLE`
    /// sent a member to check a gateway that was awake and had told the phone
    /// why.
    #[error("the gateway refused: {reason}")]
    GatewayRefused { reason: String },

    /// **THIS VAULT MOVED TO ANOTHER PHONE** (#1029 F1, §1; #1080).
    ///
    /// A gateway's refusal, heard by this core because a pass writes under a
    /// token whose writer epoch another phone's claim has passed — a restore,
    /// or a pairing that took the vault over. The shell freezes the vault
    /// read-only, shows the unacknowledged work as "N changes since `<date>`",
    /// and **keeps everything** — nothing is wiped and nothing is taken back
    /// automatically. The ledger remembers it, so every later pass refuses
    /// the same way.
    ///
    /// It is deliberately NOT a `DrainStop`: a stop reason says why a pass
    /// ended and invites the next one, and "unreachable" in particular promises
    /// the next pass will work. This is a refusal, and the only honest answer
    /// to it is to stop drawing a backup at all.
    #[error("this vault moved to another phone at epoch {current_epoch}")]
    VaultMoved {
        /// The writer epoch that holds it now.
        current_epoch: u64,
        /// When, on the GATEWAY's clock.
        moved_at_ms: i64,
    },

    /// The request itself is wrong: a zero limit, a cursor with a non-decimal
    /// seq, a page query with no order column. Not the state.
    #[error("invalid request: {detail}")]
    InvalidRequest { detail: String },

    /// A request refused in words written for the member.
    #[error("{sentence}")]
    Refused { sentence: String },

    /// AN APP QUERY REACHED ITS OWN STATED CEILING (#1046).
    ///
    /// A loader walks its joins to a declared fan-out and expands a series to a
    /// declared instance cap, and stops here rather than answering what it
    /// had: a short calendar list that reads as a whole one is the truncation flag
    /// again (D-1020-D3-12). `query` is the statement that reached it and `cap`
    /// the rows it reached, so the log names the bound and not a guess at it.
    #[error("`{query}` reached its stated ceiling of {cap} rows; ask for a narrower range")]
    ReadBoundReached { query: String, cap: usize },

    /// A message type or body this build does not carry.
    #[error("unsupported message: {type_url}")]
    Unsupported { type_url: String },

    /// Not built yet. **Never a silent stub** — a caller gets this and can say
    /// so, rather than getting an empty answer that looks like "no data".
    #[error("`{what}` is not yet available: {lands_in}")]
    NotYetAvailable {
        what: &'static str,
        lands_in: &'static str,
    },

    /// The request was cancelled by a `Cancel`.
    #[error("request {request_id} was cancelled")]
    Cancelled { request_id: u64 },

    /// A bounded read was asked to be cancelled. Bounded reads are bounded
    /// instead: cancelling one leaves a SQLite read transaction to be rolled
    /// back by a dropped future, which is how v0's four-statements-in-one-read
    /// rule gets broken (census seam 4).
    #[error("request {request_id} is a bounded read and is not cancellable")]
    NotCancellable { request_id: u64 },

    #[error(transparent)]
    Vault(#[from] centraid_vault::VaultError),

    #[error(transparent)]
    Protocol(#[from] crate::protocol::ProtocolError),

    #[error(transparent)]
    Decode(#[from] prost::DecodeError),

    /// THE STALE-ARTIFACT REFUSAL, at `open` (#1020 Artifacts, D-1020-G2).
    ///
    /// The shell passed an `expectedIdentity` its own build recorded and this
    /// core's digest is a different one. Refused before the handle exists, so
    /// nothing answers a single call from the wrong schema.
    #[error(
        "stale core refused: the shell expects digest {expected} and this core is {found};          rebuild or re-download the prebuilt core for this commit"
    )]
    StaleCore { expected: String, found: String },

    #[error("core invariant: {context}")]
    Invariant { context: String },

    /// A restore was handed a backup that a newer build made: update, then restore again.
    #[error(
        "the backup was made by a newer build (schema {found}; this build reads up to {supported})"
    )]
    BackupFromNewerBuild { found: i64, supported: i64 },

    /// A restore found no backup that opens: every snapshot failed a check. Nothing was claimed.
    #[error("no backup on the device opens: {detail}")]
    BackupUnreadable { detail: String },
}

impl CoreError {
    /// The one code a shell branches on.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            // A closed or poisoned handle is INTERNAL from the shell's side:
            // the remedy is the same, which is to restart the core.
            Self::Closed | Self::Poisoned { .. } | Self::Invariant { .. } => ErrorCode::Internal,
            Self::BackupFromNewerBuild { .. } => ErrorCode::BackupFromNewerBuild,
            Self::BackupUnreadable { .. } => ErrorCode::BackupUnreadable,
            Self::StaleCore { .. } => ErrorCode::VersionWindow,
            Self::Unavailable { .. } => ErrorCode::PeerUnreachable,
            Self::PairingCodeExpired => ErrorCode::PairingCodeExpired,
            Self::PairingCodeNotFound => ErrorCode::PairingCodeNotFound,
            Self::GatewayRefused { .. } => ErrorCode::Unauthorized,
            Self::VaultMoved { .. } => ErrorCode::VaultMoved,
            Self::Unpaired => ErrorCode::NoVault,
            Self::VaultNotOpen => ErrorCode::VaultNotOpen,
            Self::VaultAlreadyHeld { .. } => ErrorCode::VaultAlreadyHeld,
            Self::InvalidRequest { .. }
            | Self::Refused { .. }
            | Self::NotCancellable { .. }
            | Self::Decode(_) => ErrorCode::InvalidRequest,
            Self::Unsupported { .. } => ErrorCode::UnsupportedMessage,
            Self::ReadBoundReached { .. } => ErrorCode::ReadBoundReached,
            Self::NotYetAvailable { .. } => ErrorCode::NotYetAvailable,
            Self::Cancelled { .. } => ErrorCode::Cancelled,
            Self::Vault(vault) => vault_code(vault),
            Self::Protocol(_) => ErrorCode::MalformedFrame,
        }
    }

    /// The diagnostic id, when this error has one.
    #[must_use]
    pub fn diagnostic_id(&self) -> Option<&str> {
        match self {
            Self::Poisoned { diagnostic_id } => Some(diagnostic_id),
            _ => None,
        }
    }

    /// Member-facing words: a refusal written for the member, or else the sentence for the error
    /// code. Never the diagnostic detail.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Refused { sentence }
            | Self::Vault(centraid_vault::VaultError::Refused { sentence }) => {
                centraid_vault::error::member_sentence(sentence)
            }
            _ => None,
        }
        .unwrap_or_else(|| sentence_for_code(self.code()))
        .to_owned()
    }

    /// The wire `Error`. `detail` is **for logs only** — a shell renders
    /// [`Self::sentence`], or its own words for the code, and never `detail`.
    #[must_use]
    pub fn to_wire(&self) -> centraid_api_proto::core_v1::Error {
        centraid_api_proto::core_v1::Error {
            code: self.code() as i32,
            detail: self.to_string(),
            diagnostic_id: self.diagnostic_id().unwrap_or_default().to_owned(),
            sentence: self.sentence(),
            // FILLED SINCE #1029 W15-2, AND THE PARAGRAPH THAT SAID IT COULD
            // NOT BE IS SUPERSEDED. It read: "that code is a GATEWAY's
            // refusal … a statement about a lease this core neither holds nor
            // hears about". That was true when it was written, in W5, and the
            // drain changed it — `phone::drain` claims nothing but commits
            // under the lease, so `ClientError::Moved` arrives here with the
            // gateway's OWN epoch and the gateway's OWN moment. Nothing is
            // invented: both numbers are copied out of the refusal, which is
            // exactly what the old paragraph was guarding against.
            moved: match self {
                Self::VaultMoved {
                    current_epoch,
                    moved_at_ms,
                } => Some(centraid_api_proto::core_v1::VaultMoved {
                    current_epoch: *current_epoch,
                    moved_at_ms: *moved_at_ms,
                }),
                _ => None,
            },
        }
    }
}

/// Member-facing sentence for a wire error code.
#[must_use]
pub fn sentence_for_code(code: ErrorCode) -> &'static str {
    use ErrorCode as C;
    match code {
        C::Unspecified => "Something went wrong. Try again.",
        C::Unauthorized => "This phone no longer has access.",
        C::VersionWindow => "Centraid and the backup device are out of step. Update the older one.",
        C::MalformedFrame => "Couldn’t read the reply. Try again.",
        C::UnsupportedMessage => "This version of Centraid can’t do that.",
        C::PeerUnreachable => "Your backup device didn't answer.",
        C::Timeout => "That took too long. Try again.",
        C::Cancelled => "Cancelled.",
        C::RebootstrapRequired => "This phone needs a fresh copy of the vault to catch up.",
        C::InvalidRequest => centraid_vault::error::COULD_NOT_SAVE,
        C::PairingCodeExpired => {
            "That pairing code has expired. Run “centraid-gateway pair” for a new one."
        }
        C::PairingCodeNotFound => {
            "No backup device answered to that code. Check it’s running and on the same network."
        }
        C::NoVault => "There is no vault here yet. Create one or restore from backup.",
        C::VaultNotOpen => "Your vault isn’t open. Restart Centraid.",
        // The sentence says the true reason no part of the answer is shown: a
        // part would read as the whole (#1046, D-1020-D3-12).
        C::ReadBoundReached => "Too much to show at once. Try a shorter range.",
        // The member's vault is intact, which is the fact they need. Mobile
        // rarely renders it — `Shelf.found` founds into a fresh file every
        // time (#1025 S7-9, #1029 W5).
        C::VaultAlreadyHeld => "That file already holds a vault. Make a new one.",
        C::IntentIdReused => "Couldn’t save that. Try again.",
        C::IntentOutcomeExpired => "Couldn’t finish that. Try again.",
        C::DowngradeRefused => "A newer Centraid wrote this vault. Update Centraid.",
        C::UpgradeRequired => "This vault needs a newer Centraid.",
        C::NotYetAvailable => "Not available yet.",
        C::Internal => "Something went wrong. Restart Centraid.",
        C::DiskFull => "The phone is full. Free up space and try again.",
        C::VaultDamaged => "Your vault needs restoring. Open Backup to restore it.",
        C::BackupFromNewerBuild => "A newer Centraid made this backup. Update Centraid.",
        C::BackupUnreadable => "This version of Centraid can't open this backup.",

        // --- the gateway (#1029 §3) ---
        //
        // Written for somebody whose backup did not go through, and none of
        // them names a key, a hash or an object: those mean nothing to a member.

        // The phone freezes this vault read-only. Pairing again is refused the same way, so the
        // way back is Backup's own "Use this phone instead".
        C::VaultMoved => {
            "This vault moved to another phone. Open Backup to use this phone instead."
        }
    }
}

fn vault_code(error: &centraid_vault::VaultError) -> ErrorCode {
    use centraid_vault::VaultError as V;
    if error.is_disk_full() {
        // A FULL DISK HAS ITS OWN CODE (#1202): the member's remedy is to free space, which no
        // other internal failure of the file shares, so the sentence says so.
        return ErrorCode::DiskFull;
    }
    match error {
        V::RebootstrapRequired { .. } => ErrorCode::RebootstrapRequired,
        V::DowngradeRefused { .. } => ErrorCode::DowngradeRefused,
        V::Damaged { .. } => ErrorCode::VaultDamaged,
        V::InvalidInput { .. }
        | V::Refused { .. }
        | V::InvalidCursor { .. }
        | V::UnknownCommand { .. }
        | V::OntologyVersionMismatch { .. } => ErrorCode::InvalidRequest,
        V::IntentRefused { refusal, .. } => intent_refusal_code(*refusal),
        _ => ErrorCode::Internal,
    }
}

fn intent_refusal_code(refusal: centraid_vault::IntentRefusal) -> ErrorCode {
    use centraid_vault::IntentRefusal as R;
    match refusal {
        // The SAME code for both: `intent_already_terminal` is a reused id seen
        // from the other side — the ledger holds an answer and is being asked
        // for a different one. A shell's remedy is identical (mint a new id).
        R::IdReused | R::AlreadyTerminal => ErrorCode::IntentIdReused,
        R::OutcomeExpired => ErrorCode::IntentOutcomeExpired,
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_disk_is_its_own_code_and_the_core_words_it() {
        let error = CoreError::from(centraid_vault::VaultError::DiskFull {
            context: "stage".to_owned(),
        });
        assert_eq!(error.code(), ErrorCode::DiskFull);
        assert_eq!(
            error.to_wire().sentence,
            "The phone is full. Free up space and try again."
        );
    }

    #[test]
    fn a_closed_handle_is_a_typed_error_and_not_a_hang() {
        let error = CoreError::Closed;
        assert_eq!(error.code(), ErrorCode::Internal);
        assert!(error.diagnostic_id().is_none());
    }

    #[test]
    fn a_poisoned_handle_carries_the_diagnostic_id_onto_the_wire() {
        let error = CoreError::Poisoned {
            diagnostic_id: "diag-1".to_owned(),
        };
        let wire = error.to_wire();
        assert_eq!(wire.diagnostic_id, "diag-1");
        assert_eq!(wire.code, ErrorCode::Internal as i32);
        // And the DETAIL is for logs. It is present, and a shell must not
        // render it; the test records the intent rather than enforcing it.
        assert!(!wire.detail.is_empty());
    }

    #[test]
    fn unpaired_carries_no_vault_and_rebootstrap_stays_rebootstrap() {
        assert_eq!(CoreError::Unpaired.code(), ErrorCode::NoVault);
        assert_eq!(
            CoreError::PairingCodeExpired.code(),
            ErrorCode::PairingCodeExpired
        );
        assert_eq!(
            CoreError::PairingCodeNotFound.code(),
            ErrorCode::PairingCodeNotFound
        );
        assert_eq!(
            CoreError::Vault(centraid_vault::VaultError::RebootstrapRequired {
                reason: centraid_vault::RebootstrapReason::EpochMismatch,
            })
            .code(),
            ErrorCode::RebootstrapRequired
        );
    }

    #[test]
    fn a_bounded_read_refusing_to_be_cancelled_is_an_invalid_request_not_an_internal_error() {
        // The peer asked for something the protocol does not offer. That is the
        // peer's mistake, not a failure of this core.
        assert_eq!(
            CoreError::NotCancellable { request_id: 7 }.code(),
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            CoreError::Cancelled { request_id: 7 }.code(),
            ErrorCode::Cancelled
        );
    }

    #[test]
    fn a_not_yet_available_capability_names_where_it_lands() {
        let error = CoreError::NotYetAvailable {
            what: "content",
            lands_in: "wave 3",
        };
        assert_eq!(error.code(), ErrorCode::NotYetAvailable);
        assert!(error.to_string().contains("wave 3"));
    }

    #[test]
    fn the_owner_facing_sentence_carries_no_database_text_and_the_detail_still_does() {
        // Verbatim, from `contracts/schema/vault-ddl.sql`'s trigger and from
        // lane E's Kotlin run through the real C ABI.
        let raised = "entity id is already held by another kind: core_party (#916)";
        let error = CoreError::Vault(centraid_vault::VaultError::Invariant {
            context: raised.to_owned(),
        });
        let wire = error.to_wire();

        assert!(
            wire.detail.contains(raised),
            "the audit trail keeps the predicate: {}",
            wire.detail
        );
        assert!(
            !wire.sentence.contains(raised),
            "and the owner-facing sentence does not: {}",
            wire.sentence
        );
        assert_eq!(wire.code, ErrorCode::Internal as i32);

        // And not by luck: nothing that looks like a schema object or a SQL
        // keyword appears in ANY code's sentence.
        for code in EVERY_CODE {
            let sentence = sentence_for_code(code);
            assert!(!sentence.is_empty(), "{code:?} has no sentence");
            let lowered = sentence.to_lowercase();
            // SQL-SHAPED, not merely English: `update` is a word an owner
            // reads ("update this one"), `update ... set` is a statement.
            for fragment in [
                "select ",
                "insert into",
                "delete from",
                " set ",
                "raise(",
                "sqlite",
                "pragma ",
                "constraint",
                "core_",
                "knowledge_",
                "media_",
                "_json",
                "#916",
                "(#",
            ] {
                assert!(
                    !lowered.contains(fragment),
                    "`{code:?}`'s sentence contains `{fragment}`: {sentence}"
                );
            }
        }
    }

    /// Every code the enum carries, so the sweep above cannot miss one: a new
    /// code with no sentence is a code whose refusal renders as nothing.
    const EVERY_CODE: [ErrorCode; 20] = [
        ErrorCode::Unspecified,
        ErrorCode::Unauthorized,
        ErrorCode::VersionWindow,
        ErrorCode::MalformedFrame,
        ErrorCode::UnsupportedMessage,
        ErrorCode::PeerUnreachable,
        ErrorCode::Timeout,
        ErrorCode::Cancelled,
        ErrorCode::RebootstrapRequired,
        ErrorCode::InvalidRequest,
        ErrorCode::NoVault,
        ErrorCode::VaultNotOpen,
        ErrorCode::IntentIdReused,
        ErrorCode::IntentOutcomeExpired,
        ErrorCode::DowngradeRefused,
        ErrorCode::UpgradeRequired,
        ErrorCode::NotYetAvailable,
        ErrorCode::Internal,
        ErrorCode::BackupFromNewerBuild,
        ErrorCode::BackupUnreadable,
    ];
}
