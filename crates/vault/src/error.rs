//! Every way the vault refuses, as a value.
//!
//! Two rules this module is written to.
//!
//! **A deny is an outcome, not an exception.** `evaluate_access` returns a
//! `Decision`, never an error — the authority plane's whole job is to answer,
//! and an answer that arrives as a panic cannot be receipted (plane census
//! §3.2). So there is no `VaultError::Denied`.
//!
//! **A refusal a caller must act on differently gets its own variant.** `DiskFull`
//! and `RebootstrapRequired` are the two the product renders: one is "your disk
//! is full", the other is "throw your copy away and take a snapshot". A caller
//! that had to grep a message string for either would eventually stop.

use std::path::PathBuf;

pub const COULD_NOT_SAVE: &str = "Couldn’t save that. Check what you entered and try again.";
pub const TOO_LONG: &str = "That’s too long. Shorten it and try again.";

pub const SKIPPED_TIME: &str = "That time doesn’t exist because the clocks change. Choose another.";

/// `sentence` when it reads as written for the member. Code in backticks, a `snake_case` name or a
/// lowercase fragment outside quoted member text marks a sentence written for a developer.
#[must_use]
pub fn member_sentence(sentence: &str) -> Option<&str> {
    let mut quoted = 0_u32;
    let unquoted: String = sentence
        .chars()
        .filter(|c| {
            match c {
                '“' => quoted += 1,
                '”' => quoted = quoted.saturating_sub(1),
                _ => return quoted == 0,
            }
            false
        })
        .collect();
    let developer = unquoted.contains(['`', '_'])
        || sentence
            .chars()
            .next()
            .is_none_or(|first| first.is_ascii_lowercase());
    (!developer).then_some(sentence)
}

/// Why a seat's cursor cannot be served, in v0's closed vocabulary.
///
/// Ten values wide on the wire; the three a cursor can earn at the log door
/// are here, plus `Initial` for a seat that has none. Anything a future
/// reader does not recognise normalises to `InvalidCursor` — no raw error
/// text ever reaches a peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebootstrapReason {
    /// The cursor names an epoch this vault is no longer in.
    EpochMismatch,
    /// The cursor is below the retention floor: the rows it wants are gone.
    Retention,
    /// The cursor is above the watermark — a seat that ran ahead of the
    /// gateway, which after a restore from backup is the normal case.
    CursorAhead,
    /// The seat has no cursor yet.
    Initial,
    /// A cursor that did not parse, and every reason a reader did not know.
    InvalidCursor,
}

impl RebootstrapReason {
    /// The wire spelling, matching v0's verdict strings exactly.
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::EpochMismatch => "epoch-mismatch",
            Self::Retention => "retention",
            Self::CursorAhead => "cursor-ahead",
            Self::Initial => "initial",
            Self::InvalidCursor => "invalid-cursor",
        }
    }
}

impl std::fmt::Display for RebootstrapReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_wire())
    }
}

/// Why an idempotency claim was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentRefusal {
    /// The intent id is held by a different command, caller or payload.
    IdReused,
    /// A terminal outcome is being asked for a different status.
    AlreadyTerminal,
    /// Past the 30-day window: the outcome can no longer say where its effect
    /// landed, because the log rows its `commit_seq` points into are pruned.
    OutcomeExpired,
}

impl IntentRefusal {
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::IdReused => "intent_id_reused",
            Self::AlreadyTerminal => "intent_already_terminal",
            Self::OutcomeExpired => "outcome_expired",
        }
    }
}

impl std::fmt::Display for IntentRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_wire())
    }
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VaultError {
    #[error("{path} does not exist")]
    Missing { path: PathBuf },

    #[error(
        "{path} is not a Centraid vault: application_id {found:#010x}, expected {expected:#010x}"
    )]
    NotAVault {
        path: PathBuf,
        found: i64,
        expected: i64,
    },

    /// A file the model before #1135 made ([`crate::format::EARLIER_APPLICATION_ID`]). There is no
    /// compatibility with it (R-FP-10): no migration, and no guess at what its tables mean.
    #[error("{path} was made by an earlier version of Centraid that this one cannot open")]
    EarlierModel { path: PathBuf },

    /// A file of this model whose tables are not the ones this build was written against
    /// ([`crate::format::SCHEMA_DIGEST`]).
    #[error(
        "the vault at {path} does not match this version of Centraid: its tables are not the ones this version expects"
    )]
    SchemaMismatch {
        path: PathBuf,
        found: String,
        expected: String,
    },

    /// A file a NEWER build wrote. The core never guesses a schema down.
    #[error("{path} is at schema version {found}; this build understands {expected}")]
    DowngradeRefused {
        path: PathBuf,
        found: i64,
        expected: i64,
    },

    /// The disk is full. Typed because the product renders it and because the
    /// commit that hit it was rolled back WHOLE — `commit_seq` did not move
    /// and no artifact was left behind (D-1020-D1-8).
    #[error("the disk is full: {context}")]
    DiskFull { context: String },

    /// The vault file is damaged: SQLite says a page is malformed, the file is not a database,
    /// or the quick check at open found a broken page or index (#1191, V21). Typed because the
    /// product answers it differently from "something went wrong": a damaged vault is not
    /// written to or backed up, and the way back is a restore.
    #[error("the vault is damaged: {detail}")]
    Damaged { detail: String },

    /// A seat's cursor cannot be served; it must bootstrap from a snapshot.
    #[error("re-bootstrap required: {reason}")]
    RebootstrapRequired { reason: RebootstrapReason },

    #[error("intent refused: {refusal}")]
    IntentRefused {
        refusal: IntentRefusal,
        detail: String,
    },

    /// The decode ran outside its transaction. v0's message, kept verbatim,
    /// because it names the ONE mistake that produces it.
    #[error("{table} key {key} read back missing: the decode ran outside its transaction")]
    DecodeOutsideTransaction { table: String, key: String },

    #[error("no command named `{name}` is registered")]
    UnknownCommand { name: String },

    #[error("`{name}`: {detail}")]
    InvalidInput { name: String, detail: String },

    /// A command's handler refusing in words written for the member.
    #[error("{sentence}")]
    Refused { sentence: String },

    /// An ontology-version mismatch is a STALE REGISTRATION, not an old
    /// client: there is one served ontology version, so compatibility is
    /// equality on purpose (#310, plane census §3.3).
    #[error("`{name}` was registered against ontology {registered}; this gateway serves {served}")]
    OntologyVersionMismatch {
        name: String,
        registered: String,
        served: String,
    },

    #[error("a cursor must be `<epoch>:<seq>`, and `{found}` is not")]
    InvalidCursor { found: String },

    #[error("{context}")]
    Invariant { context: String },

    #[error(transparent)]
    Sqlite(rusqlite::Error),

    #[error(transparent)]
    Io(std::io::Error),

    #[error("{context}: {source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },

    #[error(transparent)]
    Ontology(#[from] centraid_ontology::OntologyError),
}

/// EVERY rusqlite error is classified, including the ones a `?` converts.
///
/// This is a hand-written `From` rather than `#[from]` for one reason: a
/// handler's own `?` on a `rusqlite::Result` is the MOST common way a
/// `SQLITE_FULL` reaches a caller, and a `DiskFull` that only got classified
/// where the log plane remembered to call a helper would arrive as a generic
/// SQLite error from everywhere else. The product renders "your disk is full",
/// so the classification has to be unconditional (D-1020-D1-8).
impl From<rusqlite::Error> for VaultError {
    fn from(error: rusqlite::Error) -> Self {
        // The PRIMARY code, not the message: `disk I/O error` and `database or
        // disk is full` are both things SQLite says and only one is this.
        if matches!(
            &error,
            rusqlite::Error::SqliteFailure(inner, _)
                if inner.code == rusqlite::ErrorCode::DiskFull
        ) {
            return Self::DiskFull {
                context: error.to_string(),
            };
        }
        // A malformed page and a file that is no database are damage, wherever SQLite says so.
        if matches!(
            &error,
            rusqlite::Error::SqliteFailure(inner, _)
                if matches!(
                    inner.code,
                    rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
                )
        ) {
            return Self::Damaged {
                detail: error.to_string(),
            };
        }
        if matches!(
            error,
            rusqlite::Error::SqliteFailure(inner, _)
                if inner.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
        ) {
            return Self::Invariant {
                context: crate::lookups::REFUSAL.to_owned(),
            };
        }
        Self::Sqlite(error)
    }
}

impl From<crate::bytes::BlobError> for VaultError {
    fn from(error: crate::bytes::BlobError) -> Self {
        match error {
            crate::bytes::BlobError::Io { source, .. } => source.into(),
            error => Self::Invariant {
                context: format!("the content store could not verify the claimed bytes: {error}"),
            },
        }
    }
}

/// A FILE WRITE THAT RAN OUT OF DISK IS THE SAME REFUSAL (#1047).
///
/// SQLite is not the only writer of vault bytes: the snapshot's gzip is a Rust
/// `write`, and ENOSPC there is the member's disk being full exactly as
/// `SQLITE_FULL` is. Classified here,
/// unconditionally, for the reason the rusqlite `From` above is: a `?` is how
/// most of them reach a caller. `ErrorKind::StorageFull` is std's name for
/// ENOSPC; nothing else is folded in.
impl From<std::io::Error> for VaultError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::StorageFull {
            return Self::DiskFull {
                context: error.to_string(),
            };
        }
        Self::Io(error)
    }
}

impl VaultError {
    /// Classify a rusqlite error and name what was being done.
    ///
    /// The context is the only thing this adds over the `From` above; the
    /// classification is the same and happens in one place.
    pub fn from_sqlite(context: &str, error: rusqlite::Error) -> Self {
        match Self::from(error) {
            Self::DiskFull { context: detail } => Self::DiskFull {
                context: format!("{context}: {detail}"),
            },
            Self::Damaged { detail } => Self::Damaged {
                detail: format!("{context}: {detail}"),
            },
            other => other,
        }
    }

    /// Is this the disk-full answer? The one predicate a caller needs, so a
    /// test does not pattern-match on a `#[non_exhaustive]` enum.
    #[must_use]
    pub const fn is_disk_full(&self) -> bool {
        matches!(self, Self::DiskFull { .. })
    }
}

pub type Result<T> = std::result::Result<T, VaultError>;
