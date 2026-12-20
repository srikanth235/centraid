//! Executes a public chat predicate and its continuations in the same vault read transaction.
use centraid_assist::ground::{CeixHit, ScreenFocus};
use centraid_assist::state::EntityHandle;
use centraid_vault::rusqlite::OptionalExtension;
use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::exec::{Handle, QueryCall, SlotValue};
use centraid_assist::math::{Decimal, DimUnit, Quantity};
use centraid_assist::result::{CARD_CAP, Card};
use centraid_assist::state::{SessionState, WORKING_SET_ID_CAP, WorkingSet};
use centraid_assist::turn::QueryResult;
use centraid_domain::apps::{calendar, docs, entity, health, money, reminders};
use centraid_domain::chat::ChatKind;
use centraid_domain::chat_query::{self as compile, Aggregate, AggregateShape, Bind};
use centraid_domain::read::{Args, Read, door::run_on};

use centraid_vault::rusqlite::{Connection, params_from_iter, types::Value};

pub(super) fn minor_value(number: &str, exponent: u8) -> Result<i64, String> {
    compile::minor_value(number, exponent).map_err(|e| e.0)
}

fn one<R: 'static>(conn: &Connection, read: &Read<R>, args: &Args) -> Result<Option<R>, String> {
    run_on(conn, read, args)
        .map(|answer| answer.rows.into_iter().next())
        .map_err(|e| e.to_string())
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
    fn compiled(&self) -> Result<compile::Predicate, String> {
        if self.omitted.len() > WORKING_SET_ID_CAP {
            return Err("This search is too complex. Start a new search.".into());
        }
        Ok(compile::Predicate {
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
                .map(Self::compiled)
                .collect::<Result<_, _>>()?,
        })
    }
}
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
struct Predicate {
    kind: String,
    fields: Vec<Filter>,
    omitted: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only: Option<Vec<String>>,
    except: Vec<Self>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Filter {
    name: String,
    value: String,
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

fn read_predicate(set: &WorkingSet) -> Result<Predicate, String> {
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
    query: &QueryCall,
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
            if matches!(name.as_str(), "sort" | "limit" | "field" | "group_by") {
                continue;
            }
            if name == "id" {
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
                        .ok_or("That record is no longer available.")?;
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
    }
    Ok((p, base))
}

struct Hit {
    at: Boundary,
    card: Card,
}

fn within_one_edit(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let min_len = ab.len().min(bb.len());
    if min_len < 3 || ab[0] != bb[0] {
        return false;
    }
    let diff = ab.len().abs_diff(bb.len());
    if diff > 1 || (min_len == 3 && diff == 0) {
        return false;
    }
    let (mut i, mut j, mut edits) = (0usize, 0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        if ab[i] == bb[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if ab.len() == bb.len() {
                if i + 1 < ab.len() && ab[i + 1] == bb[j] && ab[i] == bb[j + 1] {
                    i += 2;
                    j += 2;
                } else {
                    i += 1;
                    j += 1;
                }
            } else if ab.len() > bb.len() {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    if i < ab.len() || j < bb.len() {
        edits += 1;
    }
    edits == 1
}

fn typo_fallback_query(
    conn: &Connection,
    q: &QueryCall,
    state: &SessionState,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<Option<QueryResult>, String> {
    if q.aggregate.is_some() || q.within.is_some() || !matches!(q.page, None | Some(0)) {
        return Ok(None);
    }
    let Some(SlotValue::Text(raw_q)) = q.filters.get("query") else {
        return Ok(None);
    };
    let Ok(kind) = catalog(&q.kind) else {
        return Ok(None);
    };
    let normalized = compile::normalize_query_text(kind, raw_q).to_ascii_lowercase();
    if !normalized.is_ascii() {
        return Ok(None);
    }
    let tokens: Vec<&str> = normalized
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| {
            t.len() >= 3
                && !matches!(
                    *t,
                    "the" | "and" | "for" | "with" | "from" | "about" | "this" | "that" | "into"
                )
        })
        .collect();
    if tokens.is_empty() || tokens.len() > 4 {
        return Ok(None);
    }
    let mut probe = q.clone();
    probe.filters.remove("query");
    probe.page = Some(0);
    let Ok(broad) = query_rows(conn, &probe, state, tz, twelve, now_ms) else {
        return Ok(None);
    };
    let check_title = |title: &str| -> Option<String> {
        let title_words: Vec<String> = title
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| w.len() >= 3)
            .map(str::to_ascii_lowercase)
            .collect();
        let mut corrected_tokens = Vec::with_capacity(tokens.len());
        let mut any_fuzzy = false;
        for tok in &tokens {
            if let Some(exact) = title_words.iter().find(|w| w.as_str() == *tok) {
                corrected_tokens.push(exact.clone());
            } else if let Some(fuzzy) = title_words.iter().find(|w| within_one_edit(tok, w)) {
                corrected_tokens.push(fuzzy.clone());
                any_fuzzy = true;
            } else {
                return None;
            }
        }
        any_fuzzy.then(|| corrected_tokens.join(" "))
    };
    let mut matched_query: Option<String> = None;
    for card in &broad.cards {
        if let Some(cq) = check_title(&card.title) {
            matched_query = Some(cq);
            break;
        }
    }
    if matched_query.is_none() {
        for id in broad
            .working_set
            .entity_ids
            .iter()
            .skip(broad.cards.len())
            .take(58)
        {
            if let Ok(id_str) = centraid_vault::id::format_id_bytes(id)
                && let Ok(Some(card)) = trusted_card(conn, &q.kind, &id_str)
                && let Some(cq) = check_title(&card.title)
            {
                matched_query = Some(cq);
                break;
            }
        }
    }
    let Some(corrected) = matched_query else {
        return Ok(None);
    };
    let mut retry = q.clone();
    retry
        .filters
        .insert("query".to_owned(), SlotValue::Text(corrected));
    let res = query_rows(conn, &retry, state, tz, twelve, now_ms)?;
    Ok((res.working_set.total_count > 0).then_some(res))
}

pub(super) fn run(
    conn: &Connection,
    q: &QueryCall,
    state: &SessionState,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<QueryResult, String> {
    if !conn.is_autocommit() {
        let result = query_rows(conn, q, state, tz, twelve, now_ms)?;
        if result.working_set.total_count == 0
            && let Some(fallback) = typo_fallback_query(conn, q, state, tz, twelve, now_ms)?
        {
            return Ok(fallback);
        }
        return Ok(result);
    }
    let transaction = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut result = query_rows(&transaction, q, state, tz, twelve, now_ms)?;
    if result.working_set.total_count == 0
        && let Some(fallback) = typo_fallback_query(&transaction, q, state, tz, twelve, now_ms)?
    {
        result = fallback;
    }
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

pub(super) fn eval_binding(
    conn: &Connection,
    q: &QueryCall,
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

fn eval_binding_tx(
    conn: &Connection,
    q: &QueryCall,
    select_col: Option<&str>,
    state: &SessionState,
    tz: &str,
    now_ms: i64,
) -> Result<Option<(Quantity, String)>, String> {
    let (mut pred, _base) = prepare(q, state, tz)?;
    let kind = catalog(&pred.kind)?;
    if kind.id == "person"
        && pred
            .fields
            .iter()
            .any(|f| f.name == "due_reconnect" && f.value == "true")
    {
        let ids = overdue_reconnect_ids(conn, tz, now_ms)?;
        pred.fields.retain(|f| f.name != "due_reconnect");
        pred.only = Some(ids);
    }
    let matched = compile::matched(&pred.compiled()?).map_err(|e| e.0)?;
    let metric_name = pred
        .fields
        .iter()
        .find(|f| f.name == "metric")
        .map(|f| f.value.as_str());
    let metric_unit = metric_name.and_then(|m| match m {
        "sleep_min" => Some("min"),
        "steps" => Some("steps"),
        "resting_hr_bpm" => Some("bpm"),
        "active_cal" => Some("kcal"),
        "weight_kg" => Some("kg"),
        _ => None,
    });
    let is_outflow = kind.id == "transaction"
        && pred
            .fields
            .iter()
            .any(|f| f.name == "flow" && f.value == "outflow");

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
        let field_name = match q.filters.get("field").map(literal).transpose()? {
            Some(f) => f,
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
            AggregateShape::PerCurrency => {
                let rows = stmt
                    .query_map(params_from_iter(&args), |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?))
                    })
                    .map_err(|e| e.to_string())?;
                let mut found: Vec<(String, i64)> = Vec::new();
                for row in rows {
                    let (code, v) = row.map_err(|e| e.to_string())?;
                    let mut minor = match v {
                        Value::Integer(i) => i,
                        Value::Real(x) => x.round() as i64,
                        _ => continue,
                    };
                    if is_outflow && minor < 0 {
                        minor = minor.saturating_abs();
                    }
                    found.push((code, minor));
                }
                match found.len() {
                    0 => Ok(None),
                    1 => {
                        let (code, minor) = found.remove(0);
                        let exp = u32::from(centraid_domain::money::minor_units(&code));
                        let qty = Quantity::Money {
                            amount: Decimal::from_minor(minor, exp),
                            currency: code,
                        };
                        Ok(Some((qty.clone(), qty.format_human())))
                    }
                    _ => Err(
                        "Cannot combine multiple currencies in a single formula binding.".into(),
                    ),
                }
            }
            AggregateShape::PerRow { mean } => {
                let rows = stmt
                    .query_map(params_from_iter(&args), |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?))
                    })
                    .map_err(|e| e.to_string())?;
                let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
                for row in rows {
                    let (code, v) = row.map_err(|e| e.to_string())?;
                    let minor = match v {
                        Value::Integer(i) => i,
                        Value::Real(x) => x.round() as i64,
                        _ => continue,
                    };
                    let entry = totals.entry(code).or_default();
                    entry.0 = entry.0.saturating_add(minor);
                    entry.1 += 1;
                }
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
                    _ => Err(
                        "Cannot combine multiple currencies in a single formula binding.".into(),
                    ),
                }
            }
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
                    let mut minor = match val {
                        Value::Integer(i) => i,
                        Value::Real(x) => x.round() as i64,
                        _ => 0,
                    };
                    if minor < 0 {
                        minor = minor.saturating_abs();
                    }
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
            AggregateShape::PerAccount { .. } => Ok(None),
        };
    }

    let Some(col) = select_col else {
        return Ok(None);
    };
    let sort_override = q
        .filters
        .get("sort")
        .and_then(|v| literal(v).ok())
        .and_then(|s| match s.as_str() {
            "newest" => Some(compile::Sort::NewestFirst),
            "oldest" => Some(compile::Sort::OldestFirst),
            "amount_desc" => Some(compile::Sort::AmountDesc),
            "amount_asc" => Some(compile::Sort::AmountAsc),
            "value_desc" => Some(compile::Sort::ValueDesc),
            "value_asc" => Some(compile::Sort::ValueAsc),
            "moving_desc" => Some(compile::Sort::MovingDesc),
            "moving_asc" => Some(compile::Sort::MovingAsc),
            "distance_desc" => Some(compile::Sort::DistanceDesc),
            "distance_asc" => Some(compile::Sort::DistanceAsc),
            "due_asc" => Some(compile::Sort::DueAsc),
            "due_desc" => Some(compile::Sort::DueDesc),
            _ => None,
        });
    let sort = sort_override.unwrap_or_else(|| {
        if matched.prefers_oldest_first() {
            compile::Sort::OldestFirst
        } else {
            compile::Sort::NewestFirst
        }
    });
    let page = if matches!(
        sort,
        compile::Sort::AmountDesc
            | compile::Sort::AmountAsc
            | compile::Sort::ValueDesc
            | compile::Sort::ValueAsc
            | compile::Sort::MovingDesc
            | compile::Sort::MovingAsc
            | compile::Sort::DistanceDesc
            | compile::Sort::DistanceAsc
            | compile::Sort::DueAsc
            | compile::Sort::DueDesc
    ) {
        matched.ranked(sort, 1).map_err(|e| e.0)?
    } else {
        matched.page(None, sort, 1).map_err(|e| e.0)?
    };
    let row = conn
        .prepare_cached(&page.sql)
        .map_err(|e| e.to_string())?
        .query_row(params_from_iter(values(&page.binds)), |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(2)?))
        })
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((id, title)) = row else {
        return Ok(None);
    };
    let id_str = if compile::key_is_id(kind) {
        centraid_vault::id::format_id_bytes(&id).unwrap_or_default()
    } else {
        String::from_utf8_lossy(&id).into_owned()
    };
    let qty = match (kind.id, col) {
        ("document", "expires") => {
            let Some(doc) = one(conn, &docs::BY_ID, &Args::new().text("id", &id_str))? else {
                return Ok(None);
            };
            let Some(raw_date) = doc.expires_on.as_deref() else {
                return Ok(None);
            };
            Quantity::date_from_prefix(raw_date)
        }
        ("task", "due") => {
            let Some(task) = one(conn, &reminders::BY_ID, &Args::new().text("id", &id_str))? else {
                return Ok(None);
            };
            let Some(raw_date) = task.due.as_deref() else {
                return Ok(None);
            };
            Quantity::date_from_prefix(raw_date)
        }
        ("event", "starts") => {
            let Some(ev) = one(conn, &calendar::BY_ID, &Args::new().text("id", &id_str))? else {
                return Ok(None);
            };
            Quantity::date_from_prefix(&ev.starts)
        }
        ("workout", "start") => {
            let Some(w) = one(
                conn,
                &health::WORKOUT_BY_ID,
                &Args::new().text("id", &id_str),
            )?
            else {
                return Ok(None);
            };
            Quantity::date_from_prefix(&w.starts)
        }
        ("workout", "distance") => {
            let Some(w) = one(
                conn,
                &health::WORKOUT_BY_ID,
                &Args::new().text("id", &id_str),
            )?
            else {
                return Ok(None);
            };
            let Some(dist) = w.distance_m.and_then(Decimal::from_f64) else {
                return Ok(None);
            };
            Some(Quantity::Physical {
                value: dist,
                unit: DimUnit::M,
            })
        }
        ("workout", "moving") => {
            let Some(w) = one(
                conn,
                &health::WORKOUT_BY_ID,
                &Args::new().text("id", &id_str),
            )?
            else {
                return Ok(None);
            };
            w.moving_s.map(|s| Quantity::Physical {
                value: Decimal::from_i64(s),
                unit: DimUnit::S,
            })
        }
        ("transaction", "amount") => {
            let Some(txn) = one(conn, &money::TXN_BY_ID, &Args::new().text("id", &id_str))? else {
                return Ok(None);
            };
            let minor = if is_outflow && txn.amount_minor < 0 {
                txn.amount_minor.saturating_abs()
            } else {
                txn.amount_minor
            };
            let exp = u32::from(centraid_domain::money::minor_units(&txn.currency));
            Some(Quantity::Money {
                amount: Decimal::from_minor(minor, exp),
                currency: txn.currency,
            })
        }
        ("daily_figure", "value") => {
            let Some(reading) = one(
                conn,
                &health::READING_BY_ID,
                &Args::new().text("id", &id_str),
            )?
            else {
                return Ok(None);
            };
            let dec = Decimal::from_f64(reading.value).ok_or("Reading value out of range.")?;
            let unit = match reading.metric.as_str() {
                "sleep_min" => Some("min"),
                "steps" => Some("steps"),
                "resting_hr_bpm" => Some("bpm"),
                "active_cal" => Some("kcal"),
                "weight_kg" => Some("kg"),
                _ => None,
            };
            Some(quantity_from_unit(dec, unit))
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
            let mut minor = if mean {
                (sum as f64 / rows as f64).round() as i64
            } else {
                sum
            };
            if abs_outflow && minor < 0 {
                minor = minor.saturating_abs();
            }
            let exponent = u32::from(centraid_domain::money::minor_units(&code));
            centraid_domain::money::format(
                &centraid_domain::money::Amount::new(minor, &code, exponent),
                "en",
            )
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
                format!("{} {}", req.total, matched.kind().plural)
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
        AggregateShape::PerCurrency => {
            let rows = stmt
                .query_map(params_from_iter(&args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?))
                })
                .map_err(|e| e.to_string())?;
            let mut amounts = Vec::new();
            for row in rows {
                let (code, v) = row.map_err(|e| e.to_string())?;
                let mut minor = match v {
                    Value::Integer(i) => i,
                    Value::Real(x) => x.round() as i64,
                    _ => continue,
                };
                if is_outflow && minor < 0 {
                    minor = minor.saturating_abs();
                }
                let exponent = u32::from(centraid_domain::money::minor_units(&code));
                amounts.push(centraid_domain::money::format(
                    &centraid_domain::money::Amount::new(minor, &code, exponent),
                    "en",
                ));
            }
            Ok((
                if amounts.is_empty() {
                    "No matching amounts.".into()
                } else {
                    amounts.join(", ")
                },
                None,
            ))
        }
        AggregateShape::PerAccount { accounts, mean } => {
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
                let mut with = args.clone();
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
            Ok((sum_per_currency(totals, mean, is_outflow), None))
        }
        AggregateShape::PerRow { mean } => {
            let rows = stmt
                .query_map(params_from_iter(&args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?))
                })
                .map_err(|e| e.to_string())?;
            let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
            for row in rows {
                let (code, v) = row.map_err(|e| e.to_string())?;
                let minor = match v {
                    Value::Integer(i) => i,
                    Value::Real(x) => x.round() as i64,
                    _ => continue,
                };
                let entry = totals.entry(code).or_default();
                entry.0 = entry.0.saturating_add(minor);
                entry.1 += 1;
            }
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
                    |v| {
                        if effective_unit == Some("min")
                            && v >= 60.0
                            && let Some(dur) =
                                super::said::Said::human_duration_s((v * 60.0).round() as i64)
                        {
                            return dur;
                        }
                        format!(
                            "{} {}",
                            super::said::Said::format_number_clean(v),
                            effective_unit.unwrap_or("")
                        )
                        .trim_end()
                        .to_owned()
                    },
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
                let mut minor = match val {
                    Value::Integer(i) => i,
                    Value::Real(x) => x.round() as i64,
                    _ => 0,
                };
                if minor < 0 {
                    minor = minor.saturating_abs();
                }
                let exponent = u32::from(centraid_domain::money::minor_units(&code));
                centraid_domain::money::format(
                    &centraid_domain::money::Amount::new(minor, &code, exponent),
                    "en",
                )
            } else {
                let v = match val {
                    Value::Integer(i) => i as f64,
                    Value::Real(x) => x,
                    _ => 0.0,
                };
                let effective_unit = unit.or(metric_unit);
                if effective_unit == Some("min")
                    && v >= 60.0
                    && let Some(dur) =
                        super::said::Said::human_duration_s((v * 60.0).round() as i64)
                {
                    dur
                } else {
                    format!(
                        "{} {}",
                        super::said::Said::format_number_clean(v),
                        effective_unit.unwrap_or("")
                    )
                    .trim_end()
                    .to_owned()
                }
            };
            let id_str = if compile::key_is_id(kind) {
                centraid_vault::id::format_id_bytes(&raw_id).unwrap_or_default()
            } else {
                String::from_utf8_lossy(&raw_id).into_owned()
            };
            let card = if !id_str.is_empty() && compile::key_is_id(kind) {
                trusted_card(conn, kind.id, &id_str).ok().flatten()
            } else {
                None
            };
            let display_title = if kind.id == "daily_figure" {
                said.and_then(|s| s.day_label(&title)).unwrap_or(title)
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
    let base = Args::new()
        .int("now", now_ms)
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
                if person.last_touch.as_ref().is_none_or(|held| at > *held) {
                    person.last_touch = Some(at);
                }
            }
            let at = person.last_touch.as_deref().unwrap_or(&person.created_at);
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
    q: &QueryCall,
    state: &SessionState,
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<QueryResult, String> {
    let (mut pred, base) = prepare(q, state, tz)?;
    let kind = catalog(&pred.kind)?;
    if kind.id == "person"
        && pred
            .fields
            .iter()
            .any(|f| f.name == "due_reconnect" && f.value == "true")
    {
        let ids = overdue_reconnect_ids(conn, tz, now_ms)?;
        pred.fields.retain(|f| f.name != "due_reconnect");
        pred.only = Some(ids);
    }
    if kind.id == "event"
        && q.filters
            .get("sort")
            .and_then(|v| literal(v).ok())
            .as_deref()
            == Some("upcoming")
        && !pred.fields.iter().any(|f| f.name == "upcoming")
    {
        let zone =
            centraid_vault::time::zone::FireZone::named(if tz.is_empty() { "UTC" } else { tz })
                .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
                .map_err(|e| e.to_string())?;
        let now_wall = centraid_domain::civil::civil_minute(zone.zoned_parts(now_ms));
        pred.fields.push(Filter {
            name: "upcoming".to_owned(),
            value: now_wall,
            zone: tz.to_owned(),
        });
    }
    let mut matched = compile::matched(&pred.compiled()?).map_err(|e| e.0)?;
    let count = matched.count(WORKING_SET_ID_CAP + 1);
    let count: i64 = conn
        .query_row(&count.sql, params_from_iter(values(&count.binds)), |row| {
            row.get(0)
        })
        .map_err(|e| e.to_string())?;
    let mut total = u64::try_from(count).map_err(|e| e.to_string())?;
    let mut set = WorkingSet {
        handle: String::new(),
        kind: kind.id.into(),
        predicate: serde_json::to_string(&pred).map_err(|e| e.to_string())?,
        sort: "updated_at DESC, id DESC".into(),
        total_count: total,
        cursor: None,
        entity_ids: Vec::new(),
    };
    let mut empty_filter_summary = if total == 0 {
        unknown_taxonomy_summary(conn, kind.id, &pred)
    } else {
        None
    };
    if total == 0
        && empty_filter_summary.is_some()
        && kind.id == "transaction"
        && pred.fields.iter().any(|f| f.name == "category")
        && !pred.fields.iter().any(|f| f.name == "query")
    {
        let mut fallback_pred = pred.clone();
        for f in &mut fallback_pred.fields {
            if f.name == "category" {
                f.name = "query".to_owned();
            }
        }
        if let Ok(compiled) = fallback_pred.compiled()
            && let Ok(fb_matched) = compile::matched(&compiled)
        {
            let fb_count_q = fb_matched.count(WORKING_SET_ID_CAP + 1);
            if let Ok(fb_count) = conn.query_row(
                &fb_count_q.sql,
                params_from_iter(values(&fb_count_q.binds)),
                |row| row.get::<_, i64>(0),
            ) && let Ok(fb_total) = u64::try_from(fb_count)
                && fb_total > 0
            {
                pred = fallback_pred;
                matched = fb_matched;
                total = fb_total;
                set.predicate = serde_json::to_string(&pred).map_err(|e| e.to_string())?;
                set.total_count = total;
                empty_filter_summary = None;
            }
        }
    }
    if let Some(op) = &q.aggregate {
        if kind.id == "account" && op != "count" {
            let (summary, cards) = aggregate_account_balances(conn, &matched, op)?;
            let mut current = base.cloned().unwrap_or(set);
            current.total_count = total;
            return Ok(QueryResult {
                working_set: current,
                cards,
                has_more: false,
                next_page_count: None,
                summary: Some(summary),
            });
        }
        let group_by = q.filters.get("group_by").and_then(|v| literal(v).ok());
        if let Some(group_col) = group_by.as_deref()
            && matches!(group_col, "category" | "account" | "title")
            && kind.id == "transaction"
            && op == "sum"
        {
            let compiled = matched.grouped_txn_sum(group_col, 20).map_err(|e| e.0)?;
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
                let minor = match v {
                    Value::Integer(i) => i,
                    Value::Real(x) => x.round() as i64,
                    _ => continue,
                };
                let exponent = u32::from(centraid_domain::money::minor_units(&code));
                let formatted = centraid_domain::money::format(
                    &centraid_domain::money::Amount::new(minor, &code, exponent),
                    "en",
                );
                lines.push(format!("{cat}: {formatted}"));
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
                summary: Some(summary),
            });
        }
        let field_name = q.filters.get("field").map(literal).transpose()?;
        let metric_unit = pred
            .fields
            .iter()
            .find(|f| f.name == "metric")
            .and_then(|f| match f.value.as_str() {
                "sleep_min" => Some("min"),
                "steps" => Some("steps"),
                "resting_hr_bpm" => Some("bpm"),
                "active_cal" => Some("kcal"),
                "weight_kg" => Some("kg"),
                _ => None,
            });
        let is_outflow = kind.id == "transaction"
            && pred
                .fields
                .iter()
                .any(|f| f.name == "flow" && f.value == "outflow");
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
            fetch_page_cards(
                conn,
                &matched,
                kind,
                &mut current,
                PageSlice {
                    after: None,
                    back: false,
                    limit: CARD_CAP,
                    sort_override: None,
                },
                said.as_ref(),
            )?
        } else {
            (vec![], false, None)
        };
        return Ok(QueryResult {
            working_set: current,
            cards,
            has_more,
            next_page_count,
            summary: Some(summary),
        });
    }
    let paging = q.kind == "page";
    if let Some(set0) = base.filter(|_| paging) {
        set.handle.clone_from(&set0.handle);
        set.cursor.clone_from(&set0.cursor);
    }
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
    let explicit_limit = q
        .filters
        .get("limit")
        .and_then(|v| literal(v).ok())
        .and_then(|s| s.parse::<f64>().ok())
        .map(|n| (n.round() as usize).clamp(1, 20));
    let sort_override = q
        .filters
        .get("sort")
        .and_then(|v| literal(v).ok())
        .and_then(|s| match s.as_str() {
            "newest" => Some(compile::Sort::NewestFirst),
            "oldest" => Some(compile::Sort::OldestFirst),
            "amount_desc" => Some(compile::Sort::AmountDesc),
            "amount_asc" => Some(compile::Sort::AmountAsc),
            "value_desc" => Some(compile::Sort::ValueDesc),
            "value_asc" => Some(compile::Sort::ValueAsc),
            "moving_desc" => Some(compile::Sort::MovingDesc),
            "moving_asc" => Some(compile::Sort::MovingAsc),
            "distance_desc" => Some(compile::Sort::DistanceDesc),
            "distance_asc" => Some(compile::Sort::DistanceAsc),
            "due_asc" => Some(compile::Sort::DueAsc),
            "due_desc" => Some(compile::Sort::DueDesc),
            _ => None,
        });
    let limit = if let Some(lim) = explicit_limit {
        lim
    } else if paging {
        q.page.map_or(CARD_CAP, |n| n as usize).clamp(1, CARD_CAP)
    } else {
        CARD_CAP
    };
    let prior = if paging {
        Some(
            serde_json::from_str::<Window>(
                base.and_then(|s| s.cursor.as_deref())
                    .ok_or("This result set has no page to continue.")?,
            )
            .map_err(|_| "Invalid saved cursor")?,
        )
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
    let said = super::said::Said::new(tz, twelve, now_ms);
    let (cards, mut has_more, mut next_page_count) = fetch_page_cards(
        conn,
        &matched,
        kind,
        &mut set,
        PageSlice {
            after: after.as_ref(),
            back,
            limit,
            sort_override,
        },
        said.as_ref(),
    )?;
    if explicit_limit.is_some() {
        has_more = false;
        next_page_count = None;
    }
    Ok(QueryResult {
        working_set: set,
        cards,
        has_more,
        next_page_count,
        summary: empty_filter_summary,
    })
}

struct PageSlice<'a> {
    after: Option<&'a compile::Boundary>,
    back: bool,
    limit: usize,
    sort_override: Option<compile::Sort>,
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
    let sort = if let Some(s) = sort_override {
        s
    } else if matched.prefers_oldest_first() {
        if back {
            compile::Sort::NewestFirst
        } else {
            compile::Sort::OldestFirst
        }
    } else if back {
        compile::Sort::OldestFirst
    } else {
        compile::Sort::NewestFirst
    };
    let page = if matches!(
        sort,
        compile::Sort::AmountDesc
            | compile::Sort::AmountAsc
            | compile::Sort::ValueDesc
            | compile::Sort::ValueAsc
            | compile::Sort::MovingDesc
            | compile::Sort::MovingAsc
            | compile::Sort::DistanceDesc
            | compile::Sort::DistanceAsc
            | compile::Sort::DueAsc
            | compile::Sort::DueDesc
    ) {
        matched.ranked(sort, limit).map_err(|e| e.0)?
    } else {
        matched
            .page(after, sort, limit + CARD_CAP)
            .map_err(|e| e.0)?
    };
    let mut stmt = conn.prepare_cached(&page.sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(values(&page.binds)), |row| {
            let id: Vec<u8> = row.get(0)?;
            let stamp = match row.get::<_, Value>(1)? {
                Value::Integer(i) => compile::Stamp::Int(i),
                Value::Text(t) => compile::Stamp::Text(t),
                _ => return Err(centraid_vault::rusqlite::Error::InvalidQuery),
            };
            let raw_title: String = row.get(2)?;
            let fact = row.get::<_, Option<String>>(3)?.unwrap_or_default();
            let (title, words) = if kind.id == "daily_figure" {
                (
                    super::said::Said::human_metric_title(&raw_title),
                    said.as_ref()
                        .map(|s| s.daily_figure(&raw_title, &fact))
                        .unwrap_or_default(),
                )
            } else {
                (
                    raw_title,
                    said.as_ref()
                        .map(|s| s.of(kind.id, &fact))
                        .unwrap_or_default(),
                )
            };
            let meta = if kind.id == "note" {
                String::new()
            } else {
                compact_meta(&words)
            };
            let subtitle = if kind.id == "note" {
                strip_wiki_links(&fact)
            } else {
                fact
            };
            let id_str = if compile::key_is_id(kind) {
                centraid_vault::id::format_id_bytes(&id).unwrap_or_default()
            } else {
                String::from_utf8_lossy(&id).into_owned()
            };
            Ok(Hit {
                at: Boundary {
                    stamp,
                    key: hex::encode(&id),
                },
                card: Card::new(kind.app, kind.id, id_str, title)
                    .subtitle(subtitle)
                    .meta(meta)
                    .said(words),
            })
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
    if let (Some(first), Some(last)) = (hits.first(), hits.last()) {
        set.cursor = Some(
            serde_json::to_string(&Window {
                first: first.at.clone(),
                last: last.at.clone(),
            })
            .map_err(|e| e.to_string())?,
        );
    }
    let has_more = if back { !hits.is_empty() } else { extra };
    let cards = hits.into_iter().map(|h| h.card).collect();
    Ok((cards, has_more, next_page_count))
}

fn compact_meta(words: &str) -> String {
    let trimmed = words.trim();
    if trimmed.chars().count() <= 80 {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(79).collect();
        out.push('…');
        out
    }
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

fn strip_wiki_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        if let Some(close) = after.find("]]") {
            let inner = &after[..close];
            let shown = inner.split_once('|').map_or(inner, |(_, label)| label);
            out.push_str(shown);
            rest = &after[close + 2..];
        } else {
            out.push_str("[[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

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
        .map(|n| bounded_text(&strip_wiki_links(&n.body), 4000))),
        "document" => Ok(one(
            conn,
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", id),
        )?
        .and_then(|d| {
            let body = d.body_text.unwrap_or_default();
            let trimmed = body.trim();
            (!trimmed.is_empty()).then(|| bounded_text(trimmed, 4000))
        })),
        "event" => Ok(one(
            conn,
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", id),
        )?
        .map(|e| {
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
            if let Some(rule) = e.rule.as_deref().filter(|s| !s.trim().is_empty()) {
                let r = super::said::Said::human_rule(rule).unwrap_or_else(|| rule.to_owned());
                lines.push(format!("Repeats: {r}"));
            }
            if let Some(desc) = e.description.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Description: {desc}"));
            }
            bounded_text(&lines.join("\n"), 4000)
        })),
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
                &Args::new().text("id", id),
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
            if let Some(last) = p.last_touch.as_deref().filter(|s| !s.trim().is_empty()) {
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
            Ok(Some(bounded_text(&lines.join("\n"), 4000)))
        }
        _ => Ok(None),
    }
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
    if kind_id == "transaction"
        && let Some(cat) = pred.fields.iter().find(|f| f.name == "category")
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

fn aggregate_account_balances(
    conn: &Connection,
    matched: &compile::Matched,
    op: &str,
) -> Result<(String, Vec<Card>), String> {
    let Some(ids_q) = matched.ids(WORKING_SET_ID_CAP) else {
        return Ok(("No matching accounts.".to_owned(), Vec::new()));
    };
    let mut stmt = conn.prepare_cached(&ids_q.sql).map_err(|e| e.to_string())?;
    let raw_ids: Vec<[u8; 16]> = stmt
        .query_map(params_from_iter(values(&ids_q.binds)), |r| {
            r.get::<_, [u8; 16]>(0)
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;

    let mut entries = Vec::new();
    for raw_id in raw_ids {
        let Ok(id_str) = centraid_vault::id::format_id_bytes(&raw_id) else {
            continue;
        };
        let Some(acc) = one(
            conn,
            &centraid_domain::apps::money::ACCOUNT_BY_ID,
            &Args::new().text("id", &id_str),
        )?
        else {
            continue;
        };
        let opened = acc.opening_on.clone().unwrap_or_default();
        let since_open = one(
            conn,
            &centraid_domain::apps::money::ACCOUNT_BALANCE,
            &Args::new()
                .text("account", &acc.id)
                .text("after_day", &opened),
        )?
        .map_or(0, |b| b.total_minor);
        let balance = acc.opening_minor.saturating_add(since_open);
        let exponent = u32::from(centraid_domain::money::minor_units(&acc.currency));
        let formatted = centraid_domain::money::format(
            &centraid_domain::money::Amount::new(balance, &acc.currency, exponent),
            "en",
        );
        let card = trusted_card(conn, "account", &acc.id)?
            .unwrap_or_else(|| Card::new("money", "account", &acc.id, &acc.title))
            .meta(formatted.clone());
        entries.push((acc, balance, formatted, card));
    }
    if entries.is_empty() {
        return Ok(("No matching accounts.".to_owned(), Vec::new()));
    }
    match op {
        "min" | "max" => {
            let best = if op == "min" {
                entries.into_iter().min_by_key(|(_, b, _, _)| *b)
            } else {
                entries.into_iter().max_by_key(|(_, b, _, _)| *b)
            };
            let Some((acc, _, formatted, card)) = best else {
                return Ok(("No matching accounts.".to_owned(), Vec::new()));
            };
            Ok((format!("{} ({formatted})", acc.title), vec![card]))
        }
        _ => {
            let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
            let mut cards = Vec::new();
            for (acc, bal, _, card) in entries {
                let entry = totals.entry(acc.currency).or_default();
                entry.0 = entry.0.saturating_add(bal);
                entry.1 += 1;
                if cards.len() < CARD_CAP {
                    cards.push(card);
                }
            }
            let summary = sum_per_currency(totals, op == "avg", false);
            Ok((summary, cards))
        }
    }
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
        "task" | "list" => &centraid_domain::apps::reminders::TRASH,
        "note" | "notebook" => &centraid_domain::apps::notes::TRASH,
        "document" | "folder" => &centraid_domain::apps::docs::TRASH,
        "event" | "calendar" => &centraid_domain::apps::calendar::TRASH,
        "person" => &centraid_domain::apps::people::TRASH,
        "photo" | "album" | "place" => &centraid_domain::apps::photos::TRASH,
        "account" | "transaction" => &centraid_domain::apps::money::TRASH,
        "workout" | "daily_figure" => &centraid_domain::apps::health::TRASH,
        _ => return Ok(None),
    };
    let ans = run_on(conn, trash_read, &Args::new()).map_err(|e| e.to_string())?;
    for row in ans.rows {
        let title_low = row.title.trim().to_ascii_lowercase();
        if !title_low.is_empty()
            && (row.kind == k.entity || row.kind == k.id)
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
    name: &str,
    id: &str,
) -> Result<Option<Card>, String> {
    let key = row_key(catalog(name)?, id)?;
    let (kind, card) = compile::card(name, key).map_err(|e| e.0)?;
    conn.prepare_cached(&card.sql)
        .map_err(|e| e.to_string())?
        .query_row(params_from_iter(values(&card.binds)), |r| {
            Ok(Card::new(kind.app, kind.id, id, r.get::<_, String>(0)?)
                .subtitle(r.get::<_, Option<String>>(1)?.unwrap_or_default()))
        })
        .optional()
        .map_err(|e| e.to_string())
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
    let Ok(k) = catalog(&kind) else {
        return Ok(None);
    };
    Ok(Some(EntityHandle {
        kind: k.id.into(),
        entity_id: id.into(),
        title,
        handle: String::new(),
        exact: false,
        last_committed: false,
        deleted: false,
    }))
}

fn kind_prior_targets(word: &str) -> &'static [&'static str] {
    match word {
        "appointment" | "appointments" | "meeting" | "meetings" | "event" | "events"
        | "calendar" => &["event"],
        "reminder" | "reminders" | "task" | "tasks" | "todo" | "todos" => &["task"],
        "note" | "notes" | "journal" | "diary" => &["note"],
        "document" | "documents" | "doc" | "docs" | "pdf" | "scan" | "file" | "receipt" => {
            &["document"]
        }
        "list" | "lists" => &["list", "note"],
        "person" | "people" | "contact" | "contacts" => &["person"],
        "photo" | "photos" | "picture" | "pictures" | "pic" | "pics" => &["photo"],
        "workout" | "workouts" => &["workout"],
        "account" | "accounts" => &["account"],
        _ => &[],
    }
}

pub(super) fn ground(
    conn: &Connection,
    vault: &centraid_vault::Vault,
    text: &str,
    state: &SessionState,
    focused: &str,
    visible: &[String],
) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
    use centraid_search::{Principal, Search, SearchRequest, SqliteDoor};
    let scope = state.scope_app.as_deref();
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
    let kinds = centraid_vault::index::SEARCHABLE
        .iter()
        .map(|k| k.as_str())
        .filter(|s| catalog(s).is_ok())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut hits = Vec::new();
    if !kinds.is_empty() {
        let search = SqliteDoor::open(conn, vault.words()).map_err(|e| e.to_string())?;
        let mut seen = BTreeSet::new();
        let lower_text = text.to_lowercase();
        const FUNCTION_WORDS: &[&str] = &[
            "the",
            "and",
            "for",
            "from",
            "with",
            "into",
            "onto",
            "over",
            "under",
            "about",
            "this",
            "that",
            "these",
            "those",
            "what",
            "when",
            "where",
            "who",
            "how",
            "why",
            "which",
            "are",
            "was",
            "were",
            "been",
            "have",
            "has",
            "had",
            "does",
            "did",
            "will",
            "would",
            "can",
            "could",
            "should",
            "may",
            "might",
            "you",
            "your",
            "our",
            "his",
            "her",
            "their",
            "they",
            "them",
            "there",
            "here",
            "all",
            "some",
            "any",
            "more",
            "show",
            "find",
            "get",
            "tell",
            "give",
            "make",
            "create",
            "add",
            "delete",
            "remove",
            "trash",
            "cancel",
            "move",
            "edit",
            "change",
            "open",
            "please",
            "today",
            "tomorrow",
            "yesterday",
            "week",
            "month",
            "year",
            "due",
            "overdue",
            "open",
            "done",
            "completed",
            "cancelled",
            "canceled",
            "free",
            "busy",
            "spent",
            "paid",
            "schedule",
            "book",
            "remind",
            "remember",
            "steps",
            "sleep",
            "slept",
            "resting",
            "heart",
            "rate",
            "weight",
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
            "kal",
            "every",
            "next",
            "last",
            "morning",
            "evening",
            "night",
            "afternoon",
            "already",
            "just",
            "really",
            "actually",
            "still",
            "also",
            "plus",
            "same",
            "time",
            "call",
            "check",
            "put",
            "list",
            "keep",
            "want",
            "need",
            "like",
            "back",
            "first",
            "second",
            "third",
            "thing",
            "things",
            "one",
            "ones",
            "rid",
            "push",
            "set",
            "log",
            "to",
            "on",
            "in",
            "at",
            "by",
            "of",
            "is",
            "am",
            "pm",
            "do",
            "be",
            "go",
            "me",
            "my",
            "it",
            "up",
            "no",
            "or",
            "as",
            "so",
            "we",
            "us",
            "if",
            "an",
            "he",
            "anything",
            "something",
            "nothing",
            "weekend",
            "weekends",
            "weekday",
            "weekdays",
            "past",
            "upcoming",
            "busy",
            "available",
            "minutes",
            "minute",
            "mins",
            "hours",
            "hour",
            "hrs",
        ];
        let is_clock_or_small_num = |w: &str| {
            let b = w.as_bytes();
            if b.len() <= 2 && b.iter().all(u8::is_ascii_digit) {
                return true;
            }
            (b.len() == 3 || b.len() == 4)
                && b[..b.len() - 2].iter().all(u8::is_ascii_digit)
                && (w.ends_with("am") || w.ends_with("pm"))
        };
        let raw_words: Vec<String> = centraid_ontology::text::search_words(text)
            .into_iter()
            .filter(|w| {
                (w.chars().count() >= centraid_search::MIN_WORD_LETTERS
                    || w.chars().any(centraid_ontology::text::segmented))
                    && !FUNCTION_WORDS.contains(&w.as_str())
                    && !is_clock_or_small_num(w)
            })
            .take(16)
            .collect();
        let mut priors: Vec<&'static str> = Vec::new();
        for w in &raw_words {
            for &target in kind_prior_targets(w) {
                if !priors.contains(&target) {
                    priors.push(target);
                }
            }
        }
        let non_kind_words: Vec<String> = raw_words
            .iter()
            .filter(|w| kind_prior_targets(w).is_empty())
            .cloned()
            .collect();
        let content_words = if non_kind_words.is_empty() && !priors.is_empty() {
            Vec::new()
        } else if non_kind_words.is_empty() {
            raw_words
        } else {
            non_kind_words
        };
        let mut fts_terms = Vec::new();
        for w in &content_words {
            if !fts_terms.contains(w) {
                fts_terms.push(w.clone());
            }
            let stem = stem_en(w);
            if stem.len() >= 3 && stem != w.as_str() {
                let s = stem.to_owned();
                if !fts_terms.contains(&s) {
                    fts_terms.push(s);
                }
            }
        }
        let query = fts_terms.join(" ");
        if !query.is_empty() {
            let request = SearchRequest::across(kinds.clone(), &query, 80).any_words();
            let answer = match search.query(&Principal::Owner, &request) {
                Ok(a) => Some(a),
                Err(centraid_search::SearchError::NoSearchableWords { .. }) => None,
                Err(e) => return Err(e.to_string()),
            };
            let candidates = answer
                .as_ref()
                .and_then(|a| a.targets())
                .unwrap_or_default();

            struct ScoredCandidate<'a> {
                target: &'a centraid_search::Target,
                kind_id: String,
                exact: bool,
                kind_match: bool,
                content_hits: usize,
                coverage_pct: usize,
                scope_match: bool,
                orig_idx: usize,
            }

            let mut scored: Vec<ScoredCandidate<'_>> = Vec::new();
            for (orig_idx, t) in candidates
                .iter()
                .filter(|t| !t.in_earlier_version)
                .enumerate()
            {
                let Ok(cat_kind) = catalog(&t.entity) else {
                    continue;
                };
                let title_lower = t.title.to_lowercase();
                let exact =
                    !title_lower.is_empty() && contains_whole_phrase(&lower_text, &title_lower);
                let is_segmented = t.title.chars().any(centraid_ontology::text::segmented);
                let title_words: Vec<String> =
                    centraid_ontology::text::search_index_words(&t.title)
                        .into_iter()
                        .filter(|w| !FUNCTION_WORDS.contains(&w.as_str()))
                        .collect();
                let matched_title_words: Vec<&String> = content_words
                    .iter()
                    .filter(|w| title_words.iter().any(|tw| stems_match(tw, w)))
                    .collect();
                let content_hits = matched_title_words.len();
                let max_matched_len = matched_title_words
                    .iter()
                    .map(|w| w.chars().count())
                    .max()
                    .unwrap_or(0);
                let kind_match = !priors.is_empty() && priors.contains(&cat_kind.id);
                let coverage_pct = if title_words.is_empty() {
                    0
                } else {
                    (content_hits * 100) / title_words.len()
                };
                let exact_long_enough = exact
                    && (t.title.chars().count() >= 3 || cat_kind.id == "person" || is_segmented);
                let title_admitted = exact_long_enough
                    || content_hits >= 2
                    || (content_hits == 1
                        && (title_words.len() == 1
                            || kind_match
                            || cat_kind.id == "person"
                            || (content_hits * 2 >= title_words.len()
                                && (content_words.len() <= 2 || max_matched_len >= 5))));
                let snippet_admitted = if !title_admitted
                    && (content_words.len() >= 2
                        || (cat_kind.id == "person" && !content_words.is_empty()))
                {
                    let snip_words: Vec<String> =
                        centraid_ontology::text::search_index_words(&t.snippet)
                            .into_iter()
                            .filter(|w| !FUNCTION_WORDS.contains(&w.as_str()))
                            .collect();
                    let matched_words = content_words
                        .iter()
                        .filter(|w| snip_words.iter().any(|sw| stems_match(sw, w)))
                        .collect::<BTreeSet<_>>()
                        .len();
                    let min_hits = if cat_kind.id == "person" { 1 } else { 2 };
                    matched_words >= min_hits
                        && (cat_kind.id == "person" || kind_match || priors.is_empty())
                } else {
                    false
                };
                if !title_admitted && !snippet_admitted {
                    continue;
                }
                scored.push(ScoredCandidate {
                    target: t,
                    kind_id: cat_kind.id.into(),
                    exact,
                    kind_match,
                    content_hits,
                    coverage_pct,
                    scope_match: scope == Some(cat_kind.app),
                    orig_idx,
                });
            }

            // If a single-word exact hit shares its kind and keyword with another admitted hit
            // (e.g. done task "Passport" vs open task "Renew passport"), don't let exact=true
            // mask the sibling from ambiguity grouping.
            for idx in 0..scored.len() {
                if !scored[idx].exact {
                    continue;
                }
                let kind_i = scored[idx].kind_id.as_str();
                let title_i = scored[idx].target.title.to_lowercase();
                if title_i.split_whitespace().count() == 1
                    && scored.iter().enumerate().any(|(j, other)| {
                        j != idx
                            && other.kind_id == kind_i
                            && contains_whole_phrase(&other.target.title.to_lowercase(), &title_i)
                    })
                {
                    scored[idx].exact = false;
                }
            }

            scored.sort_by(|a, b| {
                b.kind_match
                    .cmp(&a.kind_match)
                    .then_with(|| b.exact.cmp(&a.exact))
                    .then_with(|| b.content_hits.cmp(&a.content_hits))
                    .then_with(|| b.coverage_pct.cmp(&a.coverage_pct))
                    .then_with(|| b.scope_match.cmp(&a.scope_match))
                    .then_with(|| a.orig_idx.cmp(&b.orig_idx))
            });

            for item in scored {
                if !seen.insert(item.target.id.clone())
                    || hits.iter().any(|e: &CeixHit| e.entity_id == item.target.id)
                {
                    continue;
                }
                hits.push(CeixHit {
                    kind: item.kind_id,
                    entity_id: item.target.id.clone(),
                    title: item.target.title.clone(),
                    exact: item.exact,
                });
                if hits.len() == 8 {
                    break;
                }
            }
        }
    }
    if let Some(app) = scope {
        hits.sort_by_key(|hit| !catalog(&hit.kind).is_ok_and(|kind| kind.app == app));
    }
    let used = focus.app.is_some() || focus.entity.is_some() || !focus.visible_cards.is_empty();
    Ok((hits, used.then_some(focus)))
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

fn stem_en(word: &str) -> &str {
    if !word.is_ascii() || word.len() < 4 {
        return word;
    }
    if let Some(base) = word.strip_suffix("ing")
        && base.len() >= 3
    {
        let b = base.as_bytes();
        if b.len() >= 4
            && b[b.len() - 1] == b[b.len() - 2]
            && matches!(
                b[b.len() - 1],
                b'b' | b'd' | b'g' | b'm' | b'n' | b'p' | b'r' | b't'
            )
        {
            return &base[..base.len() - 1];
        }
        return base;
    }
    if let Some(base) = word.strip_suffix("ed")
        && base.len() >= 3
    {
        return base;
    }
    if let Some(base) = word.strip_suffix("es")
        && base.len() >= 3
        && (base.ends_with('s')
            || base.ends_with('x')
            || base.ends_with("ch")
            || base.ends_with("sh"))
    {
        return base;
    }
    if let Some(base) = word.strip_suffix('s')
        && !base.ends_with('s')
        && base.len() >= 3
    {
        return base;
    }
    word
}

fn stems_match(a: &str, b: &str) -> bool {
    a == b || stem_en(a) == stem_en(b)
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
            let q = QueryCall {
                kind: source.kind.clone(),
                within: Some(Handle::Set(h.clone())),
                exclude: vec![],
                filters: BTreeMap::new(),
                page: None,
                aggregate: None,
            };
            Ok(run(conn, &q, state, tz, twelve, now_ms)?.cards)
        }
        Handle::Entity(h) => {
            let ent = state
                .salience_ring
                .iter()
                .find(|e| e.handle == *h && !e.deleted)
                .ok_or("That item is no longer available.")?;
            trusted_card(conn, &ent.kind, &ent.entity_id)?
                .map(|c| vec![c])
                .ok_or_else(|| "That item is unavailable.".into())
        }
        _ => Err("Choose an item or a search result.".into()),
    }
}

#[cfg(test)]
mod tests {
    use centraid_assist::exec::{ActCall, QueryCall, SlotValue};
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
            op: "note.create".to_owned(),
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
                (
                    "amount_minor".to_owned(),
                    SlotValue::Text("24.00 USD".to_owned()),
                ),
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
                &QueryCall {
                    kind: "transaction".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category".to_owned(),
                        SlotValue::Text("restaurant".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                },
                "UTC",
            )
            .unwrap();
        let q_cat_pl = door
            .execute_query(
                &QueryCall {
                    kind: "transaction".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category".to_owned(),
                        SlotValue::Text("restaurants".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(q_cat_sg.cards.len(), 1);
        assert_eq!(q_cat_sg.cards, q_cat_pl.cards);

        let q1 = door
            .execute_query(
                &QueryCall {
                    kind: "note".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("interview prep notes".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
                },
                "UTC",
            )
            .unwrap();
        let q2 = door
            .execute_query(
                &QueryCall {
                    kind: "note".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("interview prep".to_owned()),
                    )]),
                    aggregate: None,
                    page: Some(0),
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
            let query = QueryCall {
                kind: "task".to_owned(),
                within: None,
                exclude: Vec::new(),
                filters: BTreeMap::from([("id".to_owned(), SlotValue::HandleList(ids))]),
                aggregate: None,
                page: None,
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
            |query: QueryCall, state: &SessionState| {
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
            QueryCall {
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
            },
            &state,
        );
        let said: Vec<_> = first.cards.iter().map(|c| c.said.as_str()).collect();
        assert_eq!(said[..2], ["due today at 10:00", "due yesterday"]);
        let mut titles: Vec<_> = first.cards.iter().map(|c| c.title.clone()).collect();
        let total = first.working_set.total_count;
        let set = state.register_working_set(first.working_set);
        let second = ask(
            QueryCall {
                kind: "page".to_owned(),
                within: Some(Handle::Set(set)),
                exclude: Vec::new(),
                filters: BTreeMap::new(),
                aggregate: None,
                page: None,
            },
            &state,
        );
        titles.extend(second.cards.iter().map(|c| c.title.clone()));
        assert_eq!(titles, days[..7]);
        let starters = handle
            .with_vault(|vault| {
                Ok(vault
                    .read(|conn| Ok(crate::assist::starters::starters(conn, NOW, "UTC", false)))?)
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
                "note.create",
                &serde_json::json!({ "title": "Weekend ideas", "body": "Hike or museum" }),
                "seed-note-weekend",
            )
            .expect("note weekend");
        handle
            .command(
                "note.create",
                &serde_json::json!({ "title": "Garden ideas", "body": "Plant tomatoes" }),
                "seed-note-garden",
            )
            .expect("note garden");

        let door = handle.assist_door();
        let count_res = door
            .execute_query(
                &QueryCall {
                    kind: "task".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "status".to_owned(),
                        SlotValue::Enum("open".to_owned()),
                    )]),
                    aggregate: Some("count".to_owned()),
                    page: None,
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(count_res.summary.as_deref(), Some("7 tasks"));
        assert_eq!(count_res.cards.len(), CARD_CAP);
        assert!(count_res.has_more);
        assert_eq!(count_res.working_set.total_count, 7);

        let state = SessionState::default();
        for chat_ask in [
            "Hi there",
            "Tell me a short joke",
            "Explain photosynthesis in detail",
            "Translate good morning into Spanish",
            "I spent 200 rupees on lunch today",
        ] {
            let (hits, _) = door.grounding(chat_ask, &state).unwrap();
            assert!(
                hits.is_empty(),
                "expected zero distractors for {chat_ask:?}, got {hits:?}"
            );
        }

        let (garden_hits, _) = door.grounding("Star Garden ideas", &state).unwrap();
        assert!(
            garden_hits
                .iter()
                .any(|h| h.title == "Garden ideas" && h.exact),
            "expected exact Garden ideas hit, got {garden_hits:?}"
        );
        let (milk_hits, _) = door.grounding("Delete Buy milk", &state).unwrap();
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
                "event.propose",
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
                "event.propose",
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
                "workout.log",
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
                "measurement.log",
                &serde_json::json!({"day": "2026-12-15", "metric": "sleep_min", "value": 435.0}),
                "m-sleep",
            )
            .unwrap();
        handle
            .command(
                "measurement.log",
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
                &QueryCall {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "start".to_owned(),
                        SlotValue::Text("2026-12-15".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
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
                &QueryCall {
                    kind: "workout".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: None,
                },
                "Asia/Kolkata",
            )
            .unwrap();
        assert!(w_res.cards[0].meta.contains("30 min"));

        let doc_res = door
            .execute_query(
                &QueryCall {
                    kind: "document".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: None,
                },
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(doc_res.cards[0].meta, "PDF");

        let df_res = door
            .execute_query(
                &QueryCall {
                    kind: "daily_figure".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: None,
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
                &QueryCall {
                    kind: "photo".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("Goa".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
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
                "event.propose",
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
        let (hits, _) = door
            .grounding(
                "Move my dentist appointment to Friday at 4 pm",
                &centraid_assist::state::SessionState::default(),
            )
            .unwrap();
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
                    "amount_minor": -245000,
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
                    "amount_minor": -184000,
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
                    "amount_minor": -99900,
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
                    "amount_minor": -2500000,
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
                    "amount_minor": 2500000,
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
        let sum_query = QueryCall {
            kind: "transaction".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([
                ("flow".to_owned(), SlotValue::Enum("outflow".to_owned())),
                ("posted".to_owned(), SlotValue::Text("2026-12".to_owned())),
                ("field".to_owned(), SlotValue::Text("amount".to_owned())),
            ]),
            aggregate: Some("sum".to_owned()),
            page: None,
        };
        let sum_res = door.execute_query(&sum_query, "Asia/Kolkata").unwrap();
        let sum_text = sum_res.summary.as_deref().unwrap_or("");
        assert!(
            sum_text.contains("₹4,290.00"),
            "chat spending sum must equal Home CASHFLOW_WINDOW (429,000 minor), got: {sum_text}"
        );

        let max_query = QueryCall {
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
                "event.propose",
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
                "event.propose",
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
                "note.create",
                &serde_json::json!({
                    "title": "Packing list",
                    "body": "- [ ] Rain jacket\n- [ ] Sunglasses"
                }),
                "seed-packing",
            )
            .unwrap();
        handle
            .command(
                "note.create",
                &serde_json::json!({
                    "title": "Trip plan",
                    "body": "Go to Lisbon on Saturday"
                }),
                "seed-trip-plan",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = crate::assist::SessionState::default();

        let (yoga_hits, _) = door
            .grounding("move yoga to 8am on saturday", &state)
            .unwrap();
        assert!(
            yoga_hits.iter().any(|h| h.title == "Yoga with Hana"),
            "expected Yoga with Hana to ground cleanly, got: {yoga_hits:?}"
        );
        assert!(
            !yoga_hits.iter().any(|h| h.title == "Trip plan"),
            "function words to/on must not admit unrelated Trip plan: {yoga_hits:?}"
        );

        let (pack_hits, _) = door
            .grounding("what do i still need to pack for the trip", &state)
            .unwrap();
        assert!(
            pack_hits.iter().any(|h| h.title == "Packing list"),
            "expected stemmed pack -> Packing list, got: {pack_hits:?}"
        );

        let morning_res = door
            .execute_query(
                &QueryCall {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "start".to_owned(),
                        SlotValue::Text("2026-12-19T06:00..2026-12-19T12:00".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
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
                    "opening_minor": 10000000,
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
                    "amount_minor": -50000,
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
            "touch.log",
            &serde_json::json!({
                "person_id": person_id,
                "kind": "call",
                "at": "2026-11-28T10:00:00Z"
            }),
            "touch-leo",
        );

        handle
            .command(
                "note.create",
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
                &QueryCall {
                    kind: "transaction".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category".to_owned(),
                        SlotValue::Text("Swiggy".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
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
                &QueryCall {
                    kind: "transaction".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "category".to_owned(),
                        SlotValue::Text("NoSuchPlace".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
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
                &QueryCall {
                    kind: "account".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "type".to_owned(),
                        SlotValue::Enum("savings".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        let ws_h = state.register_working_set(acc_res.working_set);
        let bal_res = door
            .execute_scoped_query(
                &QueryCall {
                    kind: "aggregate".to_owned(),
                    within: Some(centraid_assist::exec::Handle::Set(ws_h)),
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "field".to_owned(),
                        SlotValue::Enum("amount".to_owned()),
                    )]),
                    aggregate: Some("sum".to_owned()),
                    page: None,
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
                &QueryCall {
                    kind: "note".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([(
                        "query".to_owned(),
                        SlotValue::Text("Flights".to_owned()),
                    )]),
                    aggregate: None,
                    page: None,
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
                "measurement.log",
                &serde_json::json!({ "day": "2026-12-16", "metric": "steps", "value": 4300.0 }),
                "m-steps-16",
            )
            .unwrap();
        handle
            .command(
                "measurement.log",
                &serde_json::json!({ "day": "2026-12-17", "metric": "steps", "value": 9100.0 }),
                "m-steps-17",
            )
            .unwrap();
        handle
            .command(
                "workout.log",
                &serde_json::json!({
                    "title": "Short run",
                    "type": "run",
                    "starts": "2026-12-15T07:00",
                    "moving_s": 1200,
                    "distance_m": 3000.0
                }),
                "wk-short",
            )
            .unwrap();
        handle
            .command(
                "workout.log",
                &serde_json::json!({
                    "title": "Long run",
                    "type": "run",
                    "starts": "2026-12-16T07:00",
                    "moving_s": 3600,
                    "distance_m": 10000.0
                }),
                "wk-long",
            )
            .unwrap();

        let door = handle.assist_door();
        let state = centraid_assist::state::SessionState::default();
        let (hits, _) = door.grounding("who is my landlord", &state).unwrap();
        assert!(
            hits.iter()
                .any(|h| h.kind == "person" && h.title == "Ana Díaz"),
            "expected landlord person hit: {hits:?}"
        );

        let wk_res = door
            .execute_scoped_query(
                &QueryCall {
                    kind: "workout".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([
                        ("sort".to_owned(), SlotValue::Enum("moving_desc".to_owned())),
                        ("limit".to_owned(), SlotValue::Text("1".to_owned())),
                    ]),
                    aggregate: None,
                    page: None,
                },
                &state,
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(wk_res.cards.len(), 1);
        assert_eq!(wk_res.cards[0].title, "Long run");

        let df_res = door
            .execute_scoped_query(
                &QueryCall {
                    kind: "daily_figure".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([
                        ("metric".to_owned(), SlotValue::Enum("steps".to_owned())),
                        ("field".to_owned(), SlotValue::Enum("value".to_owned())),
                    ]),
                    aggregate: Some("min".to_owned()),
                    page: None,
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
                &QueryCall {
                    kind: "workout".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([
                        ("sort".to_owned(), SlotValue::Enum("moving_desc".to_owned())),
                        ("limit".to_owned(), SlotValue::Text("1".to_owned())),
                    ]),
                    aggregate: None,
                    page: None,
                },
                Some("distance"),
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
                &QueryCall {
                    kind: "daily_figure".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::from([
                        ("metric".to_owned(), SlotValue::Enum("steps".to_owned())),
                        ("field".to_owned(), SlotValue::Enum("value".to_owned())),
                    ]),
                    aggregate: Some("min".to_owned()),
                    page: None,
                },
                None,
                &state,
                "Asia/Kolkata",
            )
            .unwrap()
            .expect("steps min binding");
        assert_eq!(steps_qty.format_human(), "4,300 steps");
    }
}
