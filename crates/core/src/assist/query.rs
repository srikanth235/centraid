//! Executes a public chat predicate and its continuations in the same vault read transaction.
use centraid_assist::ground::{CeixHit, ScreenFocus};
use centraid_assist::state::EntityHandle;
use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::exec::{Handle, ReadPlan, SlotValue};
use centraid_assist::math::{Decimal, DimUnit, Quantity};
use centraid_assist::result::{CARD_CAP, Card};
use centraid_assist::state::{SessionState, WORKING_SET_ID_CAP, WorkingSet};
use centraid_assist::turn::QueryResult;
use centraid_domain::apps::{calendar, docs, entity, health, money, reminders};
use centraid_domain::chat::{ChatKind, OrderKey};
use centraid_domain::chat_query::{self as compile, Aggregate, AggregateShape, Bind};
use centraid_domain::chat_related::{Covers, related_to};
use centraid_domain::read::{Args, Read, door::run_on};

use super::listing::{self, Listing, ROW_CAP};

use centraid_vault::rusqlite::{Connection, OptionalExtension, params_from_iter, types::Value};

fn one<R: 'static>(conn: &Connection, read: &Read<R>, args: &Args) -> Result<Option<R>, String> {
    run_on(conn, read, args)
        .map(|answer| answer.rows.into_iter().next())
        .map_err(|e| e.to_string())
}

fn stored_kind(kind: &str) -> Option<&'static ChatKind> {
    centraid_domain::chat::KINDS
        .iter()
        .find(|k| k.id == kind && k.id != "locker_item")
}

fn catalog(kind: &str) -> Result<&'static ChatKind, String> {
    compile::kind(kind).map_err(|e| e.0)
}

pub(super) fn values(binds: &[Bind]) -> Vec<Value> {
    binds
        .iter()
        .map(|b| match b {
            Bind::Text(t) => Value::Text(t.clone()),
            Bind::Int(i) => Value::Integer(*i),
            Bind::Real(r) => Value::Real(*r),
            Bind::Blob(b) => Value::Blob(b.clone()),
        })
        .collect()
}

impl Predicate {
    fn compiled(&self, as_of_ms: i64) -> Result<compile::Predicate, String> {
        if self.omitted.len() > WORKING_SET_ID_CAP {
            return Err("This search is too complex. Start a new search.".into());
        }
        Ok(compile::Predicate {
            as_of_ms,
            kind: self.kind.clone(),
            fields: self
                .fields
                .iter()
                .map(|f| compile::Filter {
                    name: f.name.clone(),
                    value: f.value.clone(),
                    zone: f.zone.clone(),
                })
                .collect(),
            only: self
                .only
                .as_ref()
                .map(|ids| {
                    ids.iter()
                        .map(|id| hex::decode(id).map_err(|_| "Invalid selected record"))
                        .collect::<Result<_, _>>()
                })
                .transpose()?,
            omitted: self
                .omitted
                .iter()
                .map(|id| hex::decode(id).map_err(|_| "Invalid excluded record"))
                .collect::<Result<_, _>>()?,
            except: self
                .except
                .iter()
                .map(|item| item.compiled(as_of_ms))
                .collect::<Result<_, _>>()?,
        })
    }
}
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Predicate {
    kind: String,
    pub(super) fields: Vec<Filter>,
    omitted: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only: Option<Vec<String>>,
    except: Vec<Self>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Filter {
    pub(super) name: String,
    pub(super) value: String,
    zone: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Boundary {
    stamp: compile::Stamp,
    key: String,
}

#[derive(Serialize, Deserialize)]
struct Window {
    first: Boundary,
    last: Boundary,
}

fn selected<'a>(state: &'a SessionState, handle: &Handle) -> Result<&'a WorkingSet, String> {
    let Handle::Set(h) = handle else {
        return Err("Expected a result set".to_owned());
    };
    state
        .working_sets
        .iter()
        .find(|s| &s.handle == h)
        .ok_or_else(|| "That result set has expired.".to_owned())
}

pub(super) fn read_predicate(set: &WorkingSet) -> Result<Predicate, String> {
    let result: Predicate = serde_json::from_str(&set.predicate)
        .map_err(|_| "That saved search has expired. Run the search again.")?;
    if result.kind != set.kind {
        return Err("Invalid saved search".to_owned());
    }
    Ok(result)
}

fn literal(value: &SlotValue) -> Result<String, String> {
    match value {
        SlotValue::Text(text) | SlotValue::Enum(text) => Ok(text.clone()),
        SlotValue::Bool(b) => Ok(b.to_string()),
        SlotValue::Handle(Handle::Entity(id)) if !id.starts_with('@') => Ok(id.clone()),
        _ => Err("This filter needs a current value.".to_owned()),
    }
}

fn prepare<'s>(
    query: &ReadPlan,
    state: &'s SessionState,
    tz: &str,
) -> Result<(Predicate, Option<&'s WorkingSet>), String> {
    let base = query
        .within
        .as_ref()
        .map(|h| selected(state, h))
        .transpose()?;
    let kind = if matches!(query.kind.as_str(), "page" | "aggregate") {
        catalog(&base.ok_or("Select a result set first")?.kind)?
    } else {
        catalog(&query.kind)?
    };
    let mut p = if let Some(set) = base {
        read_predicate(set)?
    } else {
        Predicate {
            kind: kind.id.into(),
            ..Default::default()
        }
    };
    if p.kind != kind.id {
        return Err("The requested kind differs from the selected result set.".into());
    }
    if !matches!(query.kind.as_str(), "page" | "aggregate") {
        for (name, v) in &query.filters {
            if name == "id" {
                if kind.id == "budget" {
                    return Err("Choose a budget by category, month and currency.".into());
                }
                let ids = match v {
                    SlotValue::HandleList(list) => list
                        .iter()
                        .map(|h| literal(&SlotValue::Handle(h.clone())))
                        .collect::<Result<Vec<_>, _>>()?,
                    one => vec![literal(one)?],
                };
                p.only = Some(
                    ids.iter()
                        .map(|id| row_key(kind, id).map(hex::encode))
                        .collect::<Result<_, _>>()?,
                );
                continue;
            }
            p.fields.push(Filter {
                name: name.clone(),
                value: literal(v)?,
                zone: tz.to_owned(),
            });
        }
        for h in &query.exclude {
            match h {
                Handle::Entity(name) => {
                    let ent = state
                        .salience_ring
                        .iter()
                        .find(|e| &e.handle == name && !e.deleted)
                        .ok_or("That item is no longer here.")?;
                    if catalog(&ent.kind)?.id == kind.id {
                        p.omitted.push(hex::encode(row_key(kind, &ent.entity_id)?));
                    }
                }
                Handle::Set(_) => {
                    let other = selected(state, h)?;
                    if other.kind == kind.id {
                        p.except.push(read_predicate(other)?);
                    }
                }
                _ => return Err("Choose a record or set to exclude.".into()),
            }
        }
        for id in &query.exclude_ids {
            p.omitted.push(hex::encode(row_key(kind, id)?));
        }
        for term in &query.exclude_queries {
            let trimmed = term.trim();
            if trimmed.is_empty() {
                continue;
            }
            if p.except.len() >= 8 {
                return Err("This search excludes too many items at once.".into());
            }
            p.except.push(Predicate {
                kind: kind.id.into(),
                fields: vec![Filter {
                    name: "query".to_owned(),
                    value: trimmed.to_owned(),
                    zone: tz.to_owned(),
                }],
                ..Default::default()
            });
        }
    }
    Ok((p, base))
}

struct Hit {
    at: Boundary,
    card: Card,
}

pub(super) fn run(
    conn: &Connection,
    q: &ReadPlan,
    state: &SessionState,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<QueryResult, String> {
    if !conn.is_autocommit() {
        return query_rows(conn, q, state, tz, twelve, now_ms);
    }
    let transaction = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let result = query_rows(&transaction, q, state, tz, twelve, now_ms)?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

pub(super) fn eval_binding(
    conn: &Connection,
    q: &ReadPlan,
    select_col: Option<&str>,
    state: &SessionState,
    tz: &str,
    now_ms: i64,
) -> Result<Option<(Quantity, String)>, String> {
    if !conn.is_autocommit() {
        return eval_binding_tx(conn, q, select_col, state, tz, now_ms);
    }
    let transaction = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let out = eval_binding_tx(&transaction, q, select_col, state, tz, now_ms)?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(out)
}

fn metric_unit_name(metric: &str) -> Option<&'static str> {
    centraid_domain::chat::chat_metric(metric).map(centraid_domain::chat::ChatMetric::display_unit)
}

fn metric_unit_for(pred: &Predicate) -> Option<&'static str> {
    pred.fields
        .iter()
        .find(|f| f.name == "metric")
        .and_then(|f| metric_unit_name(f.value.as_str()))
}

fn is_outflow_pred(kind: &ChatKind, pred: &Predicate) -> bool {
    kind.id == "txn"
        && pred
            .fields
            .iter()
            .any(|f| f.name == "flow" && f.value == "out")
}

fn apply_reconnect_filter(
    conn: &Connection,
    kind: &ChatKind,
    pred: &mut Predicate,
    tz: &str,
    now_ms: i64,
) -> Result<(), String> {
    if kind.id == "person"
        && pred
            .fields
            .iter()
            .any(|f| f.name == "reconnect" && f.value == "true")
    {
        let ids = overdue_reconnect_ids(conn, tz, now_ms)?;
        pred.fields.retain(|f| f.name != "reconnect");
        pred.only = Some(ids);
    }
    Ok(())
}

fn default_money_currency(conn: &Connection) -> Option<String> {
    let accounts = centraid_domain::read::door::run_on(
        conn,
        &centraid_domain::apps::money::ACCOUNTS,
        &centraid_domain::read::Args::new(),
    )
    .ok()?
    .rows;
    accounts
        .iter()
        .find(|a| {
            !a.account_type.eq_ignore_ascii_case("cash")
                && !a.title.to_ascii_lowercase().contains("cash")
        })
        .or_else(|| accounts.first())
        .map(|a| a.currency.clone())
}

fn apply_default_money_currency(conn: &Connection, kind: &ChatKind, pred: &mut Predicate) {
    if kind.id == "budget" {
        return;
    }
    let has_money_missing_code = pred.fields.iter().any(|f| {
        let base = f
            .name
            .strip_suffix("_before")
            .or_else(|| f.name.strip_suffix("_through"))
            .or_else(|| f.name.strip_suffix("_after"))
            .or_else(|| f.name.strip_suffix("_from"))
            .or_else(|| f.name.strip_suffix("_not"))
            .unwrap_or(&f.name);
        kind.fields
            .iter()
            .any(|cf| cf.name == base && cf.kind == "money")
            && !f.value.trim().contains(' ')
    });
    if !has_money_missing_code {
        return;
    }
    let Some(code) = default_money_currency(conn) else {
        return;
    };
    for f in &mut pred.fields {
        let base = f
            .name
            .strip_suffix("_before")
            .or_else(|| f.name.strip_suffix("_through"))
            .or_else(|| f.name.strip_suffix("_after"))
            .or_else(|| f.name.strip_suffix("_from"))
            .or_else(|| f.name.strip_suffix("_not"))
            .unwrap_or(&f.name);
        if kind
            .fields
            .iter()
            .any(|cf| cf.name == base && cf.kind == "money")
            && !f.value.trim().contains(' ')
        {
            f.value = format!("{} {code}", f.value.trim());
        }
    }
}

fn validate_order(q: &ReadPlan, kind: &ChatKind) -> Result<Option<compile::Sort>, String> {
    let table = centraid_assist::schema::AssistSchema::compiled()
        .table(kind.id)
        .ok_or("That view is unavailable.")?;
    let order = q
        .sort
        .as_deref()
        .map(|sort| {
            let (key, direction) = sort.rsplit_once('_').ok_or("Unknown order.")?;
            let descending = match direction {
                "asc" => false,
                "desc" => true,
                _ => return Err("Unknown order direction."),
            };
            Ok((key, descending))
        })
        .transpose()?;
    if !table.supports(
        q.aggregate.as_deref(),
        q.agg_field.as_deref(),
        q.group_by.as_deref(),
        order.map(|(key, _)| key),
    ) || q
        .limit
        .is_some_and(|n| !(1..=50).contains(&n) || (q.aggregate.is_some() && q.group_by.is_none()))
    {
        return Err("I can’t run that grouping, calculation or sort on these records.".into());
    }
    if let Some((name, descending)) = order
        && q.group_by.is_none()
    {
        let key = table
            .column(name)
            .and_then(|c| c.order)
            .ok_or("Unknown order.")?;
        return Ok(Some(compile::Sort::By { key, descending }));
    }
    Ok(None)
}

const CHOOSE_CURRENCY: &str = "Choose one currency or account to compare amounts.";

fn check_amount_order(
    conn: &Connection,
    q: &ReadPlan,
    matched: &compile::Matched,
) -> Result<(), String> {
    if q.group_by.is_none()
        && matches!(matched.kind().id, "txn" | "account")
        && (matches!(
            q.sort.as_deref(),
            Some("amount_asc" | "amount_desc" | "opening_asc" | "opening_desc")
        ) || matches!(q.aggregate.as_deref(), Some("min" | "max")))
    {
        let check = matched.mixed_currencies().map_err(|e| e.0)?;
        let mixed: bool = conn
            .query_row(&check.sql, params_from_iter(values(&check.binds)), |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        if mixed {
            return Err(CHOOSE_CURRENCY.into());
        }
    }
    Ok(())
}

fn value_to_minor(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        Value::Real(x) => Some(x.round() as i64),
        _ => None,
    }
}

fn format_money_minor(minor: i64, code: &str, abs_outflow: bool) -> String {
    let m = if abs_outflow && minor < 0 {
        minor.saturating_abs()
    } else {
        minor
    };
    let exp = u32::from(centraid_domain::money::minor_units(code));
    centraid_domain::money::format(&centraid_domain::money::Amount::new(m, code, exp), "en")
}

fn collect_per_row_totals(
    stmt: &mut centraid_vault::rusqlite::CachedStatement<'_>,
    args: &[Value],
) -> Result<BTreeMap<String, (i64, i64)>, String> {
    let rows = stmt
        .query_map(params_from_iter(args), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for row in rows {
        let (code, v) = row.map_err(|e| e.to_string())?;
        let Some(minor) = value_to_minor(&v) else {
            continue;
        };
        let entry = totals.entry(code).or_default();
        entry.0 = entry.0.saturating_add(minor);
        entry.1 += 1;
    }
    Ok(totals)
}

struct BudgetExtreme {
    amount: i64,
    title: String,
    key: Vec<u8>,
}

fn category_spending(
    stmt: &mut centraid_vault::rusqlite::CachedStatement<'_>,
    args: &[Value],
) -> Result<BTreeMap<String, (i64, i64)>, String> {
    let mut month = String::new();
    let mut totals = BTreeMap::<String, (i64, i64)>::new();
    let mut nets = BTreeMap::<(String, Option<[u8; 16]>), i64>::new();
    let mut finish = |nets: &mut BTreeMap<(String, Option<[u8; 16]>), i64>| {
        for ((code, _), net) in std::mem::take(nets) {
            if net <= 0 {
                let (sum, rows) = totals.entry(code).or_default();
                *sum = sum
                    .checked_sub(net)
                    .ok_or("Spending total is out of range.")?;
                *rows += 1;
            }
        }
        Ok::<_, String>(())
    };
    let rows = stmt
        .query_map(params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (when, category, code, amount) = row.map_err(|e| e.to_string())?;
        if when != month {
            finish(&mut nets)?;
            month = when;
        }
        let net = nets.entry((code, category)).or_default();
        *net = net
            .checked_add(amount)
            .ok_or("Spending total is out of range.")?;
    }
    finish(&mut nets)?;
    Ok(totals)
}

fn budget_extremes(
    stmt: &mut centraid_vault::rusqlite::CachedStatement<'_>,
    args: &[Value],
    minimum: bool,
) -> Result<BTreeMap<String, BudgetExtreme>, String> {
    let rows = stmt
        .query_map(params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(2)?,
                BudgetExtreme {
                    key: r.get(0)?,
                    title: r.get(1)?,
                    amount: r.get(3)?,
                },
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut best = BTreeMap::<String, BudgetExtreme>::new();
    for row in rows {
        let (code, entry) = row.map_err(|e| e.to_string())?;
        if best.get(&code).is_none_or(|other| {
            if minimum {
                entry.amount < other.amount
            } else {
                entry.amount > other.amount
            }
        }) {
            best.insert(code, entry);
        }
    }
    Ok(best)
}

fn per_account_totals(
    conn: &Connection,
    stmt: &mut centraid_vault::rusqlite::CachedStatement<'_>,
    args: &[Value],
    accounts: &compile::Compiled,
) -> Result<BTreeMap<String, (i64, i64)>, String> {
    let mut stmt_accounts = conn
        .prepare_cached(&accounts.sql)
        .map_err(|e| e.to_string())?;
    let listed: Vec<(Vec<u8>, String)> = stmt_accounts
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for (account, code) in listed {
        let mut with = args.to_vec();
        with.push(Value::Blob(account));
        let (sum, rows): (Option<i64>, i64) = stmt
            .query_row(params_from_iter(&with), |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        if let Some(sum) = sum {
            let entry = totals.entry(code).or_default();
            entry.0 = entry.0.saturating_add(sum);
            entry.1 += rows;
        }
    }
    Ok(totals)
}

fn single_currency(
    totals: BTreeMap<String, (i64, i64)>,
    mean: bool,
    is_outflow: bool,
) -> Result<Option<(Quantity, String)>, String> {
    let entries: Vec<(String, i64, i64)> = totals
        .into_iter()
        .filter(|(_, (_, rows))| *rows > 0)
        .map(|(c, (s, r))| (c, s, r))
        .collect();
    match entries.len() {
        0 => Ok(None),
        1 => {
            let (code, mut sum, count) = entries[0].clone();
            if is_outflow && sum < 0 {
                sum = sum.saturating_abs();
            }
            let exp = u32::from(centraid_domain::money::minor_units(&code));
            let sum_dec = Decimal::from_minor(sum, exp);
            let amount = if mean {
                sum_dec
                    .checked_div(Decimal::from_i64(count))
                    .ok_or("Average division failed.")?
            } else {
                sum_dec
            };
            let qty = Quantity::Money {
                amount,
                currency: code,
            };
            Ok(Some((qty.clone(), qty.format_human())))
        }
        _ => Err("Cannot combine multiple currencies in a single formula binding.".into()),
    }
}

fn count_of(conn: &Connection, matched: &compile::Matched) -> Result<u64, String> {
    let query = matched.count(WORKING_SET_ID_CAP + 1);
    let count: i64 = conn
        .query_row(&query.sql, params_from_iter(values(&query.binds)), |row| {
            row.get(0)
        })
        .map_err(|e| e.to_string())?;
    u64::try_from(count).map_err(|e| e.to_string())
}

struct Widened {
    pred: Predicate,
    matched: compile::Matched,
    total: u64,
    note: Option<String>,
}

fn widen_empty_money_search(
    conn: &Connection,
    pred: &Predicate,
) -> Result<Option<Widened>, String> {
    if pred.kind != "txn" {
        return Ok(None);
    }
    let retry = |pred: Predicate, note: Option<String>| -> Result<Option<Widened>, String> {
        let matched = compile::matched(&pred.compiled(0)?).map_err(|e| e.0)?;
        let total = count_of(conn, &matched)?;
        Ok((total > 0).then_some(Widened {
            pred,
            matched,
            total,
            note,
        }))
    };
    let named = |name: &str| pred.fields.iter().position(|f| f.name == name);
    if let (Some(at), None) = (named("category_id"), named("query"))
        && unknown_taxonomy_summary(conn, "txn", pred).is_some()
    {
        let mut titled = pred.clone();
        titled.fields[at].name = "query".to_owned();
        if let Some(found) = retry(titled, None)? {
            return Ok(Some(found));
        }
    }
    let Some(at) = named("query").or_else(|| named("category_id")) else {
        return Ok(None);
    };
    let term = pred.fields[at].value.trim().to_owned();
    let Some(related) = related_to(&term) else {
        return Ok(None);
    };
    let covered = match related.covers {
        Covers::Category(slug) => {
            let Some(category) = one(conn, &entity::NAMEABLE, &Args::new().text("id", slug))?
            else {
                return Ok(None);
            };
            format!("the {} category", category.title)
        }
        Covers::Titles { said, .. } => said.to_owned(),
    };
    let mut wider = pred.clone();
    wider.fields[at].name = "related".to_owned();
    wider.fields[at].value = related.id.to_owned();
    retry(
        wider,
        Some(format!(
            "Nothing matches \"{term}\" by name, so this covers {covered}."
        )),
    )
}

struct Found {
    pred: Predicate,
    matched: compile::Matched,
    listing: Option<Listing>,
    total: u64,
    note: Option<String>,
}

fn resolve_category_filters(conn: &Connection, pred: &mut Predicate) {
    if matches!(pred.kind.as_str(), "txn" | "budget") {
        for filter in &mut pred.fields {
            if filter.name != "category_id" {
                continue;
            }
            let trimmed = filter.value.trim();
            if trimmed.is_empty()
                || centraid_vault::id::parse_uuid_bytes(trimmed).is_some()
                || trimmed.starts_with("category:")
            {
                continue;
            }
            let q = compile::category_ids_by_title(trimmed);
            let Ok(mut stmt) = conn.prepare_cached(&q.sql) else {
                continue;
            };
            let Ok(rows) = stmt
                .query_map(params_from_iter(values(&q.binds)), |r| {
                    r.get::<_, Vec<u8>>(0)
                })
                .and_then(|iter| iter.collect::<centraid_vault::rusqlite::Result<Vec<_>>>())
            else {
                continue;
            };
            if let [only] = rows.as_slice()
                && let Ok(id) = centraid_vault::id::format_id_bytes(only)
            {
                filter.value = id;
            }
        }
    }
    for sub in &mut pred.except {
        resolve_category_filters(conn, sub);
    }
}

fn find(conn: &Connection, mut pred: Predicate, tz: &str, now_ms: i64) -> Result<Found, String> {
    resolve_category_filters(conn, &mut pred);
    let compiled = pred.compiled(now_ms)?;
    let matched = compile::matched(&compiled).map_err(|e| e.0)?;
    let listing = match matched.kind().id {
        "event" => listing::events(conn, &compiled, tz)?,
        "task" if pred.fields.iter().any(|f| f.name == "parent_id") => {
            Some(listing::children(conn, &compiled)?)
        }
        _ => None,
    };
    let total = match &listing {
        Some(listing) => (listing.rows.len() + usize::from(listing.capped)) as u64,
        None => count_of(conn, &matched)?,
    };
    Ok(Found {
        pred,
        matched,
        listing,
        total,
        note: None,
    })
}

const SEARCH_STOP_WORDS: &[&str] = &[
    "a", "about", "am", "an", "and", "any", "are", "at", "be", "by", "can", "could", "did", "do",
    "does", "for", "from", "get", "got", "have", "how", "i", "in", "is", "it", "its", "me", "my",
    "of", "on", "or", "our", "should", "that", "the", "their", "there", "this", "to", "was", "we",
    "what", "when", "where", "which", "who", "will", "with", "would", "you", "your",
];

fn is_date_filter(name: &str) -> bool {
    let base = ["_before", "_through", "_after", "_from", "_not"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name);
    matches!(
        base,
        "starts"
            | "date"
            | "due"
            | "created_at"
            | "updated_at"
            | "posted_on"
            | "taken_at"
            | "day"
            | "upcoming"
    )
}

/// A words search that found nothing is tried again on the words that do match something. Dates
/// stay as asked, and a search emptied by its dates is not widened.
fn widen_words(
    conn: &Connection,
    pred: &Predicate,
    tz: &str,
    now_ms: i64,
) -> Result<Option<Found>, String> {
    if matches!(pred.kind.as_str(), "txn" | "measurement") {
        return Ok(None);
    }
    let Some(at) = pred
        .fields
        .iter()
        .position(|f| matches!(f.name.as_str(), "query" | "text"))
    else {
        return Ok(None);
    };
    let term = pred.fields[at].value.trim().to_owned();
    let words: Vec<&str> = term.split_whitespace().collect();
    if words.len() < 2 {
        return Ok(None);
    }
    if pred.fields.iter().any(|f| is_date_filter(&f.name)) {
        let mut undated = pred.clone();
        undated.fields.retain(|f| !is_date_filter(&f.name));
        if find(conn, undated, tz, now_ms)?.total > 0 {
            return Ok(None);
        }
    }
    let mut content: Vec<&str> = words
        .iter()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty() && !SEARCH_STOP_WORDS.contains(&w.to_lowercase().as_str()))
        .collect();
    let asked = content.len();
    content.truncate(4);
    let attempt = |term: &str| -> Result<Found, String> {
        let mut wider = pred.clone();
        wider.fields[at].value = term.to_owned();
        find(conn, wider, tz, now_ms)
    };
    let said = |mut found: Found, used: &str| {
        if used.split_whitespace().count() < asked {
            found.note = Some(format!(
                "Nothing matches \"{term}\". This is for \"{used}\"."
            ));
        }
        Some(found)
    };
    if content.len() < words.len() && content.len() >= 2 {
        let used = content.join(" ");
        let found = attempt(&used)?;
        if found.total > 0 {
            return Ok(said(found, &used));
        }
    }
    let mut matching = Vec::new();
    for word in &content {
        let found = attempt(word)?;
        if found.total > 0 {
            matching.push((*word, found.total));
        }
    }
    if matching.len() >= 2 {
        let held: Vec<&str> = matching.iter().map(|(word, _)| *word).collect();
        let mut groups = Vec::new();
        if held.len() < content.len() {
            groups.push(held.clone());
        }
        if held.len() >= 3 {
            for skip in 0..held.len() {
                let mut group = held.clone();
                group.remove(skip);
                groups.push(group);
            }
        }
        for group in groups {
            let used = group.join(" ");
            let found = attempt(&used)?;
            if found.total > 0 {
                return Ok(said(found, &used));
            }
        }
    }
    let rarest = matching
        .iter()
        .filter(|(word, _)| word.chars().count() >= 4)
        .min_by_key(|(_, total)| *total);
    match rarest {
        Some((word, _)) => Ok(said(attempt(word)?, word)),
        None => Ok(None),
    }
}

fn widen_empty_about_person(
    conn: &Connection,
    pred: &Predicate,
    tz: &str,
    now_ms: i64,
) -> Result<Option<Found>, String> {
    if !matches!(pred.kind.as_str(), "task" | "note") {
        return Ok(None);
    }
    let Some(at) = pred.fields.iter().position(|f| f.name == "about_person") else {
        return Ok(None);
    };
    if pred
        .fields
        .iter()
        .any(|f| matches!(f.name.as_str(), "query" | "text"))
    {
        return Ok(None);
    }
    let val = pred.fields[at].value.trim();
    if val.is_empty() || matches!(val, "null" | "!null") {
        return Ok(None);
    }
    if pred.fields.iter().any(|f| is_date_filter(&f.name)) {
        let mut undated = pred.clone();
        undated.fields.retain(|f| !is_date_filter(&f.name));
        if find(conn, undated, tz, now_ms)?.total > 0 {
            return Ok(None);
        }
    }
    let mut terms: Vec<String> = Vec::new();
    let mut push_term = |raw: &str| {
        let trimmed = raw.trim();
        if trimmed.chars().count() < 2 {
            return;
        }
        if !terms.iter().any(|t| t.eq_ignore_ascii_case(trimmed)) {
            terms.push(trimmed.to_owned());
        }
    };
    if centraid_vault::id::parse_uuid_bytes(val).is_some() {
        let Some(p) = one(
            conn,
            &centraid_domain::apps::people::BY_ID,
            &Args::new().text("id", val).int("now", now_ms),
        )?
        else {
            return Ok(None);
        };
        let title = p.title.trim();
        push_term(title);
        if let Some(given) = p.given.as_deref() {
            push_term(given);
        }
        if let Some(first) = title.split_whitespace().next() {
            push_term(first);
        }
        if let Some(nick) = p.nickname.as_deref() {
            push_term(nick);
        }
    } else {
        push_term(val);
        if let Some(first) = val.split_whitespace().next() {
            push_term(first);
        }
    }
    for term in terms {
        let mut wider = pred.clone();
        wider.fields[at] = Filter {
            name: "query".to_owned(),
            value: term,
            zone: tz.to_owned(),
        };
        let found = find(conn, wider, tz, now_ms)?;
        if found.total > 0 {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn starts_of(facts: &str) -> &str {
    facts.split([' ', '–']).next().unwrap_or_default()
}

fn said_minutes_total(minutes: f64) -> String {
    if minutes >= 60.0
        && let Some(said) = super::said::Said::human_duration_s((minutes * 60.0).round() as i64)
    {
        return said;
    }
    format!("{} min", super::said::Said::format_number_clean(minutes))
}

/// The aggregates over events placed on their days, where every occurrence counts; None for one
/// the stored rows answer.
fn event_aggregate(
    conn: &Connection,
    q: &ReadPlan,
    op: &str,
    listing: &Listing,
    said: Option<&super::said::Said>,
) -> Result<Option<(String, Option<Card>)>, String> {
    if op == "count" && q.group_by.as_deref() == Some("day") {
        let ascending = q.sort.as_deref() == Some("count_asc");
        let lim = q.limit.map_or(20, |n| (n as usize).clamp(1, 50));
        let mut days: BTreeMap<&str, usize> = BTreeMap::new();
        for row in &listing.every {
            *days.entry(row.day.as_str()).or_default() += 1;
        }
        let mut days: Vec<(&str, usize)> = days.into_iter().collect();
        days.sort_by_key(|(day, count)| {
            let count = i64::try_from(*count).unwrap_or(i64::MAX);
            (if ascending { count } else { -count }, *day)
        });
        let lines: Vec<String> = days
            .into_iter()
            .take(lim)
            .map(|(day, count)| {
                let shown = said
                    .and_then(|s| s.day_label(day))
                    .unwrap_or_else(|| day.to_owned());
                let unit = if count == 1 { "event" } else { "events" };
                format!("{shown}: {count} {unit}")
            })
            .collect();
        return Ok(Some((
            if lines.is_empty() {
                "No events found.".to_owned()
            } else {
                lines.join("\n")
            },
            None,
        )));
    }
    if op == "count" {
        let count = listing.every.len();
        return Ok(Some((
            if listing.capped {
                format!("more than {count} events")
            } else {
                format!("{count} {}", if count == 1 { "event" } else { "events" })
            },
            None,
        )));
    }
    if q.agg_field.as_deref() != Some("duration_min") {
        return Ok(None);
    }
    let timed: Vec<(&listing::Row, i64)> = listing
        .every
        .iter()
        .filter_map(|row| row.minutes.map(|minutes| (row, minutes)))
        .collect();
    let total: i64 = timed.iter().map(|(_, minutes)| minutes).sum();
    let extreme = match op {
        "max" => timed.iter().max_by_key(|(_, minutes)| *minutes),
        "min" => timed.iter().min_by_key(|(_, minutes)| *minutes),
        "sum" | "avg" => None,
        _ => return Ok(None),
    };
    if timed.is_empty() {
        return Ok(Some(("No matching values.".to_owned(), None)));
    }
    Ok(Some(match extreme {
        Some((row, minutes)) => {
            let id = centraid_vault::id::format_id_bytes(&row.key).map_err(|e| e.to_string())?;
            (
                format!("{} ({})", row.title, said_minutes_total(*minutes as f64)),
                trusted_card(conn, None, "event", &id)?,
            )
        }
        None => {
            let value = if op == "avg" {
                total as f64 / timed.len() as f64
            } else {
                total as f64
            };
            (said_minutes_total(value), None)
        }
    }))
}

fn eval_binding_tx(
    conn: &Connection,
    q: &ReadPlan,
    select_col: Option<&str>,
    state: &SessionState,
    tz: &str,
    now_ms: i64,
) -> Result<Option<(Quantity, String)>, String> {
    let (mut pred, _base) = prepare(q, state, tz)?;
    let kind = catalog(&pred.kind)?;
    validate_order(q, kind)?;
    if q.group_by.is_some() {
        return Err("A formula needs one result.".into());
    }
    apply_reconnect_filter(conn, kind, &mut pred, tz, now_ms)?;
    apply_default_money_currency(conn, kind, &mut pred);
    if kind.id == "budget"
        && (needs_budget_calculation(&pred, q, q.sort.as_deref().unwrap_or(""))
            || q.aggregate.is_none())
    {
        let entries = budget_entries(conn, &mut pred, q.sort.as_deref().unwrap_or(""), tz, now_ms)?;
        return bound_budget_value(&entries, q, select_col);
    }
    let found = find(conn, pred.clone(), tz, now_ms)?;
    let listing = found.listing;
    let mut matched = found.matched;
    let mut note = None;
    if kind.id == "txn"
        && found.total == 0
        && let Some(wider) = widen_empty_money_search(conn, &pred)?
    {
        pred = wider.pred;
        matched = wider.matched;
        note = wider.note;
    }
    check_amount_order(conn, q, &matched)?;
    let bound = match listing.filter(|_| kind.id == "event") {
        Some(listing) => bound_events(conn, q, select_col, &listing, tz, now_ms)?,
        None => bound_value(conn, q, select_col, &pred, &matched, tz, now_ms)?,
    };
    Ok(bound.map(|(qty, receipt)| match note {
        Some(note) => (qty, format!("{receipt}. {note}")),
        None => (qty, receipt),
    }))
}

fn bound_events(
    conn: &Connection,
    q: &ReadPlan,
    select_col: Option<&str>,
    listing: &Listing,
    tz: &str,
    now_ms: i64,
) -> Result<Option<(Quantity, String)>, String> {
    let said = super::said::Said::new(tz, false, now_ms);
    if let Some(op) = q.aggregate.as_deref() {
        if op == "count" {
            let qty = Quantity::Count {
                value: Decimal::from_i64(listing.every.len() as i64),
                noun: "events".to_owned(),
            };
            return Ok(Some((qty.clone(), qty.format_human())));
        }
        let mut asked = q.clone();
        if asked.agg_field.is_none() {
            asked.agg_field = select_col.map(str::to_owned);
        }
        return Ok(
            event_aggregate(conn, &asked, op, listing, said.as_ref())?.and_then(|(text, _)| {
                let mut times = listing.every.iter().filter_map(|r| r.minutes).peekable();
                times.peek()?;
                let minutes = match op {
                    "sum" => Decimal::from_i64(times.sum()),
                    "avg" => {
                        Decimal::from_f64(times.clone().sum::<i64>() as f64 / times.count() as f64)?
                    }
                    "max" => Decimal::from_i64(times.max()?),
                    "min" => Decimal::from_i64(times.min()?),
                    _ => return None,
                };
                Some((quantity_from_unit(minutes, Some("min")), text))
            }),
        );
    }
    if select_col != Some("starts") {
        return Ok(None);
    }
    let row = match q.sort.as_deref() {
        Some("title_asc") => listing
            .rows
            .iter()
            .min_by_key(|row| (row.title.to_ascii_lowercase(), &row.key)),
        Some("title_desc") => listing
            .rows
            .iter()
            .max_by_key(|row| (row.title.to_ascii_lowercase(), &row.key)),
        Some("starts_desc") => listing.rows.last(),
        _ => listing.rows.first(),
    };
    Ok(row.and_then(|row| {
        let starts = starts_of(&row.facts);
        let local = said.as_ref().and_then(|s| s.local_iso(starts));
        let qty = Quantity::date_from_prefix(local.as_deref().unwrap_or(starts))?;
        let receipt = format!("{}: {}", row.title, qty.format_human());
        Some((qty, receipt))
    }))
}

fn bound_value(
    conn: &Connection,
    q: &ReadPlan,
    select_col: Option<&str>,
    pred: &Predicate,
    matched: &compile::Matched,
    tz: &str,
    now_ms: i64,
) -> Result<Option<(Quantity, String)>, String> {
    let kind = matched.kind();
    let metric_unit = metric_unit_for(pred);
    let is_outflow = is_outflow_pred(kind, pred);

    if let Some(op) = q.aggregate.as_deref() {
        if op == "count" {
            let count_q = matched.count(WORKING_SET_ID_CAP + 1);
            let count: i64 = conn
                .query_row(
                    &count_q.sql,
                    params_from_iter(values(&count_q.binds)),
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            let qty = Quantity::Count {
                value: Decimal::from_i64(count),
                noun: kind.plural.to_owned(),
            };
            return Ok(Some((qty.clone(), qty.format_human())));
        }
        let field_name = match &q.agg_field {
            Some(f) => f.clone(),
            None => match select_col {
                Some(col) => col.to_owned(),
                None => return Err("Name a numeric field for this aggregate.".into()),
            },
        };
        let reduction = match op {
            "sum" => Aggregate::Sum(field_name),
            "avg" => Aggregate::Avg(field_name),
            "max" => Aggregate::Max(field_name),
            "min" => Aggregate::Min(field_name),
            _ => return Err("Unsupported aggregate operation".into()),
        };
        let agg_q = matched
            .aggregate(&reduction, &window(tz, now_ms))
            .map_err(|e| e.0)?;
        let args = values(&agg_q.compiled.binds);
        let mut stmt = conn
            .prepare_cached(&agg_q.compiled.sql)
            .map_err(|e| e.to_string())?;
        return match agg_q.shape {
            AggregateShape::CategorySpending => {
                single_currency(category_spending(&mut stmt, &args)?, false, false)
            }
            AggregateShape::BudgetExtremes { minimum } => {
                let entries = budget_extremes(&mut stmt, &args, minimum)?;
                let amounts = entries
                    .into_iter()
                    .map(|(code, e)| (code, (e.amount, 1)))
                    .collect();
                single_currency(amounts, false, false)
            }
            AggregateShape::PerRow { mean } => {
                single_currency(collect_per_row_totals(&mut stmt, &args)?, mean, is_outflow)
            }
            AggregateShape::PerAccount { accounts, mean } => single_currency(
                per_account_totals(conn, &mut stmt, &args, &accounts)?,
                mean,
                is_outflow,
            ),
            AggregateShape::Total { unit } => {
                let val: Option<f64> = stmt
                    .query_row(params_from_iter(&args), |r| r.get(0))
                    .map_err(|e| e.to_string())?;
                let Some(v) = val else {
                    return Ok(None);
                };
                let dec = Decimal::from_f64(v).ok_or("Numeric aggregate out of range.")?;
                let qty = quantity_from_unit(dec, unit.or(metric_unit));
                Ok(Some((qty.clone(), qty.format_human())))
            }
            AggregateShape::Extreme { is_money, unit } => {
                let row = stmt
                    .query_row(params_from_iter(&args), |r| {
                        Ok((
                            r.get::<_, Vec<u8>>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Value>(3)?,
                        ))
                    })
                    .optional()
                    .map_err(|e| e.to_string())?;
                let Some((_raw_id, title, code, val)) = row else {
                    return Ok(None);
                };
                let qty = if is_money {
                    let minor = value_to_minor(&val)
                        .map(|m| if m < 0 { m.saturating_abs() } else { m })
                        .unwrap_or(0);
                    let exp = u32::from(centraid_domain::money::minor_units(&code));
                    Quantity::Money {
                        amount: Decimal::from_minor(minor, exp),
                        currency: code,
                    }
                } else {
                    let num = match val {
                        Value::Integer(i) => Decimal::from_i64(i),
                        Value::Real(x) => {
                            Decimal::from_f64(x).ok_or("Numeric value out of range.")?
                        }
                        _ => return Ok(None),
                    };
                    quantity_from_unit(num, unit.or(metric_unit))
                };
                let receipt = if title.trim().is_empty() {
                    qty.format_human()
                } else {
                    format!("{title}: {}", qty.format_human())
                };
                Ok(Some((qty, receipt)))
            }
        };
    }

    let Some(col) = select_col else {
        return Ok(None);
    };
    let sort = validate_order(q, kind)?.unwrap_or_else(|| {
        if matched.prefers_oldest_first() {
            compile::Sort::OldestFirst
        } else {
            compile::Sort::NewestFirst
        }
    });
    let page = matched.page(None, sort, 1).map_err(|e| e.0)?;
    let row = conn
        .prepare_cached(&page.sql)
        .map_err(|e| e.to_string())?
        .query_row(params_from_iter(values(&page.binds)), |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((id, title, facts)) = row else {
        return Ok(None);
    };
    let id_str = if compile::key_is_id(kind) {
        centraid_vault::id::format_id_bytes(&id).unwrap_or_default()
    } else {
        String::from_utf8_lossy(&id).into_owned()
    };
    let said = super::said::Said::new(tz, false, now_ms);
    let local_date = |raw: &str| {
        said.as_ref()
            .and_then(|s| s.local_iso(raw))
            .as_deref()
            .or(Some(raw))
            .and_then(Quantity::date_from_prefix)
    };
    let qty = match (kind.id, col) {
        ("document", "expires_on") => one(conn, &docs::BY_ID, &Args::new().text("id", &id_str))?
            .and_then(|d| d.expires_on)
            .and_then(|raw| local_date(&raw)),
        ("document", "created_at") => one(conn, &docs::BY_ID, &Args::new().text("id", &id_str))?
            .and_then(|d| local_date(&d.created_at)),
        ("note", "created_at") => one(
            conn,
            &centraid_domain::apps::notes::BY_ID,
            &Args::new().text("id", &id_str),
        )?
        .and_then(|n| local_date(&n.created_at)),
        ("task", "due") => one(conn, &reminders::BY_ID, &Args::new().text("id", &id_str))?
            .and_then(|t| t.due)
            .and_then(|raw| local_date(&raw)),
        ("event", "starts") => {
            match one(conn, &calendar::BY_ID, &Args::new().text("id", &id_str))? {
                Some(event) if event.rule.is_some() => {
                    let ids = BTreeSet::from([id_str.clone()]);
                    let next = listing::current(conn, &ids, tz, now_ms)?.remove(&id_str);
                    local_date(&next.map_or(event.starts, |(starts, _)| starts))
                }
                event => event.and_then(|e| local_date(&e.starts)),
            }
        }
        ("workout", "starts") => one(
            conn,
            &health::WORKOUT_BY_ID,
            &Args::new().text("id", &id_str),
        )?
        .and_then(|w| Quantity::date_from_prefix(&w.starts)),
        ("workout", "distance_m") => one(
            conn,
            &health::WORKOUT_BY_ID,
            &Args::new().text("id", &id_str),
        )?
        .and_then(|w| w.distance_m)
        .and_then(Decimal::from_f64)
        .map(|value| Quantity::Physical {
            value,
            unit: DimUnit::M,
        }),
        ("workout", "moving_s") => one(
            conn,
            &health::WORKOUT_BY_ID,
            &Args::new().text("id", &id_str),
        )?
        .and_then(|w| w.moving_s)
        .map(|s| Quantity::Physical {
            value: Decimal::from_i64(s),
            unit: DimUnit::S,
        }),
        ("txn", "amount") => {
            let Some((minor, currency, _)) = compile::money_fact(&facts) else {
                return Ok(None);
            };
            let minor = if is_outflow && minor < 0 {
                minor.saturating_abs()
            } else {
                minor
            };
            let exp = u32::from(centraid_domain::money::minor_units(currency));
            Some(Quantity::Money {
                amount: Decimal::from_minor(minor, exp),
                currency: currency.to_owned(),
            })
        }
        ("measurement", "value") => {
            let raw_val = facts.rsplit_once(" · ").map_or("", |(_, v)| v.trim());
            let v = raw_val.parse::<f64>().ok().and_then(Decimal::from_f64);
            v.map(|dec| quantity_from_unit(dec, metric_unit_name(&title)))
        }
        _ => None,
    };
    let Some(qty) = qty else {
        return Ok(None);
    };
    let receipt = if title.trim().is_empty() {
        qty.format_human()
    } else {
        format!("{title}: {}", qty.format_human())
    };
    Ok(Some((qty, receipt)))
}

fn quantity_from_unit(value: Decimal, unit: Option<&str>) -> Quantity {
    match unit {
        Some("hr") => Quantity::Physical {
            value,
            unit: DimUnit::Hr,
        },
        Some("ml") => Quantity::Physical {
            value,
            unit: DimUnit::Ml,
        },
        Some("min") => Quantity::Physical {
            value,
            unit: DimUnit::Min,
        },
        Some("kg") => Quantity::Physical {
            value,
            unit: DimUnit::Kg,
        },
        Some("m") => Quantity::Physical {
            value,
            unit: DimUnit::M,
        },
        Some("s") => Quantity::Physical {
            value,
            unit: DimUnit::S,
        },
        Some(noun) if !noun.is_empty() => Quantity::Count {
            value,
            noun: noun.to_owned(),
        },
        _ => Quantity::Number(value),
    }
}

pub(super) fn sum_per_currency(
    totals: BTreeMap<String, (i64, i64)>,
    mean: bool,
    abs_outflow: bool,
) -> String {
    let amounts: Vec<String> = totals
        .into_iter()
        .filter(|(_, (_, rows))| *rows > 0)
        .map(|(code, (sum, rows))| {
            let minor = if mean {
                let sum = i128::from(sum);
                let rows = i128::from(rows);
                ((sum + sum.signum() * (rows / 2)) / rows) as i64
            } else {
                sum
            };
            format_money_minor(minor, &code, abs_outflow)
        })
        .collect();
    if amounts.is_empty() {
        "No matching amounts.".into()
    } else {
        amounts.join(", ")
    }
}

struct AggregateRequest<'a> {
    op: &'a str,
    field_name: Option<String>,
    total: u64,
    metric_unit: Option<&'static str>,
    is_outflow: bool,
    said: Option<&'a super::said::Said>,
}

fn run_aggregate(
    conn: &Connection,
    matched: &compile::Matched,
    now: &compile::Window,
    req: AggregateRequest<'_>,
) -> Result<(String, Option<Card>), String> {
    if req.op == "count" {
        return Ok((
            if req.total > WORKING_SET_ID_CAP as u64 {
                format!("more than {WORKING_SET_ID_CAP} {}", matched.kind().plural)
            } else {
                {
                    let kind = matched.kind();
                    let noun = if req.total == 1 {
                        kind.name
                    } else {
                        kind.plural
                    };
                    format!("{} {noun}", req.total)
                }
            },
            None,
        ));
    }
    let name = req
        .field_name
        .ok_or("Name a numeric field for this aggregate.")?;
    let reduction = match req.op {
        "sum" => Aggregate::Sum(name),
        "avg" => Aggregate::Avg(name),
        "max" => Aggregate::Max(name),
        "min" => Aggregate::Min(name),
        _ => return Err("Unsupported aggregate operation".into()),
    };
    let query = matched.aggregate(&reduction, now).map_err(|e| e.0)?;
    let named = query.window.clone();
    let (summary, card) = read_totals(
        conn,
        matched.kind(),
        query,
        req.metric_unit,
        req.is_outflow,
        req.said,
    )?;
    let formatted = match named {
        Some(window) => match summary.strip_suffix('.') {
            Some(sentence) => format!("{sentence} {window}."),
            None => format!("{summary} {window}"),
        },
        None => summary,
    };
    Ok((formatted, card))
}

fn format_metric_value(v: f64, effective_unit: Option<&str>) -> String {
    if effective_unit == Some("min")
        && v >= 60.0
        && let Some(dur) = super::said::Said::human_duration_s((v * 60.0).round() as i64)
    {
        return dur;
    }
    if effective_unit == Some("m") && v >= 1000.0 {
        let raw = format!("{:.2}", v / 1000.0);
        let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
        return format!("{trimmed} km");
    }
    format!(
        "{} {}",
        super::said::Said::format_number_clean(v),
        effective_unit.unwrap_or("")
    )
    .trim_end()
    .to_owned()
}

fn read_totals(
    conn: &Connection,
    kind: &ChatKind,
    query: compile::AggregateQuery,
    metric_unit: Option<&'static str>,
    is_outflow: bool,
    said: Option<&super::said::Said>,
) -> Result<(String, Option<Card>), String> {
    let args = values(&query.compiled.binds);
    let mut stmt = conn
        .prepare_cached(&query.compiled.sql)
        .map_err(|e| e.to_string())?;
    match query.shape {
        AggregateShape::CategorySpending => Ok((
            sum_per_currency(category_spending(&mut stmt, &args)?, false, false),
            None,
        )),
        AggregateShape::BudgetExtremes { minimum } => {
            let entries = budget_extremes(&mut stmt, &args, minimum)?;
            let card = if entries.len() == 1
                && let Some(e) = entries.values().next()
            {
                let key = std::str::from_utf8(&e.key).map_err(|_| "Invalid budget key")?;
                let mut card = Card::new("money", "budget", key, &e.title);
                show_budget_headroom(conn, std::slice::from_mut(&mut card))?;
                Some(card)
            } else {
                None
            };
            let labels = entries
                .into_iter()
                .map(|(code, e)| {
                    format!(
                        "{} ({})",
                        e.title,
                        format_money_minor(e.amount, &code, false)
                    )
                })
                .collect::<Vec<_>>();
            let summary = if labels.is_empty() {
                "No matching budgets.".into()
            } else {
                labels.join(", ")
            };
            Ok((summary, card))
        }
        AggregateShape::PerAccount { accounts, mean } => {
            let totals = per_account_totals(conn, &mut stmt, &args, &accounts)?;
            Ok((sum_per_currency(totals, mean, is_outflow), None))
        }
        AggregateShape::PerRow { mean } => {
            let totals = collect_per_row_totals(&mut stmt, &args)?;
            Ok((sum_per_currency(totals, mean, is_outflow), None))
        }
        AggregateShape::Total { unit } => {
            let val: Option<f64> = stmt
                .query_row(params_from_iter(&args), |r| r.get(0))
                .map_err(|e| e.to_string())?;
            let effective_unit = unit.or(metric_unit);
            Ok((
                val.map_or_else(
                    || "No matching values.".into(),
                    |v| format_metric_value(v, effective_unit),
                ),
                None,
            ))
        }
        AggregateShape::Extreme { is_money, unit } => {
            let row = stmt
                .query_row(params_from_iter(&args), |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Value>(3)?,
                    ))
                })
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((raw_id, title, code, val)) = row else {
                return Ok((
                    if is_money {
                        "No matching amounts.".into()
                    } else {
                        "No matching values.".into()
                    },
                    None,
                ));
            };
            let formatted_val = if is_money {
                format_money_minor(value_to_minor(&val).unwrap_or(0), &code, true)
            } else {
                let v = match val {
                    Value::Integer(i) => i as f64,
                    Value::Real(x) => x,
                    _ => 0.0,
                };
                format_metric_value(v, unit.or(metric_unit))
            };
            let id_str = if compile::key_is_id(kind) {
                centraid_vault::id::format_id_bytes(&raw_id).unwrap_or_default()
            } else {
                String::from_utf8_lossy(&raw_id).into_owned()
            };
            let card = if !id_str.is_empty() && compile::key_is_id(kind) {
                trusted_card(conn, None, kind.id, &id_str).ok().flatten()
            } else {
                None
            };
            let display_title = if kind.id == "measurement" {
                said.and_then(|s| s.day_label(s.local_iso(&title)?.get(..10)?))
                    .unwrap_or(title)
            } else {
                title
            };
            let label = if display_title.is_empty() {
                formatted_val
            } else {
                format!("{display_title} ({formatted_val})")
            };
            Ok((label, card))
        }
    }
}

fn days_between_iso(from: &str, to: &str) -> Option<i64> {
    let parse = |s: &str| -> Option<i64> {
        let mut it = s.split('-');
        let y: i64 = it.next()?.parse().ok()?;
        let m: i64 = it.next()?.parse().ok()?;
        let d: i64 = it.next()?.parse().ok()?;
        let a = (14 - m) / 12;
        let y2 = y + 4800 - a;
        let m2 = m + 12 * a - 3;
        Some(d + (153 * m2 + 2) / 5 + 365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 - 32045)
    };
    Some(parse(to)? - parse(from)?)
}

fn overdue_reconnect_ids(conn: &Connection, tz: &str, now_ms: i64) -> Result<Vec<String>, String> {
    let zone = centraid_vault::time::zone::FireZone::named(if tz.is_empty() { "UTC" } else { tz })
        .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
        .map_err(|e| e.to_string())?;
    let wall = zone.wall_clock(now_ms);
    let today = format!("{:04}-{:02}-{:02}", wall.year, wall.month, wall.day);
    let now_text = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        wall.year, wall.month, wall.day, wall.hour, wall.minute
    );
    let now_utc = centraid_vault::clock::format_iso_ms(now_ms);
    let base = Args::new()
        .int("now", now_ms)
        .text("now_utc", now_utc)
        .text("now_text", now_text)
        .day("today", &today);
    let mut args = base.clone();
    let mut ids = Vec::new();
    loop {
        let answer = run_on(
            conn,
            &centraid_domain::apps::people::RECONNECT_PEOPLE,
            &args,
        )
        .map_err(|e| e.to_string())?;
        for (mut person, contact) in answer.rows {
            for at in [contact.event, contact.payment, contact.photo, contact.note]
                .into_iter()
                .flatten()
            {
                if person.last_touch_at.as_ref().is_none_or(|held| at > *held) {
                    person.last_touch_at = Some(at);
                }
            }
            let at = person
                .last_touch_at
                .as_deref()
                .unwrap_or(&person.created_at);
            let at_day = at.get(..10).unwrap_or(at);
            let since = days_between_iso(at_day, &today).unwrap_or(0).max(0);
            if person
                .cadence_days
                .is_some_and(|cadence| cadence > 0 && since > cadence)
                && let Ok(bytes) = centraid_vault::id::parse_id_bytes(&person.id)
            {
                ids.push(hex::encode(bytes));
            }
        }
        let Some(next) = answer.next else {
            return Ok(ids);
        };
        args = base.clone().after(next);
    }
}

fn window(tz: &str, now_ms: i64) -> compile::Window {
    let zone = centraid_vault::time::zone::FireZone::named(if tz.is_empty() { "UTC" } else { tz })
        .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"));
    let (year, month) = zone.map_or((1970, 1), |zone| {
        let wall = zone.wall_clock(now_ms);
        (i64::from(wall.year), i64::from(wall.month))
    });
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    compile::Window {
        month: format!("{year:04}-{month:02}"),
        next_month: format!("{next_year:04}-{next_month:02}"),
        since_ms: now_ms - 30 * 24 * 60 * 60 * 1000,
    }
}

fn query_rows(
    conn: &Connection,
    q: &ReadPlan,
    state: &SessionState,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<QueryResult, String> {
    let (mut pred, base) = prepare(q, state, tz)?;
    let kind = catalog(&pred.kind)?;
    let mut continuation;
    let q = if q.kind == "page"
        && let Some(saved) = base
    {
        if q.sort.is_some() || q.group_by.is_some() || q.aggregate.is_some() {
            return Err("A page must keep the original query order.".into());
        }
        continuation = q.clone();
        continuation.sort = (!saved.sort.is_empty()).then(|| saved.sort.clone());
        &continuation
    } else {
        q
    };
    let sort_override = validate_order(q, kind)?;
    apply_reconnect_filter(conn, kind, &mut pred, tz, now_ms)?;
    apply_default_money_currency(conn, kind, &mut pred);
    if kind.id == "budget" {
        let sort = q
            .sort
            .as_deref()
            .or_else(|| base.map(|set| set.sort.as_str()))
            .unwrap_or("");
        if needs_budget_calculation(&pred, q, sort) {
            let entries = budget_entries(conn, &mut pred, sort, tz, now_ms)?;
            return execute_budget_computed_query(entries, q, &pred, sort, base);
        }
    }
    let virtual_account_filters: Vec<Filter> = if kind.id == "account" {
        let mut kept = Vec::new();
        let mut virt = Vec::new();
        for f in pred.fields.drain(..) {
            if is_virtual_account_filter(&f.name) {
                virt.push(f);
            } else {
                kept.push(f);
            }
        }
        pred.fields = kept;
        virt
    } else {
        Vec::new()
    };
    if kind.id == "account"
        && (!virtual_account_filters.is_empty()
            || matches!(q.agg_field.as_deref(), Some("opening" | "balance"))
            || matches!(
                q.sort.as_deref(),
                Some("balance_asc" | "balance_desc" | "opening_asc" | "opening_desc")
            ))
    {
        let matched = compile::matched(&pred.compiled(now_ms)?).map_err(|e| e.0)?;
        pred.fields.extend(virtual_account_filters);
        return execute_account_computed_query(conn, &matched, q, &pred, base, sort_override);
    }
    let mut found = find(conn, pred.clone(), tz, now_ms)?;
    let mut total = found.total;
    let mut set = WorkingSet {
        handle: String::new(),
        kind: kind.id.into(),
        predicate: serde_json::to_string(&found.pred).map_err(|e| e.to_string())?,
        sort: q.sort.clone().unwrap_or_default(),
        total_count: total,
        cursor: None,
        entity_ids: Vec::new(),
    };
    let mut empty_filter_summary = if total == 0 {
        unknown_taxonomy_summary(conn, kind.id, &pred)
    } else {
        None
    };
    let mut widened_note = None;
    let wider = if total > 0 {
        None
    } else if let Some(wider) = widen_empty_money_search(conn, &pred)? {
        Some(Found {
            pred: wider.pred,
            matched: wider.matched,
            listing: None,
            total: wider.total,
            note: wider.note,
        })
    } else if let Some(wider) = widen_empty_about_person(conn, &pred, tz, now_ms)? {
        Some(wider)
    } else if q.aggregate.is_none() && q.kind != "page" {
        widen_words(conn, &pred, tz, now_ms)?
    } else {
        None
    };
    if let Some(wider) = wider {
        pred = wider.pred.clone();
        total = wider.total;
        widened_note.clone_from(&wider.note);
        found = wider;
        set.predicate = serde_json::to_string(&pred).map_err(|e| e.to_string())?;
        set.total_count = total;
        empty_filter_summary = None;
    }
    let matched = found.matched;
    check_amount_order(conn, q, &matched)?;
    let listing = found.listing;
    let with_note = |summary: String| match &widened_note {
        Some(note) => format!("{summary}\n{note}"),
        None => summary,
    };
    if let Some(op) = &q.aggregate {
        if kind.id == "event"
            && let Some(listing) = &listing
            && let Some((summary, card)) = event_aggregate(
                conn,
                q,
                op,
                listing,
                super::said::Said::new(tz, twelve, now_ms).as_ref(),
            )?
        {
            let mut current = base.cloned().unwrap_or(set);
            current.total_count = total;
            let preview = op == "count" && q.group_by.is_none() && total > 0;
            if preview && current.entity_ids.is_empty() {
                current.entity_ids = listing.ids();
            }
            return Ok(QueryResult {
                working_set: current,
                cards: card.into_iter().collect(),
                has_more: preview,
                next_page_count: preview.then(|| listing.rows.len().min(CARD_CAP)),
                summary: Some(summary),
            });
        }
        if let Some(group_col) = q.group_by.as_deref()
            && kind.id == "txn"
            && op == "sum"
        {
            let ascending = q.sort.as_deref() == Some("amount_asc");
            let lim = q.limit.map_or(20, |n| (n as usize).clamp(1, 50));
            let compiled = matched
                .grouped_txn_sum(group_col, ascending, lim)
                .map_err(|e| e.0)?;
            let mut stmt = conn
                .prepare_cached(&compiled.sql)
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&compiled.binds)), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Value>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            let mut lines = Vec::new();
            for row in rows {
                let (cat, code, v) = row.map_err(|e| e.to_string())?;
                let Some(minor) = value_to_minor(&v) else {
                    continue;
                };
                lines.push(format!(
                    "{cat}: {}",
                    format_money_minor(minor, &code, false)
                ));
            }
            let summary = if lines.is_empty() {
                "No matching amounts.".to_owned()
            } else {
                lines.join("\n")
            };
            let mut current = base.cloned().unwrap_or(set);
            current.total_count = total;
            return Ok(QueryResult {
                working_set: current,
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some(with_note(summary)),
            });
        }
        if let Some(group_col) = q.group_by.as_deref()
            && kind.id == "txn"
            && op == "count"
        {
            let ascending = q.sort.as_deref() == Some("count_asc");
            let lim = q.limit.map_or(20, |n| (n as usize).clamp(1, 50));
            let compiled = matched
                .grouped_txn_count(group_col, ascending, lim)
                .map_err(|e| e.0)?;
            let mut stmt = conn
                .prepare_cached(&compiled.sql)
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&compiled.binds)), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|e| e.to_string())?;
            let mut lines = Vec::new();
            for row in rows {
                let (grp, cnt) = row.map_err(|e| e.to_string())?;
                let unit = if cnt == 1 { "visit" } else { "visits" };
                lines.push(format!("{grp}: {cnt} {unit}"));
            }
            let summary = if lines.is_empty() {
                "No matching transactions.".to_owned()
            } else {
                lines.join("\n")
            };
            let mut current = base.cloned().unwrap_or(set);
            current.total_count = total;
            return Ok(QueryResult {
                working_set: current,
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some(with_note(summary)),
            });
        }
        if let Some(group_col) = q.group_by.as_deref()
            && group_col == "day"
            && kind.id == "event"
            && op == "count"
        {
            let ascending = q.sort.as_deref() == Some("count_asc");
            let lim = q.limit.map_or(20, |n| (n as usize).clamp(1, 50));
            let compiled = matched
                .grouped_event_count(ascending, lim)
                .map_err(|e| e.0)?;
            let mut stmt = conn
                .prepare_cached(&compiled.sql)
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&compiled.binds)), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|e| e.to_string())?;
            let said = super::said::Said::new(tz, twelve, now_ms);
            let mut lines = Vec::new();
            for row in rows {
                let (day, cnt) = row.map_err(|e| e.to_string())?;
                let day_display = said.as_ref().and_then(|s| s.day_label(&day)).unwrap_or(day);
                let unit = if cnt == 1 { "event" } else { "events" };
                lines.push(format!("{day_display}: {cnt} {unit}"));
            }
            let summary = if lines.is_empty() {
                "No events found.".to_owned()
            } else {
                lines.join("\n")
            };
            let mut current = base.cloned().unwrap_or(set);
            current.total_count = total;
            return Ok(QueryResult {
                working_set: current,
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some(summary),
            });
        }
        if kind.id == "task" && op == "count" && q.group_by.as_deref() == Some("status") {
            let counts = matched.task_status_counts().map_err(|e| e.0)?;
            let mut stmt = conn
                .prepare_cached(&counts.sql)
                .map_err(|e| e.to_string())?;
            let mut groups = stmt
                .query_map(params_from_iter(values(&counts.binds)), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            let ascending = q.sort.as_deref() == Some("count_asc");
            groups.sort_by(|(a, x), (b, y)| {
                let order = if ascending { x.cmp(y) } else { y.cmp(x) };
                order.then_with(|| a.cmp(b))
            });
            let lines = groups
                .into_iter()
                .take(q.limit.unwrap_or(50) as usize)
                .map(|(status, count)| format!("{status}: {count}"))
                .collect::<Vec<_>>();
            let summary = if lines.is_empty() {
                "No reminders found.".to_owned()
            } else {
                lines.join("\n")
            };
            return Ok(QueryResult {
                working_set: set,
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some(with_note(summary)),
            });
        }
        if q.group_by.is_some() {
            return Err("I can’t group these records that way.".into());
        }
        let field_name = q.agg_field.clone();
        let metric_unit = metric_unit_for(&pred);
        let is_outflow = is_outflow_pred(kind, &pred);
        let said = super::said::Said::new(tz, twelve, now_ms);
        let (summary, extreme_card) = run_aggregate(
            conn,
            &matched,
            &window(tz, now_ms),
            AggregateRequest {
                op,
                field_name,
                total,
                metric_unit,
                is_outflow,
                said: said.as_ref(),
            },
        )?;
        let mut current = base.cloned().unwrap_or(set);
        current.total_count = total;
        let (cards, has_more, next_page_count) = if let Some(card) = extreme_card {
            (vec![card], false, None)
        } else if op == "count" && total > 0 {
            if current.entity_ids.is_empty()
                && let Some(ids) = matched.ids(WORKING_SET_ID_CAP)
            {
                let mut id_stmt = conn.prepare_cached(&ids.sql).map_err(|e| e.to_string())?;
                let rows = id_stmt
                    .query_map(params_from_iter(values(&ids.binds)), |r| {
                        r.get::<_, [u8; 16]>(0)
                    })
                    .map_err(|e| e.to_string())?;
                current.entity_ids = rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
            }
            let preview_n = usize::try_from(total).unwrap_or(CARD_CAP).min(CARD_CAP);
            (vec![], true, Some(preview_n))
        } else {
            (vec![], false, None)
        };
        return Ok(QueryResult {
            working_set: current,
            cards,
            has_more,
            next_page_count,
            summary: Some(with_note(summary)),
        });
    }
    let paging = q.kind == "page";
    if let Some(set0) = base.filter(|_| paging) {
        set.handle.clone_from(&set0.handle);
        set.cursor.clone_from(&set0.cursor);
    }
    let (after, back, limit) = page_request(q, base)?;
    let said = super::said::Said::new(tz, twelve, now_ms);
    let slice = PageSlice {
        after: after.as_ref(),
        back,
        limit,
        sort_override,
        marks_free_time: q.marks_free_time,
    };
    let (mut cards, mut has_more, mut next_page_count) = match listing
        .as_ref()
        .filter(|_| kind.id != "task" || sort_override.is_none())
    {
        Some(listing) => listed_page_cards(kind, listing, &mut set, slice, said.as_ref())?,
        None => {
            let mut page = fetch_page_cards(conn, &matched, kind, &mut set, slice, said.as_ref())?;
            match kind.id {
                "event" => place_repeating(conn, &mut page.0, tz, now_ms, said.as_ref())?,
                "account" => show_balances(conn, &mut page.0)?,
                _ => {}
            }
            page
        }
    };
    match kind.id {
        "event" => show_event_guests(conn, &mut cards)?,
        "document" => show_document_folders(conn, &mut cards)?,
        "budget" => show_budget_headroom(conn, &mut cards)?,
        _ => {}
    }
    if q.limit.is_some() {
        has_more = false;
        next_page_count = None;
    }
    Ok(QueryResult {
        working_set: set,
        cards,
        has_more,
        next_page_count,
        summary: empty_filter_summary.or(widened_note),
    })
}

fn page_request(
    q: &ReadPlan,
    base: Option<&WorkingSet>,
) -> Result<(Option<compile::Boundary>, bool, usize), String> {
    let paging = q.kind == "page";
    let direction = q
        .filters
        .get("dir")
        .map(literal)
        .transpose()?
        .unwrap_or_else(|| "next".into());
    if paging && !matches!(direction.as_str(), "next" | "prev") {
        return Err("Unknown page direction.".into());
    }
    let back = paging && direction == "prev";
    let explicit_limit = q.limit.map(|n| (n as usize).clamp(1, 20));
    let limit = if let Some(lim) = explicit_limit {
        lim
    } else if paging {
        q.page.map_or(CARD_CAP, |n| n as usize).clamp(1, CARD_CAP)
    } else {
        CARD_CAP
    };
    let prior = if paging {
        base.and_then(|s| s.cursor.as_deref())
            .map(|raw| serde_json::from_str::<Window>(raw).map_err(|_| "Invalid saved cursor"))
            .transpose()?
    } else {
        None
    };
    let after = match &prior {
        Some(prior) => {
            let at = if back { &prior.first } else { &prior.last };
            Some(compile::Boundary {
                stamp: at.stamp.clone(),
                key: hex::decode(&at.key).map_err(|_| "Invalid saved cursor")?,
            })
        }
        None => None,
    };
    Ok((after, back, limit))
}

struct PageSlice<'a> {
    after: Option<&'a compile::Boundary>,
    back: bool,
    limit: usize,
    sort_override: Option<compile::Sort>,
    marks_free_time: bool,
}

fn hit(
    kind: &ChatKind,
    id: &[u8],
    stamp: compile::Stamp,
    raw_title: &str,
    fact: String,
    said: Option<&super::said::Said>,
) -> Hit {
    let (title, words) = if kind.id == "measurement" {
        (
            super::said::Said::human_metric_title(raw_title),
            said.map(|s| s.daily_figure(raw_title, &fact))
                .unwrap_or_default(),
        )
    } else {
        (
            raw_title.to_owned(),
            said.map(|s| s.of(kind.id, &fact)).unwrap_or_default(),
        )
    };
    let meta = if kind.id == "note" {
        String::new()
    } else {
        compact_meta(&words)
    };
    let subtitle = card_subtitle(kind, fact);
    let id_str = if compile::key_is_id(kind) {
        centraid_vault::id::format_id_bytes(id).unwrap_or_default()
    } else {
        String::from_utf8_lossy(id).into_owned()
    };
    Hit {
        at: Boundary {
            stamp,
            key: hex::encode(id),
        },
        card: Card::new(kind.app, kind.id, id_str, title)
            .subtitle(subtitle)
            .meta(meta)
            .said(words),
    }
}

fn place_repeating(
    conn: &Connection,
    cards: &mut [Card],
    tz: &str,
    now_ms: i64,
    said: Option<&super::said::Said>,
) -> Result<(), String> {
    let repeats = |card: &Card| card.subtitle.contains(" · recurring");
    let ids: BTreeSet<String> = cards
        .iter()
        .filter(|card| repeats(card))
        .map(|card| card.id.clone())
        .collect();
    let next = listing::current(conn, &ids, tz, now_ms)?;
    for card in cards {
        if let Some((starts, ends)) = next.get(&card.id) {
            card.subtitle = listing::placed(&card.subtitle, starts, ends.as_deref());
            card.said = said
                .map(|s| s.of("event", &card.subtitle))
                .unwrap_or_default();
            card.meta = compact_meta(&card.said);
        }
    }
    Ok(())
}

fn listed_page_cards(
    kind: &ChatKind,
    listing: &Listing,
    set: &mut WorkingSet,
    slice: PageSlice<'_>,
    said: Option<&super::said::Said>,
) -> Result<(Vec<Card>, bool, Option<usize>), String> {
    let PageSlice {
        after,
        back,
        limit,
        sort_override,
        marks_free_time,
    } = slice;
    if set.entity_ids.is_empty() {
        set.entity_ids = listing.ids();
        set.entity_ids.truncate(ROW_CAP);
    }
    let descending = matches!(
        sort_override,
        Some(compile::Sort::By {
            descending: true,
            ..
        })
    );
    let by_title = matches!(
        sort_override,
        Some(compile::Sort::By {
            key: OrderKey::Title,
            ..
        })
    );
    let mut ordered: Vec<&listing::Row> = listing.rows.iter().collect();
    if by_title {
        if listing.capped {
            return Err("Choose a shorter date range to sort all matching events.".into());
        }
        ordered.sort_by_cached_key(|row| (row.title.to_ascii_lowercase(), &row.key));
    }
    let reversed = descending != back;
    if reversed {
        ordered.reverse();
    }
    if let Some(after) = after {
        match (&after.stamp, by_title) {
            (compile::Stamp::Text(title), true) => ordered.retain(|row| {
                let at = (row.title.to_ascii_lowercase(), &row.key);
                let mark = (title.clone(), &after.key);
                if reversed { at < mark } else { at > mark }
            }),
            (compile::Stamp::Int(order), false) => ordered.retain(|row| {
                let at = (row.order, &row.key);
                let mark = (*order, &after.key);
                if reversed { at < mark } else { at > mark }
            }),
            _ => return Err("Invalid saved cursor".to_owned()),
        }
    }
    let next_page_count = (!back).then_some(ordered.len().saturating_sub(limit).min(CARD_CAP));
    let extra = ordered.len() > limit;
    ordered.truncate(limit);
    let mut hits: Vec<Hit> = ordered
        .into_iter()
        .map(|row| {
            let mut found = hit(
                kind,
                &row.key,
                if by_title {
                    compile::Stamp::Text(row.title.to_ascii_lowercase())
                } else {
                    compile::Stamp::Int(row.order)
                },
                &row.title,
                row.facts.clone(),
                said,
            );
            if marks_free_time && row.open {
                found.card.qualifier = centraid_assist::turn::FREE_TIME.to_owned();
            }
            found
        })
        .collect();
    if back {
        hits.reverse();
    }
    keep_window(set, &hits)?;
    let has_more = if back { !hits.is_empty() } else { extra };
    Ok((
        hits.into_iter().map(|h| h.card).collect(),
        has_more,
        next_page_count,
    ))
}

fn keep_window(set: &mut WorkingSet, hits: &[Hit]) -> Result<(), String> {
    if let (Some(first), Some(last)) = (hits.first(), hits.last()) {
        set.cursor = Some(
            serde_json::to_string(&Window {
                first: first.at.clone(),
                last: last.at.clone(),
            })
            .map_err(|e| e.to_string())?,
        );
    }
    Ok(())
}

fn fetch_page_cards(
    conn: &Connection,
    matched: &compile::Matched,
    kind: &ChatKind,
    set: &mut WorkingSet,
    slice: PageSlice<'_>,
    said: Option<&super::said::Said>,
) -> Result<(Vec<Card>, bool, Option<usize>), String> {
    let PageSlice {
        after,
        back,
        limit,
        sort_override,
        ..
    } = slice;
    if set.entity_ids.is_empty()
        && let Some(ids) = matched.ids(WORKING_SET_ID_CAP)
    {
        let mut stmt = conn.prepare_cached(&ids.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&ids.binds)), |r| {
                r.get::<_, [u8; 16]>(0)
            })
            .map_err(|e| e.to_string())?;
        set.entity_ids = rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    }
    let sort = sort_override.unwrap_or_else(|| {
        if matched.prefers_oldest_first() {
            compile::Sort::OldestFirst
        } else {
            compile::Sort::NewestFirst
        }
    });
    let page = matched
        .ordered_page(
            after,
            sort,
            back,
            limit + CARD_CAP,
            said.and_then(|s| s.today.get(5..10)),
        )
        .map_err(|e| e.0)?;
    let mut stmt = conn.prepare_cached(&page.sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(values(&page.binds)), |row| {
            let id: Vec<u8> = row.get(0)?;
            let stamp = match row.get::<_, Value>(1)? {
                Value::Integer(i) => compile::Stamp::Int(i),
                Value::Text(text) if row.as_ref().column_count() == 5 => compile::Stamp::Title {
                    text,
                    created: row.get(4)?,
                },
                Value::Text(t) => compile::Stamp::Text(t),
                Value::Real(x) => compile::Stamp::Real(x),
                Value::Null => compile::Stamp::Missing,
                _ => return Err(centraid_vault::rusqlite::Error::InvalidQuery),
            };
            let raw_title: String = row.get(2)?;
            let fact = facts_of(kind, row.get(3)?);
            Ok(hit(kind, &id, stamp, &raw_title, fact, said))
        })
        .map_err(|e| e.to_string())?;
    let mut hits = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let next_page_count = (!back).then_some(hits.len().saturating_sub(limit));
    let extra = hits.len() > limit;
    hits.truncate(limit);
    if back {
        hits.reverse();
    }
    keep_window(set, &hits)?;
    let has_more = if back { !hits.is_empty() } else { extra };
    let cards = hits.into_iter().map(|h| h.card).collect();
    Ok((cards, has_more, next_page_count))
}

fn card_subtitle(kind: &ChatKind, fact: String) -> String {
    match kind.id {
        "txn" | "budget" => super::said::money_subtitle(&fact),
        "note" => strip_wiki_links(&fact),
        _ => fact,
    }
}

fn facts_of(kind: &ChatKind, stored: Option<String>) -> String {
    let stored = stored.unwrap_or_default();
    if kind.id != "note" {
        return stored;
    }
    centraid_vault::rich_text::parse_head(&stored)
        .iter()
        .map(centraid_vault::rich_text::Line::words)
        .collect::<Vec<_>>()
        .join("\n")
}

fn compact_meta(words: &str) -> String {
    let cleaned = words
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
        .replace("**", "");
    let trimmed = cleaned.trim();
    let mut chars = trimmed.chars();
    let prefix: String = chars.by_ref().take(80).collect();
    if chars.next().is_none() {
        return trimmed.to_owned();
    }
    if let Some(last_space) = prefix.rfind(' ')
        && last_space >= 40
    {
        return format!("{}…", prefix[..last_space].trim_end());
    }
    format!("{}…", prefix.trim_end())
}

fn row_key(kind: &ChatKind, id: &str) -> Result<Vec<u8>, String> {
    if compile::key_is_id(kind) {
        Ok(centraid_vault::id::parse_id_bytes(id)
            .map_err(|e| e.to_string())?
            .to_vec())
    } else {
        Ok(id.as_bytes().to_vec())
    }
}

pub(super) fn note_body(conn: &Connection, id: &str) -> Result<Option<String>, String> {
    Ok(one(
        conn,
        &centraid_domain::apps::notes::BY_ID,
        &Args::new().text("id", id),
    )?
    .map(|note| note.body))
}

fn bounded_text(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        text.to_owned()
    } else {
        text.chars().take(cap).collect()
    }
}

use centraid_assist::turn::strip_wiki_links;

pub(super) fn read_scalar_time(
    conn: &Connection,
    kind: &str,
    id: &str,
) -> Result<Option<String>, String> {
    if id.is_empty() {
        return Ok(None);
    }
    let canon = catalog(kind).map_or(kind, |c| c.id);
    match canon {
        "task" => Ok(one(
            conn,
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", id),
        )?
        .and_then(|t| t.due.filter(|s| !s.trim().is_empty()))),
        "event" => Ok(one(
            conn,
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", id),
        )?
        .and_then(|e| (!e.starts.trim().is_empty()).then_some(e.starts))),
        "photo" => {
            let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(id) else {
                return Ok(None);
            };
            let q = compile::photo_disambig(id_bytes.to_vec());
            let row: Option<(i64, Option<i64>)> = conn
                .query_row(&q.sql, params_from_iter(values(&q.binds)), |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()
                .map_err(|e| e.to_string())?;
            Ok(row.and_then(|(at_ms, offset_min)| {
                let day = local_iso_day_ms(at_ms, offset_min, "UTC");
                (!day.is_empty()).then_some(day)
            }))
        }
        "txn" => {
            let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(id) else {
                return Ok(None);
            };
            let q = compile::txn_mention_summary(id_bytes.to_vec());
            let posted_on: Option<String> = conn
                .query_row(&q.sql, params_from_iter(values(&q.binds)), |r| r.get(0))
                .optional()
                .map_err(|e| e.to_string())?;
            Ok(posted_on.filter(|s| !s.trim().is_empty()))
        }
        "workout" => {
            let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(id) else {
                return Ok(None);
            };
            let q = compile::workout_disambig(id_bytes.to_vec());
            let starts: Option<i64> = conn
                .query_row(&q.sql, params_from_iter(values(&q.binds)), |r| r.get(0))
                .optional()
                .map_err(|e| e.to_string())?;
            Ok(starts.and_then(|starts_ms| {
                let day = local_iso_day_ms(starts_ms, None, "UTC");
                (!day.is_empty()).then_some(day)
            }))
        }
        _ => Ok(None),
    }
}

pub(super) fn full_record_text(
    conn: &Connection,
    kind: &str,
    id: &str,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<Option<String>, String> {
    if kind.starts_with("locker") || id.is_empty() {
        return Ok(None);
    }
    let said = super::said::Said::new(tz, twelve, now_ms);
    let canon = catalog(kind).map_or(kind, |c| c.id);
    match canon {
        "note" => Ok(one(
            conn,
            &centraid_domain::apps::notes::BY_ID,
            &Args::new().text("id", id),
        )?
        .map(|n| {
            let mut text = strip_wiki_links(&n.body);
            if let Some(mood) = n.mood {
                text.push_str(&format!("\nMood: {mood}"));
            }
            bounded_text(&text, 4000)
        })),
        "txn" => Ok(one(conn, &money::TXN_BY_ID, &Args::new().text("id", id))?
            .and_then(|txn| txn.memo)
            .map(|memo| bounded_text(&memo, 4000))),
        "document" => Ok(one(
            conn,
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", id),
        )?
        .and_then(|d| {
            let mut lines = Vec::new();
            if let Some(pid) = d.parent_id.as_deref()
                && let Ok(Some(meta)) = one(conn, &entity::META_BY_ID, &Args::new().text("id", pid))
            {
                lines.push(format!("Folder: {}", meta.title));
            }
            let body = d.search_text.unwrap_or_default();
            let trimmed = body.trim();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_owned());
            }
            (!lines.is_empty()).then(|| bounded_text(&lines.join("\n"), 4000))
        })),
        "event" => Ok(one(
            conn,
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", id),
        )?
        .map(|mut e| -> Result<String, String> {
            if e.rule.is_some() {
                let ids = BTreeSet::from([e.id.clone()]);
                if let Some((starts, ends)) =
                    listing::current(conn, &ids, tz, now_ms)?.remove(&e.id)
                {
                    e.starts = starts;
                    e.ends = ends;
                }
            }
            let mut lines = vec![e.title];
            let span = said
                .as_ref()
                .and_then(|s| s.event_span(&e.starts, e.ends.as_deref()))
                .unwrap_or_else(|| match e.ends.as_deref().filter(|s| !s.is_empty()) {
                    Some(end) if end != e.starts => format!("{} – {end}", e.starts),
                    _ => e.starts,
                });
            lines.push(format!("When: {span}"));
            if !e.status.is_empty() {
                lines.push(format!("Status: {}", e.status));
            }
            if let Some(loc) = e.location.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Location: {loc}"));
            }
            let guests = run_on(
                conn,
                &centraid_domain::apps::calendar::GUESTS,
                &Args::new().text("event_id", id),
            )
            .map_err(|err| err.to_string())?;
            let guest_names: Vec<String> = guests
                .rows
                .into_iter()
                .filter_map(|g| {
                    g.name
                        .as_deref()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                })
                .collect();
            if !guest_names.is_empty() {
                lines.push(format!("Guests: {}", guest_names.join(", ")));
            }
            if let Some(rule) = e.rule.as_deref().filter(|s| !s.trim().is_empty()) {
                let r = super::said::Said::human_rule(rule).unwrap_or_else(|| rule.to_owned());
                lines.push(format!("Repeats: {r}"));
            }
            if let Some(desc) = e.description.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Description: {desc}"));
            }
            Ok(bounded_text(&lines.join("\n"), 4000))
        })
        .transpose()?),
        "task" => Ok(one(
            conn,
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", id),
        )?
        .map(|t| {
            let mut lines = vec![t.title];
            if !t.status.is_empty() {
                lines.push(format!("Status: {}", t.status));
            }
            if let Some(due) = t.due.as_deref().filter(|s| !s.trim().is_empty()) {
                let formatted = said
                    .as_ref()
                    .and_then(|s| s.when(due))
                    .unwrap_or_else(|| due.to_owned());
                lines.push(format!("Due: {formatted}"));
            }
            if t.priority != 0 {
                lines.push(format!("Priority: {}", t.priority));
            }
            if let Some(rule) = t.rule.as_deref().filter(|s| !s.trim().is_empty()) {
                let r = super::said::Said::human_rule(rule).unwrap_or_else(|| rule.to_owned());
                lines.push(format!("Repeats: {r}"));
            }
            if let Some(loc) = t.location_name.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Location: {loc}"));
            }
            if let Some(desc) = t.description.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Description: {desc}"));
            }
            bounded_text(&lines.join("\n"), 4000)
        })),
        "person" => {
            let Some(p) = one(
                conn,
                &centraid_domain::apps::people::BY_ID,
                &Args::new().text("id", id).int("now", now_ms),
            )?
            else {
                return Ok(None);
            };
            let mut lines = vec![p.title];
            let role_org = [p.role.as_deref(), p.org.as_deref()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" at ");
            if !role_org.is_empty() {
                lines.push(role_org);
            }
            if let Some(met) = p.met.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                lines.push(format!("Met: {met}"));
            }
            let contacts = run_on(
                conn,
                &centraid_domain::apps::people::CONTACT_POINTS,
                &Args::new().text("person", id),
            )
            .map_err(|e| e.to_string())?;
            for cp in contacts.rows {
                let lbl = cp.label.as_deref().filter(|s| !s.is_empty());
                match lbl {
                    Some(l) => lines.push(format!("{} ({l}): {}", cp.kind, cp.value)),
                    None => lines.push(format!("{}: {}", cp.kind, cp.value)),
                }
            }
            let dates = run_on(
                conn,
                &centraid_domain::apps::people::DATES,
                &Args::new().text("person", id),
            )
            .map_err(|e| e.to_string())?;
            for d in dates.rows {
                let label = d
                    .label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&d.kind);
                let formatted = super::said::Said::human_iso_date(&d.date)
                    .or_else(|| said.as_ref().and_then(|s| s.when(&d.date)))
                    .unwrap_or_else(|| d.date.clone());
                lines.push(format!("{label}: {formatted}"));
            }
            if let Some(last) = p.last_touch_at.as_deref().filter(|s| !s.trim().is_empty()) {
                let formatted = said
                    .as_ref()
                    .and_then(|s| s.when(last))
                    .or_else(|| super::said::Said::human_iso_date(last))
                    .unwrap_or_else(|| last.to_owned());
                lines.push(format!("Last contact: {formatted}"));
            }
            if let Some(notes) = p.notes.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Notes: {notes}"));
            }
            if let Ok(raw_person) = centraid_vault::id::parse_id_bytes(id)
                && let q = compile::person_linked_notes(raw_person.to_vec(), 8)
                && let Ok(mut stmt) = conn.prepare_cached(&q.sql)
                && let Ok(rows) = stmt.query_map(params_from_iter(values(&q.binds)), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
            {
                let mut linked = Vec::new();
                for row in rows.flatten() {
                    let (t, b) = row;
                    let b_clean = strip_wiki_links(b.trim());
                    if b_clean.is_empty() || b_clean.eq_ignore_ascii_case(t.trim()) {
                        linked.push(t);
                    } else {
                        linked.push(format!("{t}: {}", bounded_text(&b_clean, 240)));
                    }
                }
                if !linked.is_empty() {
                    lines.push(format!("Linked notes: {}", linked.join(" | ")));
                }
            }
            Ok(Some(bounded_text(&lines.join("\n"), 4000)))
        }
        "workout" => Ok(one(
            conn,
            &centraid_domain::apps::health::WORKOUT_BY_ID,
            &Args::new().text("id", id),
        )?
        .map(|w| {
            let mut lines = vec![w.title, format!("Kind: {}", w.kind)];
            let when = said
                .as_ref()
                .and_then(|s| s.when(&w.starts))
                .unwrap_or_else(|| w.starts.clone());
            lines.push(format!("When: {when}"));
            if let Some(secs) = w.moving_s.filter(|s| *s >= 60) {
                lines.push(format!("Duration: {} min", secs / 60));
            }
            if let Some(m) = w.distance_m.filter(|v| *v > 0.0) {
                if m >= 1000.0 {
                    let km = format!("{:.1}", m / 1000.0);
                    let km = km.strip_suffix(".0").unwrap_or(&km);
                    lines.push(format!("Distance: {km} km"));
                } else {
                    lines.push(format!("Distance: {} m", m.round() as i64));
                }
            }
            if let Some(k) = w.energy_kcal.filter(|v| *v > 0.0) {
                lines.push(format!("Energy: {} kcal", k.round() as i64));
            }
            let people = activity_people_named(conn, id);
            if !people.is_empty() {
                lines.push(format!("With: {people}"));
            }
            if let Some(notes) = w.notes.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Notes: {notes}"));
            }
            bounded_text(&lines.join("\n"), 4000)
        })),
        _ => Ok(None),
    }
}

pub(super) fn activity_people_named(conn: &Connection, id: &str) -> String {
    let Some(id) = centraid_vault::id::try_parse_id_bytes(id) else {
        return String::new();
    };
    let q = compile::activity_people_named(id.to_vec());
    conn.query_row(&q.sql, params_from_iter(values(&q.binds)), |row| row.get(0))
        .unwrap_or_default()
}

fn unknown_taxonomy_summary(conn: &Connection, kind_id: &str, pred: &Predicate) -> Option<String> {
    let check_missing = |entity_kind: &str, val: &str, label: &str| -> Option<String> {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut available = Vec::new();
        let mut args = Args::new().text("kind", entity_kind);
        loop {
            let ans = run_on(conn, &entity::TITLES_BY_KIND_PAGE, &args).ok()?;
            for row in ans.rows {
                if row.title.eq_ignore_ascii_case(trimmed) {
                    return None;
                }
                if available.len() < 12 {
                    available.push(row.title);
                }
            }
            let Some(next) = ans.next else {
                break;
            };
            args = Args::new().text("kind", entity_kind).after(next);
        }
        let plural = if label == "category" {
            "categories".to_owned()
        } else {
            format!("{label}s")
        };
        if available.is_empty() {
            Some(format!(
                "No {label} named \"{trimmed}\" exists in your vault."
            ))
        } else {
            Some(format!(
                "No {label} named \"{trimmed}\" in your vault. Available {plural}: {}.",
                available.join(", ")
            ))
        }
    };
    if kind_id == "txn"
        && let Some(cat) = pred.fields.iter().find(|f| f.name == "category_id")
        && centraid_vault::id::parse_uuid_bytes(cat.value.trim()).is_none()
        && !cat.value.trim().starts_with("category:")
        && let Some(msg) = check_missing("category", &cat.value, "category")
    {
        return Some(msg);
    }
    if let Some(tag) = pred.fields.iter().find(|f| f.name == "tag")
        && let Some(msg) = check_missing("tag", &tag.value, "tag")
    {
        return Some(msg);
    }
    None
}

/// The opening balance plus everything posted since.
fn account_balance(conn: &Connection, account: &money::AccountSummary) -> Result<i64, String> {
    let opened = account.opening_on.clone().unwrap_or_default();
    let since_open = one(
        conn,
        &money::ACCOUNT_BALANCE,
        &Args::new()
            .text("account", &account.id)
            .text("after_day", &opened),
    )?
    .map_or(0, |b| b.total_minor);
    Ok(account.opening_minor.saturating_add(since_open))
}

fn show_balances(conn: &Connection, cards: &mut [Card]) -> Result<(), String> {
    for card in cards {
        let Some(account) = one(
            conn,
            &money::ACCOUNT_BY_ID,
            &Args::new().text("id", &card.id),
        )?
        else {
            continue;
        };
        let balance = account_balance(conn, &account)?;
        card.said = format!(
            "{}, {}",
            format_money_minor(balance, &account.currency, false),
            account.account_type.replace('_', " ")
        );
        card.meta = card.said.clone();
    }
    Ok(())
}

fn show_event_guests(conn: &Connection, cards: &mut [Card]) -> Result<(), String> {
    for card in cards {
        if card.id.is_empty() {
            continue;
        }
        let guests = run_on(
            conn,
            &calendar::GUESTS,
            &Args::new().text("event_id", &card.id),
        )
        .map_err(|e| e.to_string())?;
        let names: Vec<String> = guests
            .rows
            .into_iter()
            .filter_map(|g| {
                g.name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(str::to_owned)
            })
            .collect();
        if names.is_empty() {
            continue;
        }
        let shown = if names.len() > 4 {
            format!("{} +{} more", names[..4].join(", "), names.len() - 4)
        } else {
            names.join(", ")
        };
        let suffix = format!("with {shown}");
        if card.said.is_empty() {
            card.said = suffix.clone();
        } else if !card.said.contains(&suffix) {
            card.said = format!("{} · {suffix}", card.said);
        }
        if card.meta.is_empty() {
            card.meta = suffix;
        } else if !card.meta.contains("with ") {
            card.meta = compact_meta(&format!("{} · {suffix}", card.meta));
        }
    }
    Ok(())
}

fn show_document_folders(conn: &Connection, cards: &mut [Card]) -> Result<(), String> {
    for card in cards {
        if card.id.is_empty() {
            continue;
        }
        let Some(doc) = one(conn, &docs::BY_ID, &Args::new().text("id", &card.id))? else {
            continue;
        };
        let Some(pid) = doc.parent_id.as_deref() else {
            continue;
        };
        let Some(meta) = one(conn, &entity::META_BY_ID, &Args::new().text("id", pid))? else {
            continue;
        };
        let folder = meta.title;
        if folder.trim().is_empty() {
            continue;
        }
        let suffix = format!("in {folder}");
        if card.said.is_empty() {
            card.said = suffix.clone();
        } else if !card.said.contains(&suffix) {
            card.said = format!("{} · {suffix}", card.said);
        }
        if card.meta.is_empty() {
            card.meta = suffix;
        } else if !card.meta.contains(&suffix) {
            card.meta = format!("{} · {suffix}", card.meta);
        }
    }
    Ok(())
}

type BudgetCache = BTreeMap<([u8; 16], String, String), centraid_domain::money::BudgetMonth>;

fn budget_month_totals(
    conn: &Connection,
    key: compile::BudgetKey<'_>,
    cache: &mut BudgetCache,
) -> Result<(i64, i64, i64), String> {
    let category = centraid_vault::id::format_id_bytes(&key.category).map_err(|e| e.to_string())?;
    let mut read = |month: &str| {
        let stored = (key.category, month.to_owned(), key.currency.to_owned());
        if let Some(previous) = cache.get(&stored) {
            return Ok::<_, String>(*previous);
        }
        let budget = one(
            conn,
            &money::BUDGET_STATE,
            &Args::new()
                .text("category", &category)
                .text("month", month)
                .text("currency", key.currency),
        )?
        .map(|b| (b.amount_minor, b.carry));
        let spent = if budget.is_some() {
            let query =
                compile::category_month_net_minor(key.category.to_vec(), month, key.currency);
            let net: i64 = conn
                .prepare_cached(&query.sql)
                .map_err(|e| e.to_string())?
                .query_row(params_from_iter(values(&query.binds)), |r| r.get(0))
                .map_err(|e| e.to_string())?;
            net.saturating_neg().max(0)
        } else {
            0
        };
        let row = centraid_domain::money::BudgetMonth { budget, spent };
        cache.insert(stored, row);
        Ok(row)
    };
    let current = read(key.month)?;
    let (limit, _) = current.budget.ok_or("This budget is no longer here.")?;
    let (year, month) = key.month.split_once('-').ok_or("Invalid budget month")?;
    let year = year.parse::<i32>().map_err(|_| "Invalid budget month")?;
    let month = month.parse::<u32>().map_err(|_| "Invalid budget month")?;
    let mut history = Vec::new();
    for back in 1..=centraid_domain::money::BUDGET_HISTORY {
        let (hy, hm) = centraid_domain::money::shift_ym(year, month, -back);
        let previous = read(&format!("{hy:04}-{hm:02}"))?;
        if !matches!(previous.budget, Some((_, true))) {
            break;
        }
        history.push(previous);
    }
    history.reverse();
    Ok((
        limit,
        centraid_domain::money::carried_into(&history),
        current.spent,
    ))
}

fn format_budget_headroom(
    base_limit_minor: i64,
    carried_in_minor: i64,
    spent_minor: i64,
    currency: &str,
    month: &str,
) -> (i64, String) {
    let effective_limit = base_limit_minor.saturating_add(carried_in_minor);
    let remaining_minor = effective_limit.saturating_sub(spent_minor);
    let month_label = if let Some((year, num_str)) = month.split_once('-')
        && let Ok(num) = num_str.parse::<usize>()
        && let Some(mname) = crate::words::said_month(num)
    {
        format!("{mname} {year}")
    } else {
        month.to_owned()
    };
    let effective_s = format_money_minor(effective_limit, currency, false);
    let spent_s = format_money_minor(spent_minor, currency, false);
    let detail = if carried_in_minor > 0 {
        let base_s = format_money_minor(base_limit_minor, currency, false);
        let carried_s = format_money_minor(carried_in_minor, currency, false);
        format!("{base_s} + {carried_s} carried, {spent_s} spent")
    } else {
        format!("{spent_s} spent")
    };
    let line = if remaining_minor >= 0 {
        let left_s = format_money_minor(remaining_minor, currency, false);
        format!("{left_s} left of {effective_s} ({detail}) · {month_label}")
    } else {
        let over_s = format_money_minor(-remaining_minor, currency, false);
        format!("{over_s} over {effective_s} budget ({detail}) · {month_label}")
    };
    (remaining_minor, line)
}

fn show_budget_headroom(conn: &Connection, cards: &mut [Card]) -> Result<(), String> {
    let mut cache = BudgetCache::new();
    for card in cards {
        let current = BudgetEntry::read(conn, card.clone(), &mut cache)?;
        *card = current.card;
    }
    Ok(())
}

fn computed_budget_filter(f: &Filter) -> bool {
    let base = f
        .name
        .split_once('_')
        .map_or(f.name.as_str(), |(name, _)| name);
    matches!(base, "spent" | "remaining") || (base == "amount" && !f.value.trim().contains(' '))
}

fn needs_budget_calculation(pred: &Predicate, q: &ReadPlan, sort: &str) -> bool {
    pred.fields.iter().any(computed_budget_filter)
        || matches!(q.agg_field.as_deref(), Some("spent" | "remaining"))
        || matches!(
            sort,
            "amount_asc"
                | "amount_desc"
                | "remaining_asc"
                | "remaining_desc"
                | "spent_asc"
                | "spent_desc"
        )
}

fn is_virtual_account_filter(name: &str) -> bool {
    matches!(
        name,
        "balance"
            | "balance_before"
            | "balance_after"
            | "balance_through"
            | "balance_from"
            | "balance_not"
    )
}

fn match_signed_minor_filter(
    actual_minor: i64,
    filter: &Filter,
    currency: &str,
) -> Result<bool, String> {
    let raw = filter.value.trim();
    let exponent = centraid_domain::money::minor_units(currency);
    let (actual_minor, target) = if let Some((number, code)) = raw.split_once(' ') {
        if !code.trim().eq_ignore_ascii_case(currency) {
            return Ok(false);
        }
        (
            i128::from(actual_minor),
            i128::from(compile::minor_value(number, exponent).map_err(|e| e.0)?),
        )
    } else {
        let places = raw
            .split_once('.')
            .map_or(0, |(_, tail)| tail.trim_end_matches('0').len());
        let scale = exponent.max(u8::try_from(places.min(3)).map_err(|e| e.to_string())?);
        let target = compile::minor_value(raw, scale).map_err(|e| e.0)?;
        (
            i128::from(actual_minor) * 10i128.pow(u32::from(scale - exponent)),
            i128::from(target),
        )
    };
    let op = if filter.name.ends_with("_before") {
        "<"
    } else if filter.name.ends_with("_through") {
        "<="
    } else if filter.name.ends_with("_after") {
        ">"
    } else if filter.name.ends_with("_from") {
        ">="
    } else if filter.name.ends_with("_not") {
        "!="
    } else {
        "="
    };
    Ok(match op {
        "<" => actual_minor < target,
        "<=" => actual_minor <= target,
        ">" => actual_minor > target,
        ">=" => actual_minor >= target,
        "!=" => actual_minor != target,
        _ => actual_minor == target,
    })
}

struct BudgetEntry {
    amount_minor: i64,
    remaining_minor: i64,
    spent_minor: i64,
    effective_limit: i64,
    currency: String,
    month: String,
    card: Card,
}

impl BudgetEntry {
    fn read(conn: &Connection, mut card: Card, cache: &mut BudgetCache) -> Result<Self, String> {
        let key = compile::budget_key(card.id.as_bytes()).map_err(|e| e.0)?;
        let (amount_minor, carry, spent_minor) = budget_month_totals(conn, key, cache)?;
        let (remaining_minor, line) =
            format_budget_headroom(amount_minor, carry, spent_minor, key.currency, key.month);
        card.subtitle = format!(
            "{} · {}",
            format_money_minor(amount_minor, key.currency, false),
            key.month
        );
        card.said.clone_from(&line);
        card.meta = line;
        Ok(Self {
            amount_minor,
            remaining_minor,
            spent_minor,
            effective_limit: amount_minor.saturating_add(carry),
            currency: key.currency.into(),
            month: key.month.into(),
            card,
        })
    }

    fn value(&self, field: &str) -> i64 {
        match field {
            "spent" => self.spent_minor,
            "remaining" => self.remaining_minor,
            _ => self.amount_minor,
        }
    }

    fn order(&self, sort: &str) -> (&str, i64, &str, &str) {
        let field = sort.split_once('_').map_or("", |(field, _)| field);
        if matches!(field, "spent" | "amount" | "remaining") {
            (
                &self.currency,
                self.value(field),
                &self.month,
                &self.card.id,
            )
        } else {
            ("", 0, &self.month, &self.card.id)
        }
    }
}

fn budget_entries(
    conn: &Connection,
    pred: &mut Predicate,
    sort: &str,
    tz: &str,
    now_ms: i64,
) -> Result<Vec<BudgetEntry>, String> {
    if !pred
        .fields
        .iter()
        .any(|f| f.name == "month" || f.name.starts_with("month_"))
    {
        pred.fields.push(Filter {
            name: "month".to_owned(),
            value: window(tz, now_ms).month,
            zone: tz.to_owned(),
        });
    }
    resolve_category_filters(conn, pred);
    let mut stored = pred.clone();
    stored.fields.retain(|f| !computed_budget_filter(f));
    let matched = compile::matched(&stored.compiled(now_ms)?).map_err(|e| e.0)?;
    let page = matched
        .page(None, compile::Sort::NewestFirst, WORKING_SET_ID_CAP + 1)
        .map_err(|e| e.0)?;
    let mut stmt = conn.prepare_cached(&page.sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(values(&page.binds)), |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(2)?))
        })
        .map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    let mut cache = BudgetCache::new();
    'rows: for (index, row) in rows.enumerate() {
        if index == WORKING_SET_ID_CAP {
            return Err(
                "There are too many budgets to compare. Choose a shorter period or a category."
                    .into(),
            );
        }
        let (key, title) = row.map_err(|e| e.to_string())?;
        let id = String::from_utf8(key).map_err(|_| "Invalid budget key")?;
        let entry = BudgetEntry::read(conn, Card::new("money", "budget", id, title), &mut cache)?;
        for f in pred.fields.iter().filter(|f| computed_budget_filter(f)) {
            let field = f
                .name
                .split_once('_')
                .map_or(f.name.as_str(), |(field, _)| field);
            if !match_signed_minor_filter(entry.value(field), f, &entry.currency)? {
                continue 'rows;
            }
        }
        entries.push(entry);
    }
    let ascending = sort.ends_with("_asc") || sort == "oldest";
    entries.sort_by(|a, b| {
        let order = a.order(sort).cmp(&b.order(sort));
        if ascending { order } else { order.reverse() }
    });
    Ok(entries)
}

fn budget_reduction(
    entries: &[BudgetEntry],
    op: &str,
    field: &str,
) -> BTreeMap<String, (i64, i64)> {
    let mut totals = BTreeMap::<String, (i64, i64)>::new();
    for e in entries {
        let value = e.value(field);
        let (total, n) = totals.entry(e.currency.clone()).or_default();
        *total = match op {
            "min" if *n > 0 => (*total).min(value),
            "max" if *n > 0 => (*total).max(value),
            _ => total.saturating_add(value),
        };
        *n += 1;
    }
    totals
}

fn budget_measure(name: Option<&str>) -> Result<&str, String> {
    match name {
        Some(name @ ("amount" | "remaining" | "spent")) => Ok(name),
        _ => Err("Choose a budget amount, spending or remaining balance.".into()),
    }
}

fn bound_budget_value(
    entries: &[BudgetEntry],
    q: &ReadPlan,
    select_col: Option<&str>,
) -> Result<Option<(Quantity, String)>, String> {
    let op = q.aggregate.as_deref();
    if op == Some("count") {
        let qty = Quantity::Count {
            value: Decimal::from_i64(entries.len() as i64),
            noun: "budgets".into(),
        };
        return Ok(Some((qty.clone(), qty.format_human())));
    }
    let field = budget_measure(q.agg_field.as_deref().or(select_col))?;
    let chosen = if op.is_none() {
        &entries[..entries.len().min(1)]
    } else {
        entries
    };
    let totals = budget_reduction(chosen, op.unwrap_or("sum"), field);
    single_currency(totals, op == Some("avg"), false)
}

fn execute_budget_computed_query(
    entries: Vec<BudgetEntry>,
    q: &ReadPlan,
    pred: &Predicate,
    sort: &str,
    base: Option<&WorkingSet>,
) -> Result<QueryResult, String> {
    if q.group_by.is_some() {
        return Err("Budget breakdowns are only available by currency.".into());
    }
    let total = entries.len() as u64;
    let mut set = WorkingSet {
        handle: base.map_or_else(String::new, |b| b.handle.clone()),
        kind: "budget".into(),
        predicate: serde_json::to_string(pred).map_err(|e| e.to_string())?,
        sort: sort.to_owned(),
        total_count: total,
        cursor: None,
        entity_ids: Vec::new(),
    };
    if let Some(op) = q.aggregate.as_deref() {
        let mut cards = Vec::new();
        let summary = if op == "count" {
            format!("{total} {}", if total == 1 { "budget" } else { "budgets" })
        } else if entries.is_empty() {
            "No matching budgets.".to_owned()
        } else {
            let field = budget_measure(q.agg_field.as_deref())?;
            let totals = budget_reduction(&entries, op, field);
            match op {
                "min" | "max" => {
                    let mut labels = Vec::new();
                    for (code, (value, _)) in totals {
                        if let Some(e) = entries
                            .iter()
                            .find(|e| e.currency == code && e.value(field) == value)
                        {
                            labels.push(format!(
                                "{} ({})",
                                e.card.title,
                                format_money_minor(value, &code, false)
                            ));
                            if cards.len() < CARD_CAP {
                                cards.push(e.card.clone());
                            }
                        }
                    }
                    labels.join(", ")
                }
                "sum" | "avg" => {
                    cards.extend(entries.iter().take(CARD_CAP).map(|e| e.card.clone()));
                    if op == "avg" || field == "amount" {
                        sum_per_currency(totals, op == "avg", false)
                    } else {
                        let mut limits = BTreeMap::<&str, i64>::new();
                        for e in &entries {
                            let limit = limits.entry(&e.currency).or_default();
                            *limit = limit.saturating_add(e.effective_limit);
                        }
                        let mut parts = Vec::new();
                        for (code, (value, _)) in totals {
                            let limit = limits[code.as_str()];
                            let spent = if field == "spent" {
                                value
                            } else {
                                limit.saturating_sub(value)
                            };
                            let left = limit.saturating_sub(spent);
                            let used = format_money_minor(spent, &code, false);
                            let plan = format_money_minor(limit, &code, false);
                            let status = format!(
                                "{} {}",
                                format_money_minor(left.saturating_abs(), &code, false),
                                if left >= 0 { "left" } else { "over" }
                            );
                            parts.push(if field == "spent" {
                                format!("{used} spent of {plan} ({status})")
                            } else {
                                format!("{status} of {plan} ({used} spent)")
                            });
                        }
                        parts.join(", ")
                    }
                }
                _ => return Err("Unsupported budget calculation.".into()),
            }
        };
        return Ok(QueryResult {
            working_set: set,
            cards,
            has_more: false,
            next_page_count: None,
            summary: Some(summary),
        });
    }
    let paging = q.kind == "page";
    let back = match q.filters.get("dir").map(literal).transpose()?.as_deref() {
        None | Some("next") => false,
        Some("prev") => true,
        _ => return Err("Unknown page direction.".into()),
    };
    let limit = q.limit.map_or_else(
        || q.page.map_or(CARD_CAP, |n| n as usize).clamp(1, CARD_CAP),
        |n| (n as usize).clamp(1, 20),
    );
    let mark = if paging {
        base.and_then(|b| b.cursor.as_deref())
            .map(|raw| serde_json::from_str::<Window>(raw).map_err(|_| "Invalid saved cursor"))
            .transpose()?
    } else {
        None
    };
    let at = if let Some(window) = mark {
        let key = if back {
            window.first.key
        } else {
            window.last.key
        };
        let id = hex::decode(key).map_err(|_| "Invalid saved cursor")?;
        entries
            .iter()
            .position(|e| e.card.id.as_bytes() == id)
            .ok_or("That budget changed. Run the search again.")?
            + usize::from(!back)
    } else {
        0
    };
    let (first, last) = if back {
        (at.saturating_sub(limit), at)
    } else {
        (at, (at + limit).min(entries.len()))
    };
    let extra = entries.len().saturating_sub(last);
    let hits = entries
        .into_iter()
        .skip(first)
        .take(last - first)
        .map(|e| Hit {
            at: Boundary {
                stamp: compile::Stamp::Text(e.month),
                key: hex::encode(&e.card.id),
            },
            card: e.card,
        })
        .collect::<Vec<_>>();
    keep_window(&mut set, &hits)?;
    Ok(QueryResult {
        working_set: set,
        cards: hits.into_iter().map(|h| h.card).collect(),
        has_more: q.limit.is_none() && extra > 0,
        next_page_count: (!back && q.limit.is_none()).then_some(extra.min(CARD_CAP)),
        summary: None,
    })
}

fn execute_account_computed_query(
    conn: &Connection,
    matched: &compile::Matched,
    q: &ReadPlan,
    pred: &Predicate,
    base: Option<&WorkingSet>,
    order: Option<compile::Sort>,
) -> Result<QueryResult, String> {
    let by_amount = matches!(
        q.sort.as_deref(),
        Some("balance_asc" | "balance_desc" | "opening_asc" | "opening_desc")
    );
    let opening = q.agg_field.as_deref() == Some("opening")
        || matches!(q.sort.as_deref(), Some("opening_asc" | "opening_desc"));
    let ids_q = if let Some(order) = order.filter(|_| !by_amount) {
        matched
            .ordered_page(None, order, false, WORKING_SET_ID_CAP + 1, None)
            .map_err(|e| e.0)?
    } else {
        matched
            .ids(WORKING_SET_ID_CAP + 1)
            .ok_or("Accounts require an id.")?
    };
    let mut stmt = conn.prepare_cached(&ids_q.sql).map_err(|e| e.to_string())?;
    let raw_ids: Vec<[u8; 16]> = stmt
        .query_map(params_from_iter(values(&ids_q.binds)), |r| {
            r.get::<_, [u8; 16]>(0)
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;

    if raw_ids.len() > WORKING_SET_ID_CAP {
        return Err("Choose fewer accounts to compare balances.".into());
    }
    let mut entries = Vec::new();
    let filters: Vec<_> = pred
        .fields
        .iter()
        .filter(|f| is_virtual_account_filter(&f.name))
        .collect();
    for raw_id in raw_ids {
        let id_str = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
        let acc = one(
            conn,
            &money::ACCOUNT_BY_ID,
            &Args::new().text("id", &id_str),
        )?
        .ok_or("Account no longer available.")?;
        let balance = account_balance(conn, &acc)?;
        let mut keep = true;
        for f in &filters {
            if !match_signed_minor_filter(balance, f, &acc.currency)? {
                keep = false;
                break;
            }
        }
        if !keep {
            continue;
        }
        let amount = if opening { acc.opening_minor } else { balance };
        let mut card = trusted_card(conn, None, "account", &acc.id)?
            .unwrap_or_else(|| Card::new("money", "account", &acc.id, &acc.title));
        card.said = format!(
            "{}, {}",
            format_money_minor(amount, &acc.currency, false),
            acc.account_type.replace('_', " ")
        );
        card.meta.clone_from(&card.said);
        entries.push((amount, acc, card, raw_id));
    }
    if (by_amount || matches!(q.aggregate.as_deref(), Some("min" | "max")))
        && entries
            .windows(2)
            .any(|pair| pair[0].1.currency != pair[1].1.currency)
    {
        return Err(CHOOSE_CURRENCY.into());
    }
    if by_amount {
        entries.sort_by_key(|(amount, _, _, id)| (*amount, *id));
        if matches!(
            order,
            Some(compile::Sort::By {
                descending: true,
                ..
            })
        ) {
            entries.reverse();
        }
    }
    let total = entries.len() as u64;
    let mut set = WorkingSet {
        handle: base.map(|s| s.handle.clone()).unwrap_or_default(),
        kind: "account".into(),
        predicate: serde_json::to_string(pred).map_err(|e| e.to_string())?,
        sort: q.sort.clone().unwrap_or_default(),
        total_count: total,
        cursor: None,
        entity_ids: entries.iter().map(|(_, _, _, id)| *id).collect(),
    };
    if let Some(op) = &q.aggregate {
        if entries.is_empty() {
            return Ok(QueryResult {
                working_set: set,
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some("No matching accounts.".to_owned()),
            });
        }
        let (summary, cards) = match op.as_str() {
            "count" => (format!("{total} accounts"), Vec::new()),
            "min" | "max" => {
                let best = if op == "min" {
                    entries.into_iter().min_by_key(|(b, _, _, _)| *b)
                } else {
                    entries.into_iter().max_by_key(|(b, _, _, _)| *b)
                };
                match best {
                    Some((b, acc, card, _)) => {
                        let fmt = format_money_minor(b, &acc.currency, false);
                        (format!("{} ({fmt})", acc.title), vec![card])
                    }
                    None => ("No matching accounts.".to_owned(), Vec::new()),
                }
            }
            _ => {
                let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
                let mut cards = Vec::new();
                for (b, acc, card, _) in entries {
                    let e = totals.entry(acc.currency).or_default();
                    e.0 = e.0.saturating_add(b);
                    e.1 += 1;
                    if cards.len() < CARD_CAP {
                        cards.push(card);
                    }
                }
                (sum_per_currency(totals, op == "avg", false), cards)
            }
        };
        return Ok(QueryResult {
            working_set: set,
            cards,
            has_more: false,
            next_page_count: None,
            summary: Some(summary),
        });
    }

    let (after, back, limit) = page_request(q, base)?;
    let anchor = after
        .map(|at| {
            entries
                .iter()
                .position(|(_, _, _, id)| id.as_slice() == at.key)
                .ok_or("Account no longer available.")
        })
        .transpose()?;
    let (start, end) = match anchor {
        Some(i) if back => (i.saturating_sub(limit), i),
        _ => {
            let start = anchor.map_or(0, |i| i + 1);
            (start, (start + limit).min(entries.len()))
        }
    };
    let remaining = entries.len() - end;
    let hits: Vec<_> = entries
        .drain(start..end)
        .map(|(amount, _, card, id)| Hit {
            at: Boundary {
                stamp: compile::Stamp::Int(amount),
                key: hex::encode(id),
            },
            card,
        })
        .collect();
    keep_window(&mut set, &hits)?;
    let has_more = remaining > 0 && q.limit.is_none();
    Ok(QueryResult {
        working_set: set,
        cards: hits.into_iter().map(|hit| hit.card).collect(),
        has_more,
        next_page_count: has_more.then_some(remaining.min(CARD_CAP)),
        summary: None,
    })
}

pub(super) fn trashed_match(
    conn: &Connection,
    kind_name: &str,
    query_text: &str,
) -> Result<Option<String>, String> {
    let needle = query_text.trim().to_ascii_lowercase();
    if needle.is_empty() || kind_name.starts_with("locker") {
        return Ok(None);
    }
    let Ok(k) = catalog(kind_name) else {
        return Ok(None);
    };
    let trash_read = match k.id {
        "task" | "task_list" => &centraid_domain::apps::reminders::TRASH,
        "note" | "notebook" => &centraid_domain::apps::notes::TRASH,
        "document" | "folder" => &centraid_domain::apps::docs::TRASH,
        "event" | "calendar" => &centraid_domain::apps::calendar::TRASH,
        "person" => &centraid_domain::apps::people::TRASH,
        "photo" | "album" | "place" => &centraid_domain::apps::photos::TRASH,
        "account" | "txn" => &centraid_domain::apps::money::TRASH,
        "workout" | "measurement" => &centraid_domain::apps::health::TRASH,
        _ => return Ok(None),
    };
    let ans = run_on(conn, trash_read, &Args::new()).map_err(|e| e.to_string())?;
    for row in ans.rows {
        let title_low = row.title.trim().to_ascii_lowercase();
        if !title_low.is_empty()
            && row.kind == k.id
            && (title_low.contains(&needle)
                || (title_low.chars().count() >= 3 && contains_whole_phrase(&needle, &title_low)))
        {
            return Ok(Some(row.title));
        }
    }
    Ok(None)
}

pub(super) fn trusted_card(
    conn: &Connection,
    as_of_ms: Option<i64>,
    name: &str,
    id: &str,
) -> Result<Option<Card>, String> {
    let key = row_key(catalog(name)?, id)?;
    let (kind, card) = compile::card(name, key, as_of_ms).map_err(|e| e.0)?;
    conn.prepare_cached(&card.sql)
        .map_err(|e| e.to_string())?
        .query_row(params_from_iter(values(&card.binds)), |r| {
            Ok(Card::new(kind.app, kind.id, id, r.get::<_, String>(0)?)
                .subtitle(card_subtitle(kind, facts_of(kind, r.get(1)?))))
        })
        .optional()
        .map_err(|e| e.to_string())
}

pub(super) fn normalize_entity_kind(kind: &str) -> Option<String> {
    if kind.starts_with("locker") {
        return None;
    }
    if matches!(kind, "place" | "touch" | "calendar") {
        return Some(kind.to_owned());
    }
    stored_kind(kind).map(|cat| cat.id.to_owned())
}

pub(super) fn named_section(
    conn: &Connection,
    list_id: Option<&str>,
    task_id: Option<&str>,
    title: &str,
) -> Result<String, String> {
    let list = match (list_id, task_id) {
        (Some(id), _) => Some(id.to_owned()),
        (_, Some(task)) => one(conn, &reminders::BY_ID, &Args::new().text("id", task))?
            .and_then(|row| row.parent_id),
        _ => None,
    };
    let id = list
        .as_deref()
        .and_then(centraid_vault::id::try_parse_id_bytes)
        .ok_or("Choose the list containing that section.")?;
    let q = compile::named_section(id.to_vec(), title);
    let mut statement = conn.prepare_cached(&q.sql).map_err(|err| err.to_string())?;
    let rows = statement
        .query_map(params_from_iter(values(&q.binds)), |row| {
            centraid_vault::id::get_id(row, 0)
        })
        .map_err(|err| err.to_string())?
        .collect::<centraid_vault::rusqlite::Result<Vec<_>>>()
        .map_err(|err| err.to_string())?;
    match rows.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err("I couldn’t find that section in this list.".to_owned()),
        _ => Err("More than one section in this list has that name.".to_owned()),
    }
}

pub(super) fn trusted_entity(conn: &Connection, id: &str) -> Result<Option<EntityHandle>, String> {
    if centraid_vault::id::try_parse_id_bytes(id).is_none() {
        return Ok(None);
    }
    let row = one(conn, &entity::NAMEABLE, &Args::new().text("id", id))?
        .map(|named| (named.kind, named.title));
    let Some((kind, title)) = row else {
        return Ok(None);
    };
    let Some(norm_kind) = normalize_entity_kind(&kind) else {
        return Ok(None);
    };
    Ok(Some(EntityHandle {
        kind: norm_kind,
        entity_id: id.into(),
        title,
        handle: String::new(),
        exact: false,
        last_committed: false,
        deleted: false,
    }))
}

pub(super) fn screen_focus(
    conn: &Connection,
    state: &SessionState,
    focused: &str,
    visible: &[String],
) -> Result<Option<ScreenFocus>, String> {
    let mut focus = ScreenFocus {
        app: state.scope_app.clone(),
        ..Default::default()
    };
    if !focused.is_empty() {
        focus.entity = trusted_entity(conn, focused)?;
    }
    for id in visible.iter().take(CARD_CAP) {
        if let Some(e) = trusted_entity(conn, id)? {
            focus.visible_cards.push(e);
        }
    }
    if let Some(e) = &focus.entity
        && e.kind == "event"
    {
        focus.event_start_iso = one(
            conn,
            &calendar::EVENT_START,
            &Args::new().text("id", &e.entity_id),
        )?;
    }
    let used = focus.app.is_some() || focus.entity.is_some() || !focus.visible_cards.is_empty();
    Ok(used.then_some(focus))
}

pub(super) fn resolve_mentions(
    conn: &Connection,
    vault: &centraid_vault::Vault,
    surface: &str,
    allowed_kinds: &[&str],
    state: &SessionState,
) -> Result<Vec<CeixHit>, String> {
    use centraid_search::{Principal, Search, SearchRequest, SqliteDoor};

    let kinds: Vec<String> = centraid_vault::index::SEARCHABLE
        .iter()
        .map(|k| k.as_str())
        .filter(|s| {
            stored_kind(s)
                .is_some_and(|k| allowed_kinds.is_empty() || allowed_kinds.contains(&k.id))
        })
        .map(str::to_owned)
        .collect();
    let wants_kind = |k: &str| allowed_kinds.is_empty() || allowed_kinds.contains(&k);
    let wants_category = wants_kind("category");
    let wants_grouping_fallback = wants_kind("album")
        || wants_kind("notebook")
        || wants_kind("task_list")
        || wants_kind("calendar");
    let wants_entity_fallback =
        wants_kind("folder") || wants_kind("account") || wants_kind("place");
    let wants_rule = wants_kind("rule");
    if kinds.is_empty()
        && !wants_category
        && !wants_grouping_fallback
        && !wants_entity_fallback
        && !wants_rule
    {
        return Ok(Vec::new());
    }

    let words: Vec<String> = centraid_ontology::text::search_words(surface)
        .into_iter()
        .filter(|w| {
            w.chars().count() >= centraid_search::MIN_WORD_LETTERS
                || w.chars().any(centraid_ontology::text::segmented)
        })
        .take(12)
        .collect();
    let fallback_words: Vec<String> = {
        let raw: Vec<String> = centraid_ontology::text::search_words(surface)
            .into_iter()
            .filter(|w| w.chars().count() >= 2 || w.chars().any(centraid_ontology::text::segmented))
            .take(12)
            .collect();
        let filtered: Vec<String> = raw
            .iter()
            .filter(|w| !SEARCH_STOP_WORDS.contains(&w.as_str()))
            .cloned()
            .collect();
        if filtered.is_empty() { raw } else { filtered }
    };
    let surface_folded = centraid_ontology::text::fold_like_index(surface.trim());
    let mut hits = Vec::new();
    let mut seen = BTreeSet::new();

    if !kinds.is_empty() && !words.is_empty() {
        let search = SqliteDoor::open(conn, vault.words()).map_err(|e| e.to_string())?;
        let request = SearchRequest::across(kinds, words.join(" "), 40).any_words();
        let answer = match search.query(&Principal::Owner, &request) {
            Ok(a) => Some(a),
            Err(centraid_search::SearchError::NoSearchableWords { .. }) => None,
            Err(e) => return Err(e.to_string()),
        };
        let candidates = answer
            .as_ref()
            .and_then(|a| a.targets())
            .unwrap_or_default();

        let scope = state.scope_app.as_deref();

        struct Scored<'a> {
            target: &'a centraid_search::Target,
            kind_id: String,
            exact: bool,
            title_hits: usize,
            coverage_pct: usize,
            scope_match: bool,
            posted_on: Option<String>,
            txn_label: Option<String>,
            workout_label: Option<String>,
            photo_label: Option<String>,
            orig_idx: usize,
        }

        let mut scored = Vec::new();
        for (orig_idx, t) in candidates
            .iter()
            .filter(|t| !t.in_earlier_version)
            .enumerate()
        {
            let Some(cat_kind) = stored_kind(&t.entity) else {
                continue;
            };
            let title_folded = centraid_ontology::text::fold_like_index(&t.title);
            let exact = !title_folded.is_empty()
                && (title_folded == surface_folded
                    || contains_whole_phrase(&surface_folded, &title_folded));
            let title_words = centraid_ontology::text::search_index_words(&t.title);
            let title_hits = words
                .iter()
                .filter(|w| title_words.iter().any(|tw| token_matches_word(w, tw)))
                .count();
            let coverage_pct = if title_words.is_empty() {
                0
            } else {
                (title_hits * 100) / title_words.len()
            };
            let snippet_match = if title_hits == 0 && !exact && cat_kind.id == "person" {
                let snip_words = centraid_ontology::text::search_index_words(&t.snippet);
                let mut content = words
                    .iter()
                    .filter(|w| !SEARCH_STOP_WORDS.contains(&w.as_str()))
                    .peekable();
                content.peek().is_some() && content.all(|w| snip_words.contains(w))
            } else {
                false
            };
            if !exact && title_hits == 0 && !snippet_match {
                continue;
            }
            let (posted_on, txn_label) = if cat_kind.id == "txn"
                && let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(&t.id)
                && let Ok(Some((day, minor, cur))) = {
                    let q = compile::txn_mention_summary(id_bytes.to_vec());
                    conn.query_row(&q.sql, params_from_iter(values(&q.binds)), |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })
                    .optional()
                } {
                let amt_s = format_money_minor(minor.abs(), &cur, false);
                let date_s = short_day_mon(&day);
                (Some(day), Some(format!("{amt_s} · {date_s}")))
            } else {
                (None, None)
            };
            let workout_label = if cat_kind.id == "workout" {
                workout_disambig_label(conn, &t.id, "UTC")
            } else {
                None
            };
            let photo_label = if cat_kind.id == "photo" {
                photo_disambig_label(conn, &t.id, "UTC", false)
            } else {
                None
            };
            scored.push(Scored {
                target: t,
                kind_id: cat_kind.id.into(),
                exact,
                title_hits,
                coverage_pct,
                scope_match: scope == Some(cat_kind.app),
                posted_on,
                txn_label,
                workout_label,
                photo_label,
                orig_idx,
            });
        }

        for idx in 0..scored.len() {
            if !scored[idx].exact {
                continue;
            }
            let kind_i = scored[idx].kind_id.as_str();
            let title_i = centraid_ontology::text::fold_like_index(&scored[idx].target.title);
            if title_i.split_whitespace().count() == 1
                && scored.iter().enumerate().any(|(j, other)| {
                    j != idx
                        && other.kind_id == kind_i
                        && contains_whole_phrase(
                            &centraid_ontology::text::fold_like_index(&other.target.title),
                            &title_i,
                        )
                })
            {
                scored[idx].exact = false;
            }
        }

        scored.sort_by(|a, b| {
            b.exact
                .cmp(&a.exact)
                .then_with(|| b.title_hits.cmp(&a.title_hits))
                .then_with(|| b.coverage_pct.cmp(&a.coverage_pct))
                .then_with(|| b.scope_match.cmp(&a.scope_match))
                .then_with(|| b.posted_on.cmp(&a.posted_on))
                .then_with(|| a.orig_idx.cmp(&b.orig_idx))
        });

        let mut picked = Vec::new();
        let mut title_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for item in scored {
            if seen.insert(item.target.id.clone()) {
                if matches!(item.kind_id.as_str(), "txn" | "photo") {
                    let key = (
                        item.kind_id.clone(),
                        centraid_ontology::text::fold_like_index(&item.target.title),
                    );
                    *title_counts.entry(key).or_insert(0) += 1;
                }
                picked.push(item);
                if picked.len() == 8 {
                    break;
                }
            }
        }
        let mut photo_label_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for item in &picked {
            if item.kind_id == "photo" {
                let folded = centraid_ontology::text::fold_like_index(&item.target.title);
                if title_counts
                    .get(&(item.kind_id.clone(), folded.clone()))
                    .is_some_and(|c| *c > 1)
                    && let Some(label) = item.photo_label.as_deref()
                    && !label.is_empty()
                {
                    *photo_label_counts
                        .entry((folded, label.to_owned()))
                        .or_insert(0) += 1;
                }
            }
        }
        for item in picked {
            let folded = centraid_ontology::text::fold_like_index(&item.target.title);
            let dup = title_counts
                .get(&(item.kind_id.clone(), folded.clone()))
                .is_some_and(|c| *c > 1);
            let title = if item.kind_id == "txn"
                && dup
                && let Some(label) = item.txn_label.as_deref()
            {
                format!("{} ({label})", item.target.title)
            } else if item.kind_id == "workout"
                && let Some(label) = item.workout_label.as_deref()
                && !label.is_empty()
            {
                format!("{} ({label})", item.target.title)
            } else if item.kind_id == "photo"
                && dup
                && let Some(label) = item.photo_label.as_deref()
                && !label.is_empty()
            {
                let shown = if photo_label_counts
                    .get(&(folded, label.to_owned()))
                    .is_some_and(|c| *c > 1)
                {
                    photo_disambig_label(conn, &item.target.id, "UTC", true)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| label.to_owned())
                } else {
                    label.to_owned()
                };
                format!("{} ({shown})", item.target.title)
            } else {
                item.target.title.clone()
            };
            hits.push(CeixHit {
                kind: item.kind_id,
                entity_id: item.target.id.clone(),
                title,
                exact: item.exact,
                line: None,
            });
        }
        hits.extend(text_hits(
            vault.clock().now_ms(),
            conn,
            candidates,
            &words,
            &seen,
        )?);
    }

    if (wants_kind("note") || wants_kind("document")) && !surface_folded.is_empty() {
        let title = surface.trim().to_owned();
        let mut exact = named_chat_items(conn, &[title], false)?;
        exact.retain(|h| wants_kind(&h.kind) && seen.insert(h.entity_id.clone()));
        if !exact.is_empty() {
            hits.splice(..0, exact);
            hits.truncate(8);
        }
    }

    let token_overlap_match = |title: &str| -> (bool, bool) {
        let title_folded = centraid_ontology::text::fold_like_index(title);
        let exact = !title_folded.is_empty()
            && (title_folded == surface_folded
                || contains_whole_phrase(&surface_folded, &title_folded));
        let title_words = centraid_ontology::text::search_index_words(title);
        let word_match = !fallback_words.is_empty()
            && fallback_words
                .iter()
                .all(|w| title_words.iter().any(|tw| token_matches_word(w, tw)));
        (exact, exact || word_match)
    };

    if !surface_folded.is_empty() && hits.len() < 8 {
        for gkind in ["album", "notebook", "task_list", "calendar"] {
            if !wants_kind(gkind) || hits.len() >= 8 {
                continue;
            }
            let q = compile::live_groupings(gkind, 200);
            let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&q.binds)), |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (raw_id, title) = row.map_err(|e| e.to_string())?;
                let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
                if seen.contains(&id) {
                    continue;
                }
                let (exact, matched) = token_overlap_match(&title);
                if matched && seen.insert(id.clone()) {
                    hits.push(CeixHit {
                        kind: gkind.to_owned(),
                        entity_id: id,
                        title,
                        exact,
                        line: None,
                    });
                    if hits.len() == 8 {
                        break;
                    }
                }
            }
        }

        for ekind in ["folder", "account"] {
            if !wants_kind(ekind) || hits.len() >= 8 {
                continue;
            }
            let q = compile::live_entities_of_kind(ekind, 200);
            let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&q.binds)), |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (raw_id, title) = row.map_err(|e| e.to_string())?;
                let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
                if seen.contains(&id) {
                    continue;
                }
                let (exact, matched) = token_overlap_match(&title);
                if matched && seen.insert(id.clone()) {
                    hits.push(CeixHit {
                        kind: ekind.to_owned(),
                        entity_id: id,
                        title,
                        exact,
                        line: None,
                    });
                    if hits.len() == 8 {
                        break;
                    }
                }
            }
        }

        if wants_kind("place") && hits.len() < 8 {
            let q = compile::live_places(200);
            let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&q.binds)), |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (raw_id, title, locality) = row.map_err(|e| e.to_string())?;
                let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
                if seen.contains(&id) {
                    continue;
                }
                let (exact, matched) = token_overlap_match(&title);
                let (_, loc_matched) = if !locality.trim().is_empty() {
                    token_overlap_match(locality.trim())
                } else {
                    (false, false)
                };
                if (matched || loc_matched) && seen.insert(id.clone()) {
                    hits.push(CeixHit {
                        kind: "place".to_owned(),
                        entity_id: id,
                        title,
                        exact,
                        line: None,
                    });
                    if hits.len() == 8 {
                        break;
                    }
                }
            }
        }

        if wants_rule && hits.len() < 8 {
            let q = compile::live_rules(200);
            let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values(&q.binds)), |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (raw_id, match_text, display_name, cat_title) =
                    row.map_err(|e| e.to_string())?;
                let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
                if seen.contains(&id) {
                    continue;
                }
                let (exact_m, matched_m) = token_overlap_match(&match_text);
                let (exact_d, matched_d) = if !display_name.trim().is_empty() {
                    token_overlap_match(display_name.trim())
                } else {
                    (false, false)
                };
                let (_, matched_c) = if !cat_title.trim().is_empty() {
                    token_overlap_match(cat_title.trim())
                } else {
                    (false, false)
                };
                if (matched_m || matched_d || matched_c) && seen.insert(id.clone()) {
                    hits.push(CeixHit {
                        kind: "rule".to_owned(),
                        entity_id: id,
                        title: match_text,
                        exact: exact_m || exact_d,
                        line: None,
                    });
                    if hits.len() == 8 {
                        break;
                    }
                }
            }
        }
    }

    if wants_category && !surface_folded.is_empty() && hits.len() < 8 {
        let alias_title =
            centraid_domain::chat_related::related_to(surface).and_then(|rel| match rel.covers {
                centraid_domain::chat_related::Covers::Category(slug) => Some(match slug {
                    "category:food.dining" => "eating out",
                    "category:food.groceries" => "groceries",
                    "category:transport.fuel" => "fuel",
                    "category:transport.transit" => "transport",
                    "category:utilities.bills" => "utilities",
                    "category:utilities.phone" => "phone & internet",
                    "category:shopping.general" => "shopping",
                    "category:income.pay" => "salary",
                    "category:health.care" | "category:health" => "health",
                    "category:fun.subscriptions" => "subscriptions",
                    "category:fun.entertainment" | "category:fun" => "entertainment",
                    _ => return None,
                }),
                _ => None,
            });
        let cat_q = compile::live_categories(200);
        let mut stmt = conn.prepare_cached(&cat_q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&cat_q.binds)), |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title) = row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            if seen.contains(&id) {
                continue;
            }
            let title_folded = centraid_ontology::text::fold_like_index(&title);
            let exact =
                title_folded == surface_folded || alias_title.is_some_and(|a| title_folded == a);
            let title_words = centraid_ontology::text::search_index_words(&title);
            let word_match = !words.is_empty()
                && words.iter().all(|w| {
                    title_words
                        .iter()
                        .any(|tw| tw == w || tw.starts_with(w.as_str()))
                });
            if (exact || word_match) && seen.insert(id.clone()) {
                hits.push(CeixHit {
                    kind: "category".to_owned(),
                    entity_id: id,
                    title,
                    exact,
                    line: None,
                });
                if hits.len() == 8 {
                    break;
                }
            }
        }
    }
    Ok(hits)
}

fn short_day_mon_year(iso_day: &str, include_year: bool) -> String {
    let parts: Vec<&str> = iso_day.get(..10).unwrap_or(iso_day).split('-').collect();
    if parts.len() == 3
        && let (Ok(m), Ok(d)) = (parts[1].parse::<usize>(), parts[2].parse::<u32>())
        && let Some(mname) = crate::words::said_month(m)
    {
        let short: String = mname.chars().take(3).collect();
        return if include_year {
            format!("{d} {short} {}", parts[0])
        } else {
            format!("{d} {short}")
        };
    }
    iso_day.to_owned()
}

fn short_day_mon(iso_day: &str) -> String {
    short_day_mon_year(iso_day, false)
}

fn local_iso_day_ms(ms: i64, offset_min: Option<i64>, tz: &str) -> String {
    let wall = if let Some(off) = offset_min {
        centraid_vault::time::zone::wall_from_epoch(ms.saturating_add(off.saturating_mul(60_000)))
    } else {
        let Ok(zone) =
            centraid_vault::time::zone::FireZone::named(if tz.is_empty() { "UTC" } else { tz })
                .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
        else {
            return String::new();
        };
        zone.zoned_parts(ms)
    };
    centraid_domain::civil::civil_day(wall)
}

fn short_day_mon_ms(ms: i64, tz: &str) -> String {
    short_day_mon(&local_iso_day_ms(ms, None, tz))
}

fn format_workout_label(
    starts_ms: i64,
    moving_s: Option<i64>,
    distance_m: Option<f64>,
    tz: &str,
) -> String {
    let mut parts = Vec::new();
    if let Some(m) = distance_m.filter(|v| *v > 0.0) {
        if m >= 1000.0 {
            let km = format!("{:.1}", m / 1000.0);
            let km = km.strip_suffix(".0").unwrap_or(&km);
            parts.push(format!("{km} km"));
        } else {
            parts.push(format!("{} m", m.round() as i64));
        }
    } else if let Some(secs) = moving_s.filter(|s| *s >= 60) {
        parts.push(format!("{} min", secs / 60));
    }
    let day = short_day_mon_ms(starts_ms, tz);
    if !day.is_empty() {
        parts.push(day);
    }
    parts.join(" · ")
}

fn workout_disambig_label(conn: &Connection, id: &str, tz: &str) -> Option<String> {
    let id_bytes = centraid_vault::id::try_parse_id_bytes(id)?;
    let q = compile::workout_disambig(id_bytes.to_vec());
    let (starts, moving_s, distance_m): (i64, Option<i64>, Option<f64>) = conn
        .query_row(&q.sql, params_from_iter(values(&q.binds)), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .ok()?;
    let label = format_workout_label(starts, moving_s, distance_m, tz);
    (!label.is_empty()).then_some(label)
}

fn photo_disambig_label(
    conn: &Connection,
    id: &str,
    tz: &str,
    include_year: bool,
) -> Option<String> {
    let id_bytes = centraid_vault::id::try_parse_id_bytes(id)?;
    let q = compile::photo_disambig(id_bytes.to_vec());
    let (at_ms, offset_min, place_title): (i64, Option<i64>, String) = conn
        .query_row(&q.sql, params_from_iter(values(&q.binds)), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .ok()?;
    let mut parts = Vec::new();
    let day = short_day_mon_year(&local_iso_day_ms(at_ms, offset_min, tz), include_year);
    if !day.is_empty() {
        parts.push(day);
    }
    let place = place_title.trim();
    if !place.is_empty() {
        parts.push(place.to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn has_trash_cue(user_text: &str) -> bool {
    centraid_assist::asks_to_restore(user_text)
        || centraid_ontology::text::fold_like_index(user_text)
            .split_whitespace()
            .any(|w| {
                matches!(
                    w,
                    "rubbish" | "purge" | "purging" | "permanently" | "forever" | "erase"
                )
            })
}

fn is_generic_touch_title(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "call"
            | "chat"
            | "coffee"
            | "meet"
            | "catch-up"
            | "catch up"
            | "phone call"
            | "lunch"
            | "dinner"
    )
}

const GENERIC_TOUCH_WORDS: &[&str] = &[
    "call", "called", "chat", "coffee", "meet", "lunch", "dinner",
];

fn named_chat_items(
    conn: &Connection,
    titles: &[String],
    trashed: bool,
) -> Result<Vec<CeixHit>, String> {
    if titles.is_empty() {
        return Ok(Vec::new());
    }
    let q = compile::named_chat_items(titles, trashed);
    let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(values(&q.binds)), |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut hits = Vec::new();
    for row in rows {
        let (raw_id, ekind, title) = row.map_err(|e| e.to_string())?;
        if let Some(kind) = normalize_entity_kind(&ekind) {
            hits.push(CeixHit {
                kind,
                entity_id: centraid_vault::id::format_id_bytes(&raw_id)
                    .map_err(|e| e.to_string())?,
                title,
                exact: true,
                line: None,
            });
        }
    }
    Ok(hits)
}

pub(super) fn resolve_trashed_mentions(
    conn: &Connection,
    surface: &str,
    allowed_kinds: &[&str],
) -> Result<Vec<CeixHit>, String> {
    let cleaned = fold_quotes(surface.trim());
    let surface_folded = centraid_ontology::text::fold_like_index(&cleaned);
    let surface_words = centraid_ontology::text::search_words(&cleaned);
    if surface_folded.is_empty() || surface_words.is_empty() {
        return Ok(Vec::new());
    }
    let mut named = named_chat_items(conn, std::slice::from_ref(&cleaned), true)?;
    named.retain(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()));
    if !named.is_empty() {
        return Ok(named);
    }
    let trashed_q = compile::recent_trashed(200);
    let mut stmt = conn
        .prepare_cached(&trashed_q.sql)
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (raw_id, ekind, title) = row.map_err(|e| e.to_string())?;
        if ekind.starts_with("locker") || title.trim().is_empty() {
            continue;
        }
        let Some(norm_kind) = normalize_entity_kind(&ekind) else {
            continue;
        };
        if !allowed_kinds.is_empty() && !allowed_kinds.contains(&norm_kind.as_str()) {
            continue;
        }
        let t_clean = fold_quotes(&title);
        let t_folded = centraid_ontology::text::fold_like_index(&t_clean);
        let t_words = centraid_ontology::text::search_index_words(&t_clean);
        let exact = t_folded == surface_folded;
        let matched = exact
            || contains_whole_phrase(&t_folded, &surface_folded)
            || surface_words.iter().all(|sw| {
                t_words.iter().any(|tw| {
                    token_matches_word(sw, tw)
                        || (sw.chars().count() >= 5
                            && sw.chars().next() == tw.chars().next()
                            && damerau_levenshtein_le_1(sw, tw))
                })
            });
        if matched {
            let entity_id =
                centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            out.push(CeixHit {
                kind: norm_kind,
                entity_id,
                title,
                exact,
                line: None,
            });
        }
    }
    out.sort_by_key(|h| !h.exact);
    Ok(out)
}

const GROUND_FILLER_WORDS: &[&str] = &[
    "all",
    "any",
    "ask",
    "asked",
    "ate",
    "been",
    "before",
    "after",
    "between",
    "bigger",
    "biggest",
    "bring",
    "brought",
    "buy",
    "bought",
    "calendar",
    "came",
    "cheapest",
    "check",
    "come",
    "coming",
    "compare",
    "cost",
    "costs",
    "count",
    "day",
    "days",
    "delete",
    "doc",
    "docs",
    "document",
    "documents",
    "done",
    "due",
    "earliest",
    "edit",
    "email",
    "ever",
    "event",
    "events",
    "every",
    "exclude",
    "excluding",
    "except",
    "expense",
    "expenses",
    "few",
    "fill",
    "filled",
    "filling",
    "find",
    "finish",
    "finished",
    "folder",
    "folders",
    "free",
    "gave",
    "get",
    "getting",
    "give",
    "given",
    "going",
    "had",
    "has",
    "help",
    "highest",
    "hours",
    "into",
    "item",
    "items",
    "just",
    "keep",
    "kept",
    "know",
    "last",
    "late",
    "largest",
    "leave",
    "leaving",
    "left",
    "let",
    "list",
    "lists",
    "log",
    "long",
    "look",
    "lot",
    "lots",
    "lowest",
    "make",
    "many",
    "mark",
    "meeting",
    "meetings",
    "minute",
    "minutes",
    "money",
    "month",
    "months",
    "more",
    "most",
    "move",
    "much",
    "need",
    "needs",
    "never",
    "next",
    "none",
    "note",
    "notes",
    "notebook",
    "notebooks",
    "not",
    "now",
    "number",
    "off",
    "one",
    "only",
    "open",
    "other",
    "out",
    "over",
    "overdue",
    "paid",
    "pay",
    "people",
    "person",
    "photo",
    "photos",
    "plan",
    "planned",
    "please",
    "purchase",
    "purchases",
    "put",
    "read",
    "record",
    "records",
    "reminder",
    "reminders",
    "remove",
    "rename",
    "said",
    "say",
    "saying",
    "schedule",
    "search",
    "see",
    "set",
    "short",
    "show",
    "since",
    "small",
    "smallest",
    "some",
    "sort",
    "spend",
    "spending",
    "spent",
    "still",
    "sum",
    "take",
    "taking",
    "task",
    "tasks",
    "tell",
    "than",
    "them",
    "then",
    "things",
    "this",
    "tick",
    "time",
    "times",
    "today",
    "todo",
    "todos",
    "told",
    "tomorrow",
    "total",
    "transaction",
    "transactions",
    "trash",
    "under",
    "until",
    "up",
    "update",
    "use",
    "used",
    "using",
    "week",
    "weeks",
    "were",
    "when",
    "with",
    "work",
    "year",
    "years",
    "yesterday",
    "yet",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "wed",
    "thu",
    "fri",
    "sat",
    "sun",
    "album",
    "albums",
    "account",
    "accounts",
    "category",
    "categories",
    "contact",
    "contacts",
    "apart",
    "without",
    "plus",
    "minus",
    "also",
    "very",
    "here",
    "there",
    "really",
    "actually",
    "please",
    "want",
    "would",
    "could",
    "should",
    "did",
    "does",
    "done",
    "got",
    "going",
    "went",
    "costing",
    "average",
    "avg",
    "mean",
    "sum",
    "top",
    "best",
    "worst",
    "oldest",
    "newest",
    "latest",
    "recent",
    "first",
    "second",
    "third",
    "both",
    "either",
    "neither",
    "anything",
    "something",
    "everything",
    "nothing",
    "else",
    "about",
    "around",
    "along",
    "back",
    "down",
    "from",
    "like",
    "made",
    "much",
    "many",
    "near",
    "same",
    "such",
    "that",
    "their",
    "these",
    "those",
    "very",
    "well",
    "your",
    "mine",
    "ours",
    "self",
    "morning",
    "afternoon",
    "evening",
    "night",
    "tonight",
    "weekend",
    "star",
    "starred",
    "pin",
    "pinned",
    "flag",
    "flagged",
    "important",
    "urgent",
    "favorite",
    "favourite",
    "favorites",
    "favourites",
    "picture",
    "pictures",
    "pic",
    "pics",
    "snap",
    "snaps",
    "shot",
    "shots",
    "image",
    "images",
    "taken",
    "took",
    "busy",
    "available",
    "upcoming",
    "recurring",
    "repeating",
    "cancelled",
    "canceled",
    "date",
    "dates",
    "set",
    "time",
    "times",
    "day",
    "days",
    "week",
    "month",
    "year",
    "list",
    "lists",
    "file",
    "files",
    "birthday",
    "birthdays",
    "task",
    "tasks",
    "reminder",
    "reminders",
    "event",
    "events",
    "meeting",
    "meetings",
    "note",
    "notes",
    "photo",
    "photos",
    "document",
    "documents",
    "doc",
    "docs",
    "email",
    "emails",
    "phone",
    "number",
];

fn fold_quotes(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            other => other,
        })
        .collect()
}

fn compact_detail(raw: &str) -> String {
    compact_snippet_detail(raw, 48)
}

fn compact_snippet_detail(raw: &str, max_chars: usize) -> String {
    let single: String = raw
        .replace(['\n', '\r', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if single.chars().count() <= max_chars {
        single
    } else {
        let mut out: String = single.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn best_snippet_window(
    text: &str,
    focus_tokens: &[String],
    all_tokens: &[String],
) -> Option<String> {
    let clean_text = strip_wiki_links(text);
    let mut best: Option<(usize, usize, String)> = None;
    for raw in clean_text
        .lines()
        .flat_map(|line| line.split_inclusive(". "))
    {
        let line = raw
            .trim()
            .trim_start_matches(['#', '>', ' '])
            .trim_start_matches("- [ ] ")
            .trim_start_matches("- [x] ")
            .trim_start_matches("- [X] ")
            .trim_start_matches("- ")
            .trim();
        if line.is_empty() {
            continue;
        }
        let held = centraid_ontology::text::search_index_words(&fold_quotes(line));
        let focus_hits = focus_tokens
            .iter()
            .filter(|t| held.iter().any(|h| token_matches_word(t, h)))
            .count();
        let total_hits = all_tokens
            .iter()
            .filter(|t| held.iter().any(|h| token_matches_word(t, h)))
            .count();
        let score = (focus_hits, total_hits);
        if score > (0, 0) && best.as_ref().is_none_or(|(bf, bt, _)| score > (*bf, *bt)) {
            best = Some((focus_hits, total_hits, line.to_owned()));
        }
    }
    best.map(|(_, _, line)| {
        let chars: Vec<char> = line.chars().collect();
        if chars.len() <= 120 {
            return line;
        }
        let lower_line = line.to_ascii_lowercase();
        let anchor = focus_tokens
            .iter()
            .chain(all_tokens.iter())
            .filter_map(|t| lower_line.find(t.as_str()))
            .min()
            .unwrap_or(0);
        let char_anchor = line[..anchor].chars().count();
        let start = char_anchor.saturating_sub(36);
        let end = (start + 118).min(chars.len());
        let start = end.saturating_sub(118);
        let mut out = String::new();
        if start > 0 {
            out.push('…');
        }
        out.extend(&chars[start..end]);
        if end < chars.len() {
            out.push('…');
        }
        out
    })
}

fn damerau_levenshtein_le_1(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let (al, bl) = (ac.len(), bc.len());
    if al.abs_diff(bl) > 1 {
        return false;
    }
    if al == bl {
        let mut diffs = Vec::with_capacity(2);
        for i in 0..al {
            if ac[i] != bc[i] {
                diffs.push(i);
                if diffs.len() > 2 {
                    return false;
                }
            }
        }
        return match diffs.as_slice() {
            [_] => true,
            [i, j] => *j == *i + 1 && ac[*i] == bc[*j] && ac[*j] == bc[*i],
            _ => false,
        };
    }
    let (short, long) = if al < bl { (&ac, &bc) } else { (&bc, &ac) };
    let (mut i, mut j, mut skipped) = (0usize, 0usize, false);
    while i < short.len() && j < long.len() {
        if short[i] == long[j] {
            i += 1;
            j += 1;
        } else if !skipped {
            skipped = true;
            j += 1;
        } else {
            return false;
        }
    }
    true
}

fn inflection_pair(short: &str, long: &str) -> bool {
    let slen = short.chars().count();
    if slen < 3 {
        return false;
    }
    if let Some(rest) = long.strip_prefix(short) {
        return matches!(rest, "s" | "es" | "ed" | "ing");
    }
    if let Some(stem) = short.strip_suffix('y')
        && stem.chars().count() >= 3
        && let Some(rest) = long.strip_prefix(stem)
    {
        return rest == "ies";
    }
    false
}

fn token_matches_word(word: &str, target: &str) -> bool {
    target == word
        || (word.chars().count() >= 5 && target.starts_with(word))
        || inflection_pair(word, target)
        || inflection_pair(target, word)
}

pub(super) fn ground_matches(
    conn: &Connection,
    vault: &centraid_vault::Vault,
    user_text: &str,
    state: &SessionState,
    tz: &str,
) -> Result<Vec<centraid_assist::ground::VaultMatch>, String> {
    use centraid_assist::ground::VaultMatch;
    use centraid_search::{Principal, Search, SearchRequest, SqliteDoor};

    let non_locker_kinds: Vec<centraid_vault::model::Kind> = centraid_vault::index::SEARCHABLE
        .iter()
        .copied()
        .filter(|k| {
            !matches!(k, centraid_vault::model::Kind::LockerItem)
                && !k.as_str().starts_with("locker")
                && stored_kind(k.as_str()).is_some()
        })
        .collect();
    if non_locker_kinds.is_empty() {
        return Ok(Vec::new());
    }
    let non_locker_mask: i64 = non_locker_kinds
        .iter()
        .fold(0_i64, |acc, k| acc | centraid_vault::index::kind_mask(*k));
    let words_mask =
        non_locker_mask | centraid_vault::index::kind_mask(centraid_vault::model::Kind::Place);

    let cleaned = fold_quotes(user_text);
    let all_cleaned_words = centraid_ontology::text::search_words(&cleaned);
    let raw_tokens: Vec<String> = all_cleaned_words
        .iter()
        .filter(|w| {
            let len = w.chars().count();
            let is_year = len == 4
                && w.bytes().all(|b| b.is_ascii_digit())
                && matches!(w.parse::<u16>(), Ok(1900..=2100));
            (len >= 2 || w.chars().any(centraid_ontology::text::segmented))
                && (!w.chars().all(|c| c.is_ascii_digit()) || is_year)
                && !SEARCH_STOP_WORDS.contains(&w.as_str())
                && !GROUND_FILLER_WORDS.contains(&w.as_str())
        })
        .take(12)
        .cloned()
        .collect();
    if raw_tokens.is_empty() {
        return Ok(Vec::new());
    }
    let titles = (2..=4)
        .flat_map(|len| all_cleaned_words.windows(len))
        .filter(|window| window.iter().any(|word| raw_tokens.contains(word)))
        .take(32)
        .map(|window| window.join(" "))
        .collect::<Vec<_>>();

    let words_idx = vault.words();
    let mut effective_tokens: Vec<(String, String)> =
        raw_tokens.iter().map(|t| (t.clone(), t.clone())).collect();
    let mut expansions = 0usize;
    for tok in &raw_tokens {
        if expansions >= 2 {
            break;
        }
        if tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let tlen = tok.chars().count();
        if tlen < 3 {
            continue;
        }
        if words_idx
            .has_prefix_in(conn, tok, words_mask)
            .map_err(|e| e.to_string())?
        {
            continue;
        }
        if tlen >= 4 {
            let cands = words_idx
                .candidates(conn, tok, words_mask)
                .map_err(|e| e.to_string())?;
            let first = tok.chars().next();
            let best = cands
                .into_iter()
                .filter(|(c, docs)| {
                    *docs > 0
                        && !SEARCH_STOP_WORDS.contains(&c.as_str())
                        && !GROUND_FILLER_WORDS.contains(&c.as_str())
                        && damerau_levenshtein_le_1(tok, c)
                        && (c.chars().next() == first || tlen >= 5)
                })
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
            if let Some((expanded, _)) = best
                && !effective_tokens.iter().any(|(e, _)| e == &expanded)
            {
                effective_tokens.push((expanded, tok.clone()));
                expansions += 1;
            }
        } else {
            let chars: Vec<char> = tok.chars().collect();
            if matches!(chars[1], 'a' | 'e' | 'i' | 'o' | 'u' | 'y') {
                continue;
            }
            let mut best: Option<(String, u64)> = None;
            for pos in 1..chars.len() {
                for vowel in ['a', 'e', 'i', 'o', 'u'] {
                    let mut attempt = String::with_capacity(tlen + 1);
                    for &c in &chars[..pos] {
                        attempt.push(c);
                    }
                    attempt.push(vowel);
                    for &c in &chars[pos..] {
                        attempt.push(c);
                    }
                    if SEARCH_STOP_WORDS.contains(&attempt.as_str())
                        || GROUND_FILLER_WORDS.contains(&attempt.as_str())
                    {
                        continue;
                    }
                    let docs = words_idx
                        .docs_in(conn, &attempt, words_mask)
                        .map_err(|e| e.to_string())?;
                    if docs > 0
                        && best
                            .as_ref()
                            .is_none_or(|(bw, bd)| docs > *bd || (docs == *bd && attempt < *bw))
                    {
                        best = Some((attempt, docs));
                    }
                }
            }
            if let Some((expanded, _)) = best
                && !effective_tokens.iter().any(|(e, _)| e == &expanded)
            {
                effective_tokens.push((expanded, tok.clone()));
                expansions += 1;
            }
        }
    }

    let mut syn_expansions = 0usize;
    for tok in &raw_tokens {
        for eq in centraid_domain::chat_related::search_equivalents(tok) {
            if syn_expansions >= 6 {
                break;
            }
            if *eq != tok.as_str() && !effective_tokens.iter().any(|(e, _)| e == eq) {
                effective_tokens.push(((*eq).to_owned(), tok.clone()));
                syn_expansions += 1;
            }
        }
    }

    let query_words: Vec<String> = effective_tokens.iter().map(|(e, _)| e.clone()).collect();
    let search_kinds: Vec<String> = non_locker_kinds
        .iter()
        .map(|k| k.as_str().to_owned())
        .collect();
    let cleaned_folded = centraid_ontology::text::fold_like_index(&cleaned);
    let scope = state.scope_app.as_deref();

    struct RawHit {
        kind: String,
        entity_id: String,
        title: String,
        detail: String,
        overlap: BTreeSet<String>,
        multi_exact_phrase: bool,
        exact_phrase: bool,
        title_hits: usize,
        is_boosted_kind: bool,
        scope_match: bool,
        snippet_only: bool,
    }

    let mut raw_hits: Vec<RawHit> = Vec::new();
    let push_hit = |raw_hits: &mut Vec<RawHit>,
                    kind: String,
                    entity_id: String,
                    title: String,
                    detail: String,
                    snippet: &str,
                    snippet_only: bool| {
        if kind.starts_with("locker") || title.trim().is_empty() {
            return;
        }
        let title_folded = centraid_ontology::text::fold_like_index(&fold_quotes(&title));
        let title_words = centraid_ontology::text::search_index_words(&fold_quotes(&title));
        let snip_words = if snippet.is_empty() {
            Vec::new()
        } else {
            centraid_ontology::text::search_index_words(&fold_quotes(snippet))
        };
        let mut overlap = BTreeSet::new();
        let mut title_hit_origs = BTreeSet::new();
        for (eff, orig) in &effective_tokens {
            let eff_first = eff.chars().next();
            let in_title = title_words.iter().any(|tw| token_matches_word(eff, tw))
                || (eff.chars().count() >= 5
                    && title_words.iter().any(|tw| {
                        tw.chars().next() == eff_first && damerau_levenshtein_le_1(eff, tw)
                    }));
            let in_snip = !in_title && snip_words.iter().any(|sw| token_matches_word(eff, sw));
            if in_title {
                title_hit_origs.insert(orig.clone());
                overlap.insert(orig.clone());
            } else if in_snip {
                overlap.insert(orig.clone());
            }
        }
        let exact_phrase = !title_folded.is_empty()
            && (title_folded == cleaned_folded
                || contains_whole_phrase(&cleaned_folded, &title_folded));
        let multi_exact_phrase = exact_phrase && title_words.len() >= 2;
        if multi_exact_phrase {
            title_hit_origs.extend(title_words.iter().cloned());
            overlap.extend(title_words.iter().cloned());
        }
        let title_hits = title_hit_origs.len();
        if overlap.is_empty() {
            return;
        }
        let is_boosted_kind = matches!(
            kind.as_str(),
            "album"
                | "notebook"
                | "task_list"
                | "folder"
                | "category"
                | "account"
                | "person"
                | "place"
                | "task"
        );
        let scope_match = catalog(&kind).ok().is_some_and(|c| scope == Some(c.app));
        let compact = if matches!(kind.as_str(), "note" | "document") {
            compact_snippet_detail(&detail, 120)
        } else {
            compact_detail(&detail)
        };
        raw_hits.push(RawHit {
            kind,
            entity_id,
            title,
            detail: compact,
            overlap,
            multi_exact_phrase,
            exact_phrase,
            title_hits,
            is_boosted_kind,
            scope_match,
            snippet_only: snippet_only && title_hits == 0,
        });
    };

    let search = SqliteDoor::open(conn, words_idx).map_err(|e| e.to_string())?;
    let mut collect_targets = |targets: &[centraid_search::Target]| -> Result<(), String> {
        for t in targets {
            if t.in_earlier_version || t.entity.starts_with("locker") {
                continue;
            }
            let Some(cat) = stored_kind(&t.entity) else {
                continue;
            };
            let title_words = centraid_ontology::text::search_index_words(&fold_quotes(&t.title));
            let title_has_match = effective_tokens
                .iter()
                .any(|(eff, _)| title_words.iter().any(|tw| token_matches_word(eff, tw)));
            let is_txn = cat.id == "txn";
            let (entity_id, detail, match_text, snippet_only) = if is_txn {
                (String::new(), "merchant".to_owned(), String::new(), false)
            } else if cat.id == "workout" {
                let wlabel = workout_disambig_label(conn, &t.id, tz)
                    .map(|l| format!("({l})"))
                    .unwrap_or_default();
                (t.id.clone(), wlabel, String::new(), false)
            } else if matches!(cat.id, "note" | "document") {
                let full_body =
                    item_text(conn, cat.id, &t.id, vault.clock().now_ms()).unwrap_or_default();
                let unmatched_body: Vec<String> = effective_tokens
                    .iter()
                    .filter(|(eff, _)| !title_words.iter().any(|tw| token_matches_word(eff, tw)))
                    .map(|(eff, _)| eff.clone())
                    .collect();
                let all_toks: Vec<String> = effective_tokens
                    .iter()
                    .map(|(eff, _)| eff.clone())
                    .collect();
                let source = if !full_body.trim().is_empty() {
                    full_body.as_str()
                } else {
                    t.snippet.as_str()
                };
                let focus_toks = if !unmatched_body.is_empty() {
                    unmatched_body.as_slice()
                } else {
                    all_toks.as_slice()
                };
                let chosen = best_snippet_window(source, focus_toks, &all_toks)
                    .or_else(|| {
                        (!title_has_match && !t.snippet.is_empty()).then(|| t.snippet.clone())
                    })
                    .unwrap_or_default();
                if !title_has_match && chosen.is_empty() && t.snippet.is_empty() {
                    continue;
                }
                (t.id.clone(), chosen, source.to_owned(), !title_has_match)
            } else if !title_has_match && !t.snippet.is_empty() {
                continue;
            } else {
                (t.id.clone(), String::new(), String::new(), false)
            };
            push_hit(
                &mut raw_hits,
                cat.id.to_owned(),
                entity_id,
                t.title.clone(),
                detail,
                &match_text,
                snippet_only,
            );
        }
        Ok(())
    };
    let request = SearchRequest::across(search_kinds, query_words.join(" "), 32).any_words();
    let answer = match search.query(&Principal::Owner, &request) {
        Ok(a) => Some(a),
        Err(centraid_search::SearchError::NoSearchableWords { .. }) => None,
        Err(e) => return Err(e.to_string()),
    };
    if let Some(targets) = answer.as_ref().and_then(|a| a.targets()) {
        collect_targets(targets)?;
    }
    for hit in named_chat_items(conn, &titles, false)? {
        if !raw_hits.iter().any(|h| h.entity_id == hit.entity_id) {
            push_hit(
                &mut raw_hits,
                hit.kind,
                hit.entity_id,
                hit.title,
                String::new(),
                "",
                false,
            );
        }
    }

    for gkind in ["album", "notebook", "task_list", "calendar"] {
        let q = compile::live_groupings(gkind, 200);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title) = row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            push_hit(
                &mut raw_hits,
                gkind.to_owned(),
                id,
                title,
                String::new(),
                "",
                false,
            );
        }
    }

    for ekind in ["folder", "category", "account"] {
        let q = compile::live_entities_of_kind(ekind, 200);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title) = row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            push_hit(
                &mut raw_hits,
                ekind.to_owned(),
                id,
                title,
                String::new(),
                "",
                false,
            );
        }
    }

    {
        let q = compile::live_rules(200);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, match_text, display_name, cat_title, enabled) =
                row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            let status = if enabled == 0 { "paused" } else { "" };
            let detail = [display_name.trim(), cat_title.trim(), status]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let search_extra = [display_name.trim(), cat_title.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            push_hit(
                &mut raw_hits,
                "rule".to_owned(),
                id,
                match_text,
                detail,
                &search_extra,
                false,
            );
        }
    }

    {
        let q = compile::live_places(200);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows: Vec<(Vec<u8>, String, String)> = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let place_titles: BTreeSet<String> = rows
            .iter()
            .map(|(_, title, _)| title.to_ascii_lowercase())
            .collect();
        for (raw_id, title, locality) in rows {
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            let locality_trimmed = locality.trim();
            let distinct_locality =
                !locality_trimmed.is_empty() && !locality_trimmed.eq_ignore_ascii_case(&title);
            let detail = if distinct_locality {
                locality_trimmed.to_owned()
            } else {
                String::new()
            };
            push_hit(
                &mut raw_hits,
                "place".to_owned(),
                id,
                title,
                detail,
                "",
                false,
            );
            if distinct_locality && !place_titles.contains(&locality_trimmed.to_ascii_lowercase()) {
                push_hit(
                    &mut raw_hits,
                    "place".to_owned(),
                    String::new(),
                    locality_trimmed.to_owned(),
                    String::new(),
                    "",
                    false,
                );
            }
        }
    }

    {
        let q = compile::live_open_tasks(100);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title) = row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            push_hit(
                &mut raw_hits,
                "task".to_owned(),
                id,
                title,
                "open".to_owned(),
                "",
                false,
            );
        }
    }

    {
        let q = compile::recent_workouts(100);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<f64>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title, starts, moving_s, distance_m, notes) =
                row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            let label = format_workout_label(starts, moving_s, distance_m, tz);
            let detail = if label.is_empty() {
                String::new()
            } else {
                format!("({label})")
            };
            push_hit(
                &mut raw_hits,
                "workout".to_owned(),
                id,
                title,
                detail,
                notes.trim(),
                false,
            );
        }
    }

    {
        let q = compile::recent_touches(100);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title, notes, people, starts) = row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            let title_trimmed = title.trim();
            let display_title = if (title_trimmed.is_empty()
                || is_generic_touch_title(title_trimmed))
                && !people.trim().is_empty()
            {
                let base = if title_trimmed.is_empty() {
                    "Catch-up"
                } else {
                    title_trimmed
                };
                format!("{base} with {}", people.trim())
            } else {
                title
            };
            let title_words =
                centraid_ontology::text::search_index_words(&fold_quotes(&display_title));
            let pn_words = centraid_ontology::text::search_index_words(&fold_quotes(&format!(
                "{people} {notes}"
            )));
            let pn_hit = effective_tokens
                .iter()
                .any(|(eff, _)| pn_words.iter().any(|w| token_matches_word(eff, w)));
            if !pn_hit {
                let matched_origs: Vec<&str> = effective_tokens
                    .iter()
                    .filter(|(eff, _)| title_words.iter().any(|tw| token_matches_word(eff, tw)))
                    .map(|(_, orig)| orig.as_str())
                    .collect();
                if !matched_origs.is_empty()
                    && matched_origs
                        .iter()
                        .all(|orig| GENERIC_TOUCH_WORDS.contains(orig))
                {
                    continue;
                }
            }
            let day = short_day_mon_ms(starts, tz);
            let detail = [day.as_str(), people.trim(), notes.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let search_extra = [people.trim(), notes.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            push_hit(
                &mut raw_hits,
                "touch".to_owned(),
                id,
                display_title,
                detail,
                &search_extra,
                true,
            );
        }
    }

    {
        let q = compile::live_person_profiles(200);
        let mut stmt = conn.prepare_cached(&q.sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(values(&q.binds)), |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, title, nickname, role, org, dept, extra_orgs) =
                row.map_err(|e| e.to_string())?;
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            let detail = [role.trim(), org.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let profile = [
                nickname.as_str(),
                role.as_str(),
                org.as_str(),
                dept.as_str(),
                extra_orgs.as_str(),
            ]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");
            push_hit(
                &mut raw_hits,
                "person".to_owned(),
                id,
                title,
                detail,
                &profile,
                false,
            );
        }
    }

    if has_trash_cue(user_text) {
        let trash_titles: Vec<_> = raw_tokens.iter().chain(&titles).cloned().collect();
        for hit in named_chat_items(conn, &trash_titles, true)? {
            push_hit(
                &mut raw_hits,
                hit.kind,
                hit.entity_id,
                hit.title,
                "in Trash".to_owned(),
                "",
                false,
            );
        }
        let trashed_q = compile::recent_trashed(200);
        let mut stmt = conn
            .prepare_cached(&trashed_q.sql)
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (raw_id, ekind, title) = row.map_err(|e| e.to_string())?;
            if ekind.starts_with("locker") || title.trim().is_empty() {
                continue;
            }
            let Some(norm_kind) = normalize_entity_kind(&ekind) else {
                continue;
            };
            let id = centraid_vault::id::format_id_bytes(&raw_id).map_err(|e| e.to_string())?;
            push_hit(
                &mut raw_hits,
                norm_kind,
                id,
                title,
                "in Trash".to_owned(),
                "",
                false,
            );
        }
    }

    raw_hits.sort_by(|a, b| {
        b.multi_exact_phrase
            .cmp(&a.multi_exact_phrase)
            .then_with(|| b.overlap.len().cmp(&a.overlap.len()))
            .then_with(|| b.exact_phrase.cmp(&a.exact_phrase))
            .then_with(|| b.title_hits.cmp(&a.title_hits))
            .then_with(|| (b.detail == "in Trash").cmp(&(a.detail == "in Trash")))
            .then_with(|| a.snippet_only.cmp(&b.snippet_only))
            .then_with(|| b.is_boosted_kind.cmp(&a.is_boosted_kind))
            .then_with(|| b.scope_match.cmp(&a.scope_match))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.entity_id.cmp(&b.entity_id))
    });

    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut deduped = Vec::new();
    for h in raw_hits {
        let key = if h.kind == "txn" && h.detail != "in Trash" {
            (
                h.kind.clone(),
                centraid_ontology::text::fold_like_index(&fold_quotes(&h.title)),
            )
        } else {
            (h.kind.clone(), h.entity_id.clone())
        };
        if seen.insert(key) {
            deduped.push(h);
        }
    }

    let mut per_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut picked = Vec::with_capacity(8);
    let mut deferred = Vec::new();
    for h in deduped {
        let count = per_kind.entry(h.kind.clone()).or_insert(0);
        if *count < 3 && picked.len() < 8 {
            *count += 1;
            picked.push(h);
        } else {
            deferred.push(h);
        }
    }
    for h in deferred {
        if picked.len() >= 8 {
            break;
        }
        picked.push(h);
    }

    let mut photo_title_counts: BTreeMap<String, usize> = BTreeMap::new();
    for h in &picked {
        if h.kind == "photo" {
            let folded = centraid_ontology::text::fold_like_index(&fold_quotes(&h.title));
            *photo_title_counts.entry(folded).or_insert(0) += 1;
        }
    }
    let mut photo_labels: Vec<Option<String>> = vec![None; picked.len()];
    let mut photo_label_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (idx, h) in picked.iter().enumerate() {
        if h.kind == "photo" {
            let folded = centraid_ontology::text::fold_like_index(&fold_quotes(&h.title));
            if photo_title_counts.get(&folded).is_some_and(|c| *c > 1)
                && let Some(label) = photo_disambig_label(conn, &h.entity_id, tz, false)
                && !label.is_empty()
            {
                *photo_label_counts
                    .entry((folded, label.clone()))
                    .or_insert(0) += 1;
                photo_labels[idx] = Some(label);
            }
        }
    }
    for (idx, h) in picked.iter_mut().enumerate() {
        if let Some(label) = photo_labels[idx].take() {
            let folded = centraid_ontology::text::fold_like_index(&fold_quotes(&h.title));
            let shown = if photo_label_counts
                .get(&(folded, label.clone()))
                .is_some_and(|c| *c > 1)
            {
                photo_disambig_label(conn, &h.entity_id, tz, true)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(label)
            } else {
                label
            };
            h.title = format!("{} ({shown})", h.title);
        }
    }

    Ok(picked
        .into_iter()
        .enumerate()
        .map(|(idx, h)| VaultMatch {
            handle: format!("@m{}", idx + 1),
            kind: h.kind,
            entity_id: h.entity_id,
            title: h.title,
            detail: h.detail,
            overlap_words: h.overlap.into_iter().collect(),
        })
        .collect())
}

const TEXT_CANDIDATES: usize = 20;
const TEXT_HITS: usize = 3;
const LINE_CHARS: usize = 160;

fn word_of(held: &str, wanted: &str) -> bool {
    held.starts_with(wanted) || wanted.strip_suffix('s') == Some(held)
}

/// The text a member wrote inside an item.
fn item_text(conn: &Connection, kind: &str, id: &str, now_ms: i64) -> Result<String, String> {
    let args = Args::new().text("id", id);
    let lines = |text: Option<String>, place: Option<String>| {
        [text, place]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok(match kind {
        "note" => one(conn, &centraid_domain::apps::notes::BY_ID, &args)?.map(|n| n.body),
        "document" => one(conn, &docs::BY_ID, &args)?.and_then(|d| d.search_text),
        "event" => one(conn, &calendar::BY_ID, &args)?.map(|e| lines(e.description, e.location)),
        "task" => {
            one(conn, &reminders::BY_ID, &args)?.map(|t| lines(t.description, t.location_name))
        }
        "person" => one(
            conn,
            &centraid_domain::apps::people::BY_ID,
            &args.int("now", now_ms),
        )?
        .and_then(|p| p.notes),
        _ => None,
    }
    .unwrap_or_default())
}

/// The items that hold every word of a search somewhere in their text, each with the line that
/// says it, the fullest line first.
fn text_hits(
    now_ms: i64,
    conn: &Connection,
    candidates: &[centraid_search::Target],
    words: &[String],
    titled: &BTreeSet<String>,
) -> Result<Vec<CeixHit>, String> {
    let content: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| !SEARCH_STOP_WORDS.contains(w))
        .collect();
    if content.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for target in candidates
        .iter()
        .filter(|t| !t.in_earlier_version && !titled.contains(&t.id))
        .take(TEXT_CANDIDATES)
    {
        let Some(kind) = stored_kind(&target.entity) else {
            continue;
        };
        let text = item_text(conn, kind.id, &target.id, now_ms)?;
        let held = centraid_ontology::text::search_index_words(&format!("{} {text}", target.title));
        if !content.iter().all(|w| held.iter().any(|h| word_of(h, w))) {
            continue;
        }
        let Some((covered, line)) = best_line(&text, &content) else {
            continue;
        };
        found.push((
            covered,
            CeixHit {
                kind: kind.id.into(),
                entity_id: target.id.clone(),
                title: target.title.clone(),
                exact: false,
                line: Some(line),
            },
        ));
    }
    found.sort_by_key(|(covered, _)| std::cmp::Reverse(*covered));
    found.truncate(TEXT_HITS);
    Ok(found.into_iter().map(|(_, hit)| hit).collect())
}

fn best_line(text: &str, content: &[&str]) -> Option<(usize, String)> {
    let mut best: Option<(usize, String)> = None;
    for raw in text.lines().flat_map(|line| line.split_inclusive(". ")) {
        let line = strip_wiki_links(raw.trim())
            .trim_start_matches(['#', '>', ' '])
            .trim_start_matches("- [ ] ")
            .trim_start_matches("- [x] ")
            .trim_start_matches("- ")
            .trim()
            .to_owned();
        let held = centraid_ontology::text::search_index_words(&line);
        let covered = content
            .iter()
            .filter(|w| held.iter().any(|h| word_of(h, w)))
            .count();
        if covered > best.as_ref().map_or(0, |(count, _)| *count) {
            best = Some((covered, line));
        }
    }
    best.map(|(covered, line)| (covered, clipped(&line, content)))
}

/// At most `LINE_CHARS` of a line, cut at word edges, around the first word asked for.
fn clipped(line: &str, content: &[&str]) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    if line.chars().count() <= LINE_CHARS {
        return line.to_owned();
    }
    let at = words
        .iter()
        .position(|word| {
            centraid_ontology::text::search_index_words(word)
                .iter()
                .any(|h| content.iter().any(|w| word_of(h, w)))
        })
        .unwrap_or(0);
    let length = |from: usize, to: usize| {
        words[from..to]
            .iter()
            .map(|w| w.chars().count() + 1)
            .sum::<usize>()
    };
    let mut from = at;
    while from > 0 && length(from - 1, at + 1) <= LINE_CHARS / 3 {
        from -= 1;
    }
    let mut to = from;
    while to < words.len() && length(from, to + 1) <= LINE_CHARS - 2 {
        to += 1;
    }
    let mut out = words[from..to.max(from + 1).min(words.len())].join(" ");
    if out.chars().count() > LINE_CHARS - 2 {
        out = out.chars().take(LINE_CHARS - 2).collect();
    }
    let head = if from > 0 { "…" } else { "" };
    let tail = if to < words.len() { "…" } else { "" };
    format!("{head}{out}{tail}")
}

fn contains_whole_phrase(haystack_lower: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    let hb = haystack_lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack_lower[start..].find(needle_lower) {
        let s = start + pos;
        let e = s + needle_lower.len();
        let left_ok = s == 0 || !hb[s - 1].is_ascii_alphanumeric();
        let right_ok = e == hb.len() || !hb[e].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = s + 1;
    }
    false
}

pub(super) fn grounded_cards(
    conn: &Connection,
    context: &Handle,
    state: &SessionState,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<Vec<Card>, String> {
    match context {
        Handle::Set(h) => {
            let source = selected(state, context)?;
            let q = ReadPlan {
                kind: source.kind.clone(),
                within: Some(Handle::Set(h.clone())),
                exclude: vec![],
                filters: BTreeMap::new(),
                page: None,
                aggregate: None,
                ..Default::default()
            };
            Ok(run(conn, &q, state, tz, twelve, now_ms)?.cards)
        }
        Handle::Entity(h) => {
            let ent = state
                .salience_ring
                .iter()
                .find(|e| e.handle == *h && !e.deleted)
                .ok_or("That item is no longer here.")?;
            trusted_card(conn, Some(now_ms), &ent.kind, &ent.entity_id)?
                .map(|c| vec![c])
                .ok_or_else(|| "That item is no longer here.".into())
        }
        _ => Err("Choose an item or a search result.".into()),
    }
}

#[cfg(test)]
mod tests {
    use centraid_assist::exec::{ActCall, ReadPlan, SlotValue};
    use centraid_assist::turn::{CommitOutcome, VaultDoor as _};
    use std::collections::BTreeMap;

    #[test]
    fn sql_execution_equivalence_normalizes_query_and_matches_category_singular_plural() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let door = handle.assist_door();

        let add_note = vec![ActCall {
            op: "note.add".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Interview prep".to_owned()),
                ),
                (
                    "body".to_owned(),
                    SlotValue::Text("System design questions".to_owned()),
                ),
            ]),
        }];
        let preview = door.dry_run_savepoint(&add_note, "UTC").unwrap();
        door.commit_pending(&preview.proposal, "UTC").unwrap();

        let add_cat = vec![ActCall {
            op: "category.add".to_owned(),
            slots: BTreeMap::from([(
                "title".to_owned(),
                SlotValue::Text("Restaurants".to_owned()),
            )]),
        }];
        let cat_prev = door.dry_run_savepoint(&add_cat, "UTC").unwrap();
        let cat_id = match door.commit_pending(&cat_prev.proposal, "UTC").unwrap() {
            CommitOutcome::Applied {
                committed_entities, ..
            } => committed_entities[0].entity_id.clone(),
            other => panic!("unexpected category commit: {other:?}"),
        };

        let add_acct = vec![ActCall {
            op: "account.add".to_owned(),
            slots: BTreeMap::from([
                ("title".to_owned(), SlotValue::Text("Checking".to_owned())),
                ("type".to_owned(), SlotValue::Enum("checking".to_owned())),
            ]),
        }];
        let acct_prev = door.dry_run_savepoint(&add_acct, "UTC").unwrap();
        let acct_id = match door.commit_pending(&acct_prev.proposal, "UTC").unwrap() {
            CommitOutcome::Applied {
                committed_entities, ..
            } => committed_entities[0].entity_id.clone(),
            other => panic!("unexpected account commit: {other:?}"),
        };

        let add_txn = vec![ActCall {
            op: "txn.add".to_owned(),
            slots: BTreeMap::from([
                ("title".to_owned(), SlotValue::Text("Bistro".to_owned())),
                ("amount".to_owned(), SlotValue::Text("24.00".to_owned())),
                ("flow".to_owned(), SlotValue::Text("in".to_owned())),
                (
                    "posted_on".to_owned(),
                    SlotValue::Text("2026-12-08".to_owned()),
                ),
                ("account_id".to_owned(), SlotValue::Text(acct_id)),
                ("category_id".to_owned(), SlotValue::Text(cat_id)),
            ]),
        }];
        let txn_prev = door.dry_run_savepoint(&add_txn, "UTC").unwrap();
        match door.commit_pending(&txn_prev.proposal, "UTC").unwrap() {
            CommitOutcome::Applied { .. } => {}
            other => panic!("unexpected txn commit: {other:?}"),
        }

        let q_cat_sg = door
            .execute_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category_id".to_owned(),
                        SlotValue::Text("restaurant".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        let q_cat_pl = door
            .execute_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category_id".to_owned(),
                        SlotValue::Text("restaurants".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(q_cat_sg.cards.len(), 1);
        assert_eq!(q_cat_sg.cards, q_cat_pl.cards);

        let q1 = door
            .execute_query(
                &ReadPlan {
                    kind: "note".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("interview prep notes".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        let q2 = door
            .execute_query(
                &ReadPlan {
                    kind: "note".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("interview prep".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(q1.cards.len(), 1);
        assert_eq!(q1.cards, q2.cards);
    }

    #[test]
    fn a_list_of_records_reads_exactly_those() {
        use centraid_assist::exec::Handle;
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let door = handle.assist_door();
        let add = |title: &str| {
            let call = vec![ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([("title".to_owned(), SlotValue::Text(title.to_owned()))]),
            }];
            let preview = door.dry_run_savepoint(&call, "UTC").unwrap();
            match door.commit_pending(&preview.proposal, "UTC").unwrap() {
                CommitOutcome::Applied {
                    committed_entities, ..
                } => Handle::Entity(committed_entities[0].entity_id.clone()),
                other => panic!("unexpected commit: {other:?}"),
            }
        };
        let wanted = vec![add("Buy milk"), add("Buy eggs")];
        add("Pay rent");
        let read = |ids: Vec<Handle>| {
            let query = ReadPlan {
                kind: "task".to_owned(),
                within: None,
                exclude: Vec::new(),
                filters: BTreeMap::from([("id".to_owned(), SlotValue::HandleList(ids))]),
                aggregate: None,
                page: None,
                ..Default::default()
            };
            let mut titles: Vec<String> = door
                .execute_query(&query, "UTC")
                .unwrap()
                .cards
                .into_iter()
                .map(|card| card.title)
                .collect();
            titles.sort();
            titles
        };
        assert_eq!(read(wanted), ["Buy eggs", "Buy milk"]);
        assert!(read(Vec::new()).is_empty());
    }

    #[test]
    fn what_is_due_lists_the_latest_first_across_pages_and_the_starter_counts_the_same() {
        use centraid_assist::exec::Handle;
        use centraid_assist::state::SessionState;
        const NOW: i64 = 1_797_141_600_000;
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let door = handle.assist_door();
        let days = [
            "2026-12-13T10:00",
            "2026-12-12",
            "2026-12-11",
            "2026-12-10",
            "2026-12-09",
            "2026-12-08",
            "2026-12-07",
            "2026-12-14",
        ];
        for day in days {
            let call = vec![ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([
                    ("title".to_owned(), SlotValue::Text(day.to_owned())),
                    ("due".to_owned(), SlotValue::Text(day.to_owned())),
                ]),
            }];
            let preview = door.dry_run_savepoint(&call, "UTC").unwrap();
            door.commit_pending(&preview.proposal, "UTC").unwrap();
        }
        let ask =
            |query: ReadPlan, state: &SessionState| {
                handle
                    .with_vault(|vault| {
                        Ok(vault
                            .read(|conn| Ok(super::run(conn, &query, state, "UTC", false, NOW)))?)
                    })
                    .unwrap()
                    .unwrap()
            };
        let mut state = SessionState::default();
        let first = ask(
            ReadPlan {
                kind: "task".to_owned(),
                within: None,
                exclude: Vec::new(),
                filters: BTreeMap::from([
                    ("status".to_owned(), SlotValue::Enum("open".to_owned())),
                    (
                        "due_before".to_owned(),
                        SlotValue::Text("2026-12-14".to_owned()),
                    ),
                ]),
                aggregate: None,
                page: None,
                ..Default::default()
            },
            &state,
        );
        let mut titles: Vec<_> = first.cards.iter().map(|c| c.title.clone()).collect();
        let total = first.working_set.total_count;
        let set = state.register_working_set(first.working_set);
        let second = ask(
            ReadPlan {
                kind: "page".to_owned(),
                within: Some(Handle::Set(set)),
                exclude: Vec::new(),
                filters: BTreeMap::new(),
                aggregate: None,
                page: None,
                ..Default::default()
            },
            &state,
        );
        titles.extend(second.cards.iter().map(|c| c.title.clone()));
        assert_eq!(titles, days[..7]);
        let starters = handle
            .with_vault(|vault| {
                Ok(vault.read(|conn| {
                    Ok(crate::assist::starters::starters(
                        conn,
                        NOW,
                        "UTC",
                        false,
                        &std::collections::BTreeSet::new(),
                    ))
                })?)
            })
            .unwrap();
        assert_eq!(starters[0].meta, format!("{total} reminders"));
    }

    #[test]
    fn count_aggregate_returns_top_six_cards_and_grounding_suppresses_chat_distractors() {
        use centraid_assist::result::CARD_CAP;
        use centraid_assist::state::SessionState;

        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        for title in [
            "Buy a birthday card for Ada",
            "Buy milk",
            "Call plumber",
            "Submit tax return",
            "Water plants",
            "Book dentist",
            "Renew passport",
        ] {
            handle
                .command("task.add", &serde_json::json!({ "title": title }), title)
                .expect("task seeded");
        }
        handle
            .command(
                "note.add",
                &serde_json::json!({ "title": "Weekend ideas", "body": "Hike or museum" }),
                "seed-note-weekend",
            )
            .expect("note weekend");
        handle
            .command(
                "note.add",
                &serde_json::json!({ "title": "Garden ideas", "body": "Plant tomatoes" }),
                "seed-note-garden",
            )
            .expect("note garden");

        let door = handle.assist_door();
        let count_res = door
            .execute_query(
                &ReadPlan {
                    kind: "task".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "status".to_owned(),
                        SlotValue::Enum("open".to_owned()),
                    )]),
                    aggregate: Some("count".to_owned()),
                    page: None,
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(count_res.summary.as_deref(), Some("7 tasks"));
        assert!(count_res.cards.is_empty());
        assert!(count_res.has_more);
        assert_eq!(count_res.working_set.total_count, 7);
        let mut state = SessionState::default();
        state.working_sets.push(count_res.working_set.clone());
        let page_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "page".to_owned(),
                    within: Some(centraid_assist::exec::Handle::Set(
                        count_res.working_set.handle.clone(),
                    )),
                    page: Some(CARD_CAP as u32),
                    ..Default::default()
                },
                &state,
                "UTC",
            )
            .unwrap();
        assert_eq!(page_res.cards.len(), CARD_CAP);
        assert!(page_res.has_more);

        let garden_hits = door.resolve_mention("Garden ideas", &["note"], &state);
        assert!(
            garden_hits
                .iter()
                .any(|h| h.title == "Garden ideas" && h.exact),
            "expected exact Garden ideas hit, got {garden_hits:?}"
        );
        let milk_hits = door.resolve_mention("Buy milk", &[], &state);
        assert!(
            milk_hits.iter().any(|h| h.title == "Buy milk" && h.exact),
            "expected exact Buy milk hit, got {milk_hits:?}"
        );
    }

    #[test]
    fn chronological_events_and_human_card_meta_and_photo_place_search() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Pickup",
                    "starts": "2026-12-15T15:30",
                    "ends": "2026-12-15T16:00",
                    "location": "School gate"
                }),
                "ev-late",
            )
            .unwrap();
        handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Lunch with Ana",
                    "starts": "2026-12-15T11:15",
                    "ends": "2026-12-15T12:30",
                    "location": "Café Lume"
                }),
                "ev-early",
            )
            .unwrap();
        handle
            .command(
                "workout.add",
                &serde_json::json!({
                    "title": "Morning run",
                    "starts": "2026-12-15T06:30:00.000Z",
                    "moving_s": 1800
                }),
                "w-1",
            )
            .unwrap();
        handle
            .command(
                "measurement.add",
                &serde_json::json!({"day": "2026-12-15", "metric": "sleep_min", "value": 435.0}),
                "m-sleep",
            )
            .unwrap();
        handle
            .command(
                "measurement.add",
                &serde_json::json!({"day": "2026-12-15", "metric": "steps", "value": 4300.0}),
                "m-steps",
            )
            .unwrap();

        let pdf_hash = "a".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({"hash": pdf_hash, "size": 13}),
                "b-pdf",
            )
            .unwrap();
        handle
            .command(
                "document.add",
                &serde_json::json!({
                    "title": "Passport scan",
                    "blob": pdf_hash,
                    "media_type": "application/pdf"
                }),
                "doc-1",
            )
            .unwrap();

        let place_res = handle
            .command(
                "place.add",
                &serde_json::json!({"title": "Baga Beach"}),
                "pl-1",
            )
            .unwrap();
        let place_id = place_res.output["id"].as_str().unwrap().to_owned();
        handle
            .command(
                "place.locate",
                &serde_json::json!({"id": place_id, "locality": "Goa"}),
                "pl-loc",
            )
            .unwrap();
        let jpg_hash = "b".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({"hash": jpg_hash, "size": 14}),
                "b-jpg",
            )
            .unwrap();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Late light",
                    "blob": jpg_hash,
                    "media_type": "image/jpeg",
                    "place_id": place_id
                }),
                "ph-1",
            )
            .unwrap();

        let door = handle.assist_door();

        let ev_res = door
            .execute_query(
                &ReadPlan {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "starts".to_owned(),
                        SlotValue::Text("2026-12-15".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        let ev_titles: Vec<&str> = ev_res.cards.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(ev_titles, vec!["Lunch with Ana", "Pickup"]);
        assert!(ev_res.cards[0].meta.contains("11:15–12:30"));
        assert!(ev_res.cards[0].meta.contains("Café Lume"));

        let w_res = door
            .execute_query(
                &ReadPlan {
                    kind: "workout".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        assert!(w_res.cards[0].meta.contains("30 min"));

        let doc_res = door
            .execute_query(
                &ReadPlan {
                    kind: "document".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(doc_res.cards[0].meta, "PDF");

        let df_res = door
            .execute_query(
                &ReadPlan {
                    kind: "measurement".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        let sleep_card = df_res.cards.iter().find(|c| c.title == "Sleep").unwrap();
        assert!(sleep_card.meta.contains("7 hr 15 min"), "{sleep_card:?}");
        let steps_card = df_res.cards.iter().find(|c| c.title == "Steps").unwrap();
        assert!(steps_card.meta.contains("4,300 steps"), "{steps_card:?}");

        let ph_res = door
            .execute_query(
                &ReadPlan {
                    kind: "photo".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("Goa".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(ph_res.cards.len(), 1);
        assert_eq!(ph_res.cards[0].title, "Late light");
    }

    #[test]
    fn kind_priors_rank_calendar_appointment_ahead_of_book_reminder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "task.add",
                &serde_json::json!({ "title": "Book dentist appointment" }),
                "seed-task-dentist",
            )
            .unwrap();
        handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Dentist",
                    "starts": "2026-12-16T17:30",
                    "ends": "2026-12-16T18:15",
                    "location": "Smile Clinic"
                }),
                "seed-ev-dentist",
            )
            .unwrap();

        let door = handle.assist_door();
        let hits = door.resolve_mention(
            "Dentist",
            &["event"],
            &centraid_assist::state::SessionState::default(),
        );
        assert!(!hits.is_empty());
        assert_eq!(hits[0].kind, "event", "hits={hits:?}");
        assert_eq!(hits[0].title, "Dentist", "hits={hits:?}");
        assert!(hits[0].exact, "hits={hits:?}");
    }

    #[test]
    fn home_and_chat_spending_parity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        let hdfc = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC", "type": "checking", "currency": "INR" }),
                "acc-hdfc",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let amex = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "Amex", "type": "credit_card", "currency": "INR" }),
                "acc-amex",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();

        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": hdfc,
                    "amount": "2450.00", "flow": "out",
                    "posted_on": "2026-12-10",
                    "title": "Nature's Basket"
                }),
                "txn-1",
            )
            .unwrap();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": amex,
                    "amount": "1840.00", "flow": "out",
                    "posted_on": "2026-12-12",
                    "title": "Third Wave Coffee"
                }),
                "txn-2",
            )
            .unwrap();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": amex,
                    "amount": "999.00", "flow": "out",
                    "posted_on": "2026-12-14",
                    "title": "Pending hotel hold",
                    "status": "pending"
                }),
                "txn-pending",
            )
            .unwrap();
        let tr_out = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": hdfc,
                    "amount": "25000.00", "flow": "out",
                    "posted_on": "2026-12-15",
                    "title": "Amex payment"
                }),
                "txn-tr-out",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let tr_in = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": amex,
                    "amount": "25000.00", "flow": "in",
                    "posted_on": "2026-12-15",
                    "title": "Payment received"
                }),
                "txn-tr-in",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.link_transfer",
                &serde_json::json!({ "id": tr_out, "other_id": tr_in }),
                "txn-tr-link",
            )
            .unwrap();

        let home_outflow_minor = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let answer = super::run_on(
                        conn,
                        &centraid_domain::apps::money::CASHFLOW_WINDOW,
                        &super::Args::new()
                            .text("from_day", "2026-12-01")
                            .text("to_day", "2026-12-31"),
                    )
                    .unwrap();
                    Ok(answer
                        .rows
                        .into_iter()
                        .find(|r| r.currency == "INR")
                        .map_or(0, |r| r.outflow_minor))
                })?)
            })
            .unwrap();
        assert_eq!(home_outflow_minor, 429_000);

        let door = handle.assist_door();
        let sum_query = ReadPlan {
            kind: "txn".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([
                ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                (
                    "posted_on".to_owned(),
                    SlotValue::Text("2026-12".to_owned()),
                ),
            ]),
            aggregate: Some("sum".to_owned()),
            agg_field: Some("amount".to_owned()),
            page: None,
            ..Default::default()
        };
        let sum_res = door.execute_query(&sum_query, "Asia/Kolkata").unwrap();
        let sum_text = sum_res.summary.as_deref().unwrap_or("");
        assert!(
            sum_text.contains("₹4,290.00"),
            "chat spending sum must equal Home CASHFLOW_WINDOW (429,000 minor), got: {sum_text}"
        );

        let max_query = ReadPlan {
            aggregate: Some("max".to_owned()),
            ..sum_query
        };
        let max_res = door.execute_query(&max_query, "Asia/Kolkata").unwrap();
        assert_eq!(max_res.cards.len(), 1);
        assert_eq!(
            max_res.cards[0].title, "Nature's Basket",
            "biggest expense must exclude linked transfers and pending holds"
        );
    }

    #[test]
    fn round4_grounding_stemming_and_time_window_filters() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Yoga with Hana",
                    "starts": "2026-12-19T07:00",
                    "ends": "2026-12-19T08:00",
                    "timing": "floating"
                }),
                "seed-yoga",
            )
            .unwrap();
        handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Coffee with Leo",
                    "starts": "2026-12-19T16:30",
                    "ends": "2026-12-19T17:30",
                    "timing": "floating"
                }),
                "seed-coffee",
            )
            .unwrap();
        handle
            .command(
                "note.add",
                &serde_json::json!({
                    "title": "Packing list",
                    "body": "- [ ] Rain jacket\n- [ ] Sunglasses"
                }),
                "seed-packing",
            )
            .unwrap();
        handle
            .command(
                "note.add",
                &serde_json::json!({
                    "title": "Trip plan",
                    "body": "Go to Lisbon on Saturday"
                }),
                "seed-trip-plan",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();

        let yoga_hits = door.resolve_mention("yoga", &["event"], &state);
        assert!(
            yoga_hits.iter().any(|h| h.title == "Yoga with Hana"),
            "expected Yoga with Hana to ground cleanly, got: {yoga_hits:?}"
        );
        assert!(
            !yoga_hits.iter().any(|h| h.title == "Trip plan"),
            "cross-kind note must not be admitted for event mention: {yoga_hits:?}"
        );

        let pack_hits = door.resolve_mention("Packing", &["note"], &state);
        assert!(
            pack_hits.iter().any(|h| h.title == "Packing list"),
            "expected Packing -> Packing list, got: {pack_hits:?}"
        );

        let morning_res = door
            .execute_query(
                &ReadPlan {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "starts".to_owned(),
                        SlotValue::Text("2026-12-19T06:00..2026-12-19T12:00".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        let titles: Vec<&str> = morning_res.cards.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, vec!["Yoga with Hana"]);
    }

    #[test]
    fn round4_core_balance_category_fallback_epoch_and_wiki_links() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "category.add",
                &serde_json::json!({"title": "Eating out"}),
                "cat-eat",
            )
            .unwrap();
        let acc_out = handle
            .command(
                "account.add",
                &serde_json::json!({
                    "title": "HDFC Savings",
                    "type": "savings",
                    "currency": "INR",
                    "opening": "100000.00",
                    "opening_on": "2026-12-01"
                }),
                "acc-savings",
            )
            .unwrap();
        let acc_id = acc_out.output["id"].as_str().unwrap().to_owned();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "title": "Swiggy",
                    "amount": "500.00", "flow": "out",
                    "posted_on": "2026-12-10",
                    "account_id": acc_id
                }),
                "txn-swiggy",
            )
            .unwrap();

        let person_out = handle
            .command(
                "person.add",
                &serde_json::json!({
                    "title": "Leo Fischer"
                }),
                "person-leo",
            )
            .unwrap();
        let person_id = person_out.output["id"].as_str().unwrap().to_owned();
        let _ = handle.command(
            "touch.add",
            &serde_json::json!({
                "person_id": person_id,
                "kind": "call",
                "at": "2026-11-28T10:00:00Z"
            }),
            "touch-leo",
        );

        handle
            .command(
                "note.add",
                &serde_json::json!({
                    "title": "Flights",
                    "body": "Booked via [[Lisbon trip|Lisbon itinerary]] and [[Passport]]."
                }),
                "note-flights",
            )
            .unwrap();

        let door = handle.assist_door();
        let mut state = crate::assist::SessionState::default();

        // #7: category="Swiggy" isn't a real category -> retries as merchant query="Swiggy".
        let swiggy_set_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category_id".to_owned(),
                        SlotValue::Text("Swiggy".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(
            swiggy_set_res.working_set.total_count, 1,
            "summary={:?}",
            swiggy_set_res.summary
        );

        // #7: completely unknown category shows "categories" (never "categorys").
        let empty_cat = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category_id".to_owned(),
                        SlotValue::Text("NoSuchPlace".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let cat_msg = empty_cat.summary.unwrap_or_default();
        assert!(cat_msg.contains("Available categories:"), "{cat_msg}");
        assert!(!cat_msg.contains("categorys"), "{cat_msg}");

        // #33: savings account balance computed from opening_minor + posted txns.
        let acc_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "account".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "type".to_owned(),
                        SlotValue::Enum("savings".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let ws_h = state.register_working_set(acc_res.working_set);
        let bal_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "aggregate".to_owned(),
                    within: Some(centraid_assist::exec::Handle::Set(ws_h)),
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: Some("sum".to_owned()),
                    agg_field: Some("balance".to_owned()),
                    page: None,
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let bal_summary = bal_res.summary.unwrap_or_default();
        assert!(
            bal_summary.contains("99,500"),
            "expected ₹99,500.00 real savings balance (100,000 - 500), got: {bal_summary}"
        );

        // #16 & #40: epoch timestamps formatted cleanly in Said::of and full_record_text.
        let said = super::super::said::Said::new("Asia/Kolkata", false, 1_795_890_600_000).unwrap();
        let person_words = said.of("person", "last contact: 1795804200000");
        assert!(!person_words.contains("1795804200000"), "{person_words}");
        let leo_full = door
            .full_record_text("person", &person_id)
            .unwrap_or_default();
        assert!(!leo_full.contains("1795804200000"), "{leo_full}");

        // #43: wiki links stripped from note cards and full_record_text.
        let notes_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "note".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("Flights".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(notes_res.cards.len(), 1);
        assert!(
            !notes_res.cards[0].subtitle.contains("[["),
            "{}",
            notes_res.cards[0].subtitle
        );
        assert!(notes_res.cards[0].subtitle.contains("Lisbon itinerary"));
        let full_note = door
            .full_record_text("note", &notes_res.cards[0].id)
            .unwrap_or_default();
        assert!(!full_note.contains("[["), "{full_note}");
        assert!(full_note.contains("Lisbon itinerary and Passport"));
    }

    #[test]
    fn chat_only_finds_money_rules_with_a_live_category() {
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let handle =
            crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db"))).unwrap();
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .unwrap();
        let add = |input, key| {
            handle.command("rule.add", &input, key).unwrap().output["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let visible = add(
            json!({"scope": "txn", "match_mode": "contains", "match_text": "Bistro", "category_id": "category:food.dining"}),
            "money",
        );
        for scope in ["note", "txn"] {
            add(
                json!({"scope": scope, "match_mode": "contains", "match_text": "Bistro", "action_json": {"tag": "lunch"}}),
                scope,
            );
        }
        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();
        let rows = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "rule".to_owned(),
                    ..Default::default()
                },
                &state,
                "UTC",
            )
            .unwrap();
        assert_eq!(rows.working_set.total_count, 1);
        assert_eq!(rows.cards[0].id, visible);
        let hits = door.resolve_mention("Bistro", &["rule"], &state);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity_id, visible);
    }

    #[test]
    fn person_notes_and_workout_participants_follow_live_commands() {
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let handle =
            crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db"))).unwrap();
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .unwrap();
        let person = handle
            .command(
                "person.add",
                &json!({"title": "Kai Reed", "notes": "Running club"}),
                "kai",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let workout = handle
            .command(
                "workout.add",
                &json!({"title": "Beach run", "kind": "run", "starts": "2026-12-15T07:00", "people": [person]}),
                "run",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();
        let matches = |kind: &str, field: &str, value: &str| {
            door.execute_scoped_query(
                &ReadPlan {
                    kind: kind.to_owned(),
                    filters: BTreeMap::from([(
                        field.to_owned(),
                        SlotValue::Text(value.to_owned()),
                    )]),
                    ..Default::default()
                },
                &state,
                "UTC",
            )
            .unwrap()
            .cards
            .into_iter()
            .map(|card| card.id)
            .collect::<Vec<_>>()
        };
        assert_eq!(
            matches("person", "notes", "Running club"),
            [person.as_str()]
        );
        assert_eq!(matches("person", "notes_null", "false"), [person.as_str()]);
        for who in ["Kai Reed", person.as_str()] {
            assert_eq!(matches("workout", "with_person", who), [workout.as_str()]);
        }
        assert!(matches("workout", "with_person", "Rin").is_empty());
        assert!(matches("workout", "with_person_null", "true").is_empty());
        let detail = || door.full_record_text("workout", &workout).unwrap();
        assert!(detail().contains("With: Kai Reed"));

        handle
            .command(
                "person.edit",
                &json!({"id": person, "notes": null}),
                "clear",
            )
            .unwrap();
        assert!(matches("person", "notes", "Running club").is_empty());
        assert!(matches("person", "notes_null", "false").is_empty());
        assert!(matches("person", "notes_null", "true").contains(&person));
        handle
            .command("entity.trash", &json!({"id": person}), "trash")
            .unwrap();
        for who in ["Kai Reed", person.as_str()] {
            assert!(matches("workout", "with_person", who).is_empty());
        }
        assert_eq!(
            matches("workout", "with_person_null", "true"),
            [workout.as_str()]
        );
        assert!(!detail().contains("Kai Reed"));
    }

    #[test]
    fn round8_person_snippet_workout_sort_and_daily_min_label() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Ana Díaz", "notes": "Landlord for flat" }),
                "seed-landlord",
            )
            .unwrap();
        handle
            .command(
                "measurement.add",
                &serde_json::json!({ "day": "2026-12-16", "metric": "steps", "value": 4300.0 }),
                "m-steps-16",
            )
            .unwrap();
        handle
            .command(
                "measurement.add",
                &serde_json::json!({ "day": "2026-12-17", "metric": "steps", "value": 9100.0 }),
                "m-steps-17",
            )
            .unwrap();
        handle
            .command(
                "workout.add",
                &serde_json::json!({
                    "title": "Short run",
                    "kind": "run",
                    "starts": "2026-12-15T07:00",
                    "moving_s": 1200,
                    "distance_m": 3000.0
                }),
                "wk-short",
            )
            .unwrap();
        handle
            .command(
                "workout.add",
                &serde_json::json!({
                    "title": "Long run",
                    "kind": "run",
                    "starts": "2026-12-16T07:00",
                    "moving_s": 3600,
                    "distance_m": 10000.0
                }),
                "wk-long",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = centraid_assist::state::SessionState::default();
        let hits = door.resolve_mention("landlord", &["person"], &state);
        assert!(
            hits.iter()
                .any(|h| h.kind == "person" && h.title == "Ana Díaz"),
            "expected landlord person hit: {hits:?}"
        );

        let wk_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "workout".to_owned(),
                    sort: Some("moving_s_desc".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(wk_res.cards.len(), 1);
        assert_eq!(wk_res.cards[0].title, "Long run");

        let df_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "measurement".to_owned(),
                    filters: BTreeMap::from([(
                        "metric".to_owned(),
                        SlotValue::Enum("steps".to_owned()),
                    )]),
                    aggregate: Some("min".to_owned()),
                    agg_field: Some("value".to_owned()),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let sum = df_res.summary.unwrap_or_default();
        assert!(!sum.starts_with("steps "), "unexpected metric label: {sum}");
        assert!(sum.contains("4,300 steps"), "{sum}");

        let (wk_qty, wk_receipt) = door
            .eval_binding(
                &ReadPlan {
                    kind: "workout".to_owned(),
                    sort: Some("moving_s_desc".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                Some("distance_m"),
                &state,
                "Asia/Kolkata",
            )
            .unwrap()
            .expect("workout distance binding");
        assert!(wk_receipt.contains("Long run"), "{wk_receipt}");
        let in_miles = wk_qty.in_unit(centraid_assist::math::DimUnit::Mi).unwrap();
        assert_eq!(in_miles.format_human(), "6.21 mi");

        let (steps_qty, _) = door
            .eval_binding(
                &ReadPlan {
                    kind: "measurement".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "metric".to_owned(),
                        SlotValue::Enum("steps".to_owned()),
                    )]),
                    aggregate: Some("min".to_owned()),
                    agg_field: Some("value".to_owned()),
                    page: None,
                    ..Default::default()
                },
                None,
                &state,
                "Asia/Kolkata",
            )
            .unwrap()
            .expect("steps min binding");
        assert_eq!(steps_qty.format_human(), "4,300 steps");
    }

    #[test]
    fn everyday_words_employers_and_weight_are_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let run = |action: &str, input: serde_json::Value, key: &str| {
            handle.command(action, &input, key).unwrap().output["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        let account = run(
            "account.add",
            serde_json::json!({"title": "Everyday", "type": "checking", "currency": "INR"}),
            "acc",
        );
        for (title, minor, category) in [
            ("Highway Stop", -340_000, "category:transport.fuel"),
            ("Corner Shop", -20_000, "category:food.groceries"),
            ("Apollo Pharmacy", -87_000, "category:health.care"),
            ("Gym", -199_900, "category:health.care"),
        ] {
            run(
                "txn.add",
                serde_json::json!({
                    "title": title, "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor), "posted_on": "2026-11-12",
                    "account_id": account, "category_id": category
                }),
                title,
            );
        }
        run(
            "person.add",
            serde_json::json!({"title": "Bea Okafor", "role": "Colleague", "org": "Brightwater"}),
            "bea",
        );
        for (at, value) in [
            ("2026-03-01T08:00:00Z", 73.1),
            ("2026-03-20T20:00:00Z", 72.4),
        ] {
            run(
                "measurement.add",
                serde_json::json!({"metric": "weight_kg", "at": at, "value": value}),
                at,
            );
        }

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();
        let ask = |kind: &str, filters: &[(&str, &str)], aggregate: Option<(&str, &str)>| {
            door.execute_scoped_query(
                &ReadPlan {
                    kind: kind.to_owned(),
                    filters: filters
                        .iter()
                        .map(|(k, v)| ((*k).to_owned(), SlotValue::Text((*v).to_owned())))
                        .collect(),
                    aggregate: aggregate.map(|(op, _)| op.to_owned()),
                    agg_field: aggregate.map(|(_, field)| field.to_owned()),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap()
        };
        let spent = |term: &str| {
            ask(
                "txn",
                &[
                    ("query", term),
                    ("flow", "out"),
                    ("posted_on", "2026-11-01..2026-11-30"),
                ],
                Some(("sum", "amount")),
            )
            .summary
            .unwrap()
        };

        let petrol = spent("Petrol");
        assert!(petrol.contains("3,400"), "{petrol}");
        assert!(petrol.contains("covers the Fuel category"), "{petrol}");
        let grocery = spent("Grocery Bill");
        assert!(grocery.contains("200"), "{grocery}");
        let medicine = spent("Medicine");
        assert!(medicine.contains("870"), "{medicine}");
        assert!(medicine.contains("covers pharmacies"), "{medicine}");
        let by_name = spent("Highway");
        assert!(!by_name.contains("Nothing matches"), "{by_name}");
        assert_eq!(spent("Decathlon"), "No matching amounts.");

        let listed = ask("txn", &[("query", "petrol")], None);
        assert_eq!(listed.cards.len(), 1);
        assert_eq!(listed.cards[0].title, "Highway Stop");
        assert!(listed.summary.unwrap().contains("Fuel category"));

        let (bound, receipt) = door
            .eval_binding(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([
                        ("query".to_owned(), SlotValue::Text("petrol".to_owned())),
                        (
                            "posted_on".to_owned(),
                            SlotValue::Text("2026-11-01..2026-11-30".to_owned()),
                        ),
                        ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                    ]),
                    aggregate: Some("sum".to_owned()),
                    agg_field: Some("amount".to_owned()),
                    ..Default::default()
                },
                None,
                &state,
                "Asia/Kolkata",
            )
            .unwrap()
            .expect("a petrol total");
        assert!(bound.format_human().contains("3,400"), "{receipt}");
        assert!(receipt.contains("Fuel category"), "{receipt}");

        let colleagues = ask("person", &[("query", "Brightwater")], None);
        assert_eq!(colleagues.cards.len(), 1);
        assert_eq!(colleagues.cards[0].title, "Bea Okafor");

        let weight = &[("metric", "weight_kg")];
        assert!(
            door.execute_scoped_query(
                &ReadPlan {
                    kind: "measurement".to_owned(),
                    filters: BTreeMap::from([(
                        "metric".to_owned(),
                        SlotValue::Text("weight_kg".to_owned())
                    )]),
                    aggregate: Some("sum".to_owned()),
                    agg_field: Some("value".to_owned()),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .is_err()
        );
        let low = ask("measurement", weight, Some(("min", "value")))
            .summary
            .unwrap();
        assert!(low.contains("72.4 kg"), "{low}");
        assert!(low.contains("21 Mar"), "{low}");
        let mean = ask("measurement", weight, Some(("avg", "value")))
            .summary
            .unwrap();
        assert!(mean.contains("72.75 kg"), "{mean}");
        let early = ask(
            "measurement",
            &[("metric", "weight_kg"), ("day", "2026-03-01..2026-03-07")],
            None,
        );
        assert_eq!(early.cards.len(), 1);
        assert!(early.cards[0].meta.contains("73.1 kg"));
        for (title, priority) in [("Water plants", 0), ("File taxes", 5), ("Renew visa", 1)] {
            run(
                "task.add",
                serde_json::json!({"title": title, "priority": priority}),
                title,
            );
        }
        let ranked = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "task".to_owned(),
                    sort: Some("priority_asc".to_owned()),
                    limit: Some(3),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let titles: Vec<_> = ranked.cards.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Renew visa", "File taxes", "Water plants"]);

        let shown = ask("measurement", &[("metric", "weight_kg")], None);
        assert_eq!(shown.cards.len(), 2);
        assert!(shown.cards[0].meta.contains("72.4 kg"), "{:?}", shown.cards);
    }

    #[test]
    fn oldest_photo_uses_effective_at_and_health_writes_apply() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();
        let h_new = "1".repeat(64);
        let h_old = "2".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({"hash": h_new, "size": 4}),
                "b1",
            )
            .unwrap();
        handle
            .command(
                "blob.stage",
                &serde_json::json!({"hash": h_old, "size": 4}),
                "b2",
            )
            .unwrap();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Newer capture inserted first",
                    "blob": h_new,
                    "media_type": "image/jpeg",
                    "taken_at": "2026-07-10T10:00:00Z"
                }),
                "p1",
            )
            .unwrap();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Oldest capture inserted second",
                    "blob": h_old,
                    "media_type": "image/jpeg",
                    "taken_at": "2025-01-05T10:00:00Z"
                }),
                "p2",
            )
            .unwrap();
        let oldest = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "photo".to_owned(),
                    sort: Some("taken_at_asc".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                &state,
                "UTC",
            )
            .unwrap();
        assert_eq!(oldest.cards.len(), 1);
        assert_eq!(oldest.cards[0].title, "Oldest capture inserted second");

        let wt_preview = door
            .dry_run_savepoint(
                &[ActCall {
                    op: "measurement.add".to_owned(),
                    slots: BTreeMap::from([
                        ("metric".to_owned(), SlotValue::Text("weight_kg".to_owned())),
                        ("value".to_owned(), SlotValue::Text("71.8".to_owned())),
                        (
                            "at".to_owned(),
                            SlotValue::Text("2026-12-23T06:00:00Z".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(wt_preview.proposal.ready, "{:?}", wt_preview.proposal);
        let wt_commit = door.commit_pending(&wt_preview.proposal, "UTC").unwrap();
        assert!(matches!(wt_commit, CommitOutcome::Applied { .. }));

        let steps_preview = door
            .dry_run_savepoint(
                &[ActCall {
                    op: "measurement.add".to_owned(),
                    slots: BTreeMap::from([
                        ("metric".to_owned(), SlotValue::Text("steps".to_owned())),
                        ("value".to_owned(), SlotValue::Text("8100".to_owned())),
                        (
                            "day".to_owned(),
                            SlotValue::Text("2026-12-23T06:00".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(steps_preview.proposal.ready, "{:?}", steps_preview.proposal);
        let steps_commit = door.commit_pending(&steps_preview.proposal, "UTC").unwrap();
        assert!(matches!(steps_commit, CommitOutcome::Applied { .. }));
    }

    #[test]
    fn vault_first_ground_matches_and_excludes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let run = |action: &str, input: serde_json::Value, key: &str| {
            let out = handle.command(action, &input, key).unwrap();
            out.output["id"]
                .as_str()
                .unwrap_or_else(|| panic!("{action} ({key}) failed: {out:?}"))
                .to_owned()
        };
        let account = run(
            "account.add",
            serde_json::json!({"title": "Primary", "type": "checking", "currency": "INR"}),
            "acc-p",
        );
        run(
            "txn.add",
            serde_json::json!({
                "title": "Nature's Basket",
                "amount": "2400.00", "flow": "out",
                "posted_on": "2026-11-10",
                "account_id": account,
                "category_id": "category:food.groceries"
            }),
            "nb-1",
        );
        run(
            "txn.add",
            serde_json::json!({
                "title": "Nature's Basket",
                "amount": "3000.00", "flow": "out",
                "posted_on": "2026-11-15",
                "account_id": account,
                "category_id": "category:food.groceries"
            }),
            "nb-2",
        );
        run(
            "txn.add",
            serde_json::json!({
                "title": "Rent",
                "amount": "32000.00", "flow": "out",
                "posted_on": "2026-11-01",
                "account_id": account,
                "category_id": "category:housing.rent"
            }),
            "rent-1",
        );
        run(
            "txn.add",
            serde_json::json!({
                "title": "Uber",
                "amount": "610.00", "flow": "out",
                "posted_on": "2026-11-18",
                "account_id": account,
                "category_id": "category:transport.transit"
            }),
            "uber-1",
        );
        run(
            "txn.add",
            serde_json::json!({
                "title": "Indian Oil",
                "amount": "3400.00", "flow": "out",
                "posted_on": "2026-11-14",
                "account_id": account,
                "category_id": "category:transport.fuel"
            }),
            "fuel-1",
        );
        run(
            "note.add",
            serde_json::json!({
                "title": "Plant care",
                "body": "Water the snake plant only when soil is dry. Average sleep note."
            }),
            "note-plant",
        );
        run(
            "task.add",
            serde_json::json!({"title": "Groceries checklist"}),
            "task-groc",
        );

        handle
            .with_vault(|vault| {
                vault.commit(|tx| {
                    let id = "00000000-0000-0000-0000-000000000099";
                    let raw = centraid_vault::id::parse_id_bytes(id)?;
                    tx.insert_entity(
                        id,
                        centraid_vault::model::Kind::LockerItem,
                        "SecretVaultTitle",
                        "2026-12-01T10:00:00.000Z",
                    )?;
                    tx.connection().execute(
                        "INSERT INTO locker_item (id, type) VALUES (?1, 'login')",
                        [raw.as_slice()],
                    )?;
                    let fid = "00000000-0000-0000-0000-000000000100";
                    let fraw = centraid_vault::id::parse_id_bytes(fid)?;
                    tx.connection().execute(
                        "INSERT INTO locker_item_field (id, item_id, item_type, label, kind, value_text, created_at, updated_at) \
                         VALUES (?1, ?2, 'login', 'Note', 'text', 'TopSecretPhrase99', 1764583200000, 1764583200000)",
                        centraid_vault::rusqlite::params![fraw.as_slice(), raw.as_slice()],
                    )?;
                    Ok(())
                })?;
                Ok(())
            })
            .expect("locker item seeded");

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();

        let nb_matches = door.ground_matches("Nature\u{2019}s Basket", &state, "Asia/Kolkata");
        let nb_txns: Vec<_> = nb_matches
            .iter()
            .filter(|m| m.kind == "txn" && m.title == "Nature's Basket")
            .collect();
        assert_eq!(nb_txns.len(), 1, "{nb_matches:?}");
        assert!(nb_txns[0].entity_id.is_empty(), "{nb_txns:?}");

        let plant_matches = door.ground_matches("snake plant", &state, "Asia/Kolkata");
        assert!(
            plant_matches
                .iter()
                .any(|m| m.kind == "note" && m.title == "Plant care"),
            "{plant_matches:?}"
        );

        let ubr_matches = door.ground_matches("ubr", &state, "Asia/Kolkata");
        assert!(
            ubr_matches.iter().any(|m| m.title == "Uber"),
            "{ubr_matches:?}"
        );

        let groc_matches = door.ground_matches("grocereis", &state, "Asia/Kolkata");
        assert!(
            groc_matches
                .iter()
                .any(|m| m.title.to_ascii_lowercase().contains("groceries")),
            "{groc_matches:?}"
        );

        let avg_matches = door.ground_matches("avrage slep", &state, "Asia/Kolkata");
        assert!(
            avg_matches.iter().any(|m| m.title == "Plant care"),
            "{avg_matches:?}"
        );

        for secret_query in ["SecretVaultTitle", "TopSecretPhrase99"] {
            let leaks = door.ground_matches(secret_query, &state, "Asia/Kolkata");
            assert!(
                leaks.iter().all(|m| !m.kind.starts_with("locker")
                    && !m.title.contains("SecretVaultTitle")
                    && !m.detail.contains("TopSecretPhrase99")),
                "{secret_query}: {leaks:?}"
            );
            assert!(leaks.is_empty(), "{secret_query}: {leaks:?}");
        }

        let apostrophe_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([
                        (
                            "query".to_owned(),
                            SlotValue::Text("Nature\u{2019}s Basket".to_owned()),
                        ),
                        ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                        (
                            "posted_on".to_owned(),
                            SlotValue::Text("2026-11-01..2026-11-30".to_owned()),
                        ),
                    ]),
                    aggregate: Some("sum".to_owned()),
                    agg_field: Some("amount".to_owned()),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert!(
            apostrophe_res
                .summary
                .as_deref()
                .unwrap_or_default()
                .contains("5,400"),
            "{apostrophe_res:?}"
        );

        let top_nov = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([
                        ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                        (
                            "posted_on".to_owned(),
                            SlotValue::Text("2026-11-01..2026-11-30".to_owned()),
                        ),
                    ]),
                    sort: Some("amount_desc".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(top_nov.cards[0].title, "Rent");

        let excl_q = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    exclude_queries: vec!["Rent".to_owned()],
                    filters: BTreeMap::from([
                        ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                        (
                            "posted_on".to_owned(),
                            SlotValue::Text("2026-11-01..2026-11-30".to_owned()),
                        ),
                    ]),
                    sort: Some("amount_desc".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(excl_q.cards[0].title, "Indian Oil");

        let rent_res = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([
                        ("query".to_owned(), SlotValue::Text("Rent".to_owned())),
                        (
                            "posted_on".to_owned(),
                            SlotValue::Text("2026-11-01..2026-11-30".to_owned()),
                        ),
                    ]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let rent_id = rent_res.cards[0].id.clone();

        let excl_id = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    exclude_ids: vec![rent_id],
                    filters: BTreeMap::from([
                        ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                        (
                            "posted_on".to_owned(),
                            SlotValue::Text("2026-11-01..2026-11-30".to_owned()),
                        ),
                    ]),
                    sort: Some("amount_desc".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(excl_id.cards[0].title, "Indian Oil");

        handle
            .with_vault(|vault| {
                Ok(vault.read(|conn| {
                    for (sql, param) in [
                        (
                            "EXPLAIN QUERY PLAN SELECT c.id, e.title FROM grouping c INDEXED BY grouping_by_kind \
                             JOIN entity e ON e.id = c.id WHERE c.kind = ?1 AND e.deleted_at IS NULL ORDER BY c.id ASC LIMIT 200",
                            Some("album"),
                        ),
                        (
                            "EXPLAIN QUERY PLAN SELECT e.id, e.title FROM entity e INDEXED BY entity_by_updated \
                             WHERE e.kind = ?1 AND e.deleted_at IS NULL ORDER BY e.updated_at DESC LIMIT 200",
                            Some("category"),
                        ),
                        (
                            "EXPLAIN QUERY PLAN SELECT e.id, e.title FROM entity e INDEXED BY entity_by_updated \
                             JOIN task t ON t.id = e.id WHERE e.kind = 'task' AND e.deleted_at IS NULL AND t.done_at IS NULL \
                             ORDER BY e.updated_at DESC LIMIT 100",
                            None,
                        ),
                        (
                            "EXPLAIN QUERY PLAN SELECT e.title, coalesce(p.locality, '') FROM entity e INDEXED BY entity_by_updated \
                             JOIN place p ON p.id = e.id WHERE e.kind = 'place' AND e.deleted_at IS NULL \
                             ORDER BY e.updated_at DESC LIMIT 200",
                            None,
                        ),
                    ] {
                        let mut stmt = conn.prepare(sql)?;
                        let rows = match param {
                            Some(p) => stmt
                                .query_map([p], |r| r.get::<_, String>(3))?
                                .collect::<Result<Vec<_>, _>>()?,
                            None => stmt
                                .query_map([], |r| r.get::<_, String>(3))?
                                .collect::<Result<Vec<_>, _>>()?,
                        };
                        let joined = rows.join(" | ");
                        assert!(!joined.contains("SCAN "), "scan in plan: {joined}");
                    }
                    Ok(())
                })?)
            })
            .expect("query plans indexed");
    }

    #[test]
    fn ground_matches_avoids_short_noise_and_grounds_photo_places() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "note.add",
                &serde_json::json!({"title": "A quiet start", "body": "Morning routine notes"}),
                "n-start",
            )
            .unwrap();
        handle
            .command(
                "note.add",
                &serde_json::json!({"title": "Cupboard list", "body": "Spare mugs"}),
                "n-cup",
            )
            .unwrap();
        handle
            .command(
                "account.add",
                &serde_json::json!({"title": "Primary", "type": "checking", "currency": "INR"}),
                "acc-1",
            )
            .unwrap();
        let acc_id = handle
            .command(
                "account.add",
                &serde_json::json!({"title": "Secondary", "type": "checking", "currency": "INR"}),
                "acc-2",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "title": "Uber",
                    "amount": "500.00", "flow": "out",
                    "posted_on": "2026-11-18",
                    "account_id": acc_id,
                    "category_id": "category:transport.transit"
                }),
                "tx-uber",
            )
            .unwrap();
        handle
            .command(
                "task.add",
                &serde_json::json!({"title": "Groceries checklist"}),
                "t-groc",
            )
            .unwrap();
        handle
            .command(
                "person.add",
                &serde_json::json!({"title": "Ana Diaz", "notes": "Lives in Goa near the beach"}),
                "p-ana",
            )
            .unwrap();
        let place_id = handle
            .command(
                "place.add",
                &serde_json::json!({"title": "Baga Beach"}),
                "pl-baga",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "place.locate",
                &serde_json::json!({"id": place_id, "locality": "Goa"}),
                "pl-baga-loc",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();

        let starred = door.ground_matches("starred notes", &state, "Asia/Kolkata");
        assert!(
            !starred.iter().any(|m| m.title == "A quiet start"),
            "{starred:?}"
        );

        let cub = door.ground_matches("cub", &state, "Asia/Kolkata");
        assert!(cub.is_empty(), "{cub:?}");

        let ubr = door.ground_matches("ubr", &state, "Asia/Kolkata");
        assert!(ubr.iter().any(|m| m.title == "Uber"), "{ubr:?}");

        let groc = door.ground_matches("grocereis", &state, "Asia/Kolkata");
        assert!(
            groc.iter()
                .any(|m| m.title.to_ascii_lowercase().contains("groceries")),
            "{groc:?}"
        );

        let goa = door.ground_matches("photos in Goa", &state, "Asia/Kolkata");
        assert!(!goa.is_empty(), "{goa:?}");
        assert_eq!(goa[0].kind, "place", "{goa:?}");
        assert_eq!(goa[0].title, "Goa", "{goa:?}");
        assert!(goa[0].entity_id.is_empty(), "{goa:?}");

        let baga = door.ground_matches("photos at Baga Beach", &state, "Asia/Kolkata");
        assert!(!baga.is_empty(), "{baga:?}");
        assert_eq!(baga[0].kind, "place", "{baga:?}");
        assert_eq!(baga[0].title, "Baga Beach", "{baga:?}");
        assert!(!baga[0].entity_id.is_empty(), "{baga:?}");
    }

    #[test]
    fn transactions_sort_by_posted_on_not_updated_at() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let acc_id = handle
            .command(
                "account.add",
                &serde_json::json!({"title": "Primary", "type": "checking", "currency": "INR"}),
                "acc-sort",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let older_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "title": "Truffles",
                    "amount": "1000.00", "flow": "out",
                    "posted_on": "2026-10-06",
                    "account_id": acc_id,
                    "category_id": "category:food.groceries"
                }),
                "tx-oct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "title": "Truffles",
                    "amount": "1200.00", "flow": "out",
                    "posted_on": "2026-11-24",
                    "account_id": acc_id,
                    "category_id": "category:food.groceries"
                }),
                "tx-nov",
            )
            .unwrap();
        handle
            .with_vault(|vault| {
                vault.commit(|tx| {
                    let raw = centraid_vault::id::parse_id_bytes(&older_id)?;
                    tx.connection().execute(
                        "UPDATE entity SET updated_at = updated_at + 60000 WHERE id = ?1",
                        [raw.as_slice()],
                    )?;
                    Ok(())
                })?;
                Ok(())
            })
            .unwrap();

        let door = handle.assist_door();
        let res = door
            .execute_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("Truffles".to_owned()),
                    )]),
                    ..Default::default()
                },
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(res.cards.len(), 2, "{:?}", res.cards);
        assert_eq!(res.cards[0].subtitle, "-₹1,200.00 · 2026-11-24");
        assert_eq!(res.cards[1].subtitle, "-₹1,000.00 · 2026-10-06");
        assert!(
            res.cards[0].meta.contains("24 Nov") || res.cards[0].subtitle.contains("24 Nov"),
            "{:?}",
            res.cards
        );
        assert!(
            res.cards[1].meta.contains("6 Oct") || res.cards[1].subtitle.contains("6 Oct"),
            "{:?}",
            res.cards
        );
    }

    #[test]
    fn wave1_places_depicts_nulls_org_and_trash_restore() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let person_id = handle
            .command(
                "person.add",
                &serde_json::json!({"title": "Kavya Menon"}),
                "p-kavya",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "person.add_org",
                &serde_json::json!({
                    "id": person_id,
                    "org": "Apollo Clinic",
                    "role": "Doctor"
                }),
                "po-apollo",
            )
            .unwrap();
        let place_id = handle
            .command(
                "place.add",
                &serde_json::json!({"title": "Cubbon Park"}),
                "pl-cubbon",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let blob_hash = "0".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({"hash": blob_hash, "size": 4}),
                "b-photo",
            )
            .unwrap();
        let photo_id = handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Park bench",
                    "blob": blob_hash,
                    "media_type": "image/jpeg",
                    "taken_at": "2026-12-10T10:00:00Z",
                    "place_id": place_id
                }),
                "ph-park",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "edge.add",
                &serde_json::json!({
                    "from": photo_id,
                    "rel": "depicts",
                    "to": person_id
                }),
                "e-depicts",
            )
            .unwrap();
        handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Morning walk",
                    "starts": "2026-12-12T07:00",
                    "ends": "2026-12-12T08:00",
                    "place_id": place_id
                }),
                "ev-park",
            )
            .unwrap();
        handle
            .command(
                "task.add",
                &serde_json::json!({"title": "Someday task"}),
                "t-nodue",
            )
            .unwrap();
        handle
            .command(
                "task.add",
                &serde_json::json!({"title": "Dated task", "due": "2026-12-20"}),
                "t-due",
            )
            .unwrap();
        let trashed_id = handle
            .command(
                "person.add",
                &serde_json::json!({"title": "Omar Siddiqui"}),
                "p-omar",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "entity.trash",
                &serde_json::json!({"id": trashed_id}),
                "trash-omar",
            )
            .unwrap();
        let locker_id = handle.with_vault(|v| Ok(v.ids().next())).unwrap();
        let lk_out = handle
            .command(
                "locker.add_item",
                &serde_json::json!({
                    "id": locker_id,
                    "title": "Secret Wifi",
                    "type": "login"
                }),
                "lk-wifi",
            )
            .unwrap();
        assert!(!lk_out.output.is_null(), "{lk_out:?}");
        handle
            .command(
                "entity.trash",
                &serde_json::json!({"id": locker_id}),
                "trash-lk",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();

        let people = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "person".to_owned(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("Apollo Clinic".to_owned()),
                    )]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert!(
            people
                .cards
                .iter()
                .any(|c| c.title == "Kavya Menon" && c.said.contains("Apollo Clinic")),
            "{:?}",
            people.cards
        );

        let ph_place = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "photo".to_owned(),
                    filters: BTreeMap::from([(
                        "place_id".to_owned(),
                        SlotValue::Text("Cubbon Park".to_owned()),
                    )]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(ph_place.cards.len(), 1, "{:?}", ph_place.cards);
        assert_eq!(ph_place.cards[0].title, "Park bench");

        let ph_person = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "photo".to_owned(),
                    filters: BTreeMap::from([(
                        "with_person".to_owned(),
                        SlotValue::Text(person_id.clone()),
                    )]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(ph_person.cards.len(), 1);

        let ph_unfiled = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "photo".to_owned(),
                    filters: BTreeMap::from([(
                        "album_id_null".to_owned(),
                        SlotValue::Text("true".to_owned()),
                    )]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(ph_unfiled.cards.len(), 1);

        let ev_place = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "event".to_owned(),
                    filters: BTreeMap::from([(
                        "place_id".to_owned(),
                        SlotValue::Text("Cubbon Park".to_owned()),
                    )]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(ev_place.cards.len(), 1);
        assert_eq!(ev_place.cards[0].title, "Morning walk");

        let due_null = door
            .execute_scoped_query(
                &ReadPlan {
                    kind: "task".to_owned(),
                    filters: BTreeMap::from([(
                        "due_null".to_owned(),
                        SlotValue::Text("true".to_owned()),
                    )]),
                    ..Default::default()
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(due_null.cards.len(), 1);
        assert_eq!(due_null.cards[0].title, "Someday task");

        let grounded = door.ground_matches("restore Omar from trash", &state, "Asia/Kolkata");
        assert!(
            grounded
                .iter()
                .any(|m| m.title == "Omar Siddiqui" && m.detail == "in Trash"),
            "{grounded:?}"
        );
        let lk_grounded =
            door.ground_matches("restore Secret Wifi from trash", &state, "Asia/Kolkata");
        assert!(
            !lk_grounded.iter().any(|m| m.title.contains("Secret")),
            "{lk_grounded:?}"
        );
        let hits = door.resolve_trashed_mention("Omar", &[]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity_id, trashed_id);
        let lk_hits = door.resolve_trashed_mention("Secret Wifi", &[]);
        assert!(lk_hits.is_empty(), "{lk_hits:?}");

        let preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.restore".to_owned(),
                    slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(trashed_id))]),
                }],
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(preview.steps[0].kind, "person", "{:?}", preview.steps);
    }

    #[test]
    fn wave1_round21_core_enrichments_and_person_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let now = centraid_vault::clock::parse_iso_ms("2026-12-26T10:00:00.000Z").unwrap();
        let handle = crate::Core::open(
            crate::CoreConfig::new(dir.path().join("vault.db")).with_clock(
                std::sync::Arc::new(centraid_vault::clock::FixedClock::at(now)),
                std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(
                    centraid_vault::clock::FixedClock::at(now),
                ))),
            ),
        )
        .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        let leo_id = handle
            .command(
                "person.add",
                &serde_json::json!({"title": "Leo Vance"}),
                "p-leo",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "person.add_date",
                &serde_json::json!({
                    "id": leo_id,
                    "kind": "birthday",
                    "date": "1992-01-04",
                    "label": "Birthday"
                }),
                "pd-leo",
            )
            .unwrap();
        let ana_id = handle
            .command(
                "person.add",
                &serde_json::json!({"title": "Ana Diaz"}),
                "p-ana",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "person.add_date",
                &serde_json::json!({
                    "id": ana_id,
                    "kind": "birthday",
                    "date": "1990-12-28",
                    "label": "Birthday"
                }),
                "pd-ana",
            )
            .unwrap();

        let door = handle.assist_door();
        let note_call = vec![ActCall {
            op: "person.add_note".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(centraid_assist::exec::Handle::Entity(leo_id.clone())),
                ),
                (
                    "title".to_owned(),
                    SlotValue::Text("Allergic to peanuts".to_owned()),
                ),
            ]),
        }];
        let preview = door.dry_run_savepoint(&note_call, "UTC").unwrap();
        assert_eq!(preview.proposal.op, "person.add_note");
        let proposal = centraid_assist::state::Proposal {
            id: "prop-note".to_owned(),
            op: "person.add_note".to_owned(),
            calls: note_call,
            summary_lines: preview.summary_lines,
            pre_images: BTreeMap::new(),
            destructive: false,
            ready: true,
            missing_slots: Vec::new(),
            fields: Vec::new(),
            editor_route: None,
        };
        door.commit_pending(&proposal, "UTC").unwrap();
        let leo_text = door.full_record_text("person", &leo_id).unwrap();
        assert!(leo_text.contains("Allergic to peanuts"), "{leo_text}");

        let ev_id = handle
            .command(
                "event.add",
                &serde_json::json!({
                    "title": "Trip planning",
                    "starts": "2026-12-30T18:00",
                    "ends": "2026-12-30T19:00"
                }),
                "ev-trip",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "event.add_guest",
                &serde_json::json!({
                    "id": ev_id,
                    "person_id": leo_id,
                    "name": "Leo Vance"
                }),
                "eg-leo",
            )
            .unwrap();
        let ev_text = door.full_record_text("event", &ev_id).unwrap();
        assert!(ev_text.contains("Guests: Leo Vance"), "{ev_text}");
        let ev_cards = door
            .execute_query(
                &ReadPlan {
                    kind: "event".to_owned(),
                    filters: BTreeMap::from([("id".to_owned(), SlotValue::Text(ev_id))]),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap()
            .cards;
        assert!(
            ev_cards[0].said.contains("with Leo Vance"),
            "{:?}",
            ev_cards[0]
        );

        let folder_id = handle
            .command(
                "container.add",
                &serde_json::json!({"kind": "folder", "title": "Insurance"}),
                "f-ins",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let bh = "a".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({"hash": bh, "size": 10}),
                "b-doc",
            )
            .unwrap();
        let doc_id = handle
            .command(
                "document.add",
                &serde_json::json!({
                    "title": "Policy PDF",
                    "blob": bh,
                    "media_type": "application/pdf",
                    "parent_id": folder_id
                }),
                "d-pol",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let doc_text = door.full_record_text("document", &doc_id).unwrap();
        assert!(doc_text.contains("Folder: Insurance"), "{doc_text}");
        let doc_cards = door
            .execute_query(
                &ReadPlan {
                    kind: "document".to_owned(),
                    filters: BTreeMap::from([("id".to_owned(), SlotValue::Text(doc_id))]),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap()
            .cards;
        assert!(
            doc_cards[0].said.contains("in Insurance"),
            "{:?}",
            doc_cards[0]
        );

        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({
                    "title": "Main Bank",
                    "type": "checking",
                    "currency": "INR"
                }),
                "a-main",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cat_id = handle
            .command(
                "category.add",
                &serde_json::json!({"title": "Eating out"}),
                "c-eat",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "budget.set",
                &serde_json::json!({
                    "category_id": cat_id,
                    "month": "2026-12",
                    "currency": "INR",
                    "amount": "14000.00"
                }),
                "b-eat",
            )
            .unwrap();
        for (idx, merchant) in ["Cafe One", "Cafe One", "Cafe Two"].into_iter().enumerate() {
            handle
                .command(
                    "txn.add",
                    &serde_json::json!({
                        "account_id": acct_id,
                        "title": merchant,
                        "amount": "1000.00", "flow": "out",
                        "posted_on": "2026-12-10",
                        "splits": [{"category_id": cat_id, "amount": "1000.00", "flow": "out"}]
                    }),
                    &format!("tx-{idx}"),
                )
                .unwrap();
        }
        let budget_cards = door
            .execute_query(
                &ReadPlan {
                    kind: "budget".to_owned(),
                    filters: BTreeMap::from([
                        (
                            "category_id".to_owned(),
                            SlotValue::Text("Eating out".to_owned()),
                        ),
                        ("month".to_owned(), SlotValue::Text("2026-12".to_owned())),
                    ]),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap()
            .cards;
        assert_eq!(budget_cards.len(), 1);
        assert!(
            budget_cards[0].said.contains("11,000.00 left of"),
            "{:?}",
            budget_cards[0]
        );

        let grouped = door
            .execute_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([(
                        "flow".to_owned(),
                        SlotValue::Enum("out".to_owned()),
                    )]),
                    aggregate: Some("count".to_owned()),
                    group_by: Some("title".to_owned()),
                    limit: Some(1),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(grouped.summary.as_deref(), Some("Cafe One: 2 visits"));

        let bdays = door
            .execute_query(
                &ReadPlan {
                    kind: "person".to_owned(),
                    sort: Some("birthday_asc".to_owned()),
                    limit: Some(2),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap()
            .cards;
        assert_eq!(bdays.len(), 2);
        assert_eq!(bdays[0].title, "Ana Diaz");
        assert_eq!(bdays[1].title, "Leo Vance");
    }

    #[test]
    fn format_metric_value_formats_km_distances() {
        assert_eq!(super::format_metric_value(5327.0, Some("m")), "5.33 km");
        assert_eq!(super::format_metric_value(5000.0, Some("m")), "5 km");
        assert_eq!(super::format_metric_value(5500.0, Some("m")), "5.5 km");
        assert_eq!(super::format_metric_value(800.0, Some("m")), "800 m");
        assert_eq!(super::format_metric_value(90.0, Some("min")), "1 hr 30 min");
    }

    #[test]
    fn grounding_and_mention_disambiguation_fixes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        handle
            .command(
                "container.add",
                &serde_json::json!({ "kind": "album", "title": "Walks" }),
                "gm-album",
            )
            .unwrap();
        let acc_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "Main", "type": "checking", "currency": "INR" }),
                "gm-acc",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acc_id,
                    "title": "Cash withdrawal ATM",
                    "amount": "2000.00", "flow": "out",
                    "posted_on": "2026-11-10"
                }),
                "gm-atm",
            )
            .unwrap();
        handle
            .command(
                "note.add",
                &serde_json::json!({ "title": "Packing list", "body": "Passport and charger" }),
                "gm-pack",
            )
            .unwrap();
        handle
            .command(
                "note.add",
                &serde_json::json!({ "title": "Old budget 2026", "body": "Draft numbers" }),
                "gm-budget",
            )
            .unwrap();
        for (title, key) in [
            ("Budget 2026", "gm-new-budget"),
            ("Old receipt", "gm-live-note"),
        ] {
            handle
                .command(
                    "note.add",
                    &serde_json::json!({ "title": title, "body": "Draft" }),
                    key,
                )
                .unwrap();
        }
        let trashed_id = handle
            .command(
                "note.add",
                &serde_json::json!({ "title": "Old receipt", "body": "Deleted earlier" }),
                "gm-trash-note",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "entity.trash",
                &serde_json::json!({ "id": trashed_id }),
                "gm-trash",
            )
            .unwrap();
        let hana_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Hana" }),
                "gm-hana",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "touch.add",
                &serde_json::json!({ "people": [hana_id], "kind": "call", "notes": "Packing tips" }),
                "gm-touch",
            )
            .unwrap();
        handle
            .command(
                "workout.add",
                &serde_json::json!({
                    "title": "Morning run",
                    "starts": "2026-12-26T07:00",
                    "moving_s": 1800,
                    "distance_m": 5000.0
                }),
                "gm-wk",
            )
            .unwrap();
        let h1 = "1".repeat(64);
        let h2 = "2".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({ "hash": h1, "size": 10 }),
                "gm-b1",
            )
            .unwrap();
        handle
            .command(
                "blob.stage",
                &serde_json::json!({ "hash": h2, "size": 10 }),
                "gm-b2",
            )
            .unwrap();
        let place_id = handle
            .command(
                "place.add",
                &serde_json::json!({ "title": "Cubbon Park" }),
                "gm-place",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Sunrise",
                    "blob": h1,
                    "media_type": "image/jpeg",
                    "taken_at": "2026-11-05T06:00:00Z",
                    "place_id": place_id
                }),
                "gm-p1",
            )
            .unwrap();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Sunrise",
                    "blob": h2,
                    "media_type": "image/jpeg",
                    "taken_at": "2026-12-01T06:00:00Z"
                }),
                "gm-p2",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();

        let walks = door.resolve_mention("Walks", &["album"], &state);
        assert!(
            walks
                .iter()
                .any(|h| h.kind == "album" && h.title == "Walks"),
            "{walks:?}"
        );

        let atm = door.resolve_mention("ATM withdrawal", &["txn"], &state);
        assert!(
            atm.iter().any(|h| h.title == "Cash withdrawal ATM"),
            "{atm:?}"
        );

        let wk_m = door.resolve_mention("Morning run", &["workout"], &state);
        assert!(
            wk_m.iter()
                .any(|h| h.title.contains("5 km") && h.title.contains("26 Dec")),
            "{wk_m:?}"
        );

        let ph_m = door.resolve_mention("Sunrise", &["photo"], &state);
        assert_eq!(ph_m.len(), 2, "{ph_m:?}");
        assert!(
            ph_m.iter().any(|h| h.title.contains("Cubbon Park")),
            "{ph_m:?}"
        );
        assert!(ph_m.iter().any(|h| h.title.contains("1 Dec")), "{ph_m:?}");

        let pack = door.ground_matches("open packing list", &state, "UTC");
        assert!(
            !pack.is_empty() && pack[0].title == "Packing list",
            "{pack:?}"
        );

        let budget = door.ground_matches("old budget 2026", &state, "UTC");
        assert!(
            budget.iter().any(|m| m.title == "Old budget 2026"),
            "{budget:?}"
        );

        let budget = door.ground_matches("open Budget 2026", &state, "UTC");
        assert_eq!(budget[0].title, "Budget 2026", "{budget:?}");
        let restore = door.ground_matches("restore Old receipt", &state, "UTC");
        assert_eq!(restore[0].entity_id, trashed_id, "{restore:?}");
        let open = door.ground_matches("open Old receipt", &state, "UTC");
        assert!(!open.iter().any(|m| m.entity_id == trashed_id), "{open:?}");

        let rubbish = door.ground_matches("check rubbish for old receipt", &state, "UTC");
        assert!(
            rubbish
                .iter()
                .any(|m| m.title == "Old receipt" && m.detail == "in Trash"),
            "{rubbish:?}"
        );

        let generic_call = door.ground_matches("call Mum", &state, "UTC");
        assert!(
            !generic_call.iter().any(|m| m.kind == "touch"),
            "{generic_call:?}"
        );

        let wk_g = door.ground_matches("morning run", &state, "UTC");
        assert!(
            wk_g.iter().any(|m| m.kind == "workout"
                && m.detail.contains("5 km")
                && m.detail.contains("26 Dec")),
            "{wk_g:?}"
        );

        let ph_g = door.ground_matches("sunrise", &state, "UTC");
        assert_eq!(
            ph_g.iter().filter(|m| m.kind == "photo").count(),
            2,
            "{ph_g:?}"
        );
        assert!(
            ph_g.iter().any(|m| m.title.contains("Cubbon Park")),
            "{ph_g:?}"
        );
    }

    #[test]
    fn plain_category_name_resolves_to_split_aware_sum() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        let acc_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "Main", "type": "checking", "currency": "INR" }),
                "sc-acc",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let shop_id = handle
            .command(
                "category.add",
                &serde_json::json!({ "title": "Boutique" }),
                "sc-shop",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let health_id = handle
            .command(
                "category.add",
                &serde_json::json!({ "title": "Clinic" }),
                "sc-health",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let today = jiff::Zoned::now().date().to_string();
        let txn_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acc_id,
                    "title": "Pharmacy & Mall",
                    "amount": "2899.00", "flow": "out",
                    "posted_on": today
                }),
                "sc-txn",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.split",
                &serde_json::json!({
                    "id": txn_id,
                    "splits": [
                        { "category_id": shop_id, "amount": "2000.00", "flow": "out"},
                        { "category_id": health_id, "amount": "899.00", "flow": "out"}
                    ]
                }),
                "sc-split",
            )
            .unwrap();

        let door = handle.assist_door();
        let res = door
            .execute_query(
                &ReadPlan {
                    kind: "txn".to_owned(),
                    filters: BTreeMap::from([(
                        "category_id".to_owned(),
                        SlotValue::Text("clinic".to_owned()),
                    )]),
                    aggregate: Some("sum".to_owned()),
                    agg_field: Some("amount".to_owned()),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        let summary = res.summary.unwrap_or_default();
        assert!(summary.contains("899"), "{summary}");
        assert!(!summary.contains("2,899"), "{summary}");
    }
}
