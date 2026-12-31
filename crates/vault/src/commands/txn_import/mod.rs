//! STATEMENT IMPORT, AS PURE PARSERS AND ONE SOURCE-MERGED COMMAND.
//!
//! CSV and OFX readers produce normalized, source-keyed rows shared by preview
//! and the single atomic `transaction.import` command. Parsing retains no file bytes.
//!
//! The pipeline, each stage a function of the one before:
//!
//! 1. [`text::decode`] — a UTF-8 byte-order mark is dropped; bytes that are not
//!    UTF-8 are read as windows-1252, the code page banks still export in.
//! 2. [`csv::read_csv`] / [`ofx::read_ofx`] — [`ParsedRow`]s: each is an
//!    [`ImportRow`] or a [`RejectReason`] with its 1-based line. **A bad row is
//!    one rejected row, never a blocked file.**
//! 3. `transaction.import` passes accepted rows through the statement source merger,
//!    preserving member edits and tombstones.
//!
//! **Limits are refusals, not truncation** ([`Refusal`]): a file over
//! [`IMPORT_BYTES`] or with more than [`IMPORT_ROWS`] data rows is refused
//! whole, so a plan never silently covers part of a file.
//!
//! **No value reaches a log.** A [`Refusal`]'s and a [`RejectReason`]'s
//! sentence never quotes the file.

macro_rules! layout_schema {
    () => {
        r#"{
              "type": ["object", "null"],
              "required": ["header_fingerprint", "delimiter", "date_order", "sign_mode", "date_col", "desc_col"],
              "additionalProperties": false,
              "properties": {
                "header_fingerprint": { "type": "string", "minLength": 1, "maxLength": 200 },
                "delimiter": { "type": "string", "minLength": 1, "maxLength": 1 },
                "skip_lines": { "type": "integer", "minimum": 0, "maximum": 1000 },
                "date_order": { "enum": ["mdy", "dmy", "ymd"] },
                "sign_mode": { "enum": ["signed", "debit_credit", "indicator", "flip"] },
                "date_col": { "type": "integer", "minimum": 0 },
                "amount_col": { "type": ["integer", "null"], "minimum": 0 },
                "debit_col": { "type": ["integer", "null"], "minimum": 0 },
                "credit_col": { "type": ["integer", "null"], "minimum": 0 },
                "desc_col": { "type": "integer", "minimum": 0 },
                "memo_col": { "type": ["integer", "null"], "minimum": 0 },
                "indicator_col": { "type": ["integer", "null"], "minimum": 0 },
                "indicator_out_value": { "type": ["string", "null"] }
              }
            }"#
    };
}
pub(crate) use layout_schema;

pub mod amount;
pub mod civil;
pub mod command;
pub mod csv;
pub mod csv_reader;
pub mod date;
pub mod keys;
pub mod ofx;
pub mod text;

use serde::{Deserialize, Serialize};

pub use csv::{AmountSpec, Columns, CsvOptions, CsvProfile, SavedProfile, SignChoice, read_csv};
pub use date::DateOrder;
pub use ofx::{AccountRef, OfxFile, OfxStatement, StatementRefusal, read_ofx, resolve_account};

/// The most data rows one statement may hold (R-1099-7).
pub const IMPORT_ROWS: usize = 20_000;

/// The largest statement file read (R-1099-7): 8 MiB.
pub const IMPORT_BYTES: usize = 8 * 1024 * 1024;

/// The largest single amount a row may carry, in minor units. A statement cell
/// beyond it is a typo or not a statement; it keeps a sum of [`IMPORT_ROWS`]
/// rows inside `i64`.
pub const MAX_AMOUNT_MINOR: i64 = 10_000_000_000_000;

pub use command::definitions;

/// Which way money moved, from the account's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Money out of the account.
    Debit,
    /// Money into the account.
    Credit,
}

impl Direction {
    /// The command's spelling: `debit` or `credit`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        }
    }

    /// The signed minor-unit value of `magnitude` in this direction.
    #[must_use]
    pub const fn signed(self, magnitude: i64) -> i64 {
        match self {
            Self::Debit => -magnitude,
            Self::Credit => magnitude,
        }
    }
}

/// Where a statement came from; `money.import_transactions`' `source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Csv,
    Ofx,
}

impl Source {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Ofx => "ofx",
        }
    }
}

/// THE NORMALISED ROW (seam S1): what `follow.statement` takes of a line. The
/// vault mints the line's id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRow {
    /// `ofx:<FITID>`, `ofx-nofitid:<hex>` or `csv:<64 hex>` (R-1099-3).
    pub external_id: String,
    /// The printed day, `YYYY-MM-DD`; never shifted by a zone.
    pub posted_on: String,
    pub value_date: Option<String>,
    /// The magnitude in minor units of the account's currency; always > 0.
    pub amount_minor: i64,
    pub direction: Direction,
    /// Exactly as the bank wrote it, trimmed of surrounding whitespace only.
    pub description: String,
    pub memo: Option<String>,
    pub check_number: Option<String>,
    pub bank_type: Option<String>,
    /// Set by the rules (post-rules); `None` out of a parser.
    pub category_concept_id: Option<String>,
    /// The payee a rule names for the line (post-rules); `None` out of a parser. The bank's words
    /// stay in `description`.
    pub display_name: Option<String>,
}

impl ImportRow {
    /// The signed minor-unit amount: negative is money out.
    #[must_use]
    pub const fn signed_minor(&self) -> i64 {
        self.direction.signed(self.amount_minor)
    }
}

/// Why one row could not be read. The row is skipped and shown; the file is
/// not blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RejectReason {
    MissingDate,
    UnreadableDate,
    MissingAmount,
    UnreadableAmount,
    ZeroAmount,
    AmountTooLarge,
    /// A debit/credit file whose row fills both columns.
    BothDebitAndCredit,
    /// An indicator-column file whose row carries no recognisable indicator.
    UnknownIndicator,
    /// An OFX transaction that is not a complete aggregate.
    IncompleteTransaction,
}

impl RejectReason {
    /// The sentence the plan shows beside the line number.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::MissingDate => "No date.",
            Self::UnreadableDate => "Couldn’t read the date.",
            Self::MissingAmount => "No amount.",
            Self::UnreadableAmount => "Couldn’t read the amount.",
            Self::ZeroAmount => "The amount is zero.",
            Self::AmountTooLarge => "The amount is too large to be a transaction.",
            Self::BothDebitAndCredit => "Both a debit and a credit are filled.",
            Self::UnknownIndicator => "Money in or out is not marked.",
            Self::IncompleteTransaction => "The transaction is incomplete.",
        }
    }
}

/// One data row as a parser read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRow {
    /// 1-based line in the file the row starts on.
    pub line: usize,
    pub result: Result<ImportRow, RejectReason>,
}

/// A whole file the import refuses, with the limit it broke. Never quotes the
/// file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("This file is empty. Choose another.")]
    Empty,
    #[error("That file is too large.")]
    TooLarge { bytes: usize, limit: usize },
    #[error("That file has too many rows. The limit is {limit}.")]
    TooManyRows { limit: usize },
    #[error("This doesn’t look like a bank statement.")]
    NotAStatement,
    #[error("Couldn’t read this OFX file.")]
    UnreadableOfx,
}

/// A statement's closing balance, as the vault's `checkpoint` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// `YYYY-MM-DD`.
    pub as_of: String,
    /// Signed minor units, as the statement printed it.
    pub balance_minor: i64,
}

/// Something the member should see beside the plan, that is not a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Warning {
    /// A saved profile no longer fits the file's header; the columns were
    /// detected afresh.
    ProfileChanged,
    /// Which sign means money out was decided by the file's majority sign, not
    /// by a column that says so. The plan shows it so the member can flip it.
    SignGuessed,
}

/// The question a date column the file cannot answer carries to the member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DateOrderQuestion {
    /// A few raw date cells, as printed, so the sheet can show them.
    pub samples: Vec<String>,
    /// The orders still possible.
    pub options: Vec<DateOrder>,
}

/// The question a table whose columns cannot be told apart carries to the member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnsQuestion {
    /// The layout's fingerprint; the answer carries it back.
    pub layout: String,
    /// Each column's heading, or its first value where the file has none.
    pub names: Vec<String>,
}

/// A statement read: rows (or the one question that stands before any row can
/// be read), the checkpoint, the profile that read it and what to warn about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub source: Source,
    /// Empty while [`Self::question`] or [`Self::columns`] is set.
    pub rows: Vec<ParsedRow>,
    pub checkpoint: Option<Checkpoint>,
    /// CSV only: the detected or re-applied profile.
    pub profile: Option<CsvProfile>,
    pub question: Option<DateOrderQuestion>,
    pub columns: Option<ColumnsQuestion>,
    pub warnings: Vec<Warning>,
}

impl Statement {
    /// The rows that read.
    pub fn readable(&self) -> impl Iterator<Item = (usize, &ImportRow)> {
        self.rows
            .iter()
            .filter_map(|row| row.result.as_ref().ok().map(|ok| (row.line, ok)))
    }
}
