//! A line of an account's ledger: entered by hand or stated by a bank, with its categories in one
//! place ([#1214](https://github.com/srikanth235/centraid/issues/1214), E1 to E4).
//!
//! - **There is no `void`** (E1): a wrong line is trashed like any item, and `entity.trash` is the
//!   verb.
//! - **A line is entered** from a `statement` or by `hand`, on ANY account, and has a `memo` (E2).
//!   Every field of either is the member's to edit; a statement line keeps what its bank last said
//!   in `source.stated`, so a re-import keeps the member's edits and shows the bank's figure beside
//!   them. When a statement arrives the hand lines it seems to match are PROPOSED
//!   ([`proposed_matches`]) and nothing merges until the member confirms (`txn.confirm_match`):
//!   then the statement's amount and day win, the hand line's categories and memo carry over, and
//!   the hand line becomes the statement line (the one change of `entered` the table allows). A
//!   pair the member says is not the same money is dismissed (`txn.dismiss_match`) and kept, so it
//!   is not proposed again.
//! - **A line's categories are `txn_split`** (E3): one part for an ordinary line, several for a
//!   split, none for an uncategorised one, and every report reads that one table. **The parts add
//!   up to the line's amount.** No row-level constraint can say so, so the commit guard says it
//!   once, for every line a commit touched ([`check_split_sums`]), whichever path wrote it.
//! - **A transfer** pairs the two halves of one movement of the member's own money, in one currency
//!   or two (E4). The pair goes with either half, and a line is in at most one.
//! - **The amount is signed: money out is negative.** A line has no currency of its own: it is the
//!   account's, and a foreign purchase keeps what was charged in `original_*`.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value as Json, json};

use crate::commands::entity::{self, STALE_GUARD, with_rev};
use crate::commands::money::{self, Flow, fileable, is_day, is_free, is_live, unless};
use crate::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, Risk, arrival,
};
use crate::error::{Result, VaultError};
use crate::model::Kind;

/// The most lines one `txn.categorize` names.
pub const CATEGORIZE_MAX: usize = 2_000;

/// How many days apart a hand line and a statement line may be and still be proposed as one.
pub const MATCH_DAYS: i64 = 3;

// ---------------------------------------------------------------------------
// A line and its parts
// ---------------------------------------------------------------------------

/// A live line, as a command reads it.
struct Line {
    edit_version: i64,
    account_id: String,
    currency: String,
    amount_minor: i64,
    entered: String,
    parts: i64,
    in_transfer: bool,
    original_amount_minor: Option<i64>,
    original_currency: Option<String>,
    check_number: Option<String>,
    value_date: Option<String>,
}

fn line(connection: &Connection, id: &str) -> Result<Option<Line>> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(None);
    };
    Ok(connection
        .query_row(
            "SELECT t.account_id, t.amount_minor, t.entered,
                    (SELECT COUNT(*) FROM txn_split s WHERE s.txn_id = t.id),
                    (EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id)
                     OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)),
                    t.original_amount_minor, t.original_currency,
                    t.check_number, t.value_date, e.edit_version, a.currency
               FROM txn t JOIN entity e ON e.id = t.id JOIN account a ON a.id = t.account_id
              WHERE t.id = ?1 AND e.deleted_at IS NULL",
            [id_bytes],
            |row| {
                Ok(Line {
                    edit_version: row.get(9)?,
                    account_id: crate::id::get_id(row, 0)?,
                    currency: row.get(10)?,
                    amount_minor: row.get(1)?,
                    entered: row.get(2)?,
                    parts: row.get(3)?,
                    in_transfer: row.get(4)?,
                    original_amount_minor: row.get(5)?,
                    original_currency: row.get(6)?,
                    check_number: row.get(7)?,
                    value_date: row.get(8)?,
                })
            },
        )
        .optional()?)
}

/// One part of a line: a category and the share of the amount filed there.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Part {
    pub category_id: String,
    pub amount_minor: i64,
    pub memo: Option<String>,
}

/// The parts of a line, in order.
///
/// # Errors
/// A database error.
pub fn parts_of(connection: &Connection, id: &str) -> Result<Vec<Part>> {
    Ok(connection
        .prepare_cached(
            "SELECT category_id, amount_minor, memo FROM txn_split WHERE txn_id = ?1 ORDER BY position",
        )?
        .query_map([crate::id::parse_id_bytes(id)?], |row| {
            Ok(Part {
                category_id: crate::id::get_id(row, 0)?,
                amount_minor: row.get(1)?,
                memo: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn write_parts(connection: &Connection, id: &str, parts: &[Part]) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    connection.execute("DELETE FROM txn_split WHERE txn_id = ?1", [id_bytes])?;
    for (at, part) in parts.iter().enumerate() {
        connection.execute(
            "INSERT INTO txn_split (txn_id, position, category_id, amount_minor, memo)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                id_bytes,
                (at + 1) as f64,
                crate::id::parse_id_bytes(&part.category_id)?,
                part.amount_minor,
                part.memo
            ],
        )?;
    }
    Ok(())
}

/// A sentence when `parts` cannot be a line's categories: a part names a category that is not
/// there to file under, or the parts do not add up to the amount. No parts is an uncategorised line.
fn parts_sentence(connection: &Connection, amount: i64, parts: &[Part]) -> Result<Option<String>> {
    for part in parts {
        if let Some(sentence) = fileable(connection, &part.category_id)? {
            return Ok(Some(sentence));
        }
    }
    let sum = parts
        .iter()
        .try_fold(0_i64, |n, part| n.checked_add(part.amount_minor));
    Ok((!parts.is_empty() && sum != Some(amount))
        .then(|| "The parts must add up to the amount.".to_owned()))
}

// ---------------------------------------------------------------------------
// The commit guard's rule (E3)
// ---------------------------------------------------------------------------

/// THE ONE PLACE the parts-sum rule is enforced. Called by the commit guard with every entity the
/// commit touched: a line that has parts and whose parts do not add up to its amount fails the
/// commit, whatever wrote it (a command, a follow pass, a restore, a purge, raw SQL). A line with
/// no parts is uncategorised and always holds. One seek of the line by key per touched id.
///
/// # Errors
/// [`VaultError::Invariant`] naming the line, when its parts do not sum.
pub(crate) fn check_split_sums(connection: &Connection, touched: &BTreeSet<String>) -> Result<()> {
    if touched.is_empty() {
        return Ok(());
    }
    let mut statement = connection.prepare_cached(
        "SELECT t.amount_minor, (SELECT SUM(s.amount_minor) FROM txn_split s WHERE s.txn_id = t.id)
           FROM txn t WHERE t.id = ?1",
    )?;
    for id in touched {
        let held: Option<(i64, Option<i64>)> = statement
            .query_row([crate::id::parse_id_bytes(id)?], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        if let Some((amount, Some(sum))) = held
            && amount != sum
        {
            return Err(VaultError::Invariant {
                context: format!(
                    "the parts of line `{id}` add up to {sum} and the line is {amount}: \
                     a line's categories add up to its amount"
                ),
            });
        }
    }
    Ok(())
}

/// Count distinct transactions that refer to any category in the purge planner's scope. This
/// includes a lone part as well as a split transaction and uses `txn_split_by_category` seeks.
pub(crate) fn ungrouped_purge_txns(
    connection: &Connection,
    categories: &[String],
) -> Result<usize> {
    if categories.is_empty() {
        return Ok(0);
    }
    let mut transactions = BTreeSet::new();
    let mut statement = connection.prepare_cached(
        "SELECT DISTINCT txn_id FROM txn_split INDEXED BY txn_split_by_category WHERE category_id = ?1",
    )?;
    for category in categories {
        transactions.extend(
            statement
                .query_map([crate::id::parse_id_bytes(category)?], |row| {
                    crate::id::get_id(row, 0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        );
    }
    Ok(transactions.len())
}

/// Move parts to a live parent category, merging duplicate destinations while preserving the
/// line sum and first memo. An ungrouped category has no fallback destination: command preflight
/// refuses it while parts remain, and this check keeps any missed caller from dropping them.
pub(crate) fn refile_parts_of(ctx: &CommandCtx<'_, '_>, category: &str) -> Result<()> {
    let connection = ctx.connection();
    let category_bytes = crate::id::parse_id_bytes(category)?;
    let group: Option<String> = connection
        .query_row(
            "SELECT g.id FROM entity c JOIN entity g ON g.id = c.parent_id
              WHERE c.id = ?1 AND g.deleted_at IS NULL",
            [category_bytes],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?;
    let Some(group) = &group else {
        let scope = [category.to_owned()];
        if ungrouped_purge_txns(connection, &scope)? > 0 {
            return Err(VaultError::Refused {
                sentence:
                    "Move every transaction out of this category before deleting it for good."
                        .to_owned(),
            });
        }
        connection.execute(
            "DELETE FROM txn_split WHERE category_id = ?1",
            [category_bytes],
        )?;
        return Ok(());
    };
    refile_parts_into(ctx, category, group)
}

/// Take a category off every line filed there, whole: a line's parts always add up to it, so one
/// that was split keeps none of them. How many lines were changed.
pub(crate) fn unfile_parts_of(ctx: &CommandCtx<'_, '_>, category: &str) -> Result<usize> {
    let connection = ctx.connection();
    let lines: Vec<String> = connection
        .prepare_cached("SELECT DISTINCT txn_id FROM txn_split WHERE category_id = ?1")?
        .query_map([crate::id::parse_id_bytes(category)?], |row| {
            crate::id::get_id(row, 0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    for id in &lines {
        write_parts(connection, id, &[])?;
        ctx.touch(id)?;
    }
    Ok(lines.len())
}

/// File every part that names `from` under `into` instead, so each line keeps summing and keeps
/// its other parts; two parts left under one category become one (amounts added, the first one's
/// memo, in order).
pub(crate) fn refile_parts_into(ctx: &CommandCtx<'_, '_>, from: &str, into: &str) -> Result<()> {
    let connection = ctx.connection();
    let lines: Vec<String> = connection
        .prepare_cached("SELECT DISTINCT txn_id FROM txn_split WHERE category_id = ?1")?
        .query_map([crate::id::parse_id_bytes(from)?], |row| {
            crate::id::get_id(row, 0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    for id in lines {
        let mut merged: Vec<Part> = Vec::new();
        for mut part in parts_of(connection, &id)? {
            if part.category_id == from {
                part.category_id = into.to_owned();
            }
            match merged
                .iter_mut()
                .find(|m| m.category_id == part.category_id)
            {
                Some(first) => first.amount_minor += part.amount_minor,
                None => merged.push(part),
            }
        }
        write_parts(connection, &id, &merged)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// A line by hand
// ---------------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct Split {
    category_id: String,
    amount: String,
    flow: Flow,
    memo: Option<String>,
}

fn parts_from(splits: &[Split], currency: &str) -> Result<Vec<Part>> {
    splits
        .iter()
        .map(|item| {
            Ok(Part {
                category_id: item.category_id.clone(),
                amount_minor: item.flow.amount(&item.amount, currency)?,
                memo: item.memo.clone(),
            })
        })
        .collect()
}

fn charged(amount: Option<&str>, currency: Option<&str>, flow: Flow) -> Result<Option<i64>> {
    match (amount, currency) {
        (None, None) => Ok(None),
        (Some(value), Some(code)) => flow.amount(value, code).map(Some),
        _ => Err(VaultError::Refused {
            sentence: "What was charged needs both its amount and its currency.".to_owned(),
        }),
    }
}

struct Figures {
    amount: i64,
    original: Option<i64>,
    original_currency: Option<String>,
    splits: Option<Vec<Part>>,
}

fn trim_nonempty(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[derive(serde::Deserialize)]
struct AddInput {
    id: Option<String>,
    account_id: String,
    posted_on: String,
    amount: String,
    flow: Flow,
    title: Option<String>,
    memo: Option<String>,
    check_number: Option<String>,
    value_date: Option<String>,
    status: Option<String>,
    category_id: Option<String>,
    splits: Option<Vec<Split>>,
    original_amount: Option<String>,
    original_currency: Option<String>,
}

impl AddInput {
    fn figures(&self, connection: &Connection) -> Result<Figures> {
        let currency = money::account_currency(connection, &self.account_id)?;
        let amount = self.flow.amount(&self.amount, &currency)?;
        let splits = match (&self.splits, &self.category_id) {
            (Some(parts), _) => Some(parts_from(parts, &currency)?),
            (None, Some(category)) => Some(vec![Part {
                category_id: category.clone(),
                amount_minor: amount,
                memo: None,
            }]),
            (None, None) => None,
        };
        Ok(Figures {
            amount,
            original: charged(
                self.original_amount.as_deref(),
                self.original_currency.as_deref(),
                self.flow,
            )?,
            original_currency: self.original_currency.clone(),
            splits,
        })
    }
}

fn pre_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let input: AddInput = ctx.parse_input()?;
    if let Some(id) = input.id.as_deref()
        && !is_free(connection, id)?
    {
        return Ok(Some(
            "A transaction with that `id` already exists.".to_owned(),
        ));
    }
    if !is_live(connection, &input.account_id, Kind::Account)? {
        return Ok(Some("That account is no longer here.".to_owned()));
    }
    if !is_day(connection, &input.posted_on)? {
        return Ok(Some("Enter a real date.".to_owned()));
    }
    if let Some(value_date) = input.value_date.as_deref()
        && !is_day(connection, value_date)?
    {
        return Ok(Some("Enter a real date.".to_owned()));
    }
    if input.splits.is_some() && input.category_id.is_some() {
        return Ok(Some(
            "File a line under one category or split it, not both.".to_owned(),
        ));
    }
    let figures = input.figures(connection)?;
    parts_sentence(
        connection,
        figures.amount,
        figures.splits.as_deref().unwrap_or_default(),
    )
}

/// `txn.add`: a line entered by hand, on any account. A one-time import of lines that is not a
/// statement follow (a CSV from another app) is an arrival (`arrived_via` and `arrived_label`);
/// its lines are hand lines the member can edit.
fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let figures = input.figures(connection)?;
    let title = money::squash(input.title.as_deref().unwrap_or_default());
    let check_number = trim_nonempty(input.check_number.as_deref());
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_in(id, Kind::Txn, &title, None)?;
            id.to_owned()
        }
        None => ctx.insert_entity_under(Kind::Txn, &title, None)?,
    };
    crate::commands::mention::stage_pins(ctx, &id, "")?;
    connection.execute(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, status, entered, memo,
                          check_number, value_date, original_amount_minor, original_currency)
         VALUES (?1, ?2, ?3, ?4, COALESCE(?5, 'posted'), 'hand', ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            crate::id::parse_id_bytes(&id)?,
            crate::id::parse_id_bytes(&input.account_id)?,
            input.posted_on,
            figures.amount,
            input.status,
            input.memo,
            check_number,
            input.value_date,
            figures.original,
            figures.original_currency,
        ],
    )?;
    write_parts(
        connection,
        &id,
        figures.splits.as_deref().unwrap_or_default(),
    )?;
    arrival::record(ctx, &id, Kind::Txn)?;
    Ok(json!({ "id": id }))
}

#[derive(serde::Deserialize)]
struct EditInput {
    id: String,
    title: Option<String>,
    posted_on: Option<String>,
    amount: Option<String>,
    flow: Option<Flow>,
    account_id: Option<String>,
    status: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    memo: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    check_number: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    value_date: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    original_amount: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    original_currency: Option<Option<String>>,
    splits: Option<Vec<Split>>,
}

impl EditInput {
    fn figures(&self, connection: &Connection, held: &Line) -> Result<Figures> {
        let currency = match &self.account_id {
            Some(account) if account != &held.account_id => {
                money::account_currency(connection, account)?
            }
            _ => held.currency.clone(),
        };
        let flow = self.flow.unwrap_or_else(|| Flow::of(held.amount_minor));
        let amount = match &self.amount {
            Some(raw) => flow.amount(raw, &currency)?,
            None if self.flow.is_some() || currency != held.currency => {
                flow.restate(held.amount_minor, &held.currency, &currency)?
            }
            None => held.amount_minor,
        };
        let original_currency = self
            .original_currency
            .as_ref()
            .unwrap_or(&held.original_currency)
            .clone();
        let original = match (
            &self.original_amount,
            held.original_amount_minor,
            held.original_currency.as_deref(),
            original_currency.as_deref(),
        ) {
            (None, Some(value), Some(old), Some(new)) if self.flow.is_some() || old != new => {
                Some(flow.restate(value, old, new)?)
            }
            (None, Some(value), _, Some(_)) => Some(value),
            (None, Some(_), _, None) => {
                return Err(VaultError::Refused {
                    sentence: "What was charged needs both its amount and its currency.".to_owned(),
                });
            }
            (raw, _, _, code) => charged(raw.as_ref().and_then(|v| v.as_deref()), code, flow)?,
        };
        Ok(Figures {
            amount,
            original,
            original_currency,
            splits: self
                .splits
                .as_deref()
                .map(|items| parts_from(items, &currency))
                .transpose()?,
        })
    }
}

pub(super) fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let input: EditInput = ctx.parse_input()?;
    let Some(held) = line(connection, &input.id)? else {
        return Ok(Some("That transaction is no longer here.".to_owned()));
    };
    if let Some(day) = input.posted_on.as_deref()
        && !is_day(connection, day)?
    {
        return Ok(Some("Enter a real date.".to_owned()));
    }
    if let Some(Some(value_date)) = &input.value_date
        && !is_day(connection, value_date)?
    {
        return Ok(Some("Enter a real date.".to_owned()));
    }
    if let Some(account) = input.account_id.as_deref() {
        if !is_live(connection, account, Kind::Account)? {
            return Ok(Some("That account is no longer here.".to_owned()));
        }
        if account != held.account_id && held.in_transfer {
            return Ok(Some(TRANSFER_ACCOUNT.into()));
        }
    }
    let figures = input.figures(connection, &held)?;
    if held.in_transfer
        && figures.amount != held.amount_minor
        && let Some(sentence) = transfer_change(connection, &input.id, figures.amount, false)?
    {
        return Ok(Some(sentence));
    }
    let amount = figures.amount;
    match &figures.splits {
        Some(parts) => parts_sentence(connection, amount, parts),
        None if amount != held.amount_minor && held.parts > 1 => Ok(Some(
            "This line is split: say how the new amount is split.".to_owned(),
        )),
        None => Ok(None),
    }
}

/// `txn.edit`: change a line. The answer carries the revision the next save names.
fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditInput = ctx.parse_input()?;
    crate::commands::mention::stage_pins(ctx, &input.id, "")?;
    let connection = ctx.connection();
    let id = input.id.as_str();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let held = line(connection, id)?.ok_or_else(|| VaultError::Invariant {
        context: format!("`{id}` is not a line, and a precondition said it was"),
    })?;
    let figures = input.figures(connection, &held)?;
    let mut changed = false;
    if let Some(title) = input.title.as_deref() {
        changed |= entity::rename(ctx, id, title.trim())?;
    }
    let mut set = |column: &str, value: rusqlite::types::Value| -> Result<()> {
        changed |= connection.execute(
            &format!("UPDATE txn SET {column} = ?2 WHERE id = ?1 AND {column} IS NOT ?2"),
            rusqlite::params![id_bytes, value],
        )? > 0;
        Ok(())
    };
    if let Some(day) = input.posted_on {
        set("posted_on", day.into())?;
    }
    if figures.amount != held.amount_minor {
        set("amount_minor", figures.amount.into())?;
    }
    if let Some(account) = input.account_id {
        set(
            "account_id",
            rusqlite::types::Value::Blob(crate::id::parse_id_bytes(&account)?.to_vec()),
        )?;
    }
    if let Some(status) = input.status {
        set("status", status.into())?;
    }
    if let Some(memo) = input.memo {
        set(
            "memo",
            memo.map_or(rusqlite::types::Value::Null, Into::into),
        )?;
    }
    if let Some(check_number) = input.check_number {
        let next = trim_nonempty(check_number.as_deref());
        if held.check_number != next {
            set(
                "check_number",
                next.map_or(rusqlite::types::Value::Null, Into::into),
            )?;
        }
    }
    if let Some(value_date) = input.value_date
        && held.value_date != value_date
    {
        set(
            "value_date",
            value_date.map_or(rusqlite::types::Value::Null, Into::into),
        )?;
    }
    if figures.original != held.original_amount_minor
        || figures.original_currency != held.original_currency
    {
        changed |= connection.execute(
            "UPDATE txn SET original_amount_minor = ?2, original_currency = ?3
              WHERE id = ?1 AND (original_amount_minor, original_currency) IS NOT (?2, ?3)",
            rusqlite::params![id_bytes, figures.original, figures.original_currency],
        )? > 0;
    }
    match figures.splits {
        Some(parts) => {
            if parts_of(connection, id)? != parts {
                write_parts(connection, id, &parts)?;
                changed = true;
            }
        }
        // One part follows the amount it was the whole of; a split names its own (the precondition).
        None => {
            if figures.amount != held.amount_minor && held.parts == 1 {
                let amount = figures.amount;
                connection.execute(
                    "UPDATE txn_split SET amount_minor = ?2 WHERE txn_id = ?1",
                    rusqlite::params![id_bytes, amount],
                )?;
            }
        }
    }
    if changed {
        ctx.touch(id)?;
    }
    with_rev(ctx, id, json!({ "id": id, "changed": changed }))
}

// ---------------------------------------------------------------------------
// Categories of a line
// ---------------------------------------------------------------------------

/// File a whole line under one category (the one part it had keeps its words). Whether anything
/// changed.
pub(crate) fn file_whole(connection: &Connection, id: &str, category: &str) -> Result<bool> {
    let Some(found) = line(connection, id)? else {
        return Ok(false);
    };
    let before = parts_of(connection, id)?;
    let after = vec![Part {
        category_id: category.to_owned(),
        amount_minor: found.amount_minor,
        memo: match before.as_slice() {
            [only] => only.memo.clone(),
            _ => None,
        },
    }];
    if before == after {
        return Ok(false);
    }
    write_parts(connection, id, &after)?;
    Ok(true)
}

fn ids_of(ctx: &CommandCtx<'_, '_>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    ctx.input
        .get("ids")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .filter(|id| seen.insert(*id))
        .map(str::to_owned)
        .collect()
}

fn pre_categorize(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    for id in ids_of(ctx) {
        let Some(found) = line(connection, &id)? else {
            return Ok(Some(
                "One of those transactions is no longer here.".to_owned(),
            ));
        };
        // A same-payee suggestion can be accepted much later. Validate the entire
        // chosen batch inside the transaction before filing even one payment.
        if let Some(expected) = ctx.input.get("expected_unfiled")
            && (found.parts != 0
                || found.in_transfer
                || expected.get(&id).and_then(Json::as_i64) != Some(found.edit_version))
        {
            return Ok(Some(
                "It changed somewhere else since you opened it".to_owned(),
            ));
        }
    }
    match ctx.optional_str("category_id") {
        Some(category) => fileable(connection, category),
        None => Ok(None),
    }
}

#[derive(serde::Deserialize)]
struct CategorizeInput {
    ids: Vec<String>,
    category_id: Option<String>,
}

/// File lines under one category (every part of a split line goes to it as one), or under none.
fn categorize(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: CategorizeInput = ctx.parse_input()?;
    let mut seen = BTreeSet::new();
    let ids: Vec<String> = input
        .ids
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect();
    let connection = ctx.connection();
    let mut changed = Vec::new();
    // What each changed line held, kept only while every one held at most one part and the same
    // one: then the act is taken back by filing those lines under it again.
    let mut held: Option<Option<String>> = None;
    let mut uniform = true;
    for id in &ids {
        let Some(found) = line(connection, id)? else {
            continue;
        };
        let before = parts_of(connection, id)?;
        let target = input.category_id.as_ref().map(|category| Part {
            category_id: category.clone(),
            amount_minor: found.amount_minor,
            // One part keeps the words it had; a split's parts fold into one and their words go.
            memo: match before.as_slice() {
                [only] => only.memo.clone(),
                _ => None,
            },
        });
        let after: Vec<Part> = target.into_iter().collect();
        if before == after {
            continue;
        }
        write_parts(connection, id, &after)?;
        let was = match before.as_slice() {
            [] => Some(None),
            [only] => Some(Some(only.category_id.clone())),
            _ => None,
        };
        match (&held, was) {
            (_, None) => uniform = false,
            (Some(first), Some(was)) if *first != was => uniform = false,
            (None, Some(was)) => held = Some(was),
            _ => {}
        }
        changed.push(id.clone());
    }
    let replaced = match held {
        Some(category) if uniform => Some(json!({ "ids": changed, "category_id": category })),
        _ => None,
    };
    let answer = json!({ "changed": changed.len(), "replaced": replaced });
    // One line named is the record a revision is of: the answer carries the one the next save names.
    match ids.as_slice() {
        [only] => with_rev(ctx, only, answer),
        _ => Ok(answer),
    }
}

#[derive(serde::Deserialize)]
struct SplitInput {
    id: String,
    splits: Vec<Split>,
}

fn pre_split(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: SplitInput = ctx.parse_input()?;
    let Some(found) = line(ctx.connection(), &input.id)? else {
        return Ok(Some("That transaction is no longer here.".to_owned()));
    };
    let currency = money::account_currency(ctx.connection(), &found.account_id)?;
    parts_sentence(
        ctx.connection(),
        found.amount_minor,
        &parts_from(&input.splits, &currency)?,
    )
}

/// `txn.split`: say the line's categories whole: one part, several, or none (uncategorised). The
/// parts add up to the line's amount. The answer names the parts it replaced, which is how the
/// act is taken back.
fn split(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: SplitInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let before = parts_of(connection, &input.id)?;
    let currency: String = connection.query_row(
        "SELECT a.currency FROM txn t JOIN account a ON a.id = t.account_id WHERE t.id = ?1",
        [crate::id::parse_id_bytes(&input.id)?],
        |row| row.get(0),
    )?;
    let splits = parts_from(&input.splits, &currency)?;
    if before == splits {
        return with_rev(
            ctx,
            &input.id,
            json!({ "changed": false, "replaced": null }),
        );
    }
    write_parts(connection, &input.id, &splits)?;
    ctx.touch(&input.id)?;
    let replaced = json!({
        "splits": before.iter().map(|part| json!({
            "category_id": part.category_id,
            "amount": money::magnitude(part.amount_minor, &currency),
            "flow": money::flow(part.amount_minor),
            "memo": part.memo,
        })).collect::<Vec<_>>()
    });
    with_rev(
        ctx,
        &input.id,
        json!({ "changed": true, "replaced": replaced }),
    )
}

// ---------------------------------------------------------------------------
// Transfers
// ---------------------------------------------------------------------------

fn transfer_peer(connection: &Connection, id: &str) -> Result<Option<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    if let Some(peer) = connection
        .query_row(
            "SELECT inflow_id FROM transfer WHERE outflow_id = ?1",
            [id_bytes],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?
    {
        return Ok(Some(peer));
    }
    Ok(connection
        .query_row(
            "SELECT outflow_id FROM transfer WHERE inflow_id = ?1",
            [id_bytes],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?)
}

/// Let go of a line's transfer, and so of the other half's.
fn end_transfer(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<usize> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let removed = ctx.connection().execute(
        "DELETE FROM transfer WHERE outflow_id = ?1 OR inflow_id = ?1",
        [id_bytes],
    )?;
    Ok(usize::from(removed > 0))
}

fn pre_line(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(unless(
        line(ctx.connection(), ctx.required_str("id")?)?.is_some(),
        "That transaction is no longer here.",
    ))
}

const TRANSFER_ACCOUNT: &str =
    "A line in a transfer stays in its account: unlink the transfer first.";

pub(super) fn transfer_change(
    connection: &Connection,
    id: &str,
    amount: i64,
    moving: bool,
) -> Result<Option<String>> {
    let pair: Option<(i64, bool)> = connection.prepare_cached(
        "SELECT peer.amount_minor, a.currency = b.currency FROM transfer tr
           JOIN txn t ON t.id = ?1
           JOIN txn peer ON peer.id = CASE WHEN tr.outflow_id = ?1 THEN tr.inflow_id ELSE tr.outflow_id END
           JOIN account a ON a.id = t.account_id
           JOIN account b ON b.id = peer.account_id
          WHERE tr.outflow_id = ?1 OR tr.inflow_id = ?1",
    )?.query_row([crate::id::parse_id_bytes(id)?], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
    let Some((other, same_currency)) = pair else {
        return Ok(None);
    };
    if moving {
        return Ok(Some(TRANSFER_ACCOUNT.into()));
    }
    if amount.signum() == other.signum() {
        return Ok(Some(
            "A line in a transfer keeps its direction: unlink the transfer first.".to_owned(),
        ));
    }
    Ok(transfer_amounts(amount, other, same_currency))
}

const POSITIVE_TRANSFER: &str = "Enter a positive amount for each side.";

fn transfer_amounts(left: i64, right: i64, same_currency: bool) -> Option<String> {
    if left == 0 || right == 0 {
        return Some(POSITIVE_TRANSFER.into());
    }
    unless(
        !same_currency || left.unsigned_abs() == right.unsigned_abs(),
        "A transfer in one currency needs equal amounts. Record any fee as a separate expense.",
    )
}

fn pre_transfer(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let (a, b) = (ctx.required_str("id")?, ctx.required_str("other_id")?);
    if a == b {
        return Ok(Some(
            "A transfer is between two different transactions.".to_owned(),
        ));
    }
    let (Some(first), Some(second)) = (line(connection, a)?, line(connection, b)?) else {
        return Ok(Some(
            "One of those transactions is no longer here.".to_owned(),
        ));
    };
    if first.account_id == second.account_id {
        return Ok(Some(
            "A transfer moves money between two accounts.".to_owned(),
        ));
    }
    if first.amount_minor != 0 && first.amount_minor.signum() == second.amount_minor.signum() {
        return Ok(Some(
            "One side of a transfer is money out and the other money in.".to_owned(),
        ));
    }
    // The pair that already holds these two is not "another transfer".
    let peer_a = transfer_peer(connection, a)?;
    let peer_b = transfer_peer(connection, b)?;
    let elsewhere =
        peer_a.as_deref().is_some_and(|p| p != b) || peer_b.as_deref().is_some_and(|p| p != a);
    if elsewhere {
        return Ok(Some(
            "One of those is already part of another transfer.".into(),
        ));
    }
    Ok(transfer_amounts(
        first.amount_minor,
        second.amount_minor,
        first.currency == second.currency,
    ))
}

#[derive(serde::Deserialize)]
struct TransferInput {
    id: String,
    other_id: String,
    account_id: String,
    to_account_id: String,
    amount: String,
    to_amount: Option<String>,
    posted_on: String,
    title: Option<String>,
    memo: Option<String>,
    from_rev: Option<i64>,
    to_rev: Option<i64>,
}

fn pre_move(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: TransferInput = ctx.parse_input()?;
    let db = ctx.connection();
    if input.account_id == input.to_account_id {
        return Ok(Some("Choose two different accounts.".into()));
    }
    if input.id == input.other_id || !crate::model::is_minted_id(&input.other_id) {
        return Ok(Some("Each side needs its own transaction ID.".into()));
    }
    if !is_free(db, &input.id)? || !is_free(db, &input.other_id)? {
        return Ok(Some("One of these payments has already been saved.".into()));
    }
    if !is_day(db, &input.posted_on)? {
        return Ok(Some("Enter a real date.".into()));
    }
    for (account, rev) in [
        (&input.account_id, input.from_rev),
        (&input.to_account_id, input.to_rev),
    ] {
        if !is_live(db, account, Kind::Account)? {
            return Ok(Some("One of those accounts is no longer here.".into()));
        }
        if let Some(expected) = rev
            && crate::history::edit_version(db, account)? != expected
        {
            return Ok(Some("The account changed since you opened it.".into()));
        }
    }
    let (from, to): (String, String) = db.query_row(
        "SELECT a.currency, b.currency FROM account a JOIN account b ON b.id = ?2 WHERE a.id = ?1",
        [
            crate::id::parse_id_bytes(&input.account_id)?,
            crate::id::parse_id_bytes(&input.to_account_id)?,
        ],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let amount = money::parse(&input.amount, &from)?;
    let to_amount = input
        .to_amount
        .as_deref()
        .map(|v| money::parse(v, &to))
        .transpose()?;
    if from != to && to_amount.is_none() && amount != 0 {
        return Ok(Some("Enter what arrives in the other currency.".into()));
    }
    Ok(transfer_amounts(
        amount,
        to_amount.unwrap_or(amount),
        from == to,
    ))
}

fn transfer(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: TransferInput = ctx.parse_input()?;
    for (id, account, amount, flow) in [
        (&input.id, &input.account_id, &input.amount, "out"),
        (
            &input.other_id,
            &input.to_account_id,
            input.to_amount.as_ref().unwrap_or(&input.amount),
            "in",
        ),
    ] {
        let mut line = json!({"id":id,"account_id":account,"amount":amount,"flow":flow,"posted_on":input.posted_on});
        if let Some(memo) = &input.memo {
            line["memo"] = json!(memo);
        }
        if let Some(title) = &input.title {
            line["title"] = json!(title);
        }
        (ctx.apply)("txn.add", line)?;
    }
    ctx.connection().execute(
        "INSERT INTO transfer (outflow_id, inflow_id, made_together) VALUES (?1, ?2, 1)",
        [
            crate::id::parse_id_bytes(&input.id)?,
            crate::id::parse_id_bytes(&input.other_id)?,
        ],
    )?;
    Ok(json!({"id":input.id,"other_id":input.other_id,"created_ids":[input.id,input.other_id]}))
}

#[derive(serde::Deserialize)]
struct LinkTransferInput {
    id: String,
    other_id: String,
}

/// Two lines are the two halves of one movement of the member's own money: one outflow leg
/// (`amount_minor < 0`) and one inflow leg (`amount_minor > 0`) paired in `transfer`. The halves
/// may be in two currencies.
fn link_transfer(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: LinkTransferInput = ctx.parse_input()?;
    let (a, b) = (input.id.as_str(), input.other_id.as_str());
    if transfer_peer(ctx.connection(), a)?.as_deref() == Some(b) {
        return Ok(json!({ "linked": false }));
    }
    let (a_bytes, b_bytes) = (crate::id::parse_id_bytes(a)?, crate::id::parse_id_bytes(b)?);
    let a_amount: i64 = ctx.connection().query_row(
        "SELECT amount_minor FROM txn WHERE id = ?1",
        [a_bytes],
        |r| r.get(0),
    )?;
    let (outflow, inflow) = if a_amount < 0 {
        (a_bytes, b_bytes)
    } else {
        (b_bytes, a_bytes)
    };
    ctx.connection().execute(
        "INSERT INTO transfer (outflow_id, inflow_id) VALUES (?1, ?2)",
        [outflow, inflow],
    )?;
    Ok(json!({ "linked": true }))
}

#[derive(serde::Deserialize)]
struct TxnIdInput {
    id: String,
}

fn unlink_transfer(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: TxnIdInput = ctx.parse_input()?;
    // The other half, named before the link goes: linking the two again takes the act back.
    let other = transfer_peer(ctx.connection(), &input.id)?;
    let unlinked = end_transfer(ctx, &input.id)?;
    Ok(json!({
        "unlinked": unlinked,
        "replaced": other.map(|other| json!({ "other_id": other }))
    }))
}

// ---------------------------------------------------------------------------
// A statement that seems to be a hand line
// ---------------------------------------------------------------------------

/// A hand line and a statement line of one account that seem to be the same money.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub hand_id: String,
    pub statement_id: String,
}

/// The pairs of an account's hand lines and statement lines that seem to be one: the same amount,
/// at most [`MATCH_DAYS`] days apart, neither in the trash, and not a pair the member dismissed
/// (`txn.dismiss_match`, one `txn_match_dismissal` row, a seek of its primary key). **Only a proposal**: nothing is merged
/// until `txn.confirm_match`. One walk of the account's hand lines (`txn_hand_by_account`), each
/// with a seek of the days around it (`txn_by_account_day`).
///
/// # Errors
/// A database error.
pub fn proposed_matches(connection: &Connection, account_id: &str) -> Result<Vec<Proposal>> {
    let mut statement = connection.prepare_cached(PROPOSALS)?;
    let account_bytes = crate::id::parse_id_bytes(account_id)?;
    let rows = statement
        .query_map(
            rusqlite::named_params! { ":account": account_bytes, ":days": MATCH_DAYS },
            |row| {
                Ok(Proposal {
                    hand_id: crate::id::get_id_by_name(row, "hand_id")?,
                    statement_id: crate::id::get_id_by_name(row, "statement_id")?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<Proposal>>>()?;
    let mut rows = rows;
    rows.sort_by(|a, b| (&a.hand_id, &a.statement_id).cmp(&(&b.hand_id, &b.statement_id)));
    Ok(rows)
}

macro_rules! proposal_candidate {
    () => {
        "s.account_id = h.account_id \
         AND s.posted_on >= date(h.posted_on, '-' || :days || ' days') \
         AND s.posted_on <= date(h.posted_on, '+' || :days || ' days') \
         AND s.amount_minor = h.amount_minor AND s.entered = 'statement'"
    };
}

macro_rules! proposal_not_dismissed {
    () => {
        "NOT EXISTS (SELECT 1 FROM txn_match_dismissal d \
                    WHERE d.hand_id = h.id AND d.statement_id = s.id)"
    };
}

/// The pair statement of [`proposed_matches`]; `money_walks.rs` plans it.
pub const PROPOSALS: &str = concat!(
    "SELECT h.id AS hand_id, s.id AS statement_id \
     FROM txn h CROSS JOIN entity eh ON eh.id = h.id AND eh.deleted_at IS NULL \
     CROSS JOIN txn s ON ",
    proposal_candidate!(),
    " CROSS JOIN entity es ON es.id = s.id AND es.deleted_at IS NULL \
     WHERE h.account_id = :account AND h.entered = 'hand' AND ",
    proposal_not_dismissed!()
);
/// Hand lines with at least one possible statement partner. The partner list is
/// read on demand by `PROPOSAL_CANDIDATES`, avoiding an unbounded grouped value.
pub const PROPOSAL_HANDS: &str = concat!(
    "SELECT h.id AS hand_id, eh.title AS hand_title, h.posted_on AS hand_day, \
            h.amount_minor AS amount_minor, a.currency AS currency \
       FROM txn h INDEXED BY txn_hand_by_account \
       CROSS JOIN entity eh ON eh.id = h.id \
       CROSS JOIN account a ON a.id = h.account_id \
      WHERE h.account_id = :account AND h.entered = 'hand' \
        AND eh.deleted_at IS NULL \
        AND EXISTS (SELECT 1 FROM txn s INDEXED BY txn_by_account_day \
                     CROSS JOIN entity es ON es.id = s.id \
                    WHERE ",
    proposal_candidate!(),
    " AND ",
    proposal_not_dismissed!(),
    " AND es.deleted_at IS NULL) \
        AND (h.posted_on, h.id) > (:after_day, :after_id) \
      ORDER BY h.posted_on, h.id LIMIT :n"
);

pub const PROPOSAL_HAND_COUNT: &str = concat!(
    "SELECT count(*) AS count \
       FROM txn h INDEXED BY txn_hand_by_account \
       CROSS JOIN entity eh ON eh.id = h.id \
      WHERE h.account_id = :account AND h.entered = 'hand' \
        AND eh.deleted_at IS NULL \
        AND EXISTS (SELECT 1 FROM txn s INDEXED BY txn_by_account_day \
                     CROSS JOIN entity es ON es.id = s.id \
                    WHERE ",
    proposal_candidate!(),
    " AND ",
    proposal_not_dismissed!(),
    " AND es.deleted_at IS NULL)"
);

/// All non-dismissed statement partners for the selected hand line, in the
/// account/day index order. The statement is paged so dense dates remain bounded.
pub const PROPOSAL_CANDIDATES: &str = concat!(
    "SELECT s.id AS statement_id, es.title AS statement_title, s.posted_on AS statement_day, \
            s.amount_minor AS statement_amount_minor \
       FROM txn h CROSS JOIN txn s INDEXED BY txn_by_account_day \
         ON s.account_id = h.account_id \
       CROSS JOIN entity eh ON eh.id = h.id \
       CROSS JOIN entity es ON es.id = s.id \
      WHERE h.id = :hand AND h.entered = 'hand' AND eh.deleted_at IS NULL \
        AND es.deleted_at IS NULL AND ",
    proposal_candidate!(),
    " AND ",
    proposal_not_dismissed!(),
    " AND (s.posted_on, s.id) > (:after_day, :after_id) \
      ORDER BY s.posted_on, s.id LIMIT :n"
);

fn pre_confirm(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let (hand, statement) = (
        ctx.required_str("hand_id")?,
        ctx.required_str("statement_id")?,
    );
    let (Some(h), Some(s)) = (line(connection, hand)?, line(connection, statement)?) else {
        return Ok(Some(
            "One of those transactions is no longer here.".to_owned(),
        ));
    };
    if h.entered != "hand" || s.entered != "statement" {
        return Ok(Some(
            "A statement line is confirmed against a line you entered by hand.".to_owned(),
        ));
    }
    if h.account_id != s.account_id {
        return Ok(Some("Both lines are in one account.".to_owned()));
    }
    if s.in_transfer || (h.in_transfer && (h.amount_minor != s.amount_minor || !connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM transfer WHERE (outflow_id=?1 OR inflow_id=?1) AND made_together)",
        [crate::id::parse_id_bytes(hand)?],
        |row| row.get::<_,bool>(0),
    )?)) {
        return Ok(Some(
            "Unlink the transfer before confirming this line.".to_owned(),
        ));
    }
    Ok(unless(
        h.parts <= 1 || h.amount_minor == s.amount_minor,
        "This line is split and the bank's amount is different: split it again first.",
    ))
}

#[derive(serde::Deserialize)]
struct ConfirmInput {
    hand_id: String,
    statement_id: String,
}

/// `txn.confirm_match`: the hand line the member entered IS the statement line. The statement's
/// amount, day, status and what was charged win; the hand line keeps its category, its memo and its
/// name (a blank one takes the bank's); the sources that stated the statement line state this one
/// from now on, and the statement's own row, which the hand line makes a duplicate of, is purged.
fn confirm(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ConfirmInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let (hand, statement) = (input.hand_id.as_str(), input.statement_id.as_str());
    let (hand_bytes, statement_bytes) = (
        crate::id::parse_id_bytes(hand)?,
        crate::id::parse_id_bytes(statement)?,
    );
    struct StatementTxnRow {
        day: String,
        amount: i64,
        status: String,
        original_amount: Option<i64>,
        original_currency: Option<String>,
        memo: Option<String>,
        check_number: Option<String>,
        value_date: Option<String>,
        title: String,
    }
    let st = connection.query_row(
        "SELECT t.posted_on, t.amount_minor, t.status, t.original_amount_minor, t.original_currency,
                t.memo, t.check_number, t.value_date, e.title
           FROM txn t JOIN entity e ON e.id = t.id WHERE t.id = ?1",
        [statement_bytes],
        |row| {
            Ok(StatementTxnRow {
                day: row.get(0)?,
                amount: row.get(1)?,
                status: row.get(2)?,
                original_amount: row.get(3)?,
                original_currency: row.get(4)?,
                memo: row.get(5)?,
                check_number: row.get(6)?,
                value_date: row.get(7)?,
                title: row.get(8)?,
            })
        },
    )?;
    let (
        day,
        amount,
        status,
        original_amount,
        original_currency,
        memo,
        check_number,
        value_date,
        title,
    ) = (
        st.day,
        st.amount,
        st.status,
        st.original_amount,
        st.original_currency,
        st.memo,
        st.check_number,
        st.value_date,
        st.title,
    );
    // The statement's parts, kept only when the hand line has none of its own.
    let theirs = parts_of(connection, statement)?;
    let mine = parts_of(connection, hand)?;
    // While it is still a hand line the table lets its amount and day take the bank's.
    connection.execute(
        "UPDATE txn SET posted_on = ?2, amount_minor = ?3, status = ?4,
                        original_amount_minor = ?5, original_currency = ?6,
                        memo = COALESCE(memo, ?7),
                        check_number = COALESCE(check_number, ?8),
                        value_date = COALESCE(value_date, ?9)
          WHERE id = ?1",
        rusqlite::params![
            hand_bytes,
            day,
            amount,
            status,
            original_amount,
            original_currency,
            memo,
            check_number,
            value_date,
        ],
    )?;
    connection.execute(
        "UPDATE entity SET title = ?2 WHERE id = ?1 AND trim(title) = ''",
        rusqlite::params![hand_bytes, title.as_str()],
    )?;
    match mine.as_slice() {
        [_] => {
            connection.execute(
                "UPDATE txn_split SET amount_minor = ?2 WHERE txn_id = ?1",
                rusqlite::params![hand_bytes, amount],
            )?;
        }
        [] if !theirs.is_empty() => write_parts(connection, hand, &theirs)?,
        _ => {}
    }
    // The statement's own sources state the hand line now, and then its own row is a duplicate.
    connection.execute(
        "UPDATE source SET entity_id = ?1 WHERE entity_id = ?2",
        [hand_bytes, statement_bytes],
    )?;
    connection.execute(
        "UPDATE money_repeat SET source_id=?1, revision=revision+1 WHERE source_id=?2",
        [hand_bytes, statement_bytes],
    )?;
    crate::links::repoint(connection, statement, hand)?;
    entity::purge_one(ctx, statement, &mut Vec::new())?;
    // A statement line is nobody's hand line any more: what it was told not to match goes.
    connection.execute(
        "DELETE FROM txn_match_dismissal WHERE hand_id = ?1",
        [hand_bytes],
    )?;
    connection.execute(
        "UPDATE txn SET entered = 'statement' WHERE id = ?1",
        [hand_bytes],
    )?;
    ctx.touch(hand)?;
    with_rev(ctx, hand, json!({ "id": hand }))
}

fn pre_dismiss(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let (hand, statement) = (
        ctx.required_str("hand_id")?,
        ctx.required_str("statement_id")?,
    );
    let (Some(h), Some(s)) = (line(connection, hand)?, line(connection, statement)?) else {
        return Ok(Some(
            "One of those transactions is no longer here.".to_owned(),
        ));
    };
    if h.entered != "hand" || s.entered != "statement" {
        return Ok(Some(
            "Only a statement line against a line you entered by hand can be dismissed.".to_owned(),
        ));
    }
    Ok(unless(
        h.account_id == s.account_id,
        "Both lines are in one account.",
    ))
}

/// `txn.dismiss_match`: the member says this hand line and this statement line are NOT the same
/// money. The pair is kept (`txn_match_dismissal`) and [`proposed_matches`] leaves it out from now
/// on. Dismissing a pair twice is one dismissal.
fn dismiss(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ConfirmInput = ctx.parse_input()?;
    let dismissed = ctx.connection().execute(
        "INSERT INTO txn_match_dismissal (hand_id, statement_id) VALUES (?1, ?2)
         ON CONFLICT DO NOTHING",
        [
            crate::id::parse_id_bytes(&input.hand_id)?,
            crate::id::parse_id_bytes(&input.statement_id)?,
        ],
    )? > 0;
    Ok(json!({ "dismissed": dismissed }))
}

/// `txn.reconsider_match`: a dismissed pair may be proposed again.
fn reconsider(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ConfirmInput = ctx.parse_input()?;
    let removed = ctx.connection().execute(
        "DELETE FROM txn_match_dismissal WHERE hand_id = ?1 AND statement_id = ?2",
        [
            crate::id::parse_id_bytes(&input.hand_id)?,
            crate::id::parse_id_bytes(&input.statement_id)?,
        ],
    )? > 0;
    Ok(json!({ "reconsidered": removed }))
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

macro_rules! part_schema {
    () => {
        r#"{
          "type": "object",
          "required": ["category_id", "amount", "flow"],
          "additionalProperties": false,
          "properties": {
            "category_id": { "type": "string", "minLength": 1 },
            "amount": { "type": "string", "minLength": 1 },
        "flow": { "type": "string", "enum": ["in", "out"] },
            "memo": { "type": ["string", "null"], "maxLength": 500 }
          }
        }"#
    };
}

fn add_schema() -> &'static str {
    status_schema!(
        concat!(
            r#"{
      "type": "object",
      "required": ["account_id", "posted_on", "amount", "flow"],
      "additionalProperties": false,
      "properties": {
        "id": { "type": "string", "minLength": 1 },
        "account_id": { "type": "string", "minLength": 1 },
        "posted_on": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
        "amount": { "type": "string", "minLength": 1 },
        "flow": { "type": "string", "enum": ["in", "out"] },
        "title": { "type": "string", "maxLength": 200 },
        "memo": { "type": "string", "maxLength": 2000 },
        "check_number": { "type": ["string", "null"], "maxLength": 100 },
        "value_date": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "#,
            crate::commands::mention::pins_property!(),
            r#",
        "status": { "enum": "#,
        ),
        crate::lookups::TXN_INPUT_STATUS,
        concat!(
            r#" },
        "category_id": { "type": "string", "minLength": 1 },
        "splits": { "type": "array", "maxItems": 50, "items": "#,
            part_schema!(),
            r#" },
        "original_amount": { "type": "string", "minLength": 1 },
        "original_currency": { "type": "string", "minLength": 3, "maxLength": 3 },
        "arrived_via": { "enum": ["csv"] },
        "arrived_label": { "type": "string", "maxLength": 200 }
      }
    }"#
        )
    )
}

fn edit_schema() -> &'static str {
    status_schema!(
        r#"{
      "type": "object",
      "required": ["id"],
      "additionalProperties": false,
      "properties": {
        "id": { "type": "string", "minLength": 1 },
        "title": { "type": "string", "maxLength": 200 },
        "posted_on": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
        "amount": { "type": "string", "minLength": 1 },
        "flow": { "type": "string", "enum": ["in", "out"] },
        "account_id": { "type": "string", "minLength": 1 },
        "status": { "enum": "#,
        crate::lookups::TXN_INPUT_STATUS,
        concat!(
            r#" },
        "memo": { "type": ["string", "null"], "maxLength": 2000 },
        "check_number": { "type": ["string", "null"], "maxLength": 100 },
        "value_date": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "#,
            crate::commands::mention::pins_property!(),
            r#",
        "original_amount": { "type": ["string", "null"], "minLength": 1 },
        "original_currency": { "type": ["string", "null"], "minLength": 3, "maxLength": 3 },
        "splits": { "type": "array", "maxItems": 50, "items": "#,
            part_schema!(),
            r#" },
        "expected_rev": { "type": "integer", "minimum": 0 }
      }
    }"#
        )
    )
}

const SPLIT_SCHEMA: &str = concat!(
    r#"{
      "type": "object",
      "required": ["id", "splits"],
      "additionalProperties": false,
      "properties": {
        "id": { "type": "string", "minLength": 1 },
        "splits": { "type": "array", "maxItems": 50, "items": "#,
    part_schema!(),
    r#" },
        "expected_rev": { "type": "integer", "minimum": 0 }
      }
    }"#
);

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const ADD: &[CommandCondition] = &[CommandCondition {
        predicate: "line_is_sound",
        check: |ctx| money::checked(pre_add(ctx)),
    }];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "line_edit_is_sound",
            check: |ctx| money::checked(pre_edit(ctx)),
        },
    ];
    const CATEGORIZE: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "lines_can_be_filed",
            check: pre_categorize,
        },
    ];
    const SPLIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "parts_add_up_to_the_line",
            check: |ctx| money::checked(pre_split(ctx)),
        },
    ];
    const LINE: &[CommandCondition] = &[CommandCondition {
        predicate: "txn_exists",
        check: pre_line,
    }];
    const TRANSFER: &[CommandCondition] = &[CommandCondition {
        predicate: "lines_make_a_transfer",
        check: pre_transfer,
    }];
    const CONFIRM: &[CommandCondition] = &[CommandCondition {
        predicate: "a_statement_line_matches_a_hand_line",
        check: pre_confirm,
    }];

    const DISMISS: &[CommandCondition] = &[CommandCondition {
        predicate: "a_hand_line_and_a_statement_line_of_one_account",
        check: pre_dismiss,
    }];

    let mut confirm_match = CommandDefinition::plain(
        "txn.confirm_match",
        "txn",
        r#"{
          "type": "object",
          "required": ["hand_id", "statement_id"],
          "additionalProperties": false,
          "properties": {
            "hand_id": { "type": "string", "minLength": 1 },
            "statement_id": { "type": "string", "minLength": 1 }
          }
        }"#,
        Idempotency::Once,
        CONFIRM,
        confirm,
    );
    confirm_match.risk = Risk::Medium;

    vec![
        CommandDefinition::plain("txn.add", "txn", add_schema(), Idempotency::Once, ADD, add),
        CommandDefinition::plain(
            "txn.edit",
            "txn",
            edit_schema(),
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
        CommandDefinition::plain(
            "txn.categorize",
            "txn",
            r#"{
              "type": "object",
              "required": ["ids", "category_id"],
              "additionalProperties": false,
              "properties": {
                "ids": {
                  "type": "array", "minItems": 1, "maxItems": 2000,
                  "items": { "type": "string", "minLength": 1 }
                },
                "category_id": { "type": ["string", "null"], "minLength": 1 },
                "expected_unfiled": { "type": "object", "maxProperties": 2000,
                    "additionalProperties": { "type": "integer", "minimum": 0 } },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#,
            Idempotency::Idempotent,
            CATEGORIZE,
            categorize,
        ),
        CommandDefinition::plain(
            "txn.split",
            "txn",
            SPLIT_SCHEMA,
            Idempotency::Idempotent,
            SPLIT,
            split,
        ),
        confirm_match,
        CommandDefinition::plain(
            "txn.dismiss_match",
            "txn",
            r#"{
              "type": "object",
              "required": ["hand_id", "statement_id"],
              "additionalProperties": false,
              "properties": {
                "hand_id": { "type": "string", "minLength": 1 },
                "statement_id": { "type": "string", "minLength": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            DISMISS,
            dismiss,
        ),
        CommandDefinition::plain(
            "txn.reconsider_match",
            "txn",
            r#"{
              "type": "object",
              "required": ["hand_id", "statement_id"],
              "additionalProperties": false,
              "properties": {
                "hand_id": { "type": "string", "minLength": 1 },
                "statement_id": { "type": "string", "minLength": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            &[],
            reconsider,
        ),
        CommandDefinition::plain(
            "txn.transfer",
            "txn",
            r#"{
              "type": "object",
              "required": ["id","other_id","account_id","to_account_id","posted_on","amount"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "other_id": { "type": "string", "minLength": 1 },
                "account_id": { "type": "string", "minLength": 1 },
                "to_account_id": { "type": "string", "minLength": 1 },
                "from_rev": { "type": "integer", "minimum": 0 },
                "to_rev": { "type": "integer", "minimum": 0 },
                "posted_on": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "amount": { "type": "string", "minLength": 1 },
                "to_amount": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 200 },
                "memo": { "type": "string", "maxLength": 2000 }
              }
            }"#,
            Idempotency::Once,
            &[CommandCondition {
                predicate: "accounts_and_amounts_agree",
                check: |ctx| money::checked(pre_move(ctx)),
            }],
            transfer,
        ),
        CommandDefinition::plain(
            "txn.link_transfer",
            "txn",
            r#"{
              "type": "object",
              "required": ["id", "other_id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "other_id": { "type": "string", "minLength": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            TRANSFER,
            link_transfer,
        ),
        CommandDefinition::plain(
            "txn.unlink_transfer",
            "txn",
            r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": { "id": { "type": "string", "minLength": 1 } }
            }"#,
            Idempotency::Idempotent,
            LINE,
            unlink_transfer,
        ),
    ]
}
