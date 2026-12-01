//! Executes a public chat predicate and its continuations in the same vault read transaction.
use centraid_assist::ground::{CeixHit, ScreenFocus};
use centraid_assist::state::EntityHandle;
use centraid_vault::rusqlite::OptionalExtension;
use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::ir::{Handle, QueryCall, SlotValue};
use centraid_assist::result::{CARD_CAP, Card};
use centraid_assist::state::{SessionState, WORKING_SET_ID_CAP, WorkingSet};
use centraid_assist::turn::QueryResult;
use centraid_domain::chat::{ChatKind, KINDS};
use centraid_vault::rusqlite::{Connection, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct Predicate {
    kind: String,
    fields: Vec<Filter>,
    omitted: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only: Option<String>,
    except: Vec<Self>,
}

#[derive(Serialize, Deserialize)]
struct Filter {
    name: String,
    value: String,
    zone: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Boundary {
    stamp: i64,
    key: String,
}

#[derive(Serialize, Deserialize)]
struct Window {
    first: Boundary,
    last: Boundary,
}

fn catalog(kind: &str) -> Result<&'static ChatKind, String> {
    if kind.starts_with("locker") {
        return Err("Locker is private. Open Locker to view those records.".into());
    }
    let alias = match kind {
        "reminders" => "task",
        "calendar" => "event",
        "doc" | "docs" => "document",
        "money" | "txns" => "transaction",
        "health" | "health_entry" => "workout",
        "asset" | "assets" => "photo",
        other => other,
    };
    KINDS
        .iter()
        .find(|k| k.app != "locker" && (k.id == alias || k.entity == alias || k.plural == alias))
        .ok_or_else(|| format!("Unsupported private or unknown query kind {kind}"))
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

struct Source {
    from: String,
    key: &'static str,
    stamp: &'static str,
    title: &'static str,
    facts: &'static str,
    entity: bool,
}

impl Source {
    fn of(kind: &ChatKind) -> Self {
        let facts = match kind.id {
            "note" => "substr(t.body,1,512)",
            "task" => {
                "trim(t.status || ' ' || coalesce(t.due,'') || ' ' || coalesce(substr(t.description,1,160),''))"
            }
            "event" => {
                "trim(t.starts || ' ' || t.status || CASE WHEN t.rule IS NULL THEN '' ELSE ' · recurring' END || ' ' || coalesce(substr(t.description,1,160),''))"
            }
            "transaction" => {
                "t.amount_minor || ' minor units ' || (SELECT currency FROM account WHERE id = t.account_id) || ' · ' || t.posted_on"
            }
            "document" => {
                "coalesce((SELECT substr(d.text,1,512) FROM derivative d WHERE d.blob=t.blob AND d.variant='text'),t.media_type)"
            }
            "photo" => "t.media_type || coalesce(' · ' || t.taken_at,'')",
            "person" => "coalesce(t.role,'')",
            "workout" => "t.starts || ' · ' || coalesce(t.moving_s,0) || ' seconds'",
            "account" => "t.currency || ' · ' || t.type",
            _ => "''",
        };
        match kind.id {
            "daily_figure" => Self { from:"measurement t JOIN vault own ON own.self_id=t.person_id JOIN entity owner ON owner.id=t.person_id AND owner.deleted_at IS NULL".into(),key:"CAST(t.day || ':' || t.metric AS BLOB)",stamp:"unixepoch(t.day)",title:"t.metric",facts:"t.day || ' · ' || t.value",entity:false },
            "budget" => Self { from:"budget t JOIN entity owner ON owner.id=t.category_id AND owner.deleted_at IS NULL".into(),key:"CAST(hex(t.category_id) || '/' || t.month AS BLOB)",stamp:"unixepoch(t.month || '-01')",title:"owner.title",facts:"t.month || ' · ' || t.amount_minor || ' minor units'",entity:false },
            "rule" => Self { from:"rule t JOIN entity owner ON owner.id=t.category_id AND owner.deleted_at IS NULL".into(),key:"t.id",stamp:"t.created_at",title:"t.match_text",facts:"owner.title",entity:false },
            _ => Self { from:format!("entity e JOIN {} t ON t.id=e.id", kind.table),key:"e.id",stamp:"e.updated_at",title:"e.title",facts,entity:true },
        }
    }
}

fn bind(values: &mut Vec<Value>, value: Value) -> String {
    values.push(value);
    format!("?{}", values.len())
}

struct Field {
    expr: String,
    ty: &'static str,
    unit: Option<&'static str>,
}

fn field(kind: &ChatKind, key: &str, source: &Source) -> Result<Field, String> {
    if matches!(key, "title" | "text" | "query") {
        return Ok(Field {
            expr: source.title.to_owned(),
            ty: "text",
            unit: None,
        });
    }
    let date = kind.date.filter(|(name, _)| name.replace(' ', "_") == key);
    let (table, col, ty, unit) = if let Some((_, (t, c))) = date {
        (t, c, "date", None)
    } else {
        let f = kind
            .fields
            .iter()
            .find(|f| f.name == key)
            .ok_or_else(|| format!("Unsupported filter {key} for {}", kind.id))?;
        (f.source.0, f.source.1, f.kind, f.unit)
    };
    let expr = match (kind.id, key, table, col) {
        ("event","duration",_,_) => "(julianday(t.ends)-julianday(t.starts))*1440".into(),
        ("person",_, "touch",_) => "(SELECT max(x.starts) FROM edge ed JOIN touch x ON x.id=ed.from_id JOIN entity xe ON xe.id=x.id AND xe.deleted_at IS NULL WHERE ed.to_id=e.id AND ed.rel='with')".into(),
        ("transaction","category",_,_) => "(SELECT group_concat(c.title, ' ') FROM txn_split s JOIN entity c ON c.id=s.category_id WHERE s.txn_id=t.id)".into(),
        ("transaction","transfer",_,_) => "(SELECT en.title FROM transfer tr JOIN txn partner ON partner.id=CASE WHEN tr.inflow_id=t.id THEN tr.outflow_id ELSE tr.inflow_id END JOIN entity en ON en.id=partner.account_id WHERE t.id IN (tr.outflow_id,tr.inflow_id))".into(),
        (_,_,_, "account_id"|"category_id"|"parent_id") => format!("(SELECT p.title FROM entity p WHERE p.id={}.{} AND p.deleted_at IS NULL)", if table=="entity" {"e"} else {"t"},col),
        (_,_, "entity",_) if source.entity => format!("e.{col}"),
        (_,_,t,_) if t == kind.table => format!("t.{col}"),
        _ => return Err(format!("Unsupported field {key}")),
    };
    let expr = if ty == "bool" && col.ends_with("_at") {
        format!("({expr} IS NOT NULL)")
    } else {
        expr
    };
    let ty = if ty == "date"
        && (matches!(col, "created_at" | "taken_at" | "done_at")
            || matches!(table, "touch" | "workout"))
    {
        "epoch"
    } else if ty == "date"
        && matches!(col, "due" | "starts" | "ends")
        && matches!(table, "task" | "event")
    {
        "temporal"
    } else {
        ty
    };
    Ok(Field { expr, ty, unit })
}

fn day_bounds(day: &str, tz: &str) -> Result<(i64, i64), String> {
    use centraid_vault::time::zone::{FireZone, add_wall_days, parse_wall_iso};
    let day = parse_wall_iso(day).ok_or("Invalid calendar day.")?;
    let timezone =
        FireZone::named(if tz.is_empty() { "UTC" } else { tz }).map_err(|_| "Unknown time zone")?;
    let millis = |d| {
        centraid_vault::clock::parse_iso_ms(&timezone.resolve_wall_time_forward(d).instant)
            .ok_or_else(|| "Date is out of range.".to_owned())
    };
    Ok((millis(day)?, millis(add_wall_days(day, 1))?))
}

fn predicate_sql(
    pred: &Predicate,
    kind: &ChatKind,
    source: &Source,
    values: &mut Vec<Value>,
    depth: usize,
) -> Result<String, String> {
    if depth > 4
        || pred.kind != kind.id
        || pred.fields.len() > 64
        || pred.except.len() > 8
        || pred.omitted.len() > WORKING_SET_ID_CAP
    {
        return Err("This search is too complex. Start a new search.".into());
    }
    let mut clauses = Vec::new();
    if source.entity {
        let k = bind(values, Value::Text(kind.entity.into()));
        clauses.push(format!("e.kind={k} AND e.deleted_at IS NULL"));
    }
    for Filter {
        name,
        value: val,
        zone,
    } in &pred.fields
    {
        let f = field(kind, name, source)?;
        let expr = f.expr;
        let mapped = kind
            .fields
            .iter()
            .find(|f| f.name == name)
            .and_then(|f| f.values.iter().find(|(m, _)| *m == val))
            .map_or(val.as_str(), |(_, v)| *v);
        if mapped.len() == 10 && matches!(f.ty, "epoch" | "temporal") {
            let (start, end) = day_bounds(mapped, zone)?;
            let lo = bind(values, Value::Integer(start));
            let hi = bind(values, Value::Integer(end));
            if f.ty == "epoch" {
                clauses.push(format!("({expr}>={lo} AND {expr}<{hi})"));
            } else {
                let timing = if kind.id == "task" {
                    "t.due_timing"
                } else {
                    "t.timing"
                };
                let day = bind(values, Value::Text(mapped.into()));
                clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={lo} AND unixepoch({expr},'subsec')*1000<{hi}) OR ({timing}!='zoned' AND substr({expr},1,10)={day}))"));
            }
            continue;
        }
        let arg = match f.ty {
            "number" => Value::Real(
                mapped
                    .parse()
                    .map_err(|_| format!("Invalid number for {name}"))?,
            ),
            "bool" => Value::Integer(match mapped {
                "true" | "1" => 1,
                "false" | "0" => 0,
                _ => return Err(format!("Invalid boolean for {name}")),
            }),
            "money" => {
                let (number, code) = mapped
                    .split_once(' ')
                    .ok_or_else(|| format!("Supply a currency for {name}"))?;
                let currency = currency_of(kind)?;
                let code_bind = bind(values, Value::Text(code.to_owned()));
                clauses.push(format!("{currency}={code_bind}"));
                let minor = minor_value(number, centraid_domain::money::minor_units(code))?;
                Value::Integer(minor)
            }
            _ => Value::Text(mapped.into()),
        };
        let p = bind(values, arg);
        let cond = match f.ty {
            "text" => format!("instr(lower({expr}),lower({p}))>0"),
            "date" if mapped.len() == 10 => format!("substr({expr},1,10)={p}"),
            _ => format!("({expr})={p}"),
        };
        clauses.push(cond);
    }
    if let Some(id) = &pred.only {
        let p = bind(
            values,
            Value::Blob(hex::decode(id).map_err(|_| "Invalid selected record")?),
        );
        clauses.push(format!("{}={p}", source.key));
    }
    for id in &pred.omitted {
        let raw = hex::decode(id).map_err(|_| "Invalid excluded record")?;
        let p = bind(values, Value::Blob(raw));
        clauses.push(format!("{}!={p}", source.key));
    }
    for except in &pred.except {
        let condition = predicate_sql(except, kind, source, values, depth + 1)?;
        clauses.push(format!("NOT coalesce(({condition}),0)"));
    }
    Ok(if clauses.is_empty() {
        "1".into()
    } else {
        clauses.join(" AND ")
    })
}

fn prepare<'s>(
    query: &QueryCall,
    state: &'s SessionState,
    tz: &str,
    allow_health: bool,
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
    if kind.app == "health" && !allow_health {
        return Err("To use Health here, turn on Allow Health in this chat.".into());
    }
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

pub(super) fn run(
    conn: &Connection,
    q: &QueryCall,
    state: &SessionState,
    tz: &str,
    allow_health: bool,
) -> Result<QueryResult, String> {
    if !conn.is_autocommit() {
        return query_rows(conn, q, state, tz, allow_health);
    }
    let transaction = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let result = query_rows(&transaction, q, state, tz, allow_health)?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

fn query_rows(
    conn: &Connection,
    q: &QueryCall,
    state: &SessionState,
    tz: &str,
    allow_health: bool,
) -> Result<QueryResult, String> {
    let (pred, base) = prepare(q, state, tz, allow_health)?;
    let kind = catalog(&pred.kind)?;
    let src = Source::of(kind);
    let mut args = Vec::new();
    let pred_sql = predicate_sql(&pred, kind, &src, &mut args, 0)?;
    let from = format!("FROM {} WHERE {pred_sql}", src.from);
    let count: i64 = conn
        .query_row(
            &format!("SELECT count(*) {from}"),
            params_from_iter(&args),
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    let total = u64::try_from(count).map_err(|e| e.to_string())?;
    let mut set = WorkingSet {
        handle: String::new(),
        kind: kind.id.into(),
        predicate: serde_json::to_string(&pred).map_err(|e| e.to_string())?,
        sort: "updated_at DESC, id DESC".into(),
        total_count: total,
        cursor: None,
        entity_ids: Vec::new(),
    };
    if let Some(op) = &q.aggregate {
        let summary = aggregate(
            conn,
            q,
            op,
            kind,
            &src,
            &Matched {
                from: &from,
                args: &args,
                total,
            },
        )?;
        let mut current = base.cloned().unwrap_or(set);
        current.total_count = total;
        return Ok(QueryResult {
            working_set: current,
            cards: vec![],
            has_more: false,
            next_page_count: None,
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
    let limit = if paging {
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
    if src.entity {
        let mut stmt = conn
            .prepare_cached(&format!(
                "SELECT {} {from} ORDER BY {} DESC,{} DESC LIMIT {WORKING_SET_ID_CAP}",
                src.key, src.stamp, src.key
            ))
            .map_err(|e| e.to_string())?;
        let ids = stmt
            .query_map(params_from_iter(&args), |r| r.get::<_, [u8; 16]>(0))
            .map_err(|e| e.to_string())?;
        set.entity_ids = ids.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    }
    let mut after = String::new();
    if let Some(prior) = &prior {
        let at = if back { &prior.first } else { &prior.last };
        let stamp = bind(&mut args, Value::Integer(at.stamp));
        let key = bind(
            &mut args,
            Value::Blob(hex::decode(&at.key).map_err(|_| "Invalid saved cursor")?),
        );
        after = format!(
            " AND ({},{}) {} ({stamp},{key})",
            src.stamp,
            src.key,
            if back { ">" } else { "<" }
        );
    }
    let order = if back { "ASC" } else { "DESC" };
    let sql = format!(
        "SELECT {},{},{},{} {from}{after} ORDER BY {} {order},{} {order} LIMIT {}",
        src.key,
        src.stamp,
        src.title,
        src.facts,
        src.stamp,
        src.key,
        limit + CARD_CAP
    );
    let mut stmt = conn.prepare_cached(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(&args), |row| {
            let id: Vec<u8> = row.get(0)?;
            let stamp: i64 = row.get(1)?;
            let title: String = row.get(2)?;
            let fact: Option<String> = row.get(3)?;
            let id_str = if src.entity || kind.id == "rule" {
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
                    .subtitle(fact.unwrap_or_default()),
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
    Ok(QueryResult {
        working_set: set,
        cards: hits.into_iter().map(|h| h.card).collect(),
        has_more,
        next_page_count,
        summary: None,
    })
}

pub(super) fn minor_value(number: &str, exponent: u8) -> Result<i64, String> {
    let neg = number.starts_with('-');
    let (whole, fraction) = number
        .trim_start_matches(['-', '+'])
        .split_once('.')
        .unwrap_or((number.trim_start_matches(['-', '+']), ""));
    if !fraction.bytes().all(|c| c.is_ascii_digit()) || !whole.bytes().all(|c| c.is_ascii_digit()) {
        return Err("Invalid amount".into());
    }
    let scale = usize::from(exponent);
    if fraction
        .get(scale..)
        .is_some_and(|suffix| suffix.bytes().any(|c| c != b'0'))
    {
        return Err("The amount is too precise for the given currency.".into());
    }
    let frac = &fraction[..fraction.len().min(scale)];
    let combined = format!(
        "{}{}{}{:0<width$}",
        if neg { "-" } else { "" },
        whole,
        frac,
        "",
        width = scale - frac.len()
    );
    combined
        .parse()
        .map_err(|_| "Amount is out of range".into())
}

fn currency_of(kind: &ChatKind) -> Result<&'static str, String> {
    match kind.id {
        "transaction" => Ok("(SELECT currency FROM account WHERE id=t.account_id)"),
        "account" => Ok("t.currency"),
        "budget" => Ok("(SELECT currency FROM vault WHERE id=1)"),
        _ => Err("This field has no account currency for aggregation.".into()),
    }
}

/// The rows a query matched: its `FROM … WHERE …` clause, the clause's arguments and the count.
struct Matched<'a> {
    from: &'a str,
    args: &'a [Value],
    total: u64,
}

fn aggregate(
    conn: &Connection,
    q: &QueryCall,
    op: &str,
    kind: &ChatKind,
    src: &Source,
    matched: &Matched<'_>,
) -> Result<String, String> {
    let Matched { from, args, total } = *matched;
    if op == "count" {
        return Ok(format!("{total} {}", kind.plural));
    }
    let agg = match op {
        "sum" => "SUM",
        "avg" => "AVG",
        _ => return Err("Unsupported aggregate operation".into()),
    };
    let field_name = q
        .filters
        .get("field")
        .map(literal)
        .transpose()?
        .ok_or("Name a numeric field for this aggregate.")?;
    let f = field(kind, &field_name, src)?;
    if !matches!(f.ty, "money" | "number") {
        return Err(format!("{field_name} is not numeric."));
    }
    if f.ty == "money" {
        let currency = currency_of(kind)?;
        let sql = format!(
            "SELECT {currency} AS currency, {agg}({}) {from} GROUP BY currency ORDER BY currency",
            f.expr
        );
        let mut stmt = conn.prepare_cached(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(args), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut amounts = Vec::new();
        for row in rows {
            let (code, v) = row.map_err(|e| e.to_string())?;
            let minor = match v {
                Value::Integer(i) => i,
                Value::Real(x) => x.round() as i64,
                _ => continue,
            };
            let exponent = u32::from(centraid_domain::money::minor_units(&code));
            amounts.push(centraid_domain::money::format(
                &centraid_domain::money::Amount::new(minor, &code, exponent),
                "en",
            ));
        }
        return Ok(if amounts.is_empty() {
            "No matching amounts.".into()
        } else {
            amounts.join(", ")
        });
    }
    let sql = format!("SELECT {agg}({}) {from}", f.expr);
    let val: Option<f64> = conn
        .query_row(&sql, params_from_iter(args), |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok(val.map_or_else(
        || "No matching values.".into(),
        |v| {
            format!("{v} {}", f.unit.unwrap_or(""))
                .trim_end()
                .to_owned()
        },
    ))
}

fn row_key(kind: &ChatKind, id: &str) -> Result<Vec<u8>, String> {
    if Source::of(kind).entity || kind.id == "rule" {
        Ok(centraid_vault::id::parse_id_bytes(id)
            .map_err(|e| e.to_string())?
            .to_vec())
    } else {
        Ok(id.as_bytes().to_vec())
    }
}

pub(super) fn trusted_card(
    conn: &Connection,
    name: &str,
    id: &str,
    allow_health: bool,
) -> Result<Option<Card>, String> {
    let kind = catalog(name)?;
    if kind.app == "health" && !allow_health {
        return Ok(None);
    }
    let src = Source::of(kind);
    let mut args = vec![Value::Blob(row_key(kind, id)?)];
    let mut sql = format!(
        "SELECT {},{} FROM {} WHERE {}=?1",
        src.title, src.facts, src.from, src.key
    );
    if src.entity {
        args.push(Value::Text(kind.entity.into()));
        sql.push_str(" AND e.kind=?2 AND e.deleted_at IS NULL");
    }
    conn.prepare_cached(&sql)
        .map_err(|e| e.to_string())?
        .query_row(params_from_iter(&args), |r| {
            Ok(Card::new(kind.app, kind.id, id, r.get::<_, String>(0)?)
                .subtitle(r.get::<_, Option<String>>(1)?.unwrap_or_default()))
        })
        .optional()
        .map_err(|e| e.to_string())
}

pub(super) fn trusted_entity(
    conn: &Connection,
    id: &str,
    allow_health: bool,
) -> Result<Option<EntityHandle>, String> {
    let Some(key) = centraid_vault::id::try_parse_id_bytes(id) else {
        return Ok(None);
    };
    let row:Option<(String,String)>=conn.prepare_cached("SELECT kind,title FROM entity WHERE id=?1 AND deleted_at IS NULL AND kind NOT IN ('locker_item','thread')").map_err(|e|e.to_string())?.query_row([key],|r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(|e|e.to_string())?;
    let Some((kind, title)) = row else {
        return Ok(None);
    };
    let Ok(k) = catalog(&kind) else {
        return Ok(None);
    };
    if k.app == "health" && !allow_health {
        return Ok(None);
    }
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

pub(super) fn ground(
    conn: &Connection,
    vault: &centraid_vault::Vault,
    text: &str,
    state: &SessionState,
    focused: &str,
    visible: &[String],
    allow_health: bool,
) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
    use centraid_search::{Principal, Search, SearchRequest, SqliteDoor};
    let scope = state.scope_app.as_deref();
    let mut focus = ScreenFocus {
        app: state.scope_app.clone(),
        ..Default::default()
    };
    if !focused.is_empty() {
        focus.entity = trusted_entity(conn, focused, allow_health)?;
    }
    for id in visible.iter().take(CARD_CAP) {
        if let Some(e) = trusted_entity(conn, id, allow_health)? {
            focus.visible_cards.push(e);
        }
    }
    if let Some(e) = &focus.entity
        && e.kind == "event"
    {
        let id = centraid_vault::id::parse_id_bytes(&e.entity_id).map_err(|err| err.to_string())?;
        focus.event_start_iso = conn
            .query_row("SELECT starts FROM event WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
    }
    let kinds = centraid_vault::index::SEARCHABLE
        .iter()
        .map(|k| k.as_str())
        .filter(|s| catalog(s).is_ok_and(|k| k.app != "health" || allow_health))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut hits = Vec::new();
    if !kinds.is_empty() {
        let search = SqliteDoor::open(conn, vault.words()).map_err(|e| e.to_string())?;
        let mut seen = BTreeSet::new();
        let ignored = [
            "show",
            "find",
            "please",
            "what",
            "where",
            "make",
            "create",
            "about",
            "does",
            "this",
            "those",
            "with",
            "that",
            "from",
            "account",
            "money",
            "reminder",
            "reminders",
            "note",
            "notes",
            "task",
            "tasks",
            "person",
            "people",
            "list",
            "how",
            "when",
            "tell",
            "all",
            "the",
            "and",
            "for",
            "who",
            "need",
            "open",
        ];
        let words = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| {
                w.chars().count() > 1 && !ignored.contains(&w.to_ascii_lowercase().as_str())
            })
            .take(5);
        for term in std::iter::once(text).chain(words) {
            if term.trim().is_empty() || !seen.insert(term.to_lowercase()) {
                continue;
            }
            let request = SearchRequest::across(kinds.clone(), term, 8);
            let answer = match search.query(&Principal::Owner, &request) {
                Ok(answer) => answer,
                Err(centraid_search::SearchError::NoSearchableWords { .. }) => continue,
                Err(e) => return Err(e.to_string()),
            };
            for target in answer
                .targets()
                .unwrap_or_default()
                .iter()
                .filter(|t| !t.in_earlier_version)
            {
                if hits.iter().any(|e: &CeixHit| e.entity_id == target.id) {
                    continue;
                }
                let title = target.title.to_lowercase();
                hits.push(CeixHit {
                    kind: catalog(&target.entity)?.id.into(),
                    entity_id: target.id.clone(),
                    title: target.title.clone(),
                    exact: !title.is_empty() && text.to_lowercase().contains(&title),
                });
                if hits.len() == 8 {
                    break;
                }
            }
            if hits.len() == 8 {
                break;
            }
        }
    }
    if let Some(app) = scope {
        hits.sort_by_key(|hit| !catalog(&hit.kind).is_ok_and(|kind| kind.app == app));
    }
    let used = focus.app.is_some() || focus.entity.is_some() || !focus.visible_cards.is_empty();
    Ok((hits, used.then_some(focus)))
}

pub(super) fn grounded_cards(
    conn: &Connection,
    context: &Handle,
    state: &SessionState,
    tz: &str,
    allow_health: bool,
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
            Ok(run(conn, &q, state, tz, allow_health)?.cards)
        }
        Handle::Entity(h) => {
            let ent = state
                .salience_ring
                .iter()
                .find(|e| e.handle == *h && !e.deleted)
                .ok_or("That item is no longer available.")?;
            trusted_card(conn, &ent.kind, &ent.entity_id, allow_health)?
                .map(|c| vec![c])
                .ok_or_else(|| "That item is unavailable.".into())
        }
        _ => Err("Choose an item or a search result.".into()),
    }
}
