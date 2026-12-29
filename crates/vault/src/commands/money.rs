//! Money's verbs for accounts, categories, budgets and checkpoints, and the reads a screen makes
//! of them ([#1135](https://github.com/srikanth235/centraid/issues/1135), #1214).
//!
//! Money says where the member's money went. **Nothing stored is a figure**: no balance, total or
//! rollup is written; a screen derives them at read time ([`balance_on`], [`spending_in_month`],
//! [`budgets_of_month`]). What is written is a decision (a name, a category, a budget, a rule) or a
//! fact the bank stated (a line, a checkpoint).
//!
//! - **An account** is an entity with a type (a lookup: `account_type`), a currency (changing it
//!   rescales every figure kept in it, and is refused when one would lose a fraction), and the
//!   balance it opened with on a day (`opening_on`: lines on or before it
//!   are already in that balance). A statement origin fills it only once a statement is read or its
//!   bank number or column layout is remembered (`origin.ref`, `origin.config`): an account kept by
//!   hand has none. Closing is the `archived` flag, a rename is `entity.retitle`, and trashing an
//!   account takes its lines with it, as a holder takes what it holds (`entity.trash`).
//! - **A line** is [`super::txn`]'s: entered by hand on any account or stated by a bank, with its
//!   categories in `txn_split` (one place, E3). **The amount is signed: money out is negative.**
//! - **A category** is a concept; a group is a category with no parent. Its position in the
//!   hierarchy is its home (`entity.parent_id`).
//! - **A budget** is a category's amount for a month in the vault's currency (it has no currency of
//!   its own), and a checkpoint is a balance the bank stated that a derived balance is compared with.
//!   Neither is part of a category's snapshot (B1): setting one writes no copy of the others.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value as Json, json};

use crate::commands::entity::{STALE_GUARD, with_rev};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::{Kind, fold_label};
use centraid_ontology::money::{currency_name, minor_units};

// ---------------------------------------------------------------------------
// Small helpers. SQL lives in `crates/vault` by construction.
// ---------------------------------------------------------------------------

/// Every month a category has a budget for: a seek by the primary
/// key `(category_id, month)`. `money_walks.rs` plans it.
pub const PLANS_OF_CATEGORY: &str = "SELECT month, currency, amount_minor, carry FROM budget WHERE category_id = ?1 ORDER BY month, currency";

/// A category's budgets of one month, across every category: a seek by `budget_by_month`.
pub const BUDGETS_OF_MONTH: &str = "SELECT category_id, currency, amount_minor, carry FROM budget WHERE month = ?1 ORDER BY category_id, currency";

pub(crate) fn unless(ok: bool, sentence: &str) -> Option<String> {
    (!ok).then(|| sentence.to_owned())
}

/// Whether `id` names a live entity of this kind.
pub(crate) fn is_live(connection: &Connection, id: &str, kind: Kind) -> Result<bool> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(false);
    };
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1 AND kind = ?2 AND deleted_at IS NULL)",
        rusqlite::params![id_bytes, kind.as_str()],
        |row| row.get(0),
    )?)
}

pub(crate) fn is_free(connection: &Connection, id: &str) -> Result<bool> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(true);
    };
    Ok(!connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1)",
        [id_bytes],
        |row| row.get::<_, bool>(0),
    )?)
}

/// Whether the text is a real day, `YYYY-MM-DD`.
pub(crate) fn is_day(connection: &Connection, text: &str) -> Result<bool> {
    Ok(connection.query_row("SELECT date(?1) IS ?1", [text], |row| row.get(0))?)
}

fn is_month(connection: &Connection, text: &str) -> Result<bool> {
    is_day(connection, &format!("{text}-01"))
}

fn integer(ctx: &CommandCtx<'_, '_>, key: &str) -> Option<i64> {
    ctx.input.get(key).and_then(Json::as_i64)
}

/// Canonicalize a bank-stated description by collapsing each run of whitespace to one space.
///
/// Screens use this same operation for parked Money descriptions so previewed text and stored
/// statement rows have identical normalization.
#[must_use]
pub fn canonicalize_description(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Canonicalize names that use the same whitespace rule as statement descriptions.
pub(crate) fn squash(text: &str) -> String {
    canonicalize_description(text)
}

/// A sentence when a category, live and not archived, is not there to file a line under.
pub(crate) fn fileable(connection: &Connection, id: &str) -> Result<Option<String>> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(Some("That category is no longer here.".to_owned()));
    };
    let held: Option<bool> = connection
        .query_row(
            "SELECT archived_at IS NOT NULL FROM entity
              WHERE id = ?1 AND kind = 'category' AND deleted_at IS NULL",
            [id_bytes],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match held {
        None => Some("That category is no longer here.".to_owned()),
        Some(true) => Some("That category is archived. Unarchive it first.".to_owned()),
        Some(false) => None,
    })
}

/// Whether the text names a kind of account (a row of the `account_type` lookup).
fn is_account_type(connection: &Connection, code: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM vocab WHERE domain = 'account_type' AND code = ?1)",
        [code],
        |row| row.get(0),
    )?)
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

/// The bank number as an origin's `ref`: the number, or the account's own id.
fn origin_ref(account_id: &str, number: Option<&str>) -> String {
    number
        .map(str::trim)
        .filter(|number| !number.is_empty())
        .unwrap_or(account_id)
        .to_owned()
}

fn number_is_taken(connection: &Connection, number: &str, except: Option<&str>) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM origin WHERE system = 'statement' AND ref = ?1
                           AND fills IS NOT ?2)",
        rusqlite::params![number.trim(), crate::id::parse_opt_id_bytes(except)?],
        |row| row.get(0),
    )?)
}

fn name_is_taken(connection: &Connection, name: &str, except: Option<&str>) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM entity e
                         WHERE e.kind = 'account' AND e.deleted_at IS NULL AND e.id IS NOT ?2
                           AND lower(trim(e.title)) = lower(trim(?1)))",
        rusqlite::params![name, crate::id::parse_opt_id_bytes(except)?],
        |row| row.get(0),
    )?)
}

/// The statement origin that fills an account, made when there is none (a bank number or a
/// remembered layout is a fact about it, and an import finds it by its home).
fn ensure_origin(ctx: &CommandCtx<'_, '_>, account_id: &str, number: Option<&str>) -> Result<()> {
    let connection = ctx.connection();
    let account_bytes = crate::id::parse_id_bytes(account_id)?;
    let held: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM origin WHERE fills = ?1)",
        [account_bytes],
        |row| row.get(0),
    )?;
    if held {
        return Ok(());
    }
    let title: String = connection.query_row(
        "SELECT title FROM entity WHERE id = ?1",
        [account_bytes],
        |row| row.get(0),
    )?;
    connection.execute(
        "INSERT INTO origin (id, system, ref, label, fills, fills_kind, created_at)
         VALUES (?1, 'statement', ?2, ?3, ?4, 'account', ?5)",
        rusqlite::params![
            crate::id::parse_id_bytes(&ctx.next_id())?,
            origin_ref(account_id, number),
            title,
            account_bytes,
            ctx.now_ms
        ],
    )?;
    Ok(())
}

fn pre_new_account(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    if let Some(id) = ctx.optional_str("id")
        && !is_free(connection, id)?
    {
        return Ok(Some("An account with that `id` already exists.".to_owned()));
    }
    let name = squash(ctx.required_str("title")?);
    if name.is_empty() {
        return Ok(Some("An account needs a name.".to_owned()));
    }
    if name_is_taken(connection, &name, None)? {
        return Ok(Some(
            "You already have an account with that name.".to_owned(),
        ));
    }
    if !is_account_type(connection, ctx.required_str("type")?)? {
        return Ok(Some("Choose a type of account.".to_owned()));
    }
    if let Some(currency) = ctx.optional_str("currency")
        && !is_currency(currency)
    {
        return Ok(Some(NOT_A_CURRENCY.to_owned()));
    }
    if let Some(number) = ctx.optional_str("external_ref")
        && !number.trim().is_empty()
        && number_is_taken(connection, number, None)?
    {
        return Ok(Some(
            "Another account already has that bank number.".to_owned(),
        ));
    }
    opening_sentence(ctx)
}

pub(super) const NOT_A_CURRENCY: &str = "Choose a real currency, like USD.";

fn is_currency(text: &str) -> bool {
    currency_name(&text.trim().to_uppercase()).is_some()
}

fn opening_sentence(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let day = ctx.optional_str("opening_on");
    let amount = integer(ctx, "opening_minor");
    if let Some(day) = day {
        if !is_day(ctx.connection(), day)? {
            return Ok(Some("Enter a real date.".to_owned()));
        }
        if amount.is_none() {
            return Ok(Some("Enter the starting balance for that date.".into()));
        }
    }
    if ctx.input["opening_owed"] == true {
        let kind = match ctx.optional_str("type") {
            Some(value) => value.to_owned(),
            None => ctx.connection().query_row(
                "SELECT type FROM account WHERE id=?1",
                [crate::id::parse_id_bytes(ctx.required_str("id")?)?],
                |row| row.get::<_, String>(0),
            )?,
        };
        if !matches!(kind.as_str(), "credit_card" | "loan") {
            return Ok(Some(
                "Only a credit card or loan has an amount owed.".into(),
            ));
        }
        if amount.is_none_or(|n| n < 0) {
            return Ok(Some("Enter how much you owe without a minus sign.".into()));
        }
    }
    Ok(
        (day.is_none() && (amount.unwrap_or_default() != 0 || ctx.input["opening_owed"] == true))
            .then(|| "An opening balance needs the day it was true.".to_owned()),
    )
}

fn opening_amount(ctx: &CommandCtx<'_, '_>) -> i64 {
    let amount = integer(ctx, "opening_minor").unwrap_or_default();
    if ctx.input["opening_owed"] == true {
        -amount
    } else {
        amount
    }
}

#[derive(serde::Deserialize)]
struct AddAccountInput {
    id: Option<String>,
    title: String,
    #[serde(rename = "type")]
    account_type: String,
    currency: Option<String>,
    opening_on: Option<String>,
    on_budget: Option<bool>,
    external_ref: Option<String>,
}

fn add_account(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddAccountInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let title = squash(&input.title);
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_as(id, Kind::Account, &title)?;
            id.to_owned()
        }
        None => ctx.insert_entity(Kind::Account, &title)?,
    };
    let currency = match input.currency.as_deref() {
        Some(currency) => currency.trim().to_uppercase(),
        None => connection.query_row("SELECT currency FROM vault", [], |row| row.get(0))?,
    };
    connection.execute(
        "INSERT INTO account (id, type, currency, opening_minor, opening_on, on_budget)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            crate::id::parse_id_bytes(&id)?,
            input.account_type,
            currency,
            opening_amount(ctx),
            input.opening_on,
            i64::from(input.on_budget.unwrap_or(true)),
        ],
    )?;
    if let Some(number) = input
        .external_ref
        .as_deref()
        .filter(|number| !number.trim().is_empty())
    {
        ensure_origin(ctx, &id, Some(number))?;
    }
    Ok(json!({ "id": id, "currency": currency }))
}

fn pre_account(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let id = ctx.required_str("id")?;
    Ok(unless(
        is_live(ctx.connection(), id, Kind::Account)?,
        "That account is no longer here.",
    ))
}

/// The tables that keep a figure in an account's currency, each with the filter that reaches the
/// account's rows. `original_*` (another currency) and a budget (per category) are not among them.
const FIGURES: [(&str, &str, &str); 12] = [
    (
        "goal",
        "target_minor",
        "id IN (SELECT id FROM entity WHERE parent_id=?1)",
    ),
    (
        "goal",
        "starting_minor",
        "id IN (SELECT id FROM entity WHERE parent_id=?1)",
    ),
    (
        "goal",
        "monthly_minor",
        "id IN (SELECT id FROM entity WHERE parent_id=?1)",
    ),
    (
        "goal_entry",
        "amount_minor",
        "goal_id IN (SELECT id FROM entity WHERE parent_id=?1)",
    ),
    ("account", "opening_minor", "id = ?1"),
    ("txn", "amount_minor", "account_id = ?1"),
    (
        "txn_split",
        "amount_minor",
        "txn_id IN (SELECT id FROM txn WHERE account_id = ?1)",
    ),
    ("checkpoint", "balance_minor", "account_id = ?1"),
    ("rule", "min_minor", "account_id = ?1"),
    ("rule", "max_minor", "account_id = ?1"),
    (
        "money_repeat_term",
        "amount_minor",
        "repeat_id IN (SELECT id FROM money_repeat WHERE account_id = ?1)",
    ),
    (
        "money_repeat_term",
        "to_amount_minor",
        "repeat_id IN (SELECT id FROM money_repeat WHERE to_account_id = ?1)",
    ),
];

/// How an account's figures scale when its currency changes: `Some((true, f))` multiplies by `f`,
/// `Some((false, f))` divides, `None` leaves them be.
fn scale(connection: &Connection, id: &str, currency: &str) -> Result<Option<(bool, i64)>> {
    let held: String = connection.query_row(
        "SELECT currency FROM account WHERE id = ?1",
        [crate::id::parse_id_bytes(id)?],
        |row| row.get(0),
    )?;
    let (old, new) = (minor_units(&held), minor_units(currency));
    let factor = 10_i64.pow(u32::from(old.abs_diff(new)));
    Ok((old != new).then_some((new > old, factor)))
}

/// A sentence when changing the account to `currency` would lose a fraction of a figure or
/// overflow one.
pub(crate) fn rescale_sentence(
    connection: &Connection,
    id: &str,
    currency: &str,
) -> Result<Option<String>> {
    if let Some(sentence) = super::loan::account_change(connection, id, currency)? {
        return Ok(Some(sentence));
    }
    let scaled = scale(connection, id, currency)?;
    if let Some(sentence) = super::money_repeat::currency_check(connection, id, currency, scaled)? {
        return Ok(Some(sentence));
    }
    let Some((up, factor)) = scaled else {
        return Ok(None);
    };
    let id_bytes = crate::id::parse_id_bytes(id)?;
    for (table, column, filter) in FIGURES {
        if up {
            let widest: Option<i64> = connection.query_row(
                &format!("SELECT MAX(ABS({column})) FROM {table} WHERE {filter}"),
                [id_bytes],
                |row| row.get(0),
            )?;
            if widest.is_some_and(|widest| widest.checked_mul(factor).is_none()) {
                return Ok(Some(format!(
                    "An amount in this account is too large for {currency}."
                )));
            }
        } else {
            let lost: i64 = connection.query_row(
                &format!(
                    "SELECT COUNT(*) FROM {table} WHERE {filter} AND {column} % {factor} <> 0"
                ),
                [id_bytes],
                |row| row.get(0),
            )?;
            if lost > 0 {
                return Ok(Some(format!(
                    "{currency} has no cents, and {lost} figure{} in this account {}.",
                    if lost == 1 { "" } else { "s" },
                    if lost == 1 { "has some" } else { "have some" },
                )));
            }
        }
    }
    Ok(None)
}

/// Give the account `currency`, keeping every figure in the account's currency worth what it was:
/// the digits scale by the change of the currencies' minor units. Whether anything changed.
pub(crate) fn relabel(connection: &Connection, id: &str, currency: &str) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let scaled = scale(connection, id, currency)?;
    super::money_repeat::relabel(connection, id_bytes, currency)?;
    let (up, factor) = scaled.unwrap_or((true, 1));
    let operator = if up { '*' } else { '/' };
    // Change both ends atomically so the range never inverts. The account FK is deferred.
    connection.execute(
        &format!("UPDATE rule SET amount_currency = ?2,
                  min_minor = min_minor {operator} {factor}, max_minor = max_minor {operator} {factor}
                  WHERE account_id = ?1 AND amount_currency IS NOT NULL AND amount_currency <> ?2"),
        rusqlite::params![id_bytes, currency],
    )?;
    if scaled.is_none() {
        return Ok(connection.execute(
            "UPDATE account SET currency = ?2 WHERE id = ?1 AND currency IS NOT ?2",
            rusqlite::params![id_bytes, currency],
        )? > 0);
    }
    for (table, column, filter) in FIGURES
        .iter()
        .filter(|(table, _, _)| !matches!(*table, "rule" | "account"))
    {
        connection.execute(
            &format!("UPDATE {table} SET {column} = {column} {operator} {factor} WHERE {filter}"),
            [id_bytes],
        )?;
    }
    connection.execute(
        &format!(
            "UPDATE account SET currency = ?2, opening_minor = opening_minor {operator} {factor}
              WHERE id = ?1"
        ),
        rusqlite::params![id_bytes, currency],
    )?;
    Ok(true)
}

fn pre_edit_account(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = pre_account(ctx)? {
        return Ok(Some(sentence));
    }
    let connection = ctx.connection();
    let id = ctx.required_str("id")?;
    if let Some(title) = ctx.optional_str("title") {
        let name = squash(title);
        if name.is_empty() {
            return Ok(Some("An account needs a name.".to_owned()));
        }
        if name_is_taken(connection, &name, Some(id))? {
            return Ok(Some(
                "You already have an account with that name.".to_owned(),
            ));
        }
    }
    if let Some(wanted) = ctx.optional_str("type")
        && !is_account_type(connection, wanted)?
    {
        return Ok(Some("Choose a type of account.".to_owned()));
    }
    if ctx.optional_str("type").is_some_and(|kind| kind != "loan")
        && connection.query_row(
            "SELECT loan_first_minor IS NOT NULL FROM account WHERE id=?1",
            [crate::id::parse_id_bytes(id)?],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(Some(
            "Remove the loan terms before changing this account’s type.".to_owned(),
        ));
    }
    if let Some(currency) = ctx.optional_str("currency") {
        if !is_currency(currency) {
            return Ok(Some(NOT_A_CURRENCY.to_owned()));
        }
        if let Some(sentence) = rescale_sentence(connection, id, &currency.trim().to_uppercase())? {
            return Ok(Some(sentence));
        }
    }
    if let Some(number) = ctx.optional_str("external_ref")
        && !number.trim().is_empty()
        && number_is_taken(connection, number, Some(id))?
    {
        return Ok(Some(
            "Another account already has that bank number.".to_owned(),
        ));
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct EditAccountInput {
    id: String,
    title: Option<String>,
    #[serde(rename = "type")]
    account_type: Option<String>,
    currency: Option<String>,
    on_budget: Option<bool>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    external_ref: Option<Option<String>>,
}

fn edit_account(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditAccountInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let id = input.id.as_str();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut changed = false;
    let mut replaced = serde_json::Map::new();
    let (title, account_type, held, on_budget, number) = connection.query_row(
        "SELECT e.title, a.type, a.currency, a.on_budget,
                (SELECT o.ref FROM origin o WHERE o.system = 'statement' AND o.fills = a.id)
           FROM account a JOIN entity e ON e.id = a.id WHERE a.id = ?1",
        [id_bytes],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        },
    )?;
    if let Some(name) = input.title.as_deref().map(squash) {
        if connection.execute(
            "UPDATE entity SET title = ?2 WHERE id = ?1 AND title IS NOT ?2",
            rusqlite::params![id_bytes, &name],
        )? > 0
        {
            changed = true;
            replaced.insert("title".to_owned(), json!(title));
        }
        // The origin, when there is one, is labelled by the account's name.
        connection.execute(
            "UPDATE origin SET label = ?2 WHERE system = 'statement' AND fills = ?1",
            rusqlite::params![id_bytes, &name],
        )?;
    }
    if let Some(wanted) = input.account_type.as_deref()
        && connection.execute(
            "UPDATE account SET type = ?2 WHERE id = ?1 AND type IS NOT ?2",
            rusqlite::params![id_bytes, wanted],
        )? > 0
    {
        changed = true;
        replaced.insert("type".to_owned(), json!(account_type));
    }
    if let Some(currency) = input.currency.as_deref()
        && relabel(connection, id, &currency.trim().to_uppercase())?
    {
        changed = true;
        replaced.insert("currency".to_owned(), json!(held));
    }
    if let Some(budget) = input.on_budget
        && connection.execute(
            "UPDATE account SET on_budget = ?2 WHERE id = ?1 AND on_budget IS NOT ?2",
            rusqlite::params![id_bytes, i64::from(budget)],
        )? > 0
    {
        changed = true;
        replaced.insert("on_budget".to_owned(), json!(on_budget));
    }
    if let Some(wanted) = input.external_ref {
        let wanted = wanted.filter(|wanted| !wanted.trim().is_empty());
        if wanted.is_some() {
            ensure_origin(ctx, id, wanted.as_deref())?;
        }
        let number = number.filter(|number| number != id);
        connection.execute(
            "UPDATE origin SET ref = ?2 WHERE system = 'statement' AND fills = ?1 AND ref IS NOT ?2",
            rusqlite::params![id_bytes, origin_ref(id, wanted.as_deref())],
        )?;
        if number.as_deref() != wanted.as_deref().map(str::trim) {
            changed = true;
            replaced.insert("external_ref".to_owned(), json!(number));
        }
    }
    if changed {
        ctx.touch(id)?;
    }
    let mut answer = json!({ "id": id, "changed": changed });
    if !replaced.is_empty() {
        answer["replaced"] = Json::Object(replaced);
    }
    with_rev(ctx, id, answer)
}

fn pre_set_opening(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = pre_account(ctx)? {
        return Ok(Some(sentence));
    }
    opening_sentence(ctx)
}

#[derive(serde::Deserialize)]
struct SetOpeningInput {
    id: String,
    opening_on: Option<String>,
}

fn set_opening(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: SetOpeningInput = ctx.parse_input()?;
    let changed = ctx.connection().execute(
        "UPDATE account SET opening_minor = ?2, opening_on = ?3
          WHERE id = ?1 AND (opening_minor, opening_on) IS NOT (?2, ?3)",
        rusqlite::params![
            crate::id::parse_id_bytes(&input.id)?,
            opening_amount(ctx),
            input.opening_on
        ],
    )? > 0;
    if changed {
        ctx.touch(&input.id)?;
        with_rev(ctx, &input.id, json!({"id":input.id,"changed":true}))
    } else {
        let mut answer = json!({"id":input.id,"changed":false});
        if let Some(rev) = ctx.input.get("expected_rev") {
            answer["rev"] = rev.clone();
        }
        Ok(answer)
    }
}

fn pre_layout(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = pre_account(ctx)? {
        return Ok(Some(sentence));
    }
    let layout = ctx.input.get("layout").cloned().unwrap_or(Json::Null);
    if layout.is_null() {
        return Ok(None);
    }
    let has = |key: &str| layout.get(key).is_some_and(|value| !value.is_null());
    let missing = match layout.get("sign_mode").and_then(Json::as_str) {
        Some("debit_credit") => !(has("debit_col") && has("credit_col")),
        Some("indicator") => {
            !(has("amount_col") && has("indicator_col") && has("indicator_out_value"))
        }
        _ => !has("amount_col"),
    };
    Ok(missing.then(|| "Choose which column holds the amount.".to_owned()))
}

#[derive(serde::Deserialize)]
struct RememberLayoutInput {
    id: String,
    layout: Option<Json>,
}

/// Remember how the account's statements are laid out, for the next one: the layout is the
/// statement origin's `config` (a JSON object the vault defines, so it carries `"v":1`). A `null`
/// layout forgets it. The answer names the layout it replaced (`null` when none was remembered),
/// which is how the act is taken back.
fn remember_layout(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: RememberLayoutInput = ctx.parse_input()?;
    let layout = input.layout.filter(|layout| !layout.is_null());
    if layout.is_some() {
        ensure_origin(ctx, &input.id, None)?;
    }
    let stored = layout.map(|mut layout| {
        if let Some(object) = layout.as_object_mut() {
            object.insert("v".to_owned(), json!(1));
        }
        layout.to_string()
    });
    let id_bytes = crate::id::parse_id_bytes(&input.id)?;
    let held: Option<String> = ctx
        .connection()
        .query_row(
            "SELECT config FROM origin WHERE system = 'statement' AND fills = ?1",
            [id_bytes],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let saved = ctx.connection().execute(
        "UPDATE origin SET config = ?2
          WHERE system = 'statement' AND fills = ?1 AND config IS NOT ?2",
        rusqlite::params![id_bytes, stored],
    )? > 0;
    if !saved {
        return Ok(json!({ "saved": false }));
    }
    let replaced = held
        .as_deref()
        .and_then(|text| serde_json::from_str::<Json>(text).ok())
        .map(|mut layout| {
            if let Some(object) = layout.as_object_mut() {
                object.remove("v");
            }
            layout
        })
        .unwrap_or(Json::Null);
    Ok(json!({ "saved": true, "replaced": { "layout": replaced } }))
}

// ---------------------------------------------------------------------------
// What an account stood at, derived
// ---------------------------------------------------------------------------

/// The statement behind [`balance_on`]: one range of the account's lines by day. `money.rs`'s plan
/// test reads it.
pub const POSTED_BETWEEN: &str = "SELECT COALESCE(SUM(t.amount_minor), 0)
   FROM txn t CROSS JOIN entity e ON e.id = t.id
  WHERE t.account_id = ?1 AND t.posted_on > ?2 AND t.posted_on <= ?3
    AND t.status = 'posted' AND e.deleted_at IS NULL";

/// The statement behind [`spending_in_month`]: the month's lines by day, each line's parts by key.
pub const SPENDING_OF_MONTH: &str =
    "SELECT a.currency, s.category_id, COALESCE(s.amount_minor, t.amount_minor)
   FROM txn t INDEXED BY txn_by_day
   CROSS JOIN entity e ON e.id = t.id
   CROSS JOIN account a ON a.id = t.account_id
   LEFT JOIN txn_split s ON s.txn_id = t.id
  WHERE t.posted_on >= ?1 AND t.posted_on < ?2 AND t.status = 'posted'
    AND e.deleted_at IS NULL AND a.on_budget = 1
    AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id)
    AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)";

/// The sum of an account's posted lines after `after` (exclusive; `None` is the start of time) and
/// up to `until` (inclusive), the lines in the trash left out: a range of the account's lines by
/// day (`txn_by_account_day`).
fn posted_between(
    connection: &Connection,
    account_id: &str,
    after: Option<&str>,
    until: &str,
) -> Result<i64> {
    Ok(connection.query_row(
        POSTED_BETWEEN,
        rusqlite::params![
            crate::id::parse_id_bytes(account_id)?,
            after.unwrap_or(""),
            until
        ],
        |row| row.get(0),
    )?)
}

/// What the account stood at on `day`: the balance it opened with plus the posted lines after the
/// day it opened on, up to `day`; before that day, the balance it opened with less the lines in
/// between. Derived at read time and written nowhere. `None` when there is no such account.
///
/// # Errors
/// A database error.
pub fn balance_on(connection: &Connection, account_id: &str, day: &str) -> Result<Option<i64>> {
    let Some(account_bytes) = crate::id::try_parse_id_bytes(account_id) else {
        return Ok(None);
    };
    let Some((opening, opening_on)) = connection
        .query_row(
            "SELECT opening_minor, opening_on FROM account WHERE id = ?1",
            [account_bytes],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    Ok(Some(match opening_on.as_deref() {
        None => opening + posted_between(connection, account_id, None, day)?,
        Some(opened) if day >= opened => {
            opening + posted_between(connection, account_id, Some(opened), day)?
        }
        Some(opened) => opening - posted_between(connection, account_id, Some(day), opened)?,
    }))
}

/// A balance the bank stated, and what the lines say it should have been.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointGap {
    pub day: String,
    pub stated_minor: i64,
    pub derived_minor: i64,
}

/// An account's checkpoints, oldest first, each beside the balance the lines derive for its day.
/// A gap is where a statement is missing a line or a hand line is wrong.
///
/// # Errors
/// A database error.
pub fn checkpoint_gaps(connection: &Connection, account_id: &str) -> Result<Vec<CheckpointGap>> {
    let stated: Vec<(String, i64)> = connection
        .prepare_cached(
            "SELECT day, balance_minor FROM checkpoint WHERE account_id = ?1 ORDER BY day",
        )?
        .query_map([crate::id::parse_id_bytes(account_id)?], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    stated
        .into_iter()
        .map(|(day, stated_minor)| {
            Ok(CheckpointGap {
                derived_minor: balance_on(connection, account_id, &day)?.unwrap_or(0),
                day,
                stated_minor,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// What a month spent, and what was planned
// ---------------------------------------------------------------------------

/// What a month holds in one currency and one category (`None`: no category): the signed sum of
/// the parts filed there, so money out is negative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spent {
    pub currency: String,
    pub category_id: Option<String>,
    pub amount_minor: i64,
}

/// The month's lines that count toward a plan, summed by currency and category: posted, on a
/// budgeted account, not in the trash and not a half of a transfer (money moved between the
/// member's own accounts is not spent). One walk of the month by day (`txn_by_day`) with a seek of
/// each line's parts by key; the sum is made here, so the plan has no sort.
///
/// # Errors
/// A database error.
pub fn spending_in_month(connection: &Connection, month: &str) -> Result<Vec<Spent>> {
    let first = format!("{month}-01");
    let next: String =
        connection.query_row("SELECT date(?1, '+1 month')", [&first], |row| row.get(0))?;
    let mut statement = connection.prepare_cached(SPENDING_OF_MONTH)?;
    let mut sums: BTreeMap<(String, Option<String>), i64> = BTreeMap::new();
    let mut rows = statement.query([&first, &next])?;
    while let Some(row) = rows.next()? {
        *sums
            .entry((row.get(0)?, crate::id::get_opt_id(row, 1)?))
            .or_default() += row.get::<_, i64>(2)?;
    }
    Ok(sums
        .into_iter()
        .map(|((currency, category_id), amount_minor)| Spent {
            currency,
            category_id,
            amount_minor,
        })
        .collect())
}

/// What a category was budgeted for a month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budgeted {
    pub category_id: String,
    pub currency: String,
    pub amount_minor: i64,
    pub carry: bool,
}

/// Every budget of one month.
///
/// # Errors
/// A database error.
pub fn budgets_of_month(connection: &Connection, month: &str) -> Result<Vec<Budgeted>> {
    Ok(connection
        .prepare_cached(BUDGETS_OF_MONTH)?
        .query_map([month], |row| {
            Ok(Budgeted {
                category_id: crate::id::get_id(row, 0)?,
                currency: row.get(1)?,
                amount_minor: row.get(2)?,
                carry: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

// ---------------------------------------------------------------------------
// Budgets and checkpoints
// ---------------------------------------------------------------------------

fn resolve_budget_currency(connection: &Connection, explicit: Option<&str>) -> Result<String> {
    if let Some(code) = explicit {
        return Ok(code.to_owned());
    }
    Ok(connection
        .query_row("SELECT currency FROM vault WHERE id = 1", [], |row| {
            row.get::<_, String>(0)
        })
        .optional()?
        .unwrap_or_else(|| "USD".to_owned()))
}

fn pre_plan(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    if !is_month(connection, ctx.required_str("month")?)? {
        return Ok(Some("Enter a real month.".to_owned()));
    }
    if !is_live(connection, ctx.required_str("category_id")?, Kind::Category)? {
        return Ok(Some("That category is no longer here.".to_owned()));
    }
    if let Some(currency) = ctx.optional_str("currency")
        && currency_name(currency).is_none()
    {
        return Ok(Some(NOT_A_CURRENCY.to_owned()));
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct SetPlanInput {
    month: String,
    category_id: String,
    currency: Option<String>,
    amount_minor: Option<i64>,
    carry: Option<bool>,
}

fn set_plan(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: SetPlanInput = ctx.parse_input()?;
    let (month, category) = (input.month.as_str(), input.category_id.as_str());
    let category_bytes = crate::id::parse_id_bytes(category)?;
    let currency = resolve_budget_currency(ctx.connection(), input.currency.as_deref())?;
    // What the month held before, so the act is taken back by setting it again (or by removing
    // the budget when there was none): a budget is no part of a record, so the history keeps none.
    let before: Option<(i64, bool)> = ctx
        .connection()
        .query_row(
            "SELECT amount_minor, carry FROM budget WHERE month = ?1 AND category_id = ?2 AND currency = ?3",
            rusqlite::params![month, category_bytes, &currency],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let replaced = |changed: bool| -> Json {
        if !changed {
            return Json::Null;
        }
        match &before {
            Some((amount, carry)) => json!({ "amount_minor": amount, "carry": carry }),
            None => json!({ "amount_minor": null }),
        }
    };
    let Some(amount) = input.amount_minor else {
        // `null` removes the budget for that month and currency.
        let removed = ctx.connection().execute(
            "DELETE FROM budget WHERE month = ?1 AND category_id = ?2 AND currency = ?3",
            rusqlite::params![month, category_bytes, &currency],
        )? > 0;
        let current = if removed {
            None
        } else {
            before.as_ref().map(
                |(amount_minor, carry)| json!({ "amount_minor": amount_minor, "carry": carry }),
            )
        };
        return Ok(json!({
            "changed": removed,
            "replaced": replaced(removed),
            "budget_undo": removed.then(|| json!({
                "category_id": category,
                "month": month,
                "currency": &currency,
                "expected_current": current,
                "restore": before.as_ref().map(|(amount_minor, carry)| json!({ "amount_minor": amount_minor, "carry": carry }))
            }))
        }));
    };
    let carry = input.carry.map(i64::from);
    let changed = ctx.connection().execute(
        "INSERT INTO budget (category_id, month, currency, amount_minor, carry)
         VALUES (?1, ?2, ?3, ?4, COALESCE(?5, 0))
         ON CONFLICT (category_id, month, currency) DO UPDATE SET
           amount_minor = excluded.amount_minor,
           carry = COALESCE(?5, budget.carry)
         WHERE budget.amount_minor IS NOT excluded.amount_minor
            OR (?5 IS NOT NULL AND budget.carry IS NOT ?5)",
        rusqlite::params![category_bytes, month, &currency, amount, carry],
    )? > 0;
    let current: Option<(i64, bool)> = ctx
        .connection()
        .query_row(
            "SELECT amount_minor, carry FROM budget WHERE month = ?1 AND category_id = ?2 AND currency = ?3",
            rusqlite::params![month, category_bytes, &currency],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(json!({
        "changed": changed,
        "replaced": replaced(changed),
        "budget_undo": changed.then(|| json!({
            "category_id": category,
            "month": month,
            "currency": currency,
            "expected_current": current.map(|(amount_minor, carry)| json!({ "amount_minor": amount_minor, "carry": carry })),
            "restore": before.map(|(amount_minor, carry)| json!({ "amount_minor": amount_minor, "carry": carry }))
        }))
    }))
}

fn pre_carry(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    if !is_month(connection, ctx.required_str("month")?)? {
        return Ok(Some("Enter a real month.".to_owned()));
    }
    if let Some(currency) = ctx.optional_str("currency")
        && currency_name(currency).is_none()
    {
        return Ok(Some(NOT_A_CURRENCY.to_owned()));
    }
    let currency = resolve_budget_currency(connection, ctx.optional_str("currency"))?;
    let found: bool = match crate::id::try_parse_id_bytes(ctx.required_str("category_id")?) {
        Some(cat_bytes) => connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM budget WHERE month = ?1 AND category_id = ?2 AND currency = ?3)",
            rusqlite::params![ctx.required_str("month")?, cat_bytes, currency],
            |row| row.get(0),
        )?,
        None => false,
    };
    Ok(unless(found, "Set an amount for that month first."))
}

#[derive(serde::Deserialize)]
struct SetCarryInput {
    month: String,
    category_id: String,
    currency: Option<String>,
    carry: Option<bool>,
}

fn set_carry(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: SetCarryInput = ctx.parse_input()?;
    let category_bytes = crate::id::parse_id_bytes(&input.category_id)?;
    let currency = resolve_budget_currency(ctx.connection(), input.currency.as_deref())?;
    let before: Option<bool> = ctx
        .connection()
        .query_row(
            "SELECT carry FROM budget WHERE month = ?1 AND category_id = ?2 AND currency = ?3",
            rusqlite::params![input.month.as_str(), category_bytes, &currency],
            |row| row.get(0),
        )
        .optional()?;
    let changed = ctx.connection().execute(
        "UPDATE budget SET carry = ?1 WHERE month = ?2 AND category_id = ?3 AND currency = ?4 AND carry IS NOT ?1",
        rusqlite::params![
            i64::from(input.carry.unwrap_or(false)),
            input.month,
            category_bytes,
            &currency,
        ],
    )? > 0;
    let after: Option<(i64, bool)> = ctx
        .connection()
        .query_row(
            "SELECT amount_minor, carry FROM budget WHERE month = ?1 AND category_id = ?2 AND currency = ?3",
            rusqlite::params![input.month.as_str(), category_bytes, &currency],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(json!({
        "changed": changed,
        "replaced": before.filter(|_| changed).map(|carry| json!({ "carry": carry })),
        "budget_undo": changed.then(|| {
            json!({
                "category_id": input.category_id,
                "month": input.month,
                "currency": currency,
                "expected_current": after.map(|(amount_minor, carry)| json!({ "amount_minor": amount_minor, "carry": carry })),
                "restore": before.map(|carry| {
                    after.map(|(amount_minor, _)| json!({ "amount_minor": amount_minor, "carry": carry }))
                })
            })
        })
    }))
}

fn pre_checkpoint(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    if !is_live(connection, ctx.required_str("account_id")?, Kind::Account)? {
        return Ok(Some("That account is no longer here.".to_owned()));
    }
    Ok(unless(
        is_day(connection, ctx.required_str("day")?)?,
        "Enter a real date.",
    ))
}

#[derive(serde::Deserialize)]
struct RecordCheckpointInput {
    account_id: String,
    day: String,
    balance_minor: Option<i64>,
}

/// A balance the bank stated on a day. Stating it again, or differently, is the
/// same row: the latest word for the day stands.
fn record_checkpoint(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: RecordCheckpointInput = ctx.parse_input()?;
    let account_bytes = crate::id::parse_id_bytes(&input.account_id)?;
    let before: Option<i64> = ctx
        .connection()
        .query_row(
            "SELECT balance_minor FROM checkpoint WHERE account_id = ?1 AND day = ?2",
            rusqlite::params![account_bytes, input.day],
            |row| row.get(0),
        )
        .optional()?;
    let written = match input.balance_minor {
        Some(balance) => {
            ctx.connection().execute(
                "INSERT INTO checkpoint (account_id, day, balance_minor) VALUES (?1, ?2, ?3)
             ON CONFLICT (account_id, day) DO UPDATE SET balance_minor = excluded.balance_minor
              WHERE checkpoint.balance_minor IS NOT excluded.balance_minor",
                rusqlite::params![account_bytes, input.day, balance],
            )? > 0
        }
        None => {
            ctx.connection().execute(
                "DELETE FROM checkpoint WHERE account_id = ?1 AND day = ?2",
                rusqlite::params![account_bytes, input.day],
            )? > 0
        }
    };
    Ok(json!({
        "written": written,
        "replaced": written.then(|| before.map(|balance_minor| json!({ "balance_minor": balance_minor }))),
        "checkpoint_undo": written.then(|| json!({
            "account_id": input.account_id,
            "day": input.day,
            "expected_balance_minor": input.balance_minor,
            "restore_balance_minor": before
        }))
    }))
}

// ---------------------------------------------------------------------------
// Categories
// ---------------------------------------------------------------------------

fn pre_new_category(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let title = squash(ctx.required_str("title")?);
    if fold_label(&title).is_empty() {
        return Ok(Some("A category needs a name.".to_owned()));
    }
    let parent_key = match ctx.optional_str("parent_id") {
        None => None,
        Some(parent) => {
            // Two levels: a category goes under a group, and a group under nothing.
            if !is_live(connection, parent, Kind::Category)? {
                return Ok(Some("That group is no longer here.".to_owned()));
            }
            let held: Option<(String, Option<String>)> = connection
                .query_row(
                    "SELECT c.key, e.parent_id FROM grouping c JOIN entity e ON e.id = c.id
                      WHERE c.id = ?1",
                    [crate::id::parse_id_bytes(parent)?],
                    |row| Ok((row.get(0)?, crate::id::get_opt_id(row, 1)?)),
                )
                .optional()?;
            match held {
                Some((key, None)) => Some(key),
                _ => {
                    return Ok(Some(
                        "A category goes under a group, not under another category.".to_owned(),
                    ));
                }
            }
        }
    };
    let key = category_key(parent_key.as_deref(), &title);
    let taken: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM grouping WHERE kind = 'category' AND key = ?1)",
        [&key],
        |row| row.get(0),
    )?;
    Ok(unless(
        !taken,
        "There’s already a category with that name there.",
    ))
}

/// A category's key: its folded name, under its group's key when it has one.
fn category_key(group: Option<&str>, title: &str) -> String {
    match group {
        Some(group) => format!("{group}.{}", fold_label(title)),
        None => fold_label(title),
    }
}

/// A rename changes the lookup key as well as the category title. Renaming a group also changes
/// every child's derived key; those assignments are checked together before any are written.
fn category_rename_keys(
    connection: &Connection,
    id: &str,
    title: &str,
) -> Result<Vec<(String, String)>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let held: Option<(Option<String>, String)> = connection
        .query_row(
            "SELECT e.parent_id, c.key FROM entity e JOIN grouping c ON c.id = e.id
              WHERE e.id = ?1 AND e.kind = 'category'",
            [id_bytes],
            |row| Ok((crate::id::get_opt_id(row, 0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((parent_id, _)) = held else {
        return Ok(Vec::new());
    };

    if let Some(parent_id) = parent_id {
        let group_key: String = connection.query_row(
            "SELECT key FROM grouping WHERE id = ?1 AND kind = 'category'",
            [crate::id::parse_id_bytes(&parent_id)?],
            |row| row.get(0),
        )?;
        return Ok(vec![(id.to_owned(), category_key(Some(&group_key), title))]);
    }

    let group_key = category_key(None, title);
    let mut assignments = vec![(id.to_owned(), group_key.clone())];
    let mut children = connection.prepare(
        "SELECT e.id, e.title FROM entity e JOIN grouping c ON c.id = e.id
          WHERE e.kind = 'category' AND e.parent_id = ?1 ORDER BY e.id",
    )?;
    assignments.extend(
        children
            .query_map([id_bytes], |row| {
                let child_id: String = crate::id::get_id(row, 0)?;
                let child_title: String = row.get(1)?;
                Ok((child_id, category_key(Some(&group_key), &child_title)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    );
    Ok(assignments)
}

/// The title a category stores and the key uses.
pub(crate) fn category_retitle_title(title: &str) -> String {
    squash(title)
}

/// Refuse category key collisions before a retitle or historical inverse writes anything.
pub(crate) fn category_retitle_refusal(
    connection: &Connection,
    id: &str,
    title: &str,
) -> Result<Option<String>> {
    let assignments = category_rename_keys(connection, id, title)?;
    if assignments.is_empty() {
        return Ok(None);
    }
    let affected: std::collections::BTreeSet<&str> =
        assignments.iter().map(|(id, _)| id.as_str()).collect();
    let wanted: std::collections::BTreeSet<&str> =
        assignments.iter().map(|(_, key)| key.as_str()).collect();
    if wanted.len() != assignments.len() {
        return Ok(Some(
            "There’s already a category with that name there.".to_owned(),
        ));
    }
    let mut statement =
        connection.prepare("SELECT id FROM grouping WHERE kind = 'category' AND key = ?1")?;
    let mut conflicts = false;
    for key in wanted {
        if let Some(other_id) = statement
            .query_row([key], |row| crate::id::get_id(row, 0))
            .optional()?
            && !affected.contains(other_id.as_str())
        {
            conflicts = true;
            break;
        }
    }
    Ok(conflicts.then(|| "There’s already a category with that name there.".to_owned()))
}

/// Apply the derived category key assignments after the entity title changed in the same
/// command transaction. The precondition has already checked collisions; this recheck keeps
/// historical restore paths safe as well.
pub(crate) fn retitle_category_keys(connection: &Connection, id: &str, title: &str) -> Result<()> {
    let assignments = category_rename_keys(connection, id, title)?
        .into_iter()
        .map(|(entity_id, key)| {
            let held: Option<String> = connection
                .query_row(
                    "SELECT key FROM grouping WHERE id = ?1 AND kind = 'category'",
                    [crate::id::parse_id_bytes(&entity_id)?],
                    |row| row.get(0),
                )
                .optional()?;
            Ok::<_, crate::error::VaultError>(
                (held.as_deref() != Some(key.as_str())).then_some((entity_id, key)),
            )
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if assignments.is_empty() {
        return Ok(());
    }
    if category_retitle_refusal(connection, id, title)?.is_some() {
        return Err(crate::error::VaultError::Refused {
            sentence: "There’s already a category with that name there.".to_owned(),
        });
    }
    // A group key can become one of its own old child keys. Stage the complete affected set under
    // unique temporary keys so those legitimate re-keys do not depend on row update order.
    for (index, (entity_id, _)) in assignments.iter().enumerate() {
        let mut suffix = 0;
        let temporary = loop {
            let candidate = format!("\u{001f}category:{entity_id}:{index}:{suffix}");
            let exists: bool = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM grouping WHERE kind = 'category' AND key = ?1)",
                [&candidate],
                |row| row.get(0),
            )?;
            if !exists {
                break candidate;
            }
            suffix += 1;
        };
        connection.execute(
            "UPDATE grouping SET key = ?2 WHERE id = ?1 AND kind = 'category'",
            rusqlite::params![crate::id::parse_id_bytes(entity_id)?, temporary],
        )?;
    }
    for (entity_id, key) in assignments {
        connection.execute(
            "UPDATE grouping SET key = ?2 WHERE id = ?1 AND kind = 'category'",
            rusqlite::params![crate::id::parse_id_bytes(&entity_id)?, key],
        )?;
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct AddCategoryInput {
    id: Option<String>,
    title: String,
    parent_id: Option<String>,
}

fn add_category(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddCategoryInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let parent = input.parent_id.as_deref();
    let group_key: Option<String> = match parent {
        Some(parent) => Some(connection.query_row(
            "SELECT key FROM grouping WHERE id = ?1",
            [crate::id::parse_id_bytes(parent)?],
            |row| row.get(0),
        )?),
        None => None,
    };
    let title = squash(&input.title);
    let key = category_key(group_key.as_deref(), &title);
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_in(id, Kind::Category, &title, parent)?;
            id.to_owned()
        }
        None => ctx.insert_entity_under(Kind::Category, &title, parent)?,
    };
    connection.execute(
        "INSERT INTO grouping (is_label, id, kind, key) VALUES (1, ?1, 'category', ?2)",
        rusqlite::params![crate::id::parse_id_bytes(&id)?, key],
    )?;
    Ok(json!({ "id": id }))
}

fn pre_delete_category(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let id = ctx.required_str("id")?;
    if !is_live(connection, id, Kind::Category)? {
        return Ok(Some("That category is no longer here.".to_owned()));
    }
    let holds: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE parent_id = ?1 AND kind = 'category')",
        [crate::id::parse_id_bytes(id)?],
        |row| row.get(0),
    )?;
    Ok(holds.then(|| "Delete the categories in this group first.".to_owned()))
}

/// Its budgets and rules go with it; its transactions stay, with no category.
fn delete_category(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let id = ctx.required_str("id")?.to_owned();
    let unfiled = crate::commands::txn::unfile_parts_of(ctx, &id)?;
    let mut deleted = Vec::new();
    crate::commands::entity::purge_one(ctx, &id, &mut deleted)?;
    Ok(json!({ "deleted": deleted, "unfiled": unfiled }))
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const NEW_ACCOUNT: &[CommandCondition] = &[CommandCondition {
        predicate: "account_is_new_and_named",
        check: pre_new_account,
    }];
    const SET_OPENING: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "account_exists_and_opening_has_its_day",
            check: pre_set_opening,
        },
    ];
    const EDIT_ACCOUNT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "account_edit_is_sound",
            check: pre_edit_account,
        },
    ];
    const LAYOUT: &[CommandCondition] = &[CommandCondition {
        predicate: "layout_names_its_columns",
        check: pre_layout,
    }];
    const PLAN: &[CommandCondition] = &[CommandCondition {
        predicate: "plan_is_for_a_month_and_a_category",
        check: pre_plan,
    }];
    const CARRY: &[CommandCondition] = &[CommandCondition {
        predicate: "plan_exists",
        check: pre_carry,
    }];
    const CHECKPOINT: &[CommandCondition] = &[CommandCondition {
        predicate: "checkpoint_is_for_an_account_and_a_day",
        check: pre_checkpoint,
    }];
    const DELETE_CATEGORY: &[CommandCondition] = &[CommandCondition {
        predicate: "category_holds_no_others",
        check: pre_delete_category,
    }];
    const NEW_CATEGORY: &[CommandCondition] = &[CommandCondition {
        predicate: "category_is_new_and_under_a_group",
        check: pre_new_category,
    }];

    vec![
        CommandDefinition::plain(
            "account.add",
            "account",
            r#"{
              "type": "object",
              "required": ["title", "type"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "minLength": 1, "maxLength": 80 },
                "type": { "type": "string", "minLength": 1, "maxLength": 40 },
                "currency": { "type": "string", "minLength": 3, "maxLength": 3 },
                "on_budget": { "type": "boolean" },
                "external_ref": { "type": "string", "minLength": 1, "maxLength": 64 },
                "opening_minor": { "type": "integer" },
                "opening_owed": { "type": "boolean" },
                "opening_on": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" }
              }
            }"#,
            Idempotency::Once,
            NEW_ACCOUNT,
            add_account,
        ),
        CommandDefinition::plain(
            "account.edit",
            "account",
            r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "minLength": 1, "maxLength": 80 },
                "type": { "type": "string", "minLength": 1, "maxLength": 40 },
                "currency": { "type": "string", "minLength": 3, "maxLength": 3 },
                "on_budget": { "type": "boolean" },
                "external_ref": { "type": ["string", "null"], "minLength": 1, "maxLength": 64 },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#,
            Idempotency::Idempotent,
            EDIT_ACCOUNT,
            edit_account,
        ),
        CommandDefinition::plain(
            "account.set_opening",
            "account",
            r#"{
              "type": "object",
              "required": ["id", "opening_minor"],
              "additionalProperties": false,
              "properties": {
                "expected_rev": { "type": "integer", "minimum": 0 },
                "id": { "type": "string", "minLength": 1 },
                "opening_minor": { "type": "integer" },
                "opening_owed": { "type": "boolean" },
                "opening_on": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" }
              }
            }"#,
            Idempotency::Idempotent,
            SET_OPENING,
            set_opening,
        ),
        CommandDefinition::plain(
            "account.remember_layout",
            "account",
            concat!(
                r#"{
              "type": "object",
              "required": ["id", "layout"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "layout": "#,
                crate::commands::txn_import::layout_schema!(),
                r#"
              }
            }"#
            ),
            Idempotency::Idempotent,
            LAYOUT,
            remember_layout,
        ),
        CommandDefinition::plain(
            "budget.set",
            "budget",
            r#"{
              "type": "object",
              "required": ["month", "category_id", "amount_minor"],
              "additionalProperties": false,
              "properties": {
                "month": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}$" },
                "category_id": { "type": "string", "minLength": 1 },
                "currency": { "type": "string", "pattern": "^[A-Z]{3}$" },
                "amount_minor": { "type": ["integer", "null"], "minimum": 0 },
                "carry": { "type": "boolean" }
              }
            }"#,
            Idempotency::Idempotent,
            PLAN,
            set_plan,
        ),
        CommandDefinition::plain(
            "budget.set_carry",
            "budget",
            r#"{
              "type": "object",
              "required": ["month", "category_id", "carry"],
              "additionalProperties": false,
              "properties": {
                "month": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}$" },
                "category_id": { "type": "string", "minLength": 1 },
                "currency": { "type": "string", "pattern": "^[A-Z]{3}$" },
                "carry": { "type": "boolean" }
              }
            }"#,
            Idempotency::Idempotent,
            CARRY,
            set_carry,
        ),
        CommandDefinition::plain(
            "checkpoint.record",
            "checkpoint",
            r#"{
              "type": "object",
              "required": ["account_id", "day", "balance_minor"],
              "additionalProperties": false,
              "properties": {
                "account_id": { "type": "string", "minLength": 1 },
                "day": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "balance_minor": { "type": ["integer", "null"] }
              }
            }"#,
            Idempotency::Idempotent,
            CHECKPOINT,
            record_checkpoint,
        ),
        CommandDefinition::plain(
            "category.add",
            "category",
            r#"{
              "type": "object",
              "required": ["title"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "minLength": 1, "maxLength": 60 },
                "parent_id": { "type": "string", "minLength": 1 }
              }
            }"#,
            Idempotency::Once,
            NEW_CATEGORY,
            add_category,
        ),
        crate::commands::entity::permanent(CommandDefinition::plain(
            "category.delete",
            "category",
            r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": { "id": { "type": "string", "minLength": 1 } }
            }"#,
            Idempotency::Once,
            DELETE_CATEGORY,
            delete_category,
        )),
    ]
}
