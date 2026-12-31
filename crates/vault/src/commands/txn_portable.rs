//! MONEY AS PORTABLE FILES (#1185): `transaction.export_csv`, the transactions of every account, of
//! one account, or one transaction (what a transaction page shares) as one CSV file (RFC 4180),
//! and `transaction.export_json`, the full Money ledger (`centraid.money.v1`) streamed as JSON.
//! Writes nothing.
//!
//! One row per transaction, newest last as the statement reads: the day, the value date, the
//! account, the payee (the member's name for the line, else the bank's words), the bank's own
//! words, the categories (a split line names each, in order, with parent group when nested), the
//! amount as a plain decimal with its currency code (the account's) in the next column (money out
//! is negative), the status, the memo (the member's, else the bank's), the check number, what a
//! foreign purchase was charged and where the line came from (`statement` or `hand`). Lines in
//! the trash, and the lines of a trashed account, are not in it. Fields holding a comma, a quote
//! or a line break are quoted with the quote doubled; lines end in CRLF; the text is UTF-8.

use std::fs::{self, File};
use std::io::{BufWriter, Write};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value as Json;

use crate::bytes::BlobStore;
use crate::commands::csv::{self, row, text_row, words};
use crate::commands::document_portable::clear;
use crate::commands::money::{decimal, flow, magnitude};
use crate::commands::note_portable::file_stem;
use crate::commands::{CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};

/// The header row.
const HEADER: [&str; 14] = [
    "Date",
    "Value date",
    "Account",
    "Payee",
    "Description",
    "Category",
    "Amount",
    "Currency",
    "Status",
    "Memo",
    "Check number",
    "Original amount",
    "Original currency",
    "Entered",
];

/// One transaction as the file reads it.
struct Line {
    day: String,
    value_date: String,
    account: String,
    payee: String,
    bank: String,
    category: String,
    amount_minor: i64,
    currency: String,
    status: String,
    memo: String,
    check_number: String,
    original_minor: Option<i64>,
    original_currency: String,
    entered: String,
}

fn lines(connection: &Connection, account: Option<&str>, one: Option<&str>) -> Result<Vec<Line>> {
    let mut statement = connection.prepare_cached(
        "SELECT t.posted_on, t.value_date, a.title, e.title,
                (SELECT s.stated_title FROM source s
                  WHERE s.entity_id = t.id ORDER BY s.seen_at DESC, s.id LIMIT 1),
                (SELECT group_concat(title, '; ') FROM
                   (SELECT CASE WHEN p.title IS NOT NULL THEN p.title || ': ' || c.title ELSE c.title END AS title
                      FROM txn_split s
                      JOIN entity c ON c.id = s.category_id
                      LEFT JOIN entity p ON p.id = c.parent_id AND p.deleted_at IS NULL
                     WHERE s.txn_id = t.id ORDER BY s.position)),
                t.amount_minor, ac.currency, t.status,
                COALESCE(t.memo,
                         (SELECT json_extract(s.stated, '$.line.memo') FROM source s
                           WHERE s.entity_id = t.id ORDER BY s.seen_at DESC, s.id LIMIT 1)),
                COALESCE(t.check_number,
                         (SELECT json_extract(s.stated, '$.line.check_number') FROM source s
                           WHERE s.entity_id = t.id ORDER BY s.seen_at DESC, s.id LIMIT 1)),
                t.original_amount_minor, t.original_currency, t.entered
           FROM txn t
           JOIN entity e ON e.id = t.id
           JOIN entity a ON a.id = t.account_id
           JOIN account ac ON ac.id = t.account_id
          WHERE e.deleted_at IS NULL AND a.deleted_at IS NULL
            AND (?1 IS NULL OR t.account_id = ?1)
            AND (?2 IS NULL OR t.id = ?2)
          ORDER BY t.posted_on, e.n",
    )?;
    let rows = statement
        .query_map(
            rusqlite::params![
                crate::id::parse_opt_id_bytes(account)?,
                crate::id::parse_opt_id_bytes(one)?,
            ],
            |row| {
                // A stated cell may be text or a number (a check number): read it as text.
                let said = |index: usize| -> rusqlite::Result<String> {
                    Ok(match row.get::<_, rusqlite::types::Value>(index)? {
                        rusqlite::types::Value::Text(text) => text,
                        rusqlite::types::Value::Integer(n) => n.to_string(),
                        rusqlite::types::Value::Real(n) => n.to_string(),
                        _ => String::new(),
                    })
                };
                let payee: String = row.get(3)?;
                let bank = said(4)?;
                Ok(Line {
                    day: row.get(0)?,
                    value_date: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    account: row.get(2)?,
                    bank: if bank.is_empty() { payee.clone() } else { bank },
                    payee,
                    category: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    amount_minor: row.get(6)?,
                    currency: row.get(7)?,
                    status: row.get(8)?,
                    memo: said(9)?,
                    check_number: said(10)?,
                    original_minor: row.get(11)?,
                    original_currency: row.get::<_, Option<String>>(12)?.unwrap_or_default(),
                    entered: row.get(13)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn file(rows: &[Line]) -> String {
    let mut text = text_row(&HEADER);
    for line in rows {
        let original = line
            .original_minor
            .map(|minor| decimal(minor, &line.original_currency));
        text.push_str(&row(&[
            words(&line.day),
            words(&line.value_date),
            words(&line.account),
            words(&line.payee),
            words(&line.bank),
            words(&line.category),
            csv::number(&decimal(line.amount_minor, &line.currency)),
            words(&line.currency),
            words(&line.status),
            words(&line.memo),
            words(&line.check_number),
            original.as_deref().map_or_else(|| words(""), csv::number),
            words(&line.original_currency),
            words(&line.entered),
        ]));
    }
    text
}

/// The spreadsheet of every transaction as text, and how many it holds. `transaction.export_csv` answers
/// the same for any scope; the whole-vault export writes this as `Money/transactions.csv`.
pub fn transactions_csv(connection: &Connection) -> Result<(String, usize)> {
    let rows = lines(connection, None, None)?;
    Ok((file(&rows), rows.len()))
}

/// `transaction.export_csv`: every account's transactions, one account's (`account_id`), or one
/// transaction (`transaction_id`, what a transaction page shares) as a spreadsheet file. `day` is
/// the phone's day, for the name of the whole file. Writes nothing.
fn export_csv(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let account = ctx.optional_str("account_id");
    let one = ctx.optional_str("transaction_id");
    let rows = lines(ctx.connection(), account, one)?;
    let name = if let (Some(_), Some(first)) = (one, rows.first()) {
        format!("{} {}", file_stem(&first.payee), first.day)
    } else if let Some(id) = account {
        let title: Option<String> = crate::id::try_parse_id_bytes(id).and_then(|id_bytes| {
            ctx.connection()
                .query_row(
                    "SELECT title FROM entity WHERE id = ?1",
                    [id_bytes],
                    |row| row.get(0),
                )
                .ok()
        });
        title.map_or_else(
            || "Transactions".to_owned(),
            |t| format!("{} transactions", file_stem(&t)),
        )
    } else {
        ctx.optional_str("day").map_or_else(
            || "Money".to_owned(),
            |day| format!("Money {}", file_stem(day)),
        )
    };
    Ok(serde_json::json!({
        "name": format!("{name}.csv"),
        "media_type": "text/csv",
        "count": rows.len(),
        "content": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, file(&rows)),
    }))
}

#[derive(serde::Deserialize)]
struct ExportJsonInput {
    account_id: Option<String>,
    #[serde(default)]
    include_trashed: bool,
}

#[derive(Serialize)]
struct StatementOriginExport {
    #[serde(rename = "ref")]
    reference: String,
    config: Option<Json>,
}

#[derive(Serialize)]
struct AccountExport {
    id: String,
    title: String,
    #[serde(rename = "type")]
    account_type: String,
    currency: String,
    opening: String,
    opening_on: Option<String>,
    on_budget: bool,
    archived_at: Option<String>,
    deleted_at: Option<String>,
    statement: Option<StatementOriginExport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    loan: Option<Json>,
}

#[derive(Serialize)]
struct CategoryExport {
    id: String,
    key: String,
    title: String,
    parent_id: Option<String>,
    archived_at: Option<String>,
    deleted_at: Option<String>,
}

#[derive(Serialize)]
struct BudgetExport {
    category_id: String,
    month: String,
    currency: String,
    amount: String,
    carry: bool,
}

#[derive(Serialize)]
struct CheckpointExport {
    account_id: String,
    day: String,
    balance: String,
}

#[derive(Serialize)]
struct RuleExport {
    id: String,
    scope: String,
    enabled: bool,
    match_mode: String,
    match_text: String,
    min: Option<String>,
    max: Option<String>,
    amount_currency: Option<String>,
    account_id: Option<String>,
    category_id: Option<String>,
    display_name: Option<String>,
    action_json: Option<Json>,
    position: f64,
}

#[derive(Serialize)]
struct SplitExport {
    position: f64,
    category_id: String,
    amount: String,
    flow: &'static str,
    memo: Option<String>,
}

#[derive(Serialize)]
struct TransactionExport {
    id: String,
    account_id: String,
    posted_on: String,
    value_date: Option<String>,
    payee: String,
    stated_description: Option<String>,
    amount: String,
    flow: &'static str,
    currency: String,
    status: String,
    entered: String,
    memo: Option<String>,
    check_number: Option<String>,
    original_amount: Option<String>,
    original_currency: Option<String>,
    arrived_via: Option<String>,
    arrived_label: Option<String>,
    deleted_at: Option<String>,
    tags: Vec<String>,
    splits: Vec<SplitExport>,
}

#[derive(Serialize)]
struct TransferExport {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    made_together: bool,
    outflow_id: String,
    inflow_id: String,
}

fn map_json(context: &'static str, error: serde_json::Error) -> VaultError {
    VaultError::Json {
        context: context.to_owned(),
        source: error,
    }
}

pub(super) fn write_json_value<W: Write, T: Serialize>(writer: &mut W, value: &T) -> Result<()> {
    serde_json::to_writer(&mut *writer, value)
        .map_err(|error| map_json("transaction.export_json", error))
}

pub(super) fn write_array_start<W: Write>(writer: &mut W, key: &str) -> Result<()> {
    writer.write_all(b",\"")?;
    writer.write_all(key.as_bytes())?;
    writer.write_all(b"\":[")?;
    Ok(())
}

pub(super) fn write_array_item<W: Write, T: Serialize>(
    writer: &mut W,
    first: &mut bool,
    item: &T,
) -> Result<()> {
    if !*first {
        writer.write_all(b",")?;
    }
    *first = false;
    write_json_value(writer, item)
}

fn said_opt(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get::<_, rusqlite::types::Value>(index)? {
        rusqlite::types::Value::Null | rusqlite::types::Value::Blob(_) => None,
        rusqlite::types::Value::Text(text) => Some(text),
        rusqlite::types::Value::Integer(n) => Some(n.to_string()),
        rusqlite::types::Value::Real(n) => Some(n.to_string()),
    })
}

fn stream_accounts<W: Write>(
    connection: &Connection,
    account_bytes: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "accounts")?;
    let mut stmt = connection.prepare_cached(
        "SELECT a.id, e.title, a.type, a.currency, a.opening_minor, a.opening_on,
                a.on_budget, e.archived_at, e.deleted_at, o.ref, o.config,
                a.loan_first_minor, a.loan_rate_bps, a.loan_payment_minor, a.loan_payment_day, a.loan_paying_id
           FROM account a
           JOIN entity e ON e.id = a.id
           LEFT JOIN origin o ON o.fills = a.id AND o.system = 'statement'
          WHERE (?1 IS NULL OR a.id = ?1)
            AND (?2 != 0 OR e.deleted_at IS NULL)
          ORDER BY e.n",
    )?;
    let mut rows = stmt.query(rusqlite::params![account_bytes, i64::from(include_trashed)])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let statement_ref: Option<String> = row.get(9)?;
        let statement_config: Option<String> = row.get(10)?;
        let statement = match statement_ref {
            Some(reference) => Some(StatementOriginExport {
                reference,
                config: statement_config
                    .as_deref()
                    .map(serde_json::from_str::<Json>)
                    .transpose()
                    .map_err(|error| map_json("origin.config", error))?,
            }),
            None => None,
        };
        let currency: String = row.get(3)?;
        let item = AccountExport {
            id: crate::id::get_id(row, 0)?,
            title: row.get(1)?,
            account_type: row.get(2)?,
            opening: decimal(row.get(4)?, &currency),
            opening_on: row.get(5)?,
            on_budget: row.get::<_, i64>(6)? != 0,
            archived_at: row
                .get::<_, Option<i64>>(7)?
                .map(crate::clock::format_iso_ms),
            deleted_at: row
                .get::<_, Option<i64>>(8)?
                .map(crate::clock::format_iso_ms),
            statement,
            loan: super::loan::terms_of(row)?.map(|terms| terms.input(&currency)),
            currency,
        };
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_goals<W: Write>(
    db: &Connection,
    account: Option<[u8; 16]>,
    trashed: bool,
    writer: &mut W,
) -> Result<()> {
    use crate::id::get_id;
    use serde_json::json;
    write_array_start(writer, "goals")?;
    let mut first = true;
    let mut stmt=db.prepare_cached(
        "SELECT g.id, e.title, e.parent_id, a.currency, g.target_minor, g.by_day, g.starting_minor, g.monthly_minor, e.deleted_at
          FROM goal g JOIN entity e ON e.id=g.id JOIN account a ON a.id=e.parent_id
          WHERE (?1 IS NULL OR e.parent_id=?1) AND (?2 OR e.deleted_at IS NULL) ORDER BY g.id")?;
    let mut rows = stmt.query(rusqlite::params![account, trashed])?;
    while let Some(row) = rows.next()? {
        let currency: String = row.get(3)?;
        let mut item = json!({"id":get_id(row,0)?,"title":row.get::<_,String>(1)?,"account_id":get_id(row,2)?,
            "currency":currency,"target":decimal(row.get(4)?, &currency),"by_day":row.get::<_,Option<String>>(5)?,
            "starting":decimal(row.get(6)?, &currency)});
        if let Some(amount) = row.get::<_, Option<i64>>(7)? {
            item["monthly"] = json!(decimal(amount, &currency));
        }
        if let Some(at) = row.get::<_, Option<i64>>(8)? {
            item["deleted_at"] = json!(at);
        }
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    write_array_start(writer, "goal_entries")?;
    let mut first = true;
    let mut stmt=db.prepare_cached(
        "SELECT x.goal_id,x.entry_id,x.day,x.amount_minor,a.currency FROM goal_entry x JOIN entity e ON e.id=x.goal_id JOIN account a ON a.id=e.parent_id
         WHERE (?1 IS NULL OR e.parent_id=?1) AND (?2 OR e.deleted_at IS NULL) ORDER BY x.goal_id,x.day,x.entry_id")?;
    let mut rows = stmt.query(rusqlite::params![account, trashed])?;
    while let Some(row) = rows.next()? {
        let amount = row.get(3)?;
        let code: String = row.get(4)?;
        write_array_item(
            writer,
            &mut first,
            &json!({"id":get_id(row,0)?,"entry_id":get_id(row,1)?,
            "day":row.get::<_,String>(2)?,"amount":magnitude(amount,&code),"flow":flow(amount)}),
        )?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_categories<W: Write>(
    connection: &Connection,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "categories")?;
    let mut stmt = connection.prepare_cached(
        "SELECT c.id, c.key, e.title, e.parent_id, e.archived_at, e.deleted_at
           FROM grouping c
           JOIN entity e ON e.id = c.id
          WHERE c.kind = 'category' AND e.kind = 'category'
            AND (?1 != 0 OR e.deleted_at IS NULL)
          ORDER BY e.parent_id IS NOT NULL, c.key, e.n",
    )?;
    let mut rows = stmt.query([i64::from(include_trashed)])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let item = CategoryExport {
            id: crate::id::get_id(row, 0)?,
            key: row.get(1)?,
            title: row.get(2)?,
            parent_id: crate::id::get_opt_id(row, 3)?,
            archived_at: row
                .get::<_, Option<i64>>(4)?
                .map(crate::clock::format_iso_ms),
            deleted_at: row
                .get::<_, Option<i64>>(5)?
                .map(crate::clock::format_iso_ms),
        };
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_budgets<W: Write>(
    connection: &Connection,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "budgets")?;
    let mut stmt = connection.prepare_cached(
        "SELECT b.category_id, b.month, b.currency, b.amount_minor, b.carry
           FROM budget b
           JOIN entity e ON e.id = b.category_id
          WHERE (?1 != 0 OR e.deleted_at IS NULL)
          ORDER BY b.month, b.category_id, b.currency",
    )?;
    let mut rows = stmt.query([i64::from(include_trashed)])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let currency: String = row.get(2)?;
        let item = BudgetExport {
            category_id: crate::id::get_id(row, 0)?,
            month: row.get(1)?,
            amount: decimal(row.get(3)?, &currency),
            currency,
            carry: row.get::<_, i64>(4)? != 0,
        };
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_checkpoints<W: Write>(
    connection: &Connection,
    account_bytes: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "checkpoints")?;
    let mut stmt = connection.prepare_cached(
        "SELECT cp.account_id, cp.day, cp.balance_minor, a.currency
           FROM checkpoint cp JOIN account a ON a.id=cp.account_id
           JOIN entity e ON e.id = cp.account_id
          WHERE (?1 IS NULL OR cp.account_id = ?1)
            AND (?2 != 0 OR e.deleted_at IS NULL)
          ORDER BY cp.account_id, cp.day",
    )?;
    let mut rows = stmt.query(rusqlite::params![account_bytes, i64::from(include_trashed)])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let item = CheckpointExport {
            account_id: crate::id::get_id(row, 0)?,
            day: row.get(1)?,
            balance: decimal(row.get(2)?, &row.get::<_, String>(3)?),
        };
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_rules<W: Write>(
    connection: &Connection,
    account_bytes: Option<[u8; 16]>,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "rules")?;
    let mut stmt = connection.prepare_cached(
        "SELECT r.id, r.scope, r.enabled, r.match_mode, r.match_text,
                r.min_minor, r.max_minor, r.account_id, r.category_id,
                r.display_name, r.action_json, r.position, r.amount_currency
           FROM rule r
          WHERE r.scope = 'transaction'
            AND (?1 IS NULL OR r.account_id IS NULL OR r.account_id = ?1)
          ORDER BY r.position, r.created_at, r.id",
    )?;
    let mut rows = stmt.query([account_bytes])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let raw_action: Option<String> = row.get(10)?;
        let amount_currency: Option<String> = row.get(12)?;
        let bound = |n: Option<i64>| {
            n.zip(amount_currency.as_deref())
                .map(|(v, code)| decimal(v, code))
        };
        let item = RuleExport {
            id: crate::id::get_id(row, 0)?,
            scope: row.get(1)?,
            enabled: row.get::<_, i64>(2)? != 0,
            match_mode: row.get(3)?,
            match_text: row.get(4)?,
            min: bound(row.get(5)?),
            max: bound(row.get(6)?),
            amount_currency,
            account_id: crate::id::get_opt_id(row, 7)?,
            category_id: crate::id::get_opt_id(row, 8)?,
            display_name: row.get(9)?,
            action_json: raw_action
                .as_deref()
                .map(serde_json::from_str::<Json>)
                .transpose()
                .map_err(|error| map_json("rule.action_json", error))?,
            position: row.get(11)?,
        };
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_transactions<W: Write>(
    connection: &Connection,
    account_bytes: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<usize> {
    write_array_start(writer, "transactions")?;
    let mut txn_stmt = connection.prepare_cached(
        "SELECT t.id, t.account_id, t.posted_on, t.value_date, e.title,
                (SELECT s.stated_title FROM source s
                  WHERE s.entity_id = t.id ORDER BY s.seen_at DESC, s.id LIMIT 1),
                t.amount_minor, ac.currency, t.status, t.entered,
                COALESCE(t.memo,
                         (SELECT json_extract(s.stated, '$.line.memo') FROM source s
                           WHERE s.entity_id = t.id ORDER BY s.seen_at DESC, s.id LIMIT 1)),
                COALESCE(t.check_number,
                         (SELECT json_extract(s.stated, '$.line.check_number') FROM source s
                           WHERE s.entity_id = t.id ORDER BY s.seen_at DESC, s.id LIMIT 1)),
                t.original_amount_minor, t.original_currency,
                e.arrived_via, e.arrived_label, e.deleted_at
           FROM txn t
           JOIN entity e ON e.id = t.id
           JOIN entity a ON a.id = t.account_id
           JOIN account ac ON ac.id = t.account_id
          WHERE (?1 IS NULL OR t.account_id = ?1)
            AND (?2 != 0 OR (e.deleted_at IS NULL AND a.deleted_at IS NULL))
          ORDER BY t.posted_on, e.n",
    )?;
    let mut tag_stmt = connection.prepare_cached(
        "SELECT tg.title
           FROM edge x
           JOIN entity tg ON tg.id = x.to_id
          WHERE x.from_id = ?1 AND x.rel = 'tagged' AND tg.deleted_at IS NULL
          ORDER BY tg.title, tg.id",
    )?;
    let mut split_stmt = connection.prepare_cached(
        "SELECT position, category_id, amount_minor, memo
           FROM txn_split
          WHERE txn_id = ?1
          ORDER BY position",
    )?;
    let mut rows = txn_stmt.query(rusqlite::params![account_bytes, i64::from(include_trashed)])?;
    let mut first = true;
    let mut count = 0usize;
    while let Some(row) = rows.next()? {
        let id = crate::id::get_id(row, 0)?;
        let id_bytes = crate::id::parse_id_bytes(&id)?;
        let tags = tag_stmt
            .query_map([id_bytes], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        let amount = row.get(6)?;
        let currency: String = row.get(7)?;
        let original_currency: Option<String> = row.get(13)?;
        let splits = split_stmt
            .query_map([id_bytes], |r| {
                let part = r.get(2)?;
                Ok(SplitExport {
                    position: r.get(0)?,
                    category_id: crate::id::get_id(r, 1)?,
                    amount: magnitude(part, &currency),
                    flow: flow(part),
                    memo: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<SplitExport>>>()?;
        let item = TransactionExport {
            id,
            account_id: crate::id::get_id(row, 1)?,
            posted_on: row.get(2)?,
            value_date: row.get(3)?,
            payee: row.get(4)?,
            stated_description: said_opt(row, 5)?,
            amount: magnitude(amount, &currency),
            flow: flow(amount),
            currency,
            status: row.get(8)?,
            entered: row.get(9)?,
            memo: said_opt(row, 10)?,
            check_number: said_opt(row, 11)?,
            original_amount: row
                .get::<_, Option<i64>>(12)?
                .zip(original_currency.as_deref())
                .map(|(v, code)| magnitude(v, code)),
            original_currency,
            arrived_via: row.get(14)?,
            arrived_label: row.get(15)?,
            deleted_at: row
                .get::<_, Option<i64>>(16)?
                .map(crate::clock::format_iso_ms),
            tags,
            splits,
        };
        write_array_item(writer, &mut first, &item)?;
        count += 1;
    }
    writer.write_all(b"]")?;
    Ok(count)
}

fn stream_loan_payments<W: Write>(
    connection: &Connection,
    account: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "loan_payments")?;
    let mut statement = connection.prepare_cached(
        "SELECT p.loan_id,p.month,p.outflow_id,p.inflow_id,p.interest_id
           FROM loan_payment p JOIN txn debit ON debit.id=p.outflow_id
           JOIN entity borrower ON borrower.id=p.loan_id JOIN entity payer ON payer.id=debit.account_id
           JOIN entity o ON o.id=p.outflow_id JOIN entity i ON i.id=p.inflow_id JOIN entity f ON f.id=p.interest_id
          WHERE (?1 IS NULL OR p.loan_id=?1 OR debit.account_id=?1)
            AND (?2 OR (borrower.deleted_at IS NULL AND payer.deleted_at IS NULL
                 AND o.deleted_at IS NULL AND i.deleted_at IS NULL AND f.deleted_at IS NULL))
          ORDER BY p.loan_id,p.month"
    )?;
    let mut rows = statement.query(rusqlite::params![account, include_trashed])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let item = serde_json::json!({
            "id":crate::id::get_id(row,0)?,"month":row.get::<_,String>(1)?,
            "outflow_id":crate::id::get_id(row,2)?,"inflow_id":crate::id::get_id(row,3)?,
            "interest_id":crate::id::get_id(row,4)?
        });
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

fn stream_transfers<W: Write>(
    connection: &Connection,
    account_bytes: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    write_array_start(writer, "transfers")?;
    let mut stmt = connection.prepare_cached(
        "SELECT tr.outflow_id, tr.inflow_id, tr.made_together
           FROM transfer tr
           JOIN txn to_out ON to_out.id = tr.outflow_id
           JOIN entity eo ON eo.id = tr.outflow_id
           JOIN entity ao ON ao.id = to_out.account_id
           JOIN txn to_in ON to_in.id = tr.inflow_id
           JOIN entity ei ON ei.id = tr.inflow_id
           JOIN entity ai ON ai.id = to_in.account_id
          WHERE (?1 IS NULL OR to_out.account_id = ?1 OR to_in.account_id = ?1)
            AND (?2 != 0 OR (eo.deleted_at IS NULL AND ao.deleted_at IS NULL AND ei.deleted_at IS NULL AND ai.deleted_at IS NULL))
          ORDER BY tr.outflow_id, tr.inflow_id",
    )?;
    let mut rows = stmt.query(rusqlite::params![account_bytes, i64::from(include_trashed)])?;
    let mut first = true;
    while let Some(row) = rows.next()? {
        let item = TransferExport {
            made_together: row.get(2)?,
            outflow_id: crate::id::get_id(row, 0)?,
            inflow_id: crate::id::get_id(row, 1)?,
        };
        write_array_item(writer, &mut first, &item)?;
    }
    writer.write_all(b"]")?;
    Ok(())
}

pub(crate) fn write_ledger_json_to_writer<W: Write>(
    connection: &Connection,
    exported_at: &str,
    account_bytes: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<usize> {
    write_ledger_json(
        connection,
        exported_at,
        account_bytes,
        include_trashed,
        writer,
    )
}

fn write_ledger_json<W: Write>(
    connection: &Connection,
    exported_at: &str,
    account_bytes: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<usize> {
    let vault_currency: String = connection
        .query_row("SELECT currency FROM vault WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()?
        .unwrap_or_else(|| "USD".to_owned());

    writer.write_all(br#"{"schema":"centraid.money.v1","version":1,"exported_at":"#)?;
    write_json_value(writer, &exported_at)?;
    writer.write_all(br#","vault_currency":"#)?;
    write_json_value(writer, &vault_currency)?;

    stream_goals(connection, account_bytes, include_trashed, writer)?;
    stream_accounts(connection, account_bytes, include_trashed, writer)?;
    stream_categories(connection, include_trashed, writer)?;
    stream_budgets(connection, include_trashed, writer)?;
    stream_checkpoints(connection, account_bytes, include_trashed, writer)?;
    stream_rules(connection, account_bytes, writer)?;
    super::money_repeat::export(connection, account_bytes, include_trashed, writer)?;
    let count = stream_transactions(connection, account_bytes, include_trashed, writer)?;
    stream_transfers(connection, account_bytes, include_trashed, writer)?;
    stream_loan_payments(connection, account_bytes, include_trashed, writer)?;

    writer.write_all(b"}")?;
    Ok(count)
}

/// `transaction.export_json`: full Money ledger (`centraid.money.v1`) streamed to staging or encoded as
/// base64 when the vault has no staging folder. Writes nothing.
fn export_json(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ExportJsonInput = ctx.parse_input()?;
    let account_bytes = crate::id::parse_opt_id_bytes(input.account_id.as_deref())?;
    let connection = ctx.connection();

    if let Some(staging) = ctx.blobs().and_then(BlobStore::staging_dir) {
        clear(&staging)?;
        let target = staging.join("money-ledger.json");
        let write_result = (|| -> Result<usize> {
            let file = File::create(&target)?;
            let mut writer = BufWriter::new(file);
            let count = write_ledger_json(
                connection,
                &ctx.now,
                account_bytes,
                input.include_trashed,
                &mut writer,
            )?;
            writer.flush()?;
            Ok(count)
        })();
        match write_result {
            Ok(count) => Ok(serde_json::json!({
                "path": target.to_string_lossy(),
                "name": "money-ledger.json",
                "media_type": "application/json",
                "count": count,
            })),
            Err(error) => {
                // A half-written export is plaintext nobody asked to keep.
                let _ = fs::remove_file(&target);
                Err(error)
            }
        }
    } else {
        let mut bytes = Vec::new();
        let count = write_ledger_json(
            connection,
            &ctx.now,
            account_bytes,
            input.include_trashed,
            &mut bytes,
        )?;
        Ok(serde_json::json!({
            "name": "money-ledger.json",
            "media_type": "application/json",
            "count": count,
            "content": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes),
        }))
    }
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "transaction.export_csv",
            "transaction",
            r#"{
              "type": "object",
              "additionalProperties": false,
              "properties": {
                "account_id": { "type": ["string", "null"] },
                "transaction_id": { "type": ["string", "null"] },
                "day": { "type": ["string", "null"], "maxLength": 10 }
              }
            }"#,
            Idempotency::Idempotent,
            &[],
            export_csv,
        ),
        CommandDefinition::plain(
            "transaction.export_json",
            "transaction",
            r#"{
              "type": "object",
              "additionalProperties": false,
              "properties": {
                "account_id": { "type": ["string", "null"] },
                "include_trashed": { "type": "boolean" }
              }
            }"#,
            Idempotency::Idempotent,
            &[],
            export_json,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::decimal;

    #[test]
    fn amounts_are_plain_decimals_in_the_currencys_own_places() {
        assert_eq!(decimal(-1234, "USD"), "-12.34");
        assert_eq!(decimal(5, "USD"), "0.05");
        assert_eq!(decimal(-5, "EUR"), "-0.05");
        assert_eq!(decimal(1200, "JPY"), "1200");
        assert_eq!(decimal(-1234, "KWD"), "-1.234");
        assert_eq!(decimal(i64::MIN, "USD"), "-92233720368547758.08");
    }
}
