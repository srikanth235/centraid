pub mod coming_up;
pub mod repeats;

pub use coming_up::coming_up;

use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, Param, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc, desc_id,
    desc_int, param, read,
};

use super::{Held, Titled, Trashed, id, instant, opt_id, opt_instant, trash};

pub mod goals;
pub use centraid_vault::commands::loan::{
    Instalment, Loan, Payoff, Projection as LoanProjection, Terms as LoanTerms,
};

pub mod report;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSummary {
    pub id: String,
    pub title: String,
    pub account_type: String,
    pub currency: String,
    pub opening_minor: i64,
    pub opening_on: Option<String>,
    pub on_budget: bool,
    pub archived_at: Option<String>,
    pub starred_at: Option<String>,
}

/// The account identifiers needed to match an imported bank statement.
/// `external_ref` is the member-entered bank number, when present; callers
/// should derive a display mask locally and must not show this value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountImportRef {
    pub account_id: String,
    pub currency: String,
    pub external_ref: Option<String>,
}

impl AccountImportRef {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        let account_id = id(row, "account_id")?;
        let external_ref = row
            .get::<_, Option<String>>("external_ref")?
            .filter(|r| r != &account_id);
        Ok(Self {
            account_id,
            currency: row.get("currency")?,
            external_ref,
        })
    }
}

/// What an account's statements say about a file: the layout it keeps and how many of the file's
/// sampled lines it already holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementHome {
    pub account_id: String,
    pub title: String,
    pub layout: Option<String>,
    pub held: i64,
}

impl StatementHome {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            account_id: id(row, "account_id")?,
            title: row.get("title")?,
            layout: row.get("layout")?,
            held: row.get("held")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencyCode {
    pub currency: String,
    /// Transactions since `:from_day` in accounts kept in this currency.
    pub line_count: i64,
}

impl CurrencyCode {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            currency: row.get("currency")?,
            line_count: row.get("line_count")?,
        })
    }
}

/// A possible match between a hand-entered line and a followed statement line.
/// This is only a suggestion; confirming it remains an explicit transaction action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchProposalRow {
    pub hand_id: String,
    pub hand_title: String,
    pub hand_day: String,
    pub amount_minor: i64,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchCandidate {
    pub statement_id: String,
    pub statement_title: String,
    pub statement_day: String,
    pub statement_amount_minor: i64,
}

impl MatchProposalRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            hand_id: id(row, "hand_id")?,
            hand_title: row.get("hand_title")?,
            hand_day: row.get("hand_day")?,
            amount_minor: row.get("amount_minor")?,
            currency: row.get("currency")?,
        })
    }
}

impl MatchCandidate {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            statement_id: id(row, "statement_id")?,
            statement_title: row.get("statement_title")?,
            statement_day: row.get("statement_day")?,
            statement_amount_minor: row.get("statement_amount_minor")?,
        })
    }
}

/// A derived recurring-payment candidate. It is never persisted as a fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringCandidate {
    pub source_id: String,
    pub normalized_payee: String,
    pub display_payee: String,
    pub currency: String,
    pub amount_minor: i64,
    pub occurrences: usize,
    pub first_day: String,
    pub last_day: String,
    pub cadence: RecurringCadence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecurringCadence {
    Weekly,
    Monthly,
}

/// One statement line used as input to the derived recurrence detector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringObservation {
    pub id: String,
    pub payee: String,
    pub currency: String,
    pub amount_minor: i64,
    pub day: String,
}

impl RecurringObservation {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            payee: row.get("payee")?,
            currency: row.get("currency")?,
            amount_minor: row.get("amount_minor")?,
            day: row.get("day")?,
        })
    }
}

/// Incremental state for deriving candidates while consuming every page of the bounded 90-day
/// observation read. It retains one summary per normalized payee/currency/amount group.
#[derive(Debug, Default)]
pub struct RecurringAccumulator {
    groups: std::collections::BTreeMap<(String, String, i64), RecurringGroup>,
}

#[derive(Debug, Default)]
struct RecurringGroup {
    source_id: String,
    display_payee: Option<String>,
    occurrences: usize,
    first_day: Option<String>,
    last_day: Option<String>,
    previous_day: Option<String>,
    cadence: Option<RecurringCadence>,
    regular: bool,
}

fn payee_key(payee: &str) -> String {
    payee
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl RecurringAccumulator {
    /// Add one page in the read's descending day order. Calling this once per page preserves
    /// intervals across page boundaries without retaining the statement rows.
    pub fn push_page(&mut self, rows: &[RecurringObservation]) {
        for row in rows {
            if row.amount_minor >= 0 {
                continue;
            }
            let normalized_payee = payee_key(&row.payee);
            if normalized_payee.is_empty() {
                continue;
            }
            let group = self
                .groups
                .entry((normalized_payee, row.currency.clone(), row.amount_minor))
                .or_default();
            if group.display_payee.is_none() {
                group.display_payee = Some(row.payee.trim().to_owned());
                group.source_id.clone_from(&row.id);
            }
            if group.previous_day.as_deref() == Some(&row.day) {
                continue;
            }
            if let Some(newer_day) = group.previous_day.as_deref() {
                let Some(gap) = day_distance(&row.day, newer_day) else {
                    group.regular = false;
                    group.previous_day = Some(row.day.clone());
                    group.occurrences += 1;
                    group.last_day = Some(row.day.clone());
                    continue;
                };
                let cadence = if (5..=9).contains(&gap) {
                    RecurringCadence::Weekly
                } else if (20..=40).contains(&gap) {
                    RecurringCadence::Monthly
                } else {
                    group.regular = false;
                    group.previous_day = Some(row.day.clone());
                    group.occurrences += 1;
                    group.last_day = Some(row.day.clone());
                    continue;
                };
                if let Some(previous) = group.cadence {
                    if previous != cadence {
                        group.regular = false;
                    }
                } else {
                    group.cadence = Some(cadence);
                }
                group.occurrences += 1;
                group.last_day = Some(row.day.clone());
                group.previous_day = Some(row.day.clone());
            } else {
                group.occurrences = 1;
                group.first_day = Some(row.day.clone());
                group.last_day = Some(row.day.clone());
                group.previous_day = Some(row.day.clone());
                group.regular = true;
            }
        }
    }

    /// Return candidates after every page has been consumed.
    #[must_use]
    pub fn candidates(&self) -> Vec<RecurringCandidate> {
        self.groups
            .iter()
            .filter_map(|((normalized_payee, currency, amount_minor), group)| {
                let first_day = group.first_day.as_ref()?;
                let last_day = group.last_day.as_ref()?;
                let display_payee = group.display_payee.as_ref()?;
                let cadence = group.cadence?;
                (group.occurrences >= 3
                    && group.regular
                    && day_distance(last_day, first_day).is_some_and(|span| span <= 90))
                .then(|| RecurringCandidate {
                    source_id: group.source_id.clone(),
                    normalized_payee: normalized_payee.clone(),
                    display_payee: display_payee.clone(),
                    currency: currency.clone(),
                    amount_minor: *amount_minor,
                    occurrences: group.occurrences,
                    first_day: last_day.clone(),
                    last_day: first_day.clone(),
                    cadence,
                })
            })
            .collect()
    }
}

fn day_distance(first: &str, last: &str) -> Option<i64> {
    let first = centraid_vault::time::zone::parse_wall_iso(first)?;
    let last = centraid_vault::time::zone::parse_wall_iso(last)?;
    let seconds = centraid_vault::time::zone::wall_epoch(last)
        - centraid_vault::time::zone::wall_epoch(first);
    (seconds >= 0 && seconds % 86_400_000 == 0).then_some(seconds / 86_400_000)
}

impl AccountSummary {
    #[must_use]
    pub fn opening_balance(&self) -> Option<i64> {
        self.opening_on.as_ref().map(|_| self.opening_minor)
    }

    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            account_type: row.get("account_type")?,
            currency: row.get("currency")?,
            opening_minor: row.get("opening_minor")?,
            opening_on: row.get("opening_on")?,
            on_budget: row.get::<_, i64>("on_budget")? != 0,
            archived_at: opt_instant(row, "archived_at")?,
            starred_at: opt_instant(row, "starred_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountBalance {
    pub total_minor: i64,
    pub txn_count: i64,
}

impl AccountBalance {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            total_minor: row.get("total_minor")?,
            txn_count: row.get("txn_count")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLayout {
    pub id: String,
    pub config: Option<String>,
}

impl AccountLayout {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            config: row.get("config")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnSummary {
    pub id: String,
    pub title: String,
    pub account_id: String,
    pub account_title: String,
    pub currency: String,
    pub posted_on: String,
    pub amount_minor: i64,
    pub status: String,
    pub entered: String,
    pub expected: bool,
    pub memo: Option<String>,
    pub starred_at: Option<String>,
    /// The first split's category, or none when the row is uncategorised.
    pub category_id: Option<String>,
    pub category_title: Option<String>,
    /// One side of a transfer: shown, not counted as spending.
    pub transfer: bool,
}

impl TxnSummary {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            account_id: id(row, "account_id")?,
            account_title: row.get("account_title")?,
            currency: row.get("currency")?,
            posted_on: row.get("posted_on")?,
            amount_minor: row.get("amount_minor")?,
            status: row.get("status")?,
            entered: row.get("entered")?,
            expected: row.get("expected")?,
            memo: row.get("memo")?,
            starred_at: opt_instant(row, "starred_at")?,
            category_id: opt_id(row, "category_id")?,
            category_title: row.get("category_title")?,
            transfer: row.get("transfer")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnDetail {
    pub id: String,
    pub title: String,
    pub account_id: String,
    pub account_title: String,
    pub currency: String,
    pub posted_on: String,
    pub amount_minor: i64,
    pub status: String,
    pub entered: String,
    pub expected: bool,
    pub memo: Option<String>,
    pub check_number: Option<String>,
    pub value_date: Option<String>,
    pub original_amount_minor: Option<i64>,
    pub original_currency: Option<String>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub updated_at: String,
}

impl TxnDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            account_id: id(row, "account_id")?,
            account_title: row.get("account_title")?,
            currency: row.get("currency")?,
            posted_on: row.get("posted_on")?,
            amount_minor: row.get("amount_minor")?,
            status: row.get("status")?,
            entered: row.get("entered")?,
            expected: row.get("expected")?,
            memo: row.get("memo")?,
            check_number: row.get("check_number")?,
            value_date: row.get("value_date")?,
            original_amount_minor: row.get("original_amount_minor")?,
            original_currency: row.get("original_currency")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            updated_at: instant(row, "updated_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TxnSplit {
    pub txn_id: String,
    pub position: f64,
    pub category_id: String,
    pub category_title: String,
    pub amount_minor: i64,
    pub memo: Option<String>,
}

impl TxnSplit {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            txn_id: id(row, "txn_id")?,
            position: row.get("position")?,
            category_id: id(row, "category_id")?,
            category_title: row.get("category_title")?,
            amount_minor: row.get("amount_minor")?,
            memo: row.get("memo")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnSource {
    pub id: String,
    pub stated_title: Option<String>,
    pub stated: String,
    pub seen_at: String,
}

impl TxnSource {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            stated_title: row.get("stated_title")?,
            stated: row.get("stated")?,
            seen_at: instant(row, "seen_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferPair {
    pub a_id: String,
    pub b_id: String,
    pub a_title: String,
    pub b_title: String,
    pub a_account: String,
    pub b_account: String,
    pub a_minor: i64,
    pub b_minor: i64,
    pub a_currency: String,
    pub b_currency: String,
    pub a_day: String,
    pub b_day: String,
}

impl TransferPair {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            a_id: id(row, "a_id")?,
            b_id: id(row, "b_id")?,
            a_title: row.get("a_title")?,
            b_title: row.get("b_title")?,
            a_account: row.get("a_account")?,
            b_account: row.get("b_account")?,
            a_minor: row.get("a_minor")?,
            b_minor: row.get("b_minor")?,
            a_currency: row.get("a_currency")?,
            b_currency: row.get("b_currency")?,
            a_day: row.get("a_day")?,
            b_day: row.get("b_day")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendingTotal {
    pub currency: String,
    pub total_minor: i64,
    pub line_count: i64,
}

impl SpendingTotal {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            currency: row.get("currency")?,
            total_minor: row.get("total_minor")?,
            line_count: row.get("line_count")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashflowTotal {
    pub currency: String,
    pub inflow_minor: i64,
    pub outflow_minor: i64,
    pub line_count: i64,
}

impl CashflowTotal {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            currency: row.get("currency")?,
            inflow_minor: row.get("inflow_minor")?,
            outflow_minor: row.get("outflow_minor")?,
            line_count: row.get("line_count")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetRow {
    pub category_id: String,
    pub category_title: String,
    pub month: String,
    pub currency: String,
    pub amount_minor: i64,
    pub carry: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetConflict {
    pub month: String,
    pub currency: String,
    pub source_amount_minor: i64,
    pub source_carry: bool,
    pub destination_amount_minor: i64,
    pub destination_carry: bool,
}

impl BudgetConflict {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            month: row.get("month")?,
            currency: row.get("currency")?,
            source_amount_minor: row.get("source_amount_minor")?,
            source_carry: row.get("source_carry")?,
            destination_amount_minor: row.get("destination_amount_minor")?,
            destination_carry: row.get("destination_carry")?,
        })
    }
}

impl BudgetRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            category_id: id(row, "category_id")?,
            category_title: row.get("category_title")?,
            month: row.get("month")?,
            currency: row.get("currency")?,
            amount_minor: row.get("amount_minor")?,
            carry: row.get::<_, i64>("carry")? != 0,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
}

impl CategoryRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuleRow {
    pub id: String,
    pub scope: String,
    pub enabled: bool,
    pub account_id: Option<String>,
    pub match_mode: String,
    pub match_text: String,
    pub amount_currency: Option<String>,
    pub min_minor: Option<i64>,
    pub max_minor: Option<i64>,
    pub display_name: Option<String>,
    pub category_id: Option<String>,
    pub category_title: Option<String>,
    pub action_json: Option<String>,
    pub position: f64,
}

impl RuleRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            scope: row.get("scope")?,
            enabled: row.get::<_, i64>("enabled")? != 0,
            account_id: opt_id(row, "account_id")?,
            match_mode: row.get("match_mode")?,
            match_text: row.get("match_text")?,
            amount_currency: row.get("amount_currency")?,
            min_minor: row.get("min_minor")?,
            max_minor: row.get("max_minor")?,
            display_name: row.get("display_name")?,
            category_id: opt_id(row, "category_id")?,
            category_title: row.get("category_title")?,
            action_json: row.get("action_json")?,
            position: row.get("position")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointRow {
    pub account_id: String,
    pub day: String,
    pub balance_minor: i64,
}

impl CheckpointRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            account_id: id(row, "account_id")?,
            day: row.get("day")?,
            balance_minor: row.get("balance_minor")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchDismissalRow {
    pub hand_id: String,
    pub statement_id: String,
    pub hand_title: String,
    pub statement_title: String,
    pub hand_day: String,
    pub statement_day: String,
    pub amount_minor: i64,
    pub currency: String,
}

impl MatchDismissalRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            hand_id: id(row, "hand_id")?,
            statement_id: id(row, "statement_id")?,
            hand_title: row.get("hand_title")?,
            statement_title: row.get("statement_title")?,
            hand_day: row.get("hand_day")?,
            statement_day: row.get("statement_day")?,
            amount_minor: row.get("amount_minor")?,
            currency: row.get("currency")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultCurrency {
    pub currency: String,
}

impl VaultCurrency {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            currency: row.get("currency")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityRef {
    pub id: String,
    pub kind: String,
    pub title: String,
}

impl EntityRef {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLine {
    pub id: String,
    pub title: String,
    pub currency: String,
    pub posted_on: String,
    pub amount_minor: i64,
}

impl ReviewLine {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            currency: row.get("currency")?,
            posted_on: row.get("posted_on")?,
            amount_minor: row.get("amount_minor")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeLine {
    pub id: String,
    pub at: i64,
    pub revision: i64,
}

impl PayeeLine {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            revision: row.get("edit_version")?,
            at: row.get("at")?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryUse {
    pub transactions: i64,
    pub split: i64,
    pub budgets: i64,
    pub rules: i64,
}

impl CategoryUse {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            transactions: row.get("transactions")?,
            split: row.get("split")?,
            budgets: row.get("budgets")?,
            rules: row.get("rules")?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub i64);

impl Count {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self(row.get("count")?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Id(pub String);

impl Id {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self(id(row, "id")?))
    }
}

fn lines(row: &Row<'_>) -> rusqlite::Result<Held> {
    Ok(Held {
        kind: "txn".to_owned(),
        count: row.get("count")?,
    })
}

const ACCOUNT_PARAM: &[Param] = &[param("account", ParamTy::Id)];
const BY_ID_PARAM: &[Param] = &[param("id", ParamTy::Id)];
const TXN_PARAM: &[Param] = &[param("txn", ParamTy::Id)];
const CATEGORY_PARAM: &[Param] = &[param("category", ParamTy::Id)];
const FILTERED_ACTIVITY_PARAMS: &[Param] = &[
    param("from_day", ParamTy::Day),
    param("to_day", ParamTy::Day),
    param("account_id", ParamTy::OptId),
    param("category_id", ParamTy::OptId),
    param("pending_only", ParamTy::Int),
    param("uncategorized_only", ParamTy::Int),
    param("transfers_only", ParamTy::Int),
];
const BUDGET_CONFLICT_PARAMS: &[Param] = &[
    param("source", ParamTy::Id),
    param("destination", ParamTy::Id),
];
const MONTH_PARAM: &[Param] = &[param("month", ParamTy::Text)];
const BALANCE_PARAMS: &[Param] = &[
    param("account", ParamTy::Id),
    param("after_day", ParamTy::Text),
];
const SPENDING_WINDOW_PARAMS: &[Param] = &[
    param("account", ParamTy::OptId),
    param("from_day", ParamTy::Text),
    param("to_day", ParamTy::Text),
];
const SPENDING_PARAMS: &[Param] = &[
    param("account", ParamTy::OptId),
    param("category", ParamTy::Id),
    param("from_day", ParamTy::Text),
    param("to_day", ParamTy::Text),
];
const WINDOW_PARAMS: &[Param] = &[
    param("from_day", ParamTy::Text),
    param("to_day", ParamTy::Text),
];
const MATCH_PROPOSAL_PARAMS: &[Param] =
    &[param("account", ParamTy::Id), param("days", ParamTy::Int)];
const MATCH_CANDIDATE_PARAMS: &[Param] = &[param("hand", ParamTy::Id), param("days", ParamTy::Int)];
const RECURRING_PARAMS: &[Param] = &[
    param("account", ParamTy::Id),
    param("from_day", ParamTy::Day),
    param("to_day", ParamTy::Day),
];

/// Statement rows from the caller's 90-day window; candidates are derived by
/// [`RecurringAccumulator`] and are not stored as member-confirmed facts.
pub const RECURRING_OBSERVATIONS: Read<RecurringObservation> = read(
    ReadDecl {
        name: "money.recurring_observations",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, e.title AS payee, a.currency AS currency, \
                     t.amount_minor AS amount_minor, t.posted_on AS day \
              FROM txn t INDEXED BY txn_by_account_day \
              JOIN entity e ON e.id = t.id \
              JOIN account a ON a.id = t.account_id \
              WHERE t.account_id = :account AND t.entered = 'statement' \
                AND t.status = 'posted' AND e.deleted_at IS NULL \
                AND t.amount_minor < 0 \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND t.posted_on >= :from_day AND t.posted_on <= :to_day \
                AND (:after_day IS NULL OR (t.posted_on, t.id) < (:after_day, :after_id)) \
              ORDER BY t.posted_on DESC, t.id DESC LIMIT :n",
        params: RECURRING_PARAMS,
        reads: &["txn", "transfer"],
        across: &["entity", "account"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("day", "after_day"), desc_id("id", "after_id")],
    },
    RecurringObservation::of,
);

/// Hand-entered and statement rows the vault's matcher considers possible pairs.
pub const MATCH_PROPOSALS: Read<MatchProposalRow> = read(
    ReadDecl {
        name: "money.match_proposals",
        shape: Shape::PagedList,
        sql: centraid_vault::commands::txn::PROPOSAL_HANDS,
        params: MATCH_PROPOSAL_PARAMS,
        reads: &["txn", "txn_match_dismissal"],
        across: &["entity", "account"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("hand_day", "after_day"), asc_id("hand_id", "after_id")],
    },
    MatchProposalRow::of,
);

pub const MATCH_PROPOSAL_COUNT: Read<Count> = read(
    ReadDecl {
        name: "money.match_proposal_count",
        shape: Shape::Aggregate,
        sql: centraid_vault::commands::txn::PROPOSAL_HAND_COUNT,
        params: MATCH_PROPOSAL_PARAMS,
        reads: &["txn", "txn_match_dismissal"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

/// Candidate statement lines for one selected hand line, loaded as pages on demand.
pub const MATCH_CANDIDATES: Read<MatchCandidate> = read(
    ReadDecl {
        name: "money.match_candidates",
        shape: Shape::PagedList,
        sql: centraid_vault::commands::txn::PROPOSAL_CANDIDATES,
        params: MATCH_CANDIDATE_PARAMS,
        reads: &["txn"],
        across: &["entity", "txn_match_dismissal"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("statement_day", "after_day"),
            asc_id("statement_id", "after_id"),
        ],
    },
    MatchCandidate::of,
);

/// The payee's transactions without a category, by the title's own index: what "all of them" files.
pub const PAYEE_UNFILED: Read<PayeeLine> = read(
    ReadDecl {
        name: "money.payee_unfiled",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id, e.created_at AS at, e.edit_version \
              FROM entity e INDEXED BY entity_by_title_nocase \
              CROSS JOIN txn t ON t.id = e.id \
              WHERE e.kind = 'txn' AND e.title = :payee COLLATE NOCASE AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer o WHERE o.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer i WHERE i.inflow_id = t.id) \
                AND (e.created_at, e.id) > (:after_at, :after_id) \
              ORDER BY e.created_at ASC, e.id ASC LIMIT :n",
        params: &[param("payee", ParamTy::Text)],
        reads: &["txn", "txn_split", "transfer"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_int("at", "after_at"), asc_id("id", "after_id")],
    },
    PayeeLine::of,
);

/// What deleting a category would change: its live transactions, those of them that are split,
/// its budgets and its rules.
pub const CATEGORY_USE: Read<CategoryUse> = read(
    ReadDecl {
        name: "money.category_use",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS transactions, \
                     coalesce(sum(EXISTS (SELECT 1 FROM txn_split o \
                       WHERE o.txn_id = s.txn_id AND o.category_id <> :category)), 0) AS split, \
                     (SELECT count(*) FROM budget b WHERE b.category_id = :category) AS budgets, \
                     (SELECT count(*) FROM rule r WHERE r.category_id = :category) AS rules \
              FROM txn_split s INDEXED BY txn_split_by_category \
              CROSS JOIN entity e ON e.id = s.txn_id \
              WHERE s.category_id = :category AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM txn_split p WHERE p.txn_id = s.txn_id \
                      AND p.category_id = :category AND p.position < s.position)",
        params: CATEGORY_PARAM,
        reads: &["txn_split", "budget", "rule"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    CategoryUse::of,
);

/// The category of the payee's latest categorised transaction.
pub const PAYEE_CATEGORY: Read<Option<String>> = read(
    ReadDecl {
        name: "money.payee_category",
        shape: Shape::Aggregate,
        sql: "SELECT s.category_id AS category_id, max(t.posted_on) AS latest \
              FROM entity e INDEXED BY entity_by_title_nocase \
              CROSS JOIN txn t ON t.id = e.id \
              CROSS JOIN txn_split s ON s.txn_id = t.id \
              WHERE e.kind = 'txn' AND e.title = :payee COLLATE NOCASE AND e.deleted_at IS NULL",
        params: &[param("payee", ParamTy::Text)],
        reads: &["txn", "txn_split"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| opt_id(row, "category_id"),
);

pub const REVIEW_UNCATEGORISED_COUNT: Read<Count> = read(
    ReadDecl {
        name: "money.review_uncategorised_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM txn t INDEXED BY txn_by_account_day \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE t.account_id = :account AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer o WHERE o.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer i WHERE i.inflow_id = t.id)",
        params: ACCOUNT_PARAM,
        reads: &["txn", "txn_split", "transfer"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

pub const REVIEW_UNCATEGORISED: Read<ReviewLine> = read(
    ReadDecl {
        name: "money.review_uncategorised",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, e.title AS title, a.currency AS currency, t.posted_on AS posted_on, \
                    t.amount_minor AS amount_minor \
             FROM txn t INDEXED BY txn_by_day \
             CROSS JOIN entity e ON e.id = t.id \
             CROSS JOIN account a ON a.id = t.account_id \
             WHERE e.deleted_at IS NULL \
               AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id) \
               AND NOT EXISTS (SELECT 1 FROM transfer o WHERE o.outflow_id = t.id) \
               AND NOT EXISTS (SELECT 1 FROM transfer i WHERE i.inflow_id = t.id) \
               AND (t.posted_on, t.id) < (:after_day, :after_id) \
             ORDER BY t.posted_on DESC, t.id DESC LIMIT :n",
        params: &[],
        reads: &["txn", "txn_split", "transfer"],
        across: &["entity", "account"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("posted_on", "after_day"), desc_id("id", "after_id")],
    },
    ReviewLine::of,
);

pub const ACCOUNT_LINES: Read<Held> = read(
    ReadDecl {
        name: "money.account_lines",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM txn t JOIN entity e ON e.id = t.id \
              WHERE t.account_id = :account AND e.deleted_at IS NULL",
        params: ACCOUNT_PARAM,
        reads: &["txn"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    lines,
);

/// A category's budget for one month as an assistant preview keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetState {
    pub amount_minor: i64,
    pub carry: bool,
}

impl BudgetState {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            amount_minor: row.get("amount_minor")?,
            carry: row.get("carry")?,
        })
    }
}

pub const BUDGET_STATE: Read<BudgetState> = read(
    ReadDecl {
        name: "money.budget_state",
        shape: Shape::ByKey,
        sql: "SELECT amount_minor, carry FROM budget WHERE category_id = :category AND month = :month AND currency = :currency",
        params: &[
            param("category", ParamTy::Id),
            param("month", ParamTy::Text),
            param("currency", ParamTy::Text),
        ],
        reads: &["budget"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    BudgetState::of,
);

/// An account's checked balance on one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointBalance {
    pub balance_minor: i64,
}

impl CheckpointBalance {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            balance_minor: row.get("balance_minor")?,
        })
    }
}

pub const CHECKPOINT_BALANCE: Read<CheckpointBalance> = read(
    ReadDecl {
        name: "money.checkpoint_balance",
        shape: Shape::ByKey,
        sql: "SELECT balance_minor FROM checkpoint WHERE account_id = :account AND day = :day",
        params: &[param("account", ParamTy::Id), param("day", ParamTy::Day)],
        reads: &["checkpoint"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    CheckpointBalance::of,
);

/// The currency a record is kept in: its account's, whether it names the account or is one of the
/// account's lines, else the vault's.
pub const CURRENCY_OF: Read<VaultCurrency> = read(
    ReadDecl {
        name: "money.currency_of",
        shape: Shape::ByKey,
        sql: "SELECT coalesce((SELECT currency FROM account \
                               WHERE id = coalesce(NULLIF(:account, x''), \
                                                   (SELECT account_id FROM txn WHERE id = NULLIF(:id, x'')), \
                                                   NULLIF(:id, x''))), \
                              (SELECT currency FROM vault WHERE id = 1)) AS currency",
        params: &[
            param("account", ParamTy::OptId),
            param("id", ParamTy::OptId),
        ],
        reads: &["account", "txn"],
        across: &["vault"],
        bound: 1,
        cursor: &[],
    },
    VaultCurrency::of,
);

pub const VAULT_CURRENCY: Read<VaultCurrency> = read(
    ReadDecl {
        name: "money.vault_currency",
        shape: Shape::ByKey,
        sql: "SELECT currency FROM vault WHERE id = 1",
        params: &[],
        reads: &[],
        across: &["vault"],
        bound: 1,
        cursor: &[],
    },
    VaultCurrency::of,
);

pub const ACCOUNTS: Read<AccountSummary> = read(
    ReadDecl {
        name: "money.accounts",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id, e.title AS title, a.type AS account_type, a.currency AS currency, \
                     a.opening_minor AS opening_minor, a.opening_on AS opening_on, \
                     a.on_budget AS on_budget, e.archived_at AS archived_at, e.starred_at AS starred_at \
              FROM entity e INDEXED BY entity_by_title \
              CROSS JOIN account a INDEXED BY sqlite_autoindex_account_1 ON a.id = e.id \
              WHERE e.kind = 'account' AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                AND (e.title, e.id) > (:after_title, :after_id) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n",
        params: &[],
        reads: &["account"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "after_title"), asc_id("id", "after_id")],
    },
    AccountSummary::of,
);

pub const ACCOUNT_IMPORT_REFS: Read<AccountImportRef> = read(
    ReadDecl {
        name: "money.account_import_refs",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS account_id, e.title AS title, a.currency AS currency, \
                     o.ref AS external_ref \
              FROM entity e INDEXED BY entity_by_title \
              CROSS JOIN account a INDEXED BY sqlite_autoindex_account_1 ON a.id = e.id \
              LEFT JOIN origin o INDEXED BY origin_one_per_home \
                ON o.fills = e.id AND o.system = 'statement' \
              WHERE e.kind = 'account' AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                AND (e.title, e.id) > (:after_title, :after_id) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n",
        params: &[],
        reads: &["account"],
        across: &["entity", "origin"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("title", "after_title"),
            asc_id("account_id", "after_id"),
        ],
    },
    AccountImportRef::of,
);

pub const ACCOUNTS_ARCHIVED: Read<AccountSummary> = read(
    ReadDecl {
        name: "money.accounts_archived",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id, e.title AS title, a.type AS account_type, a.currency AS currency, \
                     a.opening_minor AS opening_minor, a.opening_on AS opening_on, \
                     a.on_budget AS on_budget, e.archived_at AS archived_at, e.starred_at AS starred_at \
              FROM entity e INDEXED BY entity_archived \
              CROSS JOIN account a INDEXED BY sqlite_autoindex_account_1 ON a.id = e.id \
              WHERE e.kind = 'account' AND e.deleted_at IS NULL AND e.archived_at IS NOT NULL \
                AND (e.archived_at, e.id) < (:after_at, :after_id) \
              ORDER BY e.archived_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["account"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc_int("archived_at", "after_at"),
            desc_id("id", "after_id"),
        ],
    },
    AccountSummary::of,
);

pub const ACCOUNT_BY_ID: Read<AccountSummary> = read(
    ReadDecl {
        name: "money.account_by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id AS id, entity.title AS title, account.type AS account_type, account.currency AS currency, \
                     account.opening_minor AS opening_minor, account.opening_on AS opening_on, \
                     account.on_budget AS on_budget, entity.archived_at AS archived_at, entity.starred_at AS starred_at \
              FROM entity \
              CROSS JOIN account INDEXED BY sqlite_autoindex_account_1 ON account.id = entity.id \
              WHERE entity.id = :id AND entity.deleted_at IS NULL",
        params: BY_ID_PARAM,
        reads: &["account"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    AccountSummary::of,
);

pub const LOAN: Read<Loan> = read(
    ReadDecl {
        name: "money.loan",
        shape: Shape::Aggregate,
        sql: centraid_vault::commands::loan::STATUS,
        params: &[param("id", ParamTy::Id), param("day", ParamTy::Day)],
        reads: &["account", "txn", "loan_payment"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Loan::of,
);

pub const ACCOUNT_BALANCE: Read<AccountBalance> = read(
    ReadDecl {
        name: "money.account_balance",
        shape: Shape::Aggregate,
        sql: "SELECT COALESCE(SUM(t.amount_minor), 0) AS total_minor, COUNT(*) AS txn_count \
              FROM txn t INDEXED BY txn_by_account_day \
              JOIN entity e ON e.id = t.id \
              WHERE t.account_id = :account AND t.posted_on > :after_day \
                AND t.status = 'posted' AND e.deleted_at IS NULL",
        params: BALANCE_PARAMS,
        reads: &["txn"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    AccountBalance::of,
);

pub const ACCOUNT_LAYOUT: Read<AccountLayout> = read(
    ReadDecl {
        name: "money.account_layout",
        shape: Shape::ByKey,
        sql: "SELECT origin.id AS id, origin.config AS config \
              FROM origin INDEXED BY origin_one_per_home \
              WHERE origin.fills = :account AND origin.system = 'statement'",
        params: ACCOUNT_PARAM,
        reads: &[],
        across: &["origin"],
        bound: 1,
        cursor: &[],
    },
    AccountLayout::of,
);

pub const TXN_ACTIVITY: Read<TxnSummary> = read(
    ReadDecl {
        name: "money.txn_activity",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, e.title AS title, t.account_id AS account_id, \
                     ae.title AS account_title, a.currency AS currency, \
                     t.posted_on AS posted_on, t.amount_minor AS amount_minor, \
                     t.status AS status, t.entered AS entered, t.memo AS memo, \
                     (t.entered='hand' AND (EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.txn_id=t.id AND d.decision='auto') OR EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.other_id=t.id AND d.decision='auto'))) AS expected, \
                     e.starred_at AS starred_at, \
                     (SELECT s.category_id FROM txn_split s WHERE s.txn_id = t.id \
                      ORDER BY s.position LIMIT 1) AS category_id, \
                     (SELECT ce.title FROM txn_split s JOIN entity ce ON ce.id = s.category_id \
                      WHERE s.txn_id = t.id ORDER BY s.position LIMIT 1) AS category_title, \
                     (EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                      OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)) AS transfer \
              FROM txn t INDEXED BY txn_by_day \
              JOIN entity e ON e.id = t.id \
              JOIN account a ON a.id = t.account_id \
              JOIN entity ae ON ae.id = a.id \
              WHERE e.deleted_at IS NULL AND (t.posted_on, t.id) < (:after_day, :after_id) \
              ORDER BY t.posted_on DESC, t.id DESC LIMIT :n",
        params: &[],
        reads: &[
            "money_repeat_day",
            "txn",
            "account",
            "txn_split",
            "transfer",
        ],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("posted_on", "after_day"), desc_id("id", "after_id")],
    },
    TxnSummary::of,
);

/// Activity with every selected filter applied before the bounded date/id page. Empty account
/// and category values mean “all”; booleans are passed as closed integer flags. A category view
/// keeps the established per-transaction sum for that category.
macro_rules! activity_filter {
    ($index:literal, $account:literal) => {
        concat!("SELECT t.id AS id, e.title AS title, t.account_id AS account_id, \
                     ae.title AS account_title, a.currency AS currency, \
                     t.posted_on AS posted_on, \
                     CASE WHEN :category_id <> x'' THEN COALESCE(( \
                         SELECT SUM(s.amount_minor) FROM txn_split s \
                         WHERE s.txn_id = t.id AND s.category_id = :category_id \
                     ), 0) ELSE t.amount_minor END AS amount_minor, \
                     t.status AS status, t.entered AS entered, t.memo AS memo, \
                     (t.entered='hand' AND (EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.txn_id=t.id AND d.decision='auto') OR EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.other_id=t.id AND d.decision='auto'))) AS expected, \
                     e.starred_at AS starred_at, \
                     (SELECT s.category_id FROM txn_split s WHERE s.txn_id = t.id \
                      ORDER BY s.position LIMIT 1) AS category_id, \
                     (SELECT ce.title FROM txn_split s JOIN entity ce ON ce.id = s.category_id \
                      WHERE s.txn_id = t.id ORDER BY s.position LIMIT 1) AS category_title, \
                     (EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                      OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)) AS transfer \
              FROM txn t INDEXED BY ", $index, " \
              JOIN entity e ON e.id = t.id \
              JOIN account a ON a.id = t.account_id \
              JOIN entity ae ON ae.id = a.id \
              WHERE e.deleted_at IS NULL \
                AND t.posted_on >= :from_day AND t.posted_on <= min(:to_day, :after_day) \
                AND ", $account, " \
                AND (:category_id = x'' OR EXISTS ( \
                    SELECT 1 FROM txn_split s \
                    WHERE s.txn_id = t.id AND s.category_id = :category_id \
                )) \
                AND (:pending_only = 0 OR t.status = 'pending') \
                AND (:transfers_only = 0 OR EXISTS ( \
                    SELECT 1 FROM transfer o WHERE o.outflow_id = t.id \
                ) OR EXISTS (SELECT 1 FROM transfer i WHERE i.inflow_id = t.id)) \
                AND (:uncategorized_only = 0 OR NOT EXISTS ( \
                    SELECT 1 FROM txn_split s WHERE s.txn_id = t.id \
                )) \
                AND (t.posted_on, t.id) < (:after_day, :after_id) \
              ORDER BY t.posted_on DESC, t.id DESC LIMIT :n")
    };
}

pub const TXN_ACTIVITY_FILTERED: Read<TxnSummary> = read(
    ReadDecl {
        name: "money.txn_activity_filtered",
        shape: Shape::PagedList,
        sql: activity_filter!(
            "txn_by_day",
            "(:account_id = x'' OR t.account_id = :account_id)"
        ),
        params: FILTERED_ACTIVITY_PARAMS,
        reads: &[
            "money_repeat_day",
            "txn",
            "txn_split",
            "account",
            "transfer",
        ],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("posted_on", "after_day"), desc_id("id", "after_id")],
    },
    TxnSummary::of,
);

pub const ACCOUNT_ACTIVITY_FILTERED: Read<TxnSummary> = read(
    ReadDecl {
        name: "money.account_activity_filtered",
        shape: Shape::PagedList,
        sql: activity_filter!("txn_by_account_day", "t.account_id = :account_id"),
        params: FILTERED_ACTIVITY_PARAMS,
        reads: &[
            "money_repeat_day",
            "txn",
            "txn_split",
            "account",
            "transfer",
        ],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("posted_on", "after_day"), desc_id("id", "after_id")],
    },
    TxnSummary::of,
);

pub const TXN_BY_ACCOUNT: Read<TxnSummary> = read(
    ReadDecl {
        name: "money.txn_by_account",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, e.title AS title, t.account_id AS account_id, \
                     ae.title AS account_title, a.currency AS currency, \
                     t.posted_on AS posted_on, t.amount_minor AS amount_minor, \
                     t.status AS status, t.entered AS entered, t.memo AS memo, \
                     (t.entered='hand' AND (EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.txn_id=t.id AND d.decision='auto') OR EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.other_id=t.id AND d.decision='auto'))) AS expected, \
                     e.starred_at AS starred_at, \
                     (SELECT s.category_id FROM txn_split s WHERE s.txn_id = t.id \
                      ORDER BY s.position LIMIT 1) AS category_id, \
                     (SELECT ce.title FROM txn_split s JOIN entity ce ON ce.id = s.category_id \
                      WHERE s.txn_id = t.id ORDER BY s.position LIMIT 1) AS category_title, \
                     (EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                      OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)) AS transfer \
              FROM txn t INDEXED BY txn_by_account_day \
              JOIN entity e ON e.id = t.id \
              JOIN account a ON a.id = t.account_id \
              JOIN entity ae ON ae.id = a.id \
              WHERE t.account_id = :account AND e.deleted_at IS NULL \
                AND (t.posted_on, t.id) < (:after_day, :after_id) \
              ORDER BY t.posted_on DESC, t.id DESC LIMIT :n",
        params: ACCOUNT_PARAM,
        reads: &[
            "money_repeat_day",
            "txn",
            "account",
            "txn_split",
            "transfer",
        ],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("posted_on", "after_day"), desc_id("id", "after_id")],
    },
    TxnSummary::of,
);

pub const TXN_BY_CATEGORY: Read<TxnSummary> = read(
    ReadDecl {
        name: "money.txn_by_category",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, e.title AS title, t.account_id AS account_id, \
                     ae.title AS account_title, a.currency AS currency, \
                     t.posted_on AS posted_on, SUM(s.amount_minor) AS amount_minor, \
                     t.status AS status, t.entered AS entered, t.memo AS memo, \
                     (t.entered='hand' AND (EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.txn_id=t.id AND d.decision='auto') OR EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.other_id=t.id AND d.decision='auto'))) AS expected, \
                     e.starred_at AS starred_at, \
                     (SELECT s.category_id FROM txn_split s WHERE s.txn_id = t.id \
                      ORDER BY s.position LIMIT 1) AS category_id, \
                     (SELECT ce.title FROM txn_split s JOIN entity ce ON ce.id = s.category_id \
                      WHERE s.txn_id = t.id ORDER BY s.position LIMIT 1) AS category_title, \
                     (EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                      OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)) AS transfer \
              FROM txn_split s INDEXED BY txn_split_by_category \
              JOIN txn t ON t.id = s.txn_id \
              JOIN entity e ON e.id = t.id \
              JOIN account a ON a.id = t.account_id \
              JOIN entity ae ON ae.id = a.id \
              WHERE s.category_id = :category AND e.deleted_at IS NULL \
                AND s.txn_id < :after_id \
              GROUP BY s.txn_id \
              ORDER BY s.txn_id DESC LIMIT :n",
        params: CATEGORY_PARAM,
        reads: &[
            "money_repeat_day",
            "txn_split",
            "txn",
            "account",
            "transfer",
        ],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "after_id")],
    },
    TxnSummary::of,
);

pub const TXN_BY_ID: Read<TxnDetail> = read(
    ReadDecl {
        name: "money.txn_by_id",
        shape: Shape::ByKey,
        sql: "SELECT txn.id AS id, entity.title AS title, txn.account_id AS account_id, \
                     (SELECT title FROM entity WHERE id = account.id) AS account_title, account.currency AS currency, \
                     txn.posted_on AS posted_on, txn.amount_minor AS amount_minor, \
                     txn.status AS status, txn.entered AS entered, txn.memo AS memo, \
                     (txn.entered='hand' AND (EXISTS (SELECT 1 FROM money_repeat_day WHERE money_repeat_day.txn_id=txn.id AND money_repeat_day.decision='auto') OR EXISTS (SELECT 1 FROM money_repeat_day WHERE money_repeat_day.other_id=txn.id AND money_repeat_day.decision='auto'))) AS expected, \
                     txn.check_number AS check_number, txn.value_date AS value_date, \
                     txn.original_amount_minor AS original_amount_minor, \
                     txn.original_currency AS original_currency, \
                     entity.starred_at AS starred_at, entity.arrived_via AS arrived_via, \
                     entity.arrived_label AS arrived_label, entity.updated_at AS updated_at \
              FROM txn \
              JOIN entity ON entity.id = txn.id \
              JOIN account ON account.id = txn.account_id \
              WHERE txn.id = :id AND entity.deleted_at IS NULL",
        params: BY_ID_PARAM,
        reads: &["money_repeat_day", "txn", "account"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    TxnDetail::of,
);

/// IDs already imported for this account, restricted to a batch from the current statement.
pub const STATEMENT_KNOWN: Read<String> = read(
    ReadDecl {
        name: "money.statement_known",
        shape: Shape::BoundedChild,
        sql: "SELECT DISTINCT s.external_id \
              FROM origin o INDEXED BY origin_one_per_home \
              CROSS JOIN source s INDEXED BY source_key ON s.origin_id = o.id \
              WHERE o.fills = :account AND o.system = 'statement' \
                AND s.external_id IN (:id0, :id1, :id2, :id3, :id4, :id5, :id6, :id7, \
                                      :id8, :id9, :id10, :id11, :id12, :id13, :id14, :id15) LIMIT 17",
        params: &[
            param("account", ParamTy::Id),
            param("id0", ParamTy::Text),
            param("id1", ParamTy::Text),
            param("id2", ParamTy::Text),
            param("id3", ParamTy::Text),
            param("id4", ParamTy::Text),
            param("id5", ParamTy::Text),
            param("id6", ParamTy::Text),
            param("id7", ParamTy::Text),
            param("id8", ParamTy::Text),
            param("id9", ParamTy::Text),
            param("id10", ParamTy::Text),
            param("id11", ParamTy::Text),
            param("id12", ParamTy::Text),
            param("id13", ParamTy::Text),
            param("id14", ParamTy::Text),
            param("id15", ParamTy::Text),
        ],
        reads: &["source"],
        across: &["origin"],
        bound: 16,
        cursor: &[],
    },
    |row| row.get("external_id"),
);

/// Every account in use beside [`STATEMENT_SAMPLE`] lines of a statement file, so a file finds the
/// account it belongs to.
pub const STATEMENT_HOMES: Read<StatementHome> = read(
    ReadDecl {
        name: "money.statement_homes",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS account_id, e.title AS title, o.config AS layout, \
                     (SELECT COUNT(*) FROM source s INDEXED BY source_key \
                      WHERE s.origin_id = o.id \
                        AND s.external_id IN (:id0, :id1, :id2, :id3, :id4, :id5, :id6, :id7)) AS held \
              FROM entity e INDEXED BY entity_by_title \
              CROSS JOIN origin o INDEXED BY origin_one_per_home \
                ON o.fills = e.id AND o.system = 'statement' \
              WHERE e.kind = 'account' AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                AND (e.title, e.id) > (:after_title, :after_id) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n",
        params: &[
            param("id0", ParamTy::Text),
            param("id1", ParamTy::Text),
            param("id2", ParamTy::Text),
            param("id3", ParamTy::Text),
            param("id4", ParamTy::Text),
            param("id5", ParamTy::Text),
            param("id6", ParamTy::Text),
            param("id7", ParamTy::Text),
        ],
        reads: &["source"],
        across: &["entity", "origin"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("title", "after_title"),
            asc_id("account_id", "after_id"),
        ],
    },
    StatementHome::of,
);

/// How many lines of a file [`STATEMENT_HOMES`] looks for.
pub const STATEMENT_SAMPLE: usize = 8;

pub const TXN_SPLITS: Read<TxnSplit> = read(
    ReadDecl {
        name: "money.txn_splits",
        shape: Shape::BoundedChild,
        sql: "SELECT s.txn_id AS txn_id, s.position AS position, s.category_id AS category_id, \
                     ce.title AS category_title, s.amount_minor AS amount_minor, s.memo AS memo \
              FROM txn_split s \
              JOIN entity ce ON ce.id = s.category_id \
              WHERE s.txn_id = :txn \
              ORDER BY s.position ASC LIMIT 51",
        params: TXN_PARAM,
        reads: &["txn_split"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    TxnSplit::of,
);

pub const TXN_SOURCES: Read<TxnSource> = read(
    ReadDecl {
        name: "money.txn_sources",
        shape: Shape::BoundedChild,
        sql: "SELECT s.id AS id, s.stated_title AS stated_title, s.stated AS stated, s.seen_at AS seen_at \
              FROM source s INDEXED BY source_by_entity \
              WHERE s.entity_id = :txn \
              LIMIT 11",
        params: TXN_PARAM,
        reads: &[],
        across: &["source"],
        bound: 10,
        cursor: &[],
    },
    TxnSource::of,
);

pub const TXN_TRANSFER: Read<TransferPair> = read(
    ReadDecl {
        name: "money.txn_transfer",
        shape: Shape::BoundedChild,
        sql: "SELECT ta.id AS a_id, tb.id AS b_id, \
                     ea.title AS a_title, eb.title AS b_title, \
                     na.title AS a_account, nb.title AS b_account, \
                     ta.amount_minor AS a_minor, tb.amount_minor AS b_minor, \
                     aa.currency AS a_currency, ab.currency AS b_currency, \
                     ta.posted_on AS a_day, tb.posted_on AS b_day \
              FROM ( \
                  SELECT outflow_id, inflow_id FROM transfer WHERE outflow_id = :txn \
                  UNION ALL \
                  SELECT outflow_id, inflow_id FROM transfer WHERE inflow_id = :txn \
              ) tr \
              CROSS JOIN txn ta ON ta.id = tr.outflow_id \
              CROSS JOIN txn tb ON tb.id = tr.inflow_id \
              CROSS JOIN entity ea ON ea.id = ta.id CROSS JOIN account aa ON aa.id = ta.account_id \
              CROSS JOIN entity eb ON eb.id = tb.id CROSS JOIN account ab ON ab.id = tb.account_id \
              CROSS JOIN entity na ON na.id = aa.id CROSS JOIN entity nb ON nb.id = ab.id \
              WHERE ea.deleted_at IS NULL AND eb.deleted_at IS NULL \
              LIMIT 3",
        params: TXN_PARAM,
        reads: &["transfer", "txn", "account"],
        across: &["entity"],
        bound: 2,
        cursor: &[],
    },
    TransferPair::of,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferSide {
    pub id: String,
    pub title: String,
    pub account_title: String,
    pub posted_on: String,
    pub amount_minor: i64,
    pub currency: String,
}

impl TransferSide {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            account_title: row.get("account_title")?,
            posted_on: row.get("posted_on")?,
            amount_minor: row.get("amount_minor")?,
            currency: row.get("currency")?,
        })
    }
}

/// The same money the other way in the member's other accounts, not yet part of a transfer.
pub const TRANSFER_SIDES: Read<TransferSide> = read(
    ReadDecl {
        name: "money.transfer_sides",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, e.title AS title, ae.title AS account_title, \
                     t.posted_on AS posted_on, t.amount_minor AS amount_minor, a.currency AS currency \
              FROM txn own \
              CROSS JOIN account oa ON oa.id = own.account_id \
              CROSS JOIN txn t INDEXED BY txn_by_day \
                ON t.amount_minor = -own.amount_minor AND t.account_id <> own.account_id \
              CROSS JOIN account a ON a.id = t.account_id AND a.currency = oa.currency \
              CROSS JOIN entity ae ON ae.id = a.id \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE own.id = :txn AND own.amount_minor <> 0 \
                AND (t.posted_on, t.id) > (:after_day, :after_id) \
                AND e.deleted_at IS NULL AND ae.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id) \
              ORDER BY t.posted_on ASC, t.id ASC LIMIT :n",
        params: TXN_PARAM,
        reads: &["txn", "account", "transfer"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("posted_on", "after_day"), asc_id("id", "after_id")],
    },
    TransferSide::of,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryAmount {
    pub category: String,
    pub currency: String,
    pub total_minor: i64,
}

pub const CATEGORY_AMOUNTS: Read<CategoryAmount> = read(
    ReadDecl {
        name: "money.category_amounts",
        shape: Shape::PagedList,
        sql: "SELECT t.posted_on, t.id, s.category_id, a.currency, \
                     SUM(s.amount_minor) AS total_minor, COUNT(*) AS line_count \
              FROM txn t INDEXED BY txn_by_day \
              CROSS JOIN txn_split s INDEXED BY split_by_txn_category ON s.txn_id = t.id \
              CROSS JOIN account a ON a.id = t.account_id \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE t.posted_on >= :from_day AND t.posted_on <= :to_day \
                AND (t.posted_on, t.id) >= (:day, :txn) \
                AND (t.posted_on, t.id, s.category_id) > (:day, :txn, :cat) \
                AND (:account = x'' OR t.account_id = :account) \
                AND t.status = 'posted' AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id) \
              GROUP BY t.posted_on, t.id, s.category_id \
              ORDER BY t.posted_on, t.id, s.category_id LIMIT :n",
        params: &[
            param("account", ParamTy::OptId),
            param("from_day", ParamTy::Text),
            param("to_day", ParamTy::Text),
        ],
        reads: &["txn", "txn_split", "account", "transfer"],
        across: &["entity"],
        bound: crate::read::MAX_PAGE,
        cursor: &[
            asc("posted_on", "day"),
            asc_id("id", "txn"),
            asc_id("category_id", "cat"),
        ],
    },
    |row| {
        Ok(CategoryAmount {
            category: id(row, "category_id")?,
            currency: row.get("currency")?,
            total_minor: row.get("total_minor")?,
        })
    },
);

pub const SPENDING_BY_CATEGORY: Read<SpendingTotal> = read(
    ReadDecl {
        name: "money.spending_by_category",
        shape: Shape::PagedList,
        sql: "SELECT a.currency AS currency, SUM(s.amount_minor) AS total_minor, COUNT(*) AS line_count \
              FROM account a INDEXED BY account_by_currency \
              CROSS JOIN txn_split s INDEXED BY txn_split_by_category \
              CROSS JOIN txn t ON t.id = s.txn_id \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE a.currency > :after_currency AND s.category_id = :category \
                AND t.account_id = a.id AND (:account = x'' OR a.id = :account) \
                AND t.posted_on >= :from_day AND t.posted_on <= :to_day \
                AND t.status = 'posted' \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id) \
                AND e.deleted_at IS NULL \
              GROUP BY a.currency ORDER BY a.currency ASC LIMIT :n",
        params: SPENDING_PARAMS,
        reads: &["txn_split", "txn", "account", "transfer"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("currency", "after_currency")],
    },
    SpendingTotal::of,
);

pub const MONTHLY_CATEGORY: Read<SpendingTotal> = read(
    ReadDecl {
        name: "money.monthly_category",
        shape: Shape::PagedList,
        sql: "SELECT a.currency AS currency, SUM(s.amount_minor) AS total_minor, COUNT(*) AS line_count \
              FROM account a INDEXED BY account_by_currency \
              CROSS JOIN txn t INDEXED BY txn_by_account_day ON t.account_id = a.id \
              CROSS JOIN txn_split s INDEXED BY txn_split_by_category ON s.txn_id = t.id \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE a.currency > :after_currency AND s.category_id = :category \
                AND (:account = x'' OR a.id = :account) \
                AND t.posted_on >= :from_day AND t.posted_on <= :to_day \
                AND t.status = 'posted' \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id) \
                AND e.deleted_at IS NULL \
              GROUP BY a.currency ORDER BY a.currency ASC LIMIT :n",
        params: SPENDING_PARAMS,
        reads: &["txn_split", "txn", "account", "transfer"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("currency", "after_currency")],
    },
    SpendingTotal::of,
);

/// Posted expenses without any category split, kept separate from category totals.
pub const SPENDING_UNCATEGORIZED: Read<SpendingTotal> = read(
    ReadDecl {
        name: "money.spending_uncategorized",
        shape: Shape::PagedList,
        sql: "SELECT a.currency AS currency, SUM(t.amount_minor) AS total_minor, COUNT(*) AS line_count \
              FROM account a INDEXED BY account_by_currency \
              CROSS JOIN txn t INDEXED BY txn_by_account_day ON t.account_id = a.id \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE a.currency > :after_currency AND t.posted_on >= :from_day AND t.posted_on <= :to_day \
                AND (:account = x'' OR a.id = :account) \
                AND t.status = 'posted' AND t.amount_minor < 0 \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id) \
              GROUP BY a.currency ORDER BY a.currency ASC LIMIT :n",
        params: SPENDING_WINDOW_PARAMS,
        reads: &["txn", "account", "txn_split", "transfer"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("currency", "after_currency")],
    },
    SpendingTotal::of,
);

pub const CASHFLOW_WINDOW: Read<CashflowTotal> = read(
    ReadDecl {
        name: "money.cashflow_window",
        shape: Shape::PagedList,
        sql: "SELECT a.currency AS currency, \
                     COALESCE(SUM(CASE WHEN t.amount_minor > 0 THEN t.amount_minor ELSE 0 END), 0) AS inflow_minor, \
                     COALESCE(SUM(CASE WHEN t.amount_minor < 0 THEN -t.amount_minor ELSE 0 END), 0) AS outflow_minor, \
                     COUNT(*) AS line_count \
              FROM account a INDEXED BY account_by_currency \
              CROSS JOIN txn t INDEXED BY txn_by_account_day ON t.account_id = a.id \
              CROSS JOIN entity e ON e.id = t.id \
              WHERE a.currency > :after_currency AND t.posted_on >= :from_day AND t.posted_on <= :to_day \
                AND t.status = 'posted' \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id) \
                AND e.deleted_at IS NULL \
              GROUP BY a.currency ORDER BY a.currency ASC LIMIT :n",
        params: WINDOW_PARAMS,
        reads: &["txn", "account", "transfer"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("currency", "after_currency")],
    },
    CashflowTotal::of,
);

pub const CURRENCIES: Read<CurrencyCode> = read(
    ReadDecl {
        name: "money.currencies",
        shape: Shape::PagedList,
        sql: "SELECT a.currency AS currency, COUNT(t.id) AS line_count \
              FROM account a INDEXED BY account_by_currency \
              CROSS JOIN entity e ON e.id = a.id \
              LEFT JOIN txn t INDEXED BY txn_by_account_day \
                ON t.account_id = a.id AND t.posted_on >= :from_day \
              WHERE a.currency > :after_currency AND e.deleted_at IS NULL \
              GROUP BY a.currency ORDER BY a.currency ASC LIMIT :n",
        params: &[param("from_day", ParamTy::Text)],
        reads: &["account", "txn"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("currency", "after_currency")],
    },
    CurrencyCode::of,
);

pub const BUDGETS_FOR_MONTH: Read<BudgetRow> = read(
    ReadDecl {
        name: "money.budgets_for_month",
        shape: Shape::PagedList,
        sql: "SELECT b.category_id AS category_id, ce.title AS category_title, \
                     b.month AS month, b.currency AS currency, b.amount_minor AS amount_minor, b.carry AS carry \
              FROM budget b INDEXED BY budget_by_month \
              JOIN entity ce ON ce.id = b.category_id \
              WHERE b.month = :month AND ce.deleted_at IS NULL \
                AND (b.category_id, b.currency) > (:after_category, :after_currency) \
              ORDER BY b.category_id ASC, b.currency ASC LIMIT :n",
        params: MONTH_PARAM,
        reads: &["budget"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc_id("category_id", "after_category"),
            asc("currency", "after_currency"),
        ],
    },
    BudgetRow::of,
);

pub const BUDGET_CONFLICTS: Read<BudgetConflict> = read(
    ReadDecl {
        name: "money.budget_conflicts",
        shape: Shape::PagedList,
        sql: "SELECT source.month AS month, source.currency AS currency, \
                     source.amount_minor AS source_amount_minor, source.carry AS source_carry, \
                     destination.amount_minor AS destination_amount_minor, destination.carry AS destination_carry \
              FROM budget source INDEXED BY sqlite_autoindex_budget_1 \
              JOIN budget destination ON destination.month = source.month \
                AND destination.category_id = :destination \
                AND destination.currency = source.currency \
              JOIN entity se ON se.id = source.category_id \
              JOIN entity de ON de.id = destination.category_id \
              WHERE source.category_id = :source \
                AND (source.month, source.currency) > (:after_month, :after_currency) \
                AND se.deleted_at IS NULL AND de.deleted_at IS NULL \
              ORDER BY source.month ASC, source.currency ASC LIMIT :n",
        params: BUDGET_CONFLICT_PARAMS,
        reads: &["budget"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("month", "after_month"),
            asc("currency", "after_currency"),
        ],
    },
    BudgetConflict::of,
);

pub const CATEGORIES: Read<CategoryRow> = read(
    ReadDecl {
        name: "money.categories",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id, e.title AS title, e.parent_id AS parent_id \
              FROM entity e INDEXED BY entity_by_title \
              LEFT JOIN grouping c ON c.id = e.id \
              WHERE e.kind = 'category' AND e.deleted_at IS NULL \
                AND (e.title, e.id) > (:after_title, :after_id) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n",
        params: &[],
        reads: &[],
        across: &["entity", "grouping"],
        bound: 200,
        cursor: &[asc("title", "after_title"), asc_id("id", "after_id")],
    },
    CategoryRow::of,
);

pub const CATEGORY_BY_ID: Read<CategoryRow> = read(
    ReadDecl {
        name: "money.category_by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id AS id, entity.title AS title, entity.parent_id AS parent_id \
              FROM entity JOIN grouping ON grouping.id = entity.id \
              WHERE entity.id = :id AND entity.kind = 'category' AND entity.deleted_at IS NULL",
        params: BY_ID_PARAM,
        reads: &[],
        across: &["entity", "grouping"],
        bound: 1,
        cursor: &[],
    },
    CategoryRow::of,
);

pub const RULES_BY_CATEGORY: Read<RuleRow> = read(
    ReadDecl {
        name: "money.rules_by_category",
        shape: Shape::BoundedChild,
        sql: "SELECT r.id AS id, r.scope AS scope, r.enabled AS enabled, r.account_id AS account_id, \
                     r.match_mode AS match_mode, r.match_text AS match_text, \
                     r.amount_currency, r.min_minor AS min_minor, r.max_minor AS max_minor, \
                     r.display_name AS display_name, r.category_id AS category_id, \
                     ce.title AS category_title, r.action_json AS action_json, r.position AS position \
              FROM rule r INDEXED BY rule_by_category \
              JOIN entity ce ON ce.id = r.category_id \
              WHERE r.category_id = :category AND ce.deleted_at IS NULL \
              LIMIT 101",
        params: CATEGORY_PARAM,
        reads: &["rule"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    RuleRow::of,
);

pub const RULES_BY_SCOPE: Read<RuleRow> = read(
    ReadDecl {
        name: "money.rules_by_scope",
        shape: Shape::BoundedChild,
        sql: "SELECT r.id AS id, r.scope AS scope, r.enabled AS enabled, r.account_id AS account_id, \
                     r.match_mode AS match_mode, r.match_text AS match_text, \
                     r.amount_currency, r.min_minor AS min_minor, r.max_minor AS max_minor, \
                     r.display_name AS display_name, r.category_id AS category_id, \
                     ce.title AS category_title, r.action_json AS action_json, r.position AS position \
              FROM rule r INDEXED BY rule_by_scope \
              LEFT JOIN entity ce ON ce.id = r.category_id AND ce.deleted_at IS NULL \
              WHERE r.scope = :scope \
              LIMIT 101",
        params: &[param("scope", ParamTy::Text)],
        reads: &["rule"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    RuleRow::of,
);

pub const RULE_BY_ID: Read<RuleRow> = read(
    ReadDecl {
        name: "money.rule_by_id",
        shape: Shape::ByKey,
        sql: "SELECT rule.id AS id, rule.scope AS scope, rule.enabled AS enabled, rule.account_id AS account_id, \
                     rule.match_mode AS match_mode, rule.match_text AS match_text, \
                     rule.amount_currency, rule.min_minor AS min_minor, rule.max_minor AS max_minor, \
                     rule.display_name AS display_name, rule.category_id AS category_id, \
                     (SELECT entity.title FROM entity WHERE entity.id = rule.category_id AND entity.deleted_at IS NULL) AS category_title, \
                     rule.action_json AS action_json, rule.position AS position \
              FROM rule \
              WHERE rule.id = :id",
        params: BY_ID_PARAM,
        reads: &["rule"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    RuleRow::of,
);

pub const CHECKPOINTS: Read<CheckpointRow> = read(
    ReadDecl {
        name: "money.checkpoints",
        shape: Shape::BoundedChild,
        sql: "SELECT c.account_id AS account_id, c.day AS day, c.balance_minor AS balance_minor \
              FROM checkpoint c \
              WHERE c.account_id = :account \
              ORDER BY c.day DESC LIMIT 101",
        params: ACCOUNT_PARAM,
        reads: &["checkpoint"],
        across: &[],
        bound: 100,
        cursor: &[],
    },
    CheckpointRow::of,
);

pub const MATCH_DISMISSALS: Read<MatchDismissalRow> = read(
    ReadDecl {
        name: "money.match_dismissals",
        shape: Shape::PagedList,
        sql: "SELECT d.hand_id AS hand_id, d.statement_id AS statement_id, \
                     eh.title AS hand_title, es.title AS statement_title, \
                     th.posted_on AS hand_day, ts.posted_on AS statement_day, \
                     th.amount_minor AS amount_minor, a.currency AS currency \
              FROM txn_match_dismissal d INDEXED BY txn_match_dismissal_by_statement \
              CROSS JOIN txn th ON th.id = d.hand_id JOIN entity eh ON eh.id = d.hand_id \
              JOIN txn ts ON ts.id = d.statement_id JOIN entity es ON es.id = d.statement_id \
              JOIN account a ON a.id = th.account_id \
              WHERE eh.deleted_at IS NULL AND es.deleted_at IS NULL \
                AND (d.statement_id, d.hand_id) < (:after_stmt, :after_hand) \
              ORDER BY d.statement_id DESC, d.hand_id DESC LIMIT :n",
        params: &[],
        reads: &["txn_match_dismissal", "txn", "account"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc_id("statement_id", "after_stmt"),
            desc_id("hand_id", "after_hand"),
        ],
    },
    MatchDismissalRow::of,
);

pub const LINKED: Read<Id> = read(
    ReadDecl {
        name: "money.linked",
        shape: Shape::BoundedChild,
        sql: "SELECT x.to_id AS id FROM edge x \
              WHERE x.from_id = :id AND x.rel = 'linked' \
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = x.to_id AND e.deleted_at IS NULL) \
              ORDER BY x.to_id LIMIT 51",
        params: BY_ID_PARAM,
        reads: &[],
        across: &["edge", "entity"],
        bound: 50,
        cursor: &[],
    },
    Id::of,
);

pub const MENTIONED_IN: Read<Titled> = read(
    ReadDecl {
        name: "money.mentioned_in",
        shape: Shape::BoundedChild,
        sql: "SELECT m.source_id AS id, e.title AS title \
              FROM mention_match m INDEXED BY match_by_target CROSS JOIN mention t ON t.token_id=m.token_id CROSS JOIN entity e ON e.id = m.source_id \
              WHERE m.target_id = :id AND t.token_index IS NOT NULL AND e.deleted_at IS NULL \
              ORDER BY m.source_id DESC LIMIT 21",
        params: BY_ID_PARAM,
        reads: &[],
        across: &["mention", "mention_match", "entity"],
        bound: 20,
        cursor: &[],
    },
    Titled::of,
);

pub const REVISIONS_COUNT: Read<Count> = read(
    ReadDecl {
        name: "money.revisions_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM revision WHERE entity_id = :id",
        params: BY_ID_PARAM,
        reads: &[],
        across: &["revision"],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

pub const ENTITY_REF: Read<EntityRef> = read(
    ReadDecl {
        name: "money.entity_ref",
        shape: Shape::ByKey,
        sql: "SELECT id, kind, title FROM entity WHERE id = :id AND deleted_at IS NULL",
        params: BY_ID_PARAM,
        reads: &[],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    EntityRef::of,
);

// The action, the deadline and the total on the confirmation must agree.
macro_rules! protected_account {
    () => {
        "CASE WHEN t.kind = 'account' THEN EXISTS (SELECT 1 FROM txn x \
         JOIN entity e ON e.id = x.id WHERE x.account_id = t.id AND e.deleted_at IS NULL) ELSE 0 END"
    };
}
pub(crate) use protected_account;

pub const TRASH: Read<Trashed> =
    trash!(@read "money.trash", "'account', 'txn', 'goal'", "t.title", protected_account!(), "txn");

pub const PROTECTED_ACCOUNTS: Read<Count> = read(
    ReadDecl {
        name: "money.protected_accounts",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT count(*) AS count FROM entity t INDEXED BY entity_trashed \
             WHERE t.deleted_at IS NOT NULL AND t.trashed_by IS NULL AND t.kind = 'account' AND ",
            protected_account!()
        ),
        params: &[],
        reads: &["txn"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

pub const READS: &[ReadDecl] = &[
    repeats::REPEATS.decl,
    repeats::REPEAT_DUE.decl,
    repeats::REPEAT_BY_ID.decl,
    repeats::REPEAT_OF_TXN.decl,
    coming_up::COMING_UP.decl,
    ACCOUNT_LINES.decl,
    PROTECTED_ACCOUNTS.decl,
    PAYEE_CATEGORY.decl,
    PAYEE_UNFILED.decl,
    CATEGORY_USE.decl,
    REVIEW_UNCATEGORISED_COUNT.decl,
    REVIEW_UNCATEGORISED.decl,
    VAULT_CURRENCY.decl,
    CURRENCY_OF.decl,
    BUDGET_STATE.decl,
    CHECKPOINT_BALANCE.decl,
    ACCOUNTS.decl,
    ACCOUNT_IMPORT_REFS.decl,
    STATEMENT_KNOWN.decl,
    STATEMENT_HOMES.decl,
    ACCOUNTS_ARCHIVED.decl,
    ACCOUNT_BY_ID.decl,
    ACCOUNT_BALANCE.decl,
    LOAN.decl,
    ACCOUNT_LAYOUT.decl,
    TXN_ACTIVITY.decl,
    TXN_ACTIVITY_FILTERED.decl,
    ACCOUNT_ACTIVITY_FILTERED.decl,
    TXN_BY_ACCOUNT.decl,
    TXN_BY_CATEGORY.decl,
    TXN_BY_ID.decl,
    TXN_SPLITS.decl,
    TXN_SOURCES.decl,
    TXN_TRANSFER.decl,
    TRANSFER_SIDES.decl,
    SPENDING_BY_CATEGORY.decl,
    CATEGORY_AMOUNTS.decl,
    report::OVERVIEW.decl,
    report::CATEGORY.decl,
    MONTHLY_CATEGORY.decl,
    SPENDING_UNCATEGORIZED.decl,
    CASHFLOW_WINDOW.decl,
    CURRENCIES.decl,
    BUDGETS_FOR_MONTH.decl,
    BUDGET_CONFLICTS.decl,
    CATEGORIES.decl,
    CATEGORY_BY_ID.decl,
    RULES_BY_CATEGORY.decl,
    RULES_BY_SCOPE.decl,
    RULE_BY_ID.decl,
    CHECKPOINTS.decl,
    MATCH_PROPOSALS.decl,
    MATCH_PROPOSAL_COUNT.decl,
    RECURRING_OBSERVATIONS.decl,
    MATCH_DISMISSALS.decl,
    LINKED.decl,
    MENTIONED_IN.decl,
    REVISIONS_COUNT.decl,
    ENTITY_REF.decl,
    goals::GOALS.decl,
    goals::ENTRIES.decl,
    goals::HELD.decl,
    TRASH.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        "goal",
        "money",
        "goal",
        "goals",
        Trash::Listed("money.trash"),
    )
    .sits_in(&["account"])
    .not_top()
    .exports(Export::Within("txn"))
    .shares(Share::Never("a savings goal stays on the phone")),
    KindDecl::new(
        "account",
        "money",
        "account",
        "accounts",
        Trash::Listed("money.trash"),
    )
    .holds(
        &["txn", "goal"],
        &["money.account_lines", "entity.held_counts"],
    )
    .footers(&[Footer::Linked, Footer::MentionedIn])
    .exports(Export::Within("txn"))
    .shares(Share::Never("an account's balances stay on the phone")),
    KindDecl::new(
        "txn",
        "money",
        "transaction",
        "transactions",
        Trash::Listed("money.trash"),
    )
    .takes_captures()
    .holds(&["photo", "document"], &["entity.held_counts"])
    .footers(&[
        Footer::Attachments,
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
        Footer::Says,
    ])
    .exports(Export::File {
        header: "centraid.money.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        "category",
        "money",
        "category",
        "categories",
        Trash::Purged("a category is purged outright; its lines are filed under its group"),
    )
    .sits_in(&["category"]),
];

#[cfg(test)]
mod recurrence_tests {
    use super::*;

    fn observation(
        payee: &str,
        currency: &str,
        amount_minor: i64,
        day: &str,
    ) -> RecurringObservation {
        RecurringObservation {
            id: day.to_owned(),
            payee: payee.to_owned(),
            currency: currency.to_owned(),
            amount_minor,
            day: day.to_owned(),
        }
    }

    #[test]
    fn recurrence_candidates_are_derived_from_three_weekly_or_monthly_occurrences() {
        let rows = [
            observation("  ACME   Cloud ", "USD", -1200, "2026-01-01"),
            observation("Acme Cloud", "USD", -1200, "2026-01-08"),
            observation("acme cloud", "USD", -1200, "2026-01-15"),
            observation("Transit", "EUR", -890, "2026-01-01"),
            observation("Transit", "EUR", -890, "2026-01-31"),
            observation("Transit", "EUR", -890, "2026-03-02"),
            observation("Salary", "USD", 250_000, "2026-01-01"),
            observation("Salary", "USD", 250_000, "2026-01-08"),
            observation("Salary", "USD", 250_000, "2026-01-15"),
            observation("Zero transfer", "USD", 0, "2026-01-01"),
            observation("Zero transfer", "USD", 0, "2026-01-08"),
            observation("Zero transfer", "USD", 0, "2026-01-15"),
        ];
        let mut rows = rows.to_vec();
        rows.sort_by(|a, b| b.day.cmp(&a.day));
        let mut accumulator = RecurringAccumulator::default();
        accumulator.push_page(&rows);
        let candidates = accumulator.candidates();
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].normalized_payee, "acme cloud");
        assert_eq!(candidates[0].display_payee, "acme cloud");
        assert_eq!(candidates[0].occurrences, 3);
        assert_eq!(candidates[0].cadence, RecurringCadence::Weekly);
        assert_eq!(candidates[1].normalized_payee, "transit");
        assert_eq!(candidates[1].display_payee, "Transit");
        assert_eq!(candidates[1].cadence, RecurringCadence::Monthly);
    }

    #[test]
    fn recurrence_requires_three_observations_and_a_regular_cadence_within_90_days() {
        let rows = [
            observation("Gym", "USD", -5000, "2026-01-01"),
            observation("Gym", "USD", -5000, "2026-01-08"),
            observation("Gym", "USD", -6000, "2026-01-15"),
            observation("News", "USD", -1000, "2026-01-01"),
            observation("News", "USD", -1000, "2026-01-08"),
            observation("News", "USD", -1000, "2026-01-30"),
            observation("Cloud", "USD", -900, "2026-01-01"),
            observation("Cloud", "USD", -900, "2026-01-08"),
            observation("Yearly", "USD", -300, "2026-01-01"),
            observation("Yearly", "USD", -300, "2026-02-01"),
            observation("Yearly", "USD", -300, "2026-03-03"),
            observation("Yearly", "USD", -300, "2026-04-02"),
            observation("Yearly", "USD", -300, "2026-05-02"),
        ];
        let mut rows = rows.to_vec();
        rows.sort_by(|a, b| b.day.cmp(&a.day));
        let mut accumulator = RecurringAccumulator::default();
        accumulator.push_page(&rows);
        assert!(accumulator.candidates().is_empty());
    }

    #[test]
    fn recurrence_accumulator_keeps_a_candidate_across_read_page_boundary() {
        let mut rows: Vec<_> = (0..199)
            .map(|index| observation(&format!("One-off {index}"), "USD", -100, "2026-01-14"))
            .collect();
        rows.extend([
            observation("Weekly", "USD", -700, "2026-01-15"),
            observation("Weekly", "USD", -700, "2026-01-08"),
            observation("Weekly", "USD", -700, "2026-01-01"),
        ]);
        rows.sort_by(|a, b| b.day.cmp(&a.day));
        assert_eq!(rows.len(), 202);
        let mut accumulator = RecurringAccumulator::default();
        accumulator.push_page(&rows[..200]);
        accumulator.push_page(&rows[200..]);
        let candidates = accumulator.candidates();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].normalized_payee, "weekly");
        assert_eq!(candidates[0].display_payee, "Weekly");
        assert_eq!(candidates[0].occurrences, 3);
        assert_eq!(candidates[0].first_day, "2026-01-01");
        assert_eq!(candidates[0].last_day, "2026-01-15");
    }
}
