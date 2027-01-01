//! THE SQL BEHIND THE ASSISTANT'S `query` TURN: a typed predicate over a chat kind, compiled to
//! statements and binds. It names no assistant type and runs nothing; the caller binds the values
//! and reads the rows. Every statement it can build is checked against the query plan in
//! `tests/chat_query_plans.rs`.
use super::related::{Covers, related};
use super::{KINDS, OrderKey, View, table_from_kind};
use crate::time::recurrence::shift_temporal;
use crate::time::zone::{FireZone, add_wall_days, parse_wall_iso};

/// One bound value.
#[derive(Debug, Clone, PartialEq)]
pub enum Bind {
    Text(String),
    Int(i64),
    Real(f64),
    Blob(Vec<u8>),
}

/// The sentence a member may read when a question cannot be compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError(pub String);

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for QueryError {}

impl From<&str> for QueryError {
    fn from(sentence: &str) -> Self {
        Self(sentence.to_owned())
    }
}

impl From<String> for QueryError {
    fn from(sentence: String) -> Self {
        Self(sentence)
    }
}

/// The most accounts a money total reads.
pub const ACCOUNT_CAP: usize = 1_000;

type Result<T> = std::result::Result<T, QueryError>;

/// One field filter: the model's field name, its value, and the zone a day is read in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub value: String,
    pub zone: String,
}

/// A kind, its filters, the rows picked or left out by key, and the predicates subtracted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Predicate {
    pub as_of_ms: i64,
    pub kind: String,
    pub fields: Vec<Filter>,
    pub only: Option<Vec<Vec<u8>>>,
    pub omitted: Vec<Vec<u8>>,
    pub except: Vec<Self>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Stamp {
    Int(i64),
    Text(String),
    Real(f64),
    Title { text: String, created: i64 },
    Missing,
}

impl Stamp {
    fn bind(&self) -> Result<Bind> {
        match self {
            Self::Int(i) => Ok(Bind::Int(*i)),
            Self::Text(t) => Ok(Bind::Text(t.clone())),
            Self::Real(x) if x.is_finite() => Ok(Bind::Real(*x)),
            _ => Err("Invalid saved cursor".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Boundary {
    pub stamp: Stamp,
    pub key: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    NewestFirst,
    OldestFirst,
    By { key: OrderKey, descending: bool },
}

/// A numeric reduction of one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aggregate {
    Sum(String),
    Avg(String),
    Max(String),
    Min(String),
}

/// When a total is asked: the member's current month and the instant thirty days ago, from the
/// vault's clock in the member's zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// `YYYY-MM`.
    pub month: String,
    /// The month after, `YYYY-MM`.
    pub next_month: String,
    pub since_ms: i64,
}

/// A statement and its binds, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub sql: String,
    pub binds: Vec<Bind>,
}

/// How an aggregate's row reads.
#[derive(Debug, Clone, PartialEq)]
pub enum AggregateShape {
    CategorySpending,
    BudgetExtremes {
        minimum: bool,
    },
    /// The accounts to ask, then `(sum, rows)` of the matched rows in each, with the account's
    /// key bound last; the caller adds the sums per currency. `mean` divides by the row count.
    PerAccount {
        accounts: Compiled,
        mean: bool,
    },
    /// One `(currency, value)` row per matched row, summed per currency by the caller. `mean` says
    /// whether to divide each total by its row count.
    PerRow {
        mean: bool,
    },
    /// One total, with its unit.
    Total {
        unit: Option<&'static str>,
    },
    /// Single extreme `(id, title, currency_or_empty, value)` row for `max`/`min`.
    Extreme {
        is_money: bool,
        unit: Option<&'static str>,
    },
}

/// An aggregate statement and how to read it.
#[derive(Debug, Clone, PartialEq)]
pub struct AggregateQuery {
    pub compiled: Compiled,
    pub shape: AggregateShape,
    /// The window a total was bounded to because the question named none, as the summary says it.
    pub window: Option<String>,
}

struct Source {
    from: String,
    key: &'static str,
    stamp: &'static str,
    tie: &'static str,
    title: &'static str,
    facts: &'static str,
    entity: bool,
    readings: bool,
}

impl Source {
    fn of(kind: &View) -> Self {
        let facts = match kind.id {
            "note" => "substr(t.body,1,512)",
            "task" => {
                "trim(t.status || ' ' || coalesce(t.due,'') || ' ' || coalesce(substr(t.description,1,160),''))"
            }
            "event" => {
                "trim(t.starts || CASE WHEN t.ends IS NULL OR t.ends='' THEN '' ELSE '–' || t.ends END || ' ' || t.status || CASE WHEN t.rule IS NULL THEN '' ELSE ' · recurring' END || CASE WHEN coalesce(t.location,(SELECT pe.title FROM entity pe WHERE pe.id=t.place_id AND pe.deleted_at IS NULL),'')='' THEN '' ELSE ' · ' || coalesce(t.location,(SELECT pe.title FROM entity pe WHERE pe.id=t.place_id AND pe.deleted_at IS NULL)) END || CASE WHEN coalesce(t.description,'')='' THEN '' ELSE ' · ' || substr(t.description,1,160) END)"
            }
            "transaction" => {
                "t.amount_minor || ' minor units ' || (SELECT currency FROM account WHERE id = t.account_id) || ' · ' || t.posted_on"
            }
            "document" => {
                "coalesce((SELECT substr(d.text,1,512) FROM derivative d WHERE d.blob=t.blob AND d.variant='text'),t.media_type)"
            }
            "photo" => "t.media_type || coalesce(' · ' || t.taken_at,'')",
            "person" => {
                "ltrim(coalesce(nullif(t.role,''),'') || coalesce(' · ' || coalesce(nullif(t.org,''), (SELECT group_concat(CASE WHEN nullif(po.role,'') IS NOT NULL AND nullif(po.org,'') IS NOT NULL THEN po.role || ' at ' || po.org ELSE coalesce(nullif(po.org,''), nullif(po.role,'')) END, ', ') FROM person_org po WHERE po.person_id=t.id)),'') || coalesce(' · met: ' || nullif(t.met,''),'') || coalesce(' · ' || (SELECT group_concat(CASE WHEN cp.label IS NOT NULL AND cp.label!='' THEN cp.kind || ' (' || cp.label || '): ' || cp.value ELSE cp.kind || ': ' || cp.value END, ', ') FROM contact_point cp WHERE cp.person_id=t.id),'') || coalesce(' · ' || (SELECT group_concat(coalesce(pd.label,pd.kind) || ': ' || pd.date, ', ') FROM person_date pd WHERE pd.person_id=t.id),'') || coalesce(' · last contact: ' || strftime('%Y-%m-%dT%H:%M:%fZ',t.contacted_at/1000.0,'unixepoch'),''),' ·')"
            }
            "workout" => {
                "(SELECT k.title FROM entity k WHERE k.id=t.type_id AND k.kind='workout_kind') || ' · ' || t.starts || ' · ' || coalesce(t.moving_s,0) || ' seconds' || CASE WHEN coalesce(t.distance_m,0)>0 THEN ' · ' || round(t.distance_m, 0) || ' m' ELSE '' END || CASE WHEN coalesce(t.energy_kcal,0)>0 THEN ' · ' || round(t.energy_kcal, 0) || ' kcal' ELSE '' END"
            }
            "account" => "t.currency || ' · ' || t.type",
            _ => "''",
        };
        match kind.id {
            "person" => Self {
                from:concat!("entity e JOIN (SELECT p.*, ", crate::last_touch_at!("p","?1"),
                  " AS contacted_at FROM person p) t ON t.id=e.id").into(),
                key:"e.id", stamp:"e.updated_at", tie:"e.id", title:"e.title",facts,entity:true,readings:false,
            },
            "measurement" => Self { from:"vault own CROSS JOIN measurement t ON own.id=1 AND t.person_id=own.self_id CROSS JOIN entity owner ON owner.id=t.person_id AND owner.deleted_at IS NULL".into(),key:"CAST(t.day || ':' || t.metric AS BLOB)",stamp:"t.day",tie:"t.metric",title:"t.metric",facts:"t.day || ' · ' || t.value",entity:false,readings:false },
            "budget" => Self { from:"budget t CROSS JOIN entity owner ON owner.id=t.category_id AND owner.deleted_at IS NULL".into(),key:"CAST(hex(t.category_id) || '/' || t.month || '/' || t.currency AS BLOB)",stamp:"t.month",tie:"t.category_id",title:"owner.title",facts:"t.amount_minor || ' minor units ' || t.currency || ' · ' || t.month",entity:false,readings:false },
            "rule" => Self { from:"rule t INDEXED BY rule_by_created CROSS JOIN entity owner ON owner.id=t.category_id AND owner.deleted_at IS NULL AND t.scope='transaction'".into(),key:"t.id",stamp:"t.created_at",tie:"t.id",title:"t.match_text",facts:"owner.title || ' · ' || t.match_mode || CASE WHEN t.enabled THEN ' · enabled' ELSE ' · paused' END || coalesce(' · ' || t.display_name,'')",entity:false,readings:false },
            _ => Self { from:format!("entity e JOIN {} t ON t.id=e.id", kind.table),key:"e.id",stamp:"e.updated_at",tie:"e.id",title:if kind.id=="note" {"t.sort_title"}else{"e.title"},facts,entity:true,readings:false },
        }
    }

    fn readings() -> Self {
        Self {
            from: "vault own CROSS JOIN reading t ON own.id=1 AND t.person_id=own.self_id CROSS JOIN entity owner ON owner.id=t.id AND owner.deleted_at IS NULL".into(),
            key: "CAST(hex(t.id) || ':' || t.metric AS BLOB)",
            stamp: "t.at",
            tie: "t.id",
            title: "t.metric",
            facts: "t.at || ' · ' || t.value",
            entity: false,
            readings: true,
        }
    }
}

fn reading_id(key: &[u8]) -> Option<Vec<u8>> {
    let (id, _) = std::str::from_utf8(key).ok()?.split_once(':')?;
    (id.len() == 32)
        .then(|| {
            (0..32)
                .step_by(2)
                .map(|at| u8::from_str_radix(id.get(at..at + 2)?, 16).ok())
                .collect()
        })
        .flatten()
}

/// The chat kind a model's word names. Locker is never one.
///
/// # Errors
/// The member-facing sentence for Locker or an unknown word.
pub fn kind(name: &str) -> Result<&'static View> {
    if name.starts_with("locker") {
        return Err("Locker is private. Open Locker to view those records.".into());
    }
    KINDS
        .iter()
        .find(|k| k.app != "locker" && k.id == name)
        .ok_or_else(|| QueryError(format!("Unsupported private or unknown query kind {name}")))
}

/// Whether a kind's row key is a 16-byte id (and so printed as one) rather than composed text.
#[must_use]
pub fn key_is_id(kind: &View) -> bool {
    Source::of(kind).entity || kind.id == "rule"
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BudgetKey<'a> {
    pub category: [u8; 16],
    pub month: &'a str,
    pub currency: &'a str,
}

pub fn budget_key(key: &[u8]) -> Result<BudgetKey<'_>> {
    let bad = || QueryError::from("Invalid budget key");
    let text = std::str::from_utf8(key).map_err(|_| bad())?;
    let (category, rest) = text.split_once('/').ok_or_else(bad)?;
    let (month, currency) = rest.split_once('/').ok_or_else(bad)?;
    let mut bytes = [0; 16];
    hex::decode_to_slice(category, &mut bytes).map_err(|_| bad())?;
    if month.len() != 7
        || !month.is_ascii()
        || parse_date_window(month).is_none()
        || currency.len() != 3
        || !currency.bytes().all(|b| b.is_ascii_uppercase())
    {
        return Err(bad());
    }
    Ok(BudgetKey {
        category: bytes,
        month,
        currency,
    })
}

fn tie_of(kind: &View, key: &[u8]) -> Result<Bind> {
    let bad = || QueryError::from("Invalid saved cursor");
    match kind.id {
        "measurement" => {
            if let Some(id) = reading_id(key) {
                return Ok(Bind::Blob(id));
            }
            let text = std::str::from_utf8(key).map_err(|_| bad())?;
            let (_, metric) = text.split_once(':').ok_or_else(bad)?;
            Ok(Bind::Text(metric.to_owned()))
        }
        _ => Ok(Bind::Blob(key.to_vec())),
    }
}

fn bind(values: &mut Vec<Bind>, value: Bind) -> String {
    values.push(value);
    format!("?{}", values.len())
}

struct Field {
    expr: String,
    ty: &'static str,
    unit: Option<&'static str>,
}

fn split_category(slots: &str) -> String {
    format!(
        "(s.category_id IN ({slots}) OR EXISTS (SELECT 1 FROM entity c WHERE c.id=s.category_id AND c.parent_id IN ({slots}) AND c.deleted_at IS NULL))"
    )
}

const NOT_TRANSFER: &str = "NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id=t.id) AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id=t.id)";

#[derive(Default)]
struct TransactionFilter {
    parts: Vec<String>,
    outflow: Option<bool>,
}

impl TransactionFilter {
    fn filtered_from(&self, driver: &str, condition: &str) -> String {
        let mut from = format!("FROM {driver} WHERE {condition}");
        if let Some(outgoing) = self.outflow {
            let sign = if outgoing { "<" } else { ">=" };
            from.push_str(&format!(" AND {}{sign}0", self.amount()));
        }
        from
    }

    fn amount(&self) -> String {
        if self.parts.is_empty() {
            return "t.amount_minor".into();
        }
        format!(
            "(SELECT COALESCE(SUM(s.amount_minor), 0) FROM txn_split s WHERE s.txn_id=t.id AND ({}))",
            self.parts.join(" OR ")
        )
    }
}

const CATEGORY_WORDS: &str = "(SELECT group_concat(coalesce(c.title,'') || ' ' || coalesce(g.key,''), ' ') FROM txn_split s JOIN entity c ON c.id=s.category_id LEFT JOIN grouping g ON g.id=c.id WHERE s.txn_id=t.id)";

fn field(kind: &View, key: &str, source: &Source) -> Result<Field> {
    if matches!(key, "title" | "text" | "query") {
        let expr = if key == "title" {
            source.title.to_owned()
        } else {
            match kind.id {
                "note" => format!(
                    "coalesce({},'') || ' ' || coalesce(t.body,'')",
                    source.title
                ),
                "task" | "event" => format!(
                    "coalesce({},'') || ' ' || coalesce(t.description,'')",
                    source.title
                ),
                "document" => format!(
                    "coalesce({},'') || ' ' || coalesce((SELECT d.text FROM derivative d WHERE d.blob=t.blob AND d.variant='text'),'')",
                    source.title
                ),
                "transaction" => format!(
                    "coalesce({},'') || ' ' || coalesce({CATEGORY_WORDS},'')",
                    source.title
                ),
                "person" => format!(
                    "coalesce({},'') || ' ' || coalesce(t.nickname,'') || ' ' || coalesce(t.role,'') || ' ' || coalesce(t.org,'') || ' ' || coalesce(t.department,'') || ' ' || coalesce((SELECT group_concat(coalesce(po.org,'') || ' ' || coalesce(po.role,''), ' ') FROM person_org po WHERE po.person_id=t.id),'')",
                    source.title
                ),
                _ => source.title.to_owned(),
            }
        };
        return Ok(Field {
            expr,
            ty: "text",
            unit: None,
        });
    }
    if key == "updated_at" && source.entity {
        return Ok(Field {
            expr: "e.updated_at".to_owned(),
            ty: "epoch",
            unit: None,
        });
    }
    if key == kind.name_source.1 && matches!(kind.id, "rule" | "budget") {
        return Ok(Field {
            expr: source.title.to_owned(),
            ty: "text",
            unit: None,
        });
    }
    if source.readings && key == "day" {
        return Ok(Field {
            expr: "t.at".to_owned(),
            ty: "epoch",
            unit: None,
        });
    }
    let date = kind.date.filter(|(name, _)| *name == key);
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
        ("workout","kind","activity","type_id") => "(SELECT k.title FROM entity k WHERE k.id=t.type_id AND k.kind='workout_kind' AND k.deleted_at IS NULL)".into(),
        ("event","duration_min",_,_) => "(julianday(t.ends)-julianday(t.starts))*1440".into(),
        ("person",_,_,"last_touch_at") => "t.contacted_at".into(),
        ("person","org",_,_) => "coalesce(nullif(t.org,''), (SELECT group_concat(po.org, ' ') FROM person_org po WHERE po.person_id=t.id))".into(),
        ("transaction","category_id",_,_) => CATEGORY_WORDS.into(),
        ("transaction","transfer",_,_) => "(EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id=t.id) OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id=t.id))".into(),
        (_,_,_, "account_id"|"category_id"|"parent_id") => format!("(SELECT p.title FROM entity p WHERE p.id={}.{} AND p.deleted_at IS NULL)", if table=="entity" {"e"} else {"t"},col),
        (_,_, "entity",_) if source.entity => format!("e.{col}"),
        (_,_,t,_) if t == kind.table => format!("t.{col}"),
        _ => return Err(format!("Unsupported field {key}").into()),
    };
    let expr = if ty == "bool" && col.ends_with("_at") {
        format!("({expr} IS NOT NULL)")
    } else {
        expr
    };
    let ty = if ty == "date"
        && (matches!(col, "created_at" | "taken_at" | "done_at" | "last_touch_at")
            || table == "activity")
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

fn format_wall_day(day: crate::time::zone::WallTime) -> String {
    format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
}

struct DateWindow {
    lo_day: String,
    hi_excl_day: String,
    text_prefix_len: usize,
    hi_incl_text: Option<String>,
    time_window: Option<(String, String)>,
}

fn parse_wall_minute(s: &str) -> Option<crate::time::zone::WallTime> {
    if s.len() != 16 || s.as_bytes()[10] != b'T' {
        return None;
    }
    let mut wall = parse_wall_iso(&s[..10])?;
    let hh: u8 = s.get(11..13)?.parse().ok()?;
    let mm: u8 = s.get(14..16)?.parse().ok()?;
    if hh >= 24 || mm >= 60 {
        return None;
    }
    wall.hour = i64::from(hh);
    wall.minute = i64::from(mm);
    Some(wall)
}

fn wall_minute_bounds(lo_wall: &str, hi_wall: &str, tz: &str) -> Result<(i64, i64)> {
    let lo_w = parse_wall_minute(lo_wall).ok_or("Invalid time window.")?;
    let hi_w = parse_wall_minute(hi_wall).ok_or("Invalid time window.")?;
    let timezone =
        FireZone::named(if tz.is_empty() { "UTC" } else { tz }).map_err(|_| "Unknown time zone")?;
    let resolve = |w| {
        crate::clock::parse_iso_ms(&timezone.resolve_wall_time_forward(w).instant)
            .ok_or_else(|| QueryError::from("Date is out of range."))
    };
    Ok((resolve(lo_w)?, resolve(hi_w)?))
}

/// The minute a point in time names.
fn minute_window(value: &str) -> Option<(String, String)> {
    parse_wall_minute(value)?;
    let end = shift_temporal(value, 60_000);
    Some((value.to_owned(), end.get(..16)?.to_owned()))
}

pub const NO_END_MS: i64 = 3_600_000;
/// An event with no end lasts [`NO_END_MS`].
const ZONED_END_MS: &str =
    "coalesce(unixepoch(t.ends,'subsec')*1000,unixepoch(t.starts,'subsec')*1000+3600000)";
const FLOATING_END: &str =
    "coalesce(nullif(t.ends,''),strftime('%Y-%m-%dT%H:%M',t.starts,'+3600 seconds'))";

fn parse_date_window(mapped: &str) -> Option<DateWindow> {
    if let Some((start_str, end_str)) = mapped.split_once("..") {
        if start_str.len() == 10
            && end_str.len() == 10
            && parse_wall_iso(start_str).is_some()
            && let Some(end_day) = parse_wall_iso(end_str)
        {
            return Some(DateWindow {
                lo_day: start_str.to_owned(),
                hi_excl_day: format_wall_day(add_wall_days(end_day, 1)),
                text_prefix_len: 10,
                hi_incl_text: Some(end_str.to_owned()),
                time_window: None,
            });
        }
        if start_str.is_ascii()
            && end_str.is_ascii()
            && parse_wall_minute(start_str).is_some()
            && parse_wall_minute(end_str).is_some()
            && let Some(end_day) = parse_wall_iso(&end_str[..10])
        {
            return Some(DateWindow {
                lo_day: start_str[..10].to_owned(),
                hi_excl_day: format_wall_day(add_wall_days(end_day, 1)),
                text_prefix_len: 10,
                hi_incl_text: Some(end_str[..10].to_owned()),
                time_window: Some((start_str.to_owned(), end_str.to_owned())),
            });
        }
        return None;
    }
    if mapped.len() == 10
        && let Some(day) = parse_wall_iso(mapped)
    {
        return Some(DateWindow {
            lo_day: mapped.to_owned(),
            hi_excl_day: format_wall_day(add_wall_days(day, 1)),
            text_prefix_len: 10,
            hi_incl_text: None,
            time_window: None,
        });
    }
    if mapped.is_ascii()
        && mapped.len() >= 16
        && mapped.as_bytes()[10] == b'T'
        && let Some(day) = parse_wall_iso(&mapped[..10])
    {
        return Some(DateWindow {
            lo_day: mapped[..10].to_owned(),
            hi_excl_day: format_wall_day(add_wall_days(day, 1)),
            text_prefix_len: 10,
            hi_incl_text: None,
            time_window: None,
        });
    }
    if mapped.len() == 7 && mapped.as_bytes()[4] == b'-' {
        let year: i32 = mapped[0..4].parse().ok()?;
        let month: u32 = mapped[5..7].parse().ok()?;
        if (1..=12).contains(&month) {
            let (next_y, next_m) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            return Some(DateWindow {
                lo_day: format!("{year:04}-{month:02}-01"),
                hi_excl_day: format!("{next_y:04}-{next_m:02}-01"),
                text_prefix_len: 7,
                hi_incl_text: None,
                time_window: None,
            });
        }
    }
    None
}

fn day_bounds(day: &str, tz: &str) -> Result<(i64, i64)> {
    let day = parse_wall_iso(day).ok_or("Invalid calendar day.")?;
    let timezone =
        FireZone::named(if tz.is_empty() { "UTC" } else { tz }).map_err(|_| "Unknown time zone")?;
    let millis = |d| {
        crate::clock::parse_iso_ms(&timezone.resolve_wall_time_forward(d).instant)
            .ok_or_else(|| QueryError::from("Date is out of range."))
    };
    Ok((millis(day)?, millis(add_wall_days(day, 1))?))
}

#[must_use]
pub fn money_fact(stored: &str) -> Option<(i64, &str, &str)> {
    let (money, day) = stored.split_once(" · ")?;
    let (minor, code) = money.split_once(" minor units ")?;
    Some((minor.parse().ok()?, code, day))
}

/// The amount in a currency's minor units.
///
/// # Errors
/// The sentence for a malformed, too-precise or out-of-range amount.
pub fn minor_value(number: &str, exponent: u8) -> Result<i64> {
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

fn currency_of(kind: &View) -> Result<&'static str> {
    match kind.id {
        "transaction" => Ok("(SELECT currency FROM account WHERE id=t.account_id)"),
        "account" | "budget" => Ok("t.currency"),
        _ => Err("This field has no account currency for aggregation.".into()),
    }
}

#[must_use]
pub fn normalize_query_text(kind: &View, raw: &str) -> String {
    let cleaned = raw
        .trim()
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"");
    let trimmed = cleaned.trim();
    if kind.id == "measurement" {
        let lower = trimmed.to_ascii_lowercase();
        if (lower.contains("resting") && (lower.contains("heart") || lower.contains("hr")))
            || lower == "rhr"
            || lower.contains("heart rate")
        {
            return "resting_hr_bpm".to_owned();
        }
        if lower.contains("sleep") || lower.contains("slept") {
            return "sleep_min".to_owned();
        }
        if lower.contains("step") {
            return "steps".to_owned();
        }
        if lower.contains("calor") || lower.contains("kcal") {
            return "active_energy_kcal".to_owned();
        }
        if lower.contains("weight") {
            return "weight_kg".to_owned();
        }
    }
    let mut words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() >= 2
        && let Some(last) = words.last()
    {
        let last_lower = last.to_ascii_lowercase();
        let strip = match kind.id {
            "note" => matches!(last_lower.as_str(), "note" | "notes"),
            "document" => {
                matches!(
                    last_lower.as_str(),
                    "doc" | "docs" | "document" | "documents"
                )
            }
            "event" => matches!(
                last_lower.as_str(),
                "event"
                    | "events"
                    | "appt"
                    | "appts"
                    | "appointment"
                    | "appointments"
                    | "meeting"
                    | "meetings"
            ),
            "task" => matches!(
                last_lower.as_str(),
                "task" | "tasks" | "reminder" | "reminders"
            ),
            _ => false,
        };
        if strip {
            words.pop();
        }
    }
    if words.len() >= 2 && matches!(words[0].to_ascii_lowercase().as_str(), "the" | "a" | "an") {
        words.remove(0);
    }
    if words.is_empty() {
        trimmed.to_owned()
    } else {
        words.join(" ")
    }
}

fn predicate_sql(
    pred: &Predicate,
    kind: &View,
    source: &Source,
    values: &mut Vec<Bind>,
    depth: usize,
    mut txn: Option<&mut TransactionFilter>,
) -> Result<String> {
    if depth > 4 || pred.kind != kind.id || pred.fields.len() > 64 || pred.except.len() > 8 {
        return Err("This search is too complex. Start a new search.".into());
    }
    let mut clauses = Vec::new();
    if source.entity {
        let k = bind(values, Bind::Text(kind.id.into()));
        clauses.push(format!("e.kind={k} AND e.deleted_at IS NULL"));
    }
    let category = |f: &&Filter| {
        kind.id == "transaction" && matches!(f.name.as_str(), "category_id" | "related")
    };
    for Filter {
        name,
        value: val,
        zone,
    } in pred
        .fields
        .iter()
        .filter(category)
        .chain(pred.fields.iter().filter(|f| !category(f)))
    {
        if name == "tag" && kind.id == "photo" {
            let p = bind(values, Bind::Text(val.clone()));
            clauses.push(format!(
                "(EXISTS (SELECT 1 FROM edge tx JOIN entity te ON te.id=tx.to_id AND te.deleted_at IS NULL WHERE tx.from_id=e.id AND tx.rel='tagged' AND lower(te.title)=lower({p})) OR EXISTS (SELECT 1 FROM entity pe WHERE pe.id=t.place_id AND pe.deleted_at IS NULL AND (instr(lower(pe.title),lower({p}))>0 OR EXISTS (SELECT 1 FROM place pl WHERE pl.id=pe.id AND (instr(lower(coalesce(pl.locality,'')),lower({p}))>0 OR instr(lower(coalesce(pl.address,'')),lower({p}))>0)))) OR EXISTS (SELECT 1 FROM edge ax INDEXED BY edge_reverse JOIN entity ae ON ae.id=ax.from_id AND ae.deleted_at IS NULL WHERE ax.to_id=e.id AND ax.rel='contains' AND instr(lower(ae.title),lower({p}))>0))"
            ));
            continue;
        }
        if name == "parent_id" {
            field(kind, name, source)?;
            if val.trim().is_empty() {
                return Err("Choose a parent.".into());
            }
            if let Some(id) = crate::id::parse_uuid_bytes(val).or_else(|| {
                crate::id::SEEDED_IDS
                    .contains(&val.as_str())
                    .then(|| crate::id::derive_id_bytes(val))
            }) {
                let p = bind(values, Bind::Blob(id.to_vec()));
                clauses.push(format!("e.parent_id={p} AND EXISTS (SELECT 1 FROM entity pe WHERE pe.id=e.parent_id AND pe.deleted_at IS NULL)"));
            } else {
                let p = bind(values, Bind::Text(val.clone()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM entity pe WHERE pe.id=e.parent_id AND pe.deleted_at IS NULL AND replace(replace(pe.title,'’',''''),'‘','''')=replace(replace({p},'’',''''),'‘','''') COLLATE NOCASE)"
                ));
            }
            continue;
        }
        if name == "tag" && source.entity {
            let p = bind(values, Bind::Text(val.clone()));
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM edge tx JOIN entity te ON te.id=tx.to_id AND te.deleted_at IS NULL WHERE tx.from_id=e.id AND tx.rel='tagged' AND lower(te.title)=lower({p}))"
            ));
            continue;
        }
        if name == "album_id" && kind.id == "photo" {
            if let Some(id) = crate::id::parse_uuid_bytes(val) {
                let p = bind(values, Bind::Blob(id.to_vec()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM edge ax INDEXED BY edge_reverse JOIN entity ae ON ae.id=ax.from_id AND ae.deleted_at IS NULL JOIN grouping ag ON ag.id=ae.id AND ag.kind='album' WHERE ax.to_id=e.id AND ax.rel='contains' AND ax.from_id={p})"
                ));
            } else {
                let p = bind(values, Bind::Text(val.clone()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM edge ax INDEXED BY edge_reverse JOIN entity ae ON ae.id=ax.from_id AND ae.deleted_at IS NULL JOIN grouping ag ON ag.id=ae.id AND ag.kind='album' WHERE ax.to_id=e.id AND ax.rel='contains' AND instr(lower(replace(replace(ae.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0)"
                ));
            }
            continue;
        }
        if name == "about_person" && matches!(kind.id, "task" | "note") {
            if let Some(id) = crate::id::parse_uuid_bytes(val) {
                let p = bind(values, Bind::Blob(id.to_vec()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM edge px JOIN entity pe ON pe.id=px.to_id AND pe.kind='person' AND pe.deleted_at IS NULL WHERE px.from_id=e.id AND px.rel='about' AND px.to_id={p})"
                ));
            } else {
                let p = bind(values, Bind::Text(val.clone()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM edge px JOIN entity pe ON pe.id=px.to_id AND pe.kind='person' AND pe.deleted_at IS NULL WHERE px.from_id=e.id AND px.rel='about' AND instr(lower(replace(replace(pe.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0)"
                ));
            }
            continue;
        }
        if name == "with_person" && kind.id == "event" {
            if let Some(id) = crate::id::parse_uuid_bytes(val) {
                let p = bind(values, Bind::Blob(id.to_vec()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM event_guest g WHERE g.event_id=e.id AND g.person_id={p})"
                ));
            } else {
                let p = bind(values, Bind::Text(val.clone()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM event_guest g WHERE g.event_id=e.id AND (instr(lower(replace(replace(coalesce(g.name,''),'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0 OR EXISTS (SELECT 1 FROM entity pe WHERE pe.id=g.person_id AND pe.deleted_at IS NULL AND instr(lower(replace(replace(pe.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0)))"
                ));
            }
            continue;
        }
        if name == "with_person" && kind.id == "photo" {
            if let Some(id) = crate::id::parse_uuid_bytes(val) {
                let p = bind(values, Bind::Blob(id.to_vec()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM edge dx WHERE dx.from_id=e.id AND dx.rel='depicts' AND dx.to_id={p})"
                ));
            } else {
                let p = bind(values, Bind::Text(val.clone()));
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM edge dx JOIN entity de ON de.id=dx.to_id AND de.deleted_at IS NULL WHERE dx.from_id=e.id AND dx.rel='depicts' AND instr(lower(replace(replace(de.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0)"
                ));
            }
            continue;
        }
        if name == "place_id" && matches!(kind.id, "photo" | "event") {
            if let Some(id) = crate::id::parse_uuid_bytes(val) {
                let p = bind(values, Bind::Blob(id.to_vec()));
                clauses.push(format!("t.place_id={p}"));
            } else {
                let p = bind(values, Bind::Text(val.clone()));
                let loc = if kind.id == "event" {
                    format!(
                        " OR instr(lower(replace(replace(coalesce(t.location,''),'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0"
                    )
                } else {
                    String::new()
                };
                clauses.push(format!(
                    "(EXISTS (SELECT 1 FROM entity pe WHERE pe.id=t.place_id AND pe.deleted_at IS NULL AND (instr(lower(replace(replace(pe.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0 OR EXISTS (SELECT 1 FROM place pl WHERE pl.id=pe.id AND (instr(lower(replace(replace(coalesce(pl.locality,''),'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0 OR instr(lower(replace(replace(coalesce(pl.address,''),'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0)))){loc})"
                ));
            }
            continue;
        }
        if let Some(stem) = name.strip_suffix("_null") {
            let is_null = match val.to_ascii_lowercase().as_str() {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return Err(format!("Invalid boolean for {name}").into()),
            };
            let not = if is_null { "NOT " } else { "" };
            let is_kw = if is_null { "IS NULL" } else { "IS NOT NULL" };
            let clause = match (kind.id, stem) {
                ("task", "due") => format!("t.due {is_kw}"),
                ("task", "done_at") => format!("t.done_at {is_kw}"),
                (_, "parent_id") => {
                    field(kind, stem, source)?;
                    format!("e.parent_id {is_kw}")
                }
                ("photo" | "event", "place_id") => format!("t.place_id {is_kw}"),
                ("photo", "album_id") => format!(
                    "{not}EXISTS (SELECT 1 FROM edge ax INDEXED BY edge_reverse WHERE ax.to_id=e.id AND ax.rel='contains')"
                ),
                ("photo", "with_person") => format!(
                    "{not}EXISTS (SELECT 1 FROM edge dx WHERE dx.from_id=e.id AND dx.rel='depicts')"
                ),
                ("event", "with_person") => {
                    format!("{not}EXISTS (SELECT 1 FROM event_guest g WHERE g.event_id=e.id)")
                }
                ("task" | "note", "about_person") => format!(
                    "{not}EXISTS (SELECT 1 FROM edge px WHERE px.from_id=e.id AND px.rel='about')"
                ),
                ("transaction", "category_id") => {
                    format!("{not}EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id=t.id)")
                }
                ("person", "birthday") => format!(
                    "{not}EXISTS (SELECT 1 FROM person_date pd WHERE pd.person_id=e.id AND (lower(pd.kind)='birthday' OR lower(coalesce(pd.label,'')) LIKE '%birthday%'))"
                ),
                ("person", "phone") => format!(
                    "{not}EXISTS (SELECT 1 FROM contact_point cp WHERE cp.person_id=e.id AND cp.kind='phone')"
                ),
                ("person", "email") => format!(
                    "{not}EXISTS (SELECT 1 FROM contact_point cp WHERE cp.person_id=e.id AND cp.kind='email')"
                ),
                _ => {
                    let f = field(kind, stem, source)?;
                    format!("{} {is_kw}", f.expr)
                }
            };
            clauses.push(clause);
            continue;
        }
        if matches!(name.as_str(), "query" | "text") && kind.id == "photo" {
            let p = bind(values, Bind::Text(normalize_query_text(kind, val)));
            clauses.push(format!(
                "(instr(lower(replace(replace(e.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0 OR EXISTS (SELECT 1 FROM derivative d WHERE d.blob=t.blob AND d.variant IN ('caption','text') AND instr(lower(replace(replace(d.text,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0) OR EXISTS (SELECT 1 FROM edge tx JOIN entity te ON te.id=tx.to_id AND te.deleted_at IS NULL WHERE tx.from_id=e.id AND tx.rel='tagged' AND instr(lower(replace(replace(te.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0) OR EXISTS (SELECT 1 FROM edge dx JOIN entity de ON de.id=dx.to_id AND de.deleted_at IS NULL WHERE dx.from_id=e.id AND dx.rel='depicts' AND instr(lower(replace(replace(de.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0) OR EXISTS (SELECT 1 FROM entity pe WHERE pe.id=t.place_id AND pe.deleted_at IS NULL AND (instr(lower(replace(replace(pe.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0 OR EXISTS (SELECT 1 FROM place pl WHERE pl.id=pe.id AND (instr(lower(replace(replace(coalesce(pl.locality,''),'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0 OR instr(lower(replace(replace(coalesce(pl.address,''),'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0)))) OR EXISTS (SELECT 1 FROM edge ax INDEXED BY edge_reverse JOIN entity ae ON ae.id=ax.from_id AND ae.deleted_at IS NULL WHERE ax.to_id=e.id AND ax.rel='contains' AND instr(lower(replace(replace(ae.title,'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0))"
            ));
            continue;
        }
        if matches!(name.as_str(), "query" | "text") && kind.id == "person" {
            let p = bind(values, Bind::Text(normalize_query_text(kind, val)));
            let fold = |col: &str| {
                format!(
                    "instr(lower(replace(replace({col},'’',''''),'‘','''')),lower(replace(replace({p},'’',''''),'‘','''')))>0"
                )
            };
            clauses.push(format!(
                "({} OR {} OR {} OR {} OR {} OR {} OR {} OR EXISTS (SELECT 1 FROM person_org po WHERE po.person_id=e.id AND ({} OR {} OR {})) OR EXISTS (SELECT 1 FROM contact_point cp WHERE cp.person_id=e.id AND ({} OR {})) OR EXISTS (SELECT 1 FROM edge ed INDEXED BY edge_reverse JOIN entity ne ON ne.id=ed.from_id AND ne.kind='note' AND ne.deleted_at IS NULL JOIN note n ON n.id=ne.id WHERE ed.to_id=e.id AND ed.rel='about' AND ({} OR {})))",
                fold("e.title"),
                fold("coalesce(t.nickname,'')"),
                fold("coalesce(t.role,'')"),
                fold("coalesce(t.org,'')"),
                fold("coalesce(t.department,'')"),
                fold("coalesce(t.met,'')"),
                fold("coalesce(t.notes,'')"),
                fold("po.org"),
                fold("coalesce(po.role,'')"),
                fold("coalesce(po.department,'')"),
                fold("cp.value"),
                fold("coalesce(cp.label,'')"),
                fold("ne.title"),
                fold("coalesce(n.body,'')"),
            ));
            continue;
        }
        if name == "upcoming"
            && kind.id == "event"
            && val.len() >= 16
            && val.as_bytes()[10] == b'T'
            && let Some(day_wall) = parse_wall_iso(&val[..10])
            && let (Ok(hh), Ok(mm)) = (val[11..13].parse::<u8>(), val[14..16].parse::<u8>())
            && hh < 24
            && mm < 60
        {
            let mut wall = day_wall;
            wall.hour = i64::from(hh);
            wall.minute = i64::from(mm);
            let timezone = FireZone::named(if zone.is_empty() { "UTC" } else { zone })
                .map_err(|_| "Unknown time zone")?;
            let now_ms =
                crate::clock::parse_iso_ms(&timezone.resolve_wall_time_forward(wall).instant)
                    .ok_or_else(|| QueryError::from("Date is out of range."))?;
            let floor = bind(
                values,
                Bind::Text(format_wall_day(add_wall_days(day_wall, -1))),
            );
            clauses.push(format!("t.starts>={floor}"));
            let now_b = bind(values, Bind::Int(now_ms));
            let wall_b = bind(values, Bind::Text(val[..16].to_owned()));
            clauses.push(format!(
                "((t.timing='zoned' AND unixepoch(t.starts,'subsec')*1000>={now_b}) OR (t.timing!='zoned' AND t.starts>={wall_b})) AND t.status!='cancelled'"
            ));
            continue;
        }
        if matches!(name.as_str(), "flow" | "flow_not") && kind.id == "transaction" {
            let out = match val.as_str() {
                "out" => true,
                "in" => false,
                _ => return Err(format!("Invalid flow filter {val}").into()),
            };
            let outgoing = out != (name == "flow_not");
            if let Some(txn) = txn.as_deref_mut() {
                if txn
                    .outflow
                    .replace(outgoing)
                    .is_some_and(|previous| previous != outgoing)
                {
                    clauses.push("0=1".into());
                }
            } else {
                clauses.push(
                    if outgoing {
                        "t.amount_minor<0"
                    } else {
                        "t.amount_minor>=0"
                    }
                    .into(),
                );
            }
            if !pred
                .fields
                .iter()
                .any(|f| f.name == "status" || f.name == "status_not")
            {
                clauses.push("t.status='posted'".to_owned());
            }
            if !pred
                .fields
                .iter()
                .any(|f| f.name == "transfer" || f.name == "transfer_not")
            {
                clauses.push(NOT_TRANSFER.into());
            }
            continue;
        }
        if matches!(
            (kind.id, name.as_str()),
            ("transaction", "account_id")
                | ("budget" | "rule", "category_id")
                | ("rule", "account_id")
                | ("category", "parent_id")
        ) && let Some(id) = crate::id::parse_uuid_bytes(val).or_else(|| {
            val.strip_prefix("category:")
                .filter(|s| !s.is_empty() && name == "category_id")
                .map(|_| crate::id::derive_id_bytes(val))
        }) {
            let p = bind(values, Bind::Blob(id.to_vec()));
            clauses.push(format!("t.{name}={p}"));
            continue;
        }
        if name == "category_id" && kind.id == "transaction" {
            let part = if let Some(id) = crate::id::parse_uuid_bytes(val).or_else(|| {
                val.strip_prefix("category:")
                    .is_some_and(|s| !s.is_empty())
                    .then(|| crate::id::derive_id_bytes(val))
            }) {
                split_category(&bind(values, Bind::Blob(id.to_vec())))
            } else {
                let slot = bind(values, Bind::Text(val.trim().to_owned()));
                format!(
                    "EXISTS (SELECT 1 FROM entity c LEFT JOIN entity parent ON parent.id=c.parent_id AND parent.deleted_at IS NULL WHERE c.id=s.category_id AND c.deleted_at IS NULL AND (c.title={slot} COLLATE NOCASE OR parent.title={slot} COLLATE NOCASE))"
                )
            };
            if let Some(txn) = txn.as_deref_mut() {
                txn.parts.push(part.clone());
            }
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id=t.id AND {part})"
            ));
            continue;
        }
        if name == "related" && kind.id == "transaction" {
            let found = related(val).ok_or_else(|| format!("Unknown related term {val}"))?;
            clauses.push(match &found.covers {
                Covers::Category(slug) => {
                    let id = crate::id::derive_id_bytes(slug).to_vec();
                    let part = split_category(&bind(values, Bind::Blob(id)));
                    if let Some(txn) = txn.as_deref_mut() {
                        txn.parts.push(part.clone());
                    }
                    format!("EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id=t.id AND {part})")
                }
                Covers::Titles { words, .. } => {
                    let any: Vec<String> = words
                        .iter()
                        .map(|word| {
                            let p = bind(values, Bind::Text((*word).to_owned()));
                            format!("instr(lower(e.title),{p})>0")
                        })
                        .collect();
                    format!("({})", any.join(" OR "))
                }
            });
            continue;
        }
        if name == "reconnect" && kind.id == "person" {
            match val.to_ascii_lowercase().as_str() {
                "true" | "1" => clauses.push("(t.cadence_days>0)".into()),
                "false" | "0" => {
                    clauses.push("(t.cadence_days IS NULL OR t.cadence_days<=0)".into())
                }
                _ => return Err(format!("Invalid boolean for {name}").into()),
            }
            continue;
        }
        if name == "birthday_month" && kind.id == "person" {
            if val.len() != 2 || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("Invalid month for {name}").into());
            }
            let lo_b = bind(values, Bind::Text(format!("{val}-01")));
            let hi_b = bind(values, Bind::Text(format!("{val}-31")));
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM person_date pd WHERE pd.person_id=e.id AND (lower(pd.kind)='birthday' OR lower(coalesce(pd.label,'')) LIKE '%birthday%') AND length(pd.date)>=7 AND substr(pd.date,-5)>={lo_b} AND substr(pd.date,-5)<={hi_b})"
            ));
            continue;
        }
        if name == "birthday_mmdd" && kind.id == "person" {
            let p = bind(values, Bind::Text(val.clone()));
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM person_date pd WHERE pd.person_id=e.id AND (lower(pd.kind)='birthday' OR lower(coalesce(pd.label,'')) LIKE '%birthday%') AND length(pd.date)>=7 AND substr(pd.date,-5)={p})"
            ));
            continue;
        }
        if name == "birthday_range" && kind.id == "person" {
            let (lo, hi) = val
                .split_once("..")
                .ok_or_else(|| QueryError::from("Invalid birthday range."))?;
            let lo_b = bind(values, Bind::Text(lo.to_owned()));
            let hi_b = bind(values, Bind::Text(hi.to_owned()));
            let cond = if lo <= hi {
                format!("substr(pd.date,-5)>={lo_b} AND substr(pd.date,-5)<={hi_b}")
            } else {
                format!("(substr(pd.date,-5)>={lo_b} OR substr(pd.date,-5)<={hi_b})")
            };
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM person_date pd WHERE pd.person_id=e.id AND (lower(pd.kind)='birthday' OR lower(coalesce(pd.label,'')) LIKE '%birthday%') AND length(pd.date)>=7 AND {cond})"
            ));
            continue;
        }
        if matches!(name.as_str(), "phone" | "email" | "phone_not" | "email_not")
            && kind.id == "person"
        {
            let (cp_kind, neg) = if let Some(k) = name.strip_suffix("_not") {
                (k, "NOT ")
            } else {
                (name.as_str(), "")
            };
            let p = bind(values, Bind::Text(val.clone()));
            clauses.push(format!(
                "{neg}EXISTS (SELECT 1 FROM contact_point cp WHERE cp.person_id=e.id AND cp.kind='{cp_kind}' AND instr(lower(cp.value),lower({p}))>0)"
            ));
            continue;
        }
        if matches!(name.as_str(), "repeating" | "repeating_not")
            && matches!(kind.id, "event" | "task")
        {
            let flag = match val.to_ascii_lowercase().as_str() {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return Err(format!("Invalid boolean for {name}").into()),
            };
            let want_repeating = if name == "repeating_not" { !flag } else { flag };
            clauses.push(if want_repeating {
                "(t.rule IS NOT NULL AND t.rule!='')".into()
            } else {
                "(t.rule IS NULL OR t.rule='')".into()
            });
            continue;
        }
        if name == "day" && kind.id == "measurement" && val.contains(',') {
            let days: Vec<&str> = val
                .split(',')
                .map(str::trim)
                .filter(|s| s.len() == 10)
                .take(14)
                .collect();
            if source.readings && !days.is_empty() {
                let spans = days
                    .into_iter()
                    .map(|day| {
                        let (lo, hi) = day_bounds(day, zone)?;
                        let lo = bind(values, Bind::Int(lo));
                        let hi = bind(values, Bind::Int(hi));
                        Ok(format!("(t.at>={lo} AND t.at<{hi})"))
                    })
                    .collect::<Result<Vec<_>>>()?;
                clauses.push(format!("({})", spans.join(" OR ")));
                continue;
            }
            if !days.is_empty() {
                let slots: Vec<String> = days
                    .into_iter()
                    .map(|d| bind(values, Bind::Text(d.to_owned())))
                    .collect();
                clauses.push(format!("t.day IN ({})", slots.join(",")));
                continue;
            }
        }
        let (base_name, cmp) = if let Some(stem) = name.strip_suffix("_before") {
            (stem, Some('<'))
        } else if let Some(stem) = name.strip_suffix("_through") {
            (stem, Some('L'))
        } else if let Some(stem) = name.strip_suffix("_after") {
            (stem, Some('>'))
        } else if let Some(stem) = name.strip_suffix("_from") {
            (stem, Some('G'))
        } else if let Some(stem) = name.strip_suffix("_not") {
            (stem, Some('!'))
        } else {
            (name.as_str(), None)
        };
        let f = field(kind, base_name, source)?;
        let expr = if kind.id == "transaction"
            && base_name == "amount"
            && let Some(scope) = txn.as_deref()
        {
            scope.amount()
        } else {
            f.expr
        };
        if f.ty == "enum"
            && kind
                .fields
                .iter()
                .any(|f| f.name == base_name && !f.values.contains(&val.as_str()))
        {
            return Err(format!("Invalid value for {name}").into());
        }
        let mapped = val.as_str();
        if matches!(f.ty, "epoch" | "temporal" | "date")
            && let Some(DateWindow {
                lo_day,
                hi_excl_day,
                text_prefix_len,
                hi_incl_text,
                time_window,
            }) = parse_date_window(mapped)
        {
            let lo = day_bounds(&lo_day, zone)?.0;
            let hi = day_bounds(&hi_excl_day, zone)?.0;
            if f.ty == "epoch" {
                let lo_b = bind(values, Bind::Int(lo));
                let hi_b = bind(values, Bind::Int(hi));
                let epoch_clause = match cmp {
                    Some('<') => format!("({expr}<{lo_b})"),
                    Some('L') => format!("({expr}<{hi_b})"),
                    Some('>') => format!("({expr}>={hi_b})"),
                    Some('G') => format!("({expr}>={lo_b})"),
                    Some('!') => format!("({expr}<{lo_b} OR {expr}>={hi_b})"),
                    _ => format!("({expr}>={lo_b} AND {expr}<{hi_b})"),
                };
                if kind.id == "note" && expr == "e.created_at" {
                    let lo_s = bind(values, Bind::Text(lo_day));
                    let hi_s = bind(values, Bind::Text(hi_excl_day));
                    let journal_clause = match cmp {
                        Some('<') => format!("(t.journal_on<{lo_s})"),
                        Some('L') => format!("(t.journal_on<{hi_s})"),
                        Some('>') => format!("(t.journal_on>={hi_s})"),
                        Some('G') => format!("(t.journal_on>={lo_s})"),
                        Some('!') => format!("(t.journal_on<{lo_s} OR t.journal_on>={hi_s})"),
                        _ => format!("(t.journal_on>={lo_s} AND t.journal_on<{hi_s})"),
                    };
                    clauses.push(format!(
                        "((t.journal_on IS NOT NULL AND {journal_clause}) OR (t.journal_on IS NULL AND {epoch_clause}))"
                    ));
                } else {
                    clauses.push(epoch_clause);
                }
            } else if f.ty == "temporal" {
                let timing = if kind.id == "task" {
                    "t.due_timing"
                } else {
                    "t.timing"
                };
                if kind.id == "event" && base_name == "starts" {
                    match cmp {
                        Some('<') => {
                            if let Some(lo_wall) = parse_wall_iso(&lo_day) {
                                let hi_env = bind(
                                    values,
                                    Bind::Text(format_wall_day(add_wall_days(lo_wall, 1))),
                                );
                                clauses.push(format!("(t.starts<{hi_env})"));
                            }
                        }
                        Some('L') => {
                            if let Some(hi_wall) = parse_wall_iso(&hi_excl_day) {
                                let hi_env = bind(
                                    values,
                                    Bind::Text(format_wall_day(add_wall_days(hi_wall, 1))),
                                );
                                clauses.push(format!("(t.starts<{hi_env})"));
                            }
                        }
                        Some('>') => {
                            if let Some(hi_wall) = parse_wall_iso(&hi_excl_day) {
                                let lo_env = bind(
                                    values,
                                    Bind::Text(format_wall_day(add_wall_days(hi_wall, -1))),
                                );
                                clauses.push(format!("(t.starts>={lo_env})"));
                            }
                        }
                        Some('G') => {
                            if let Some(lo_wall) = parse_wall_iso(&lo_day) {
                                let lo_env = bind(
                                    values,
                                    Bind::Text(format_wall_day(add_wall_days(lo_wall, -1))),
                                );
                                clauses.push(format!("(t.starts>={lo_env})"));
                            }
                        }
                        _ => {
                            if let (Some(lo_wall), Some(hi_wall)) =
                                (parse_wall_iso(&lo_day), parse_wall_iso(&hi_excl_day))
                            {
                                let lo_env = bind(
                                    values,
                                    Bind::Text(format_wall_day(add_wall_days(lo_wall, -1))),
                                );
                                let hi_env = bind(
                                    values,
                                    Bind::Text(format_wall_day(add_wall_days(hi_wall, 1))),
                                );
                                clauses.push(format!("(t.starts>={lo_env} AND t.starts<{hi_env})"));
                            }
                        }
                    }
                    if let Some(side @ ('<' | 'L' | '>' | 'G')) = cmp
                        && let Some((wall, next)) = minute_window(mapped)
                    {
                        let at = wall_minute_bounds(&wall, &next, zone)?.0;
                        let (at, wall) =
                            (bind(values, Bind::Int(at)), bind(values, Bind::Text(wall)));
                        let day = bind(values, Bind::Text(lo_day));
                        clauses.push(if matches!(side, '<' | 'L') {
                            format!("(({timing}='all-day' AND substr(t.starts,1,10)<={day}) OR ({timing}='zoned' AND unixepoch(t.starts,'subsec')*1000<{at}) OR ({timing}='floating' AND t.starts<{wall}))")
                        } else {
                            format!("(({timing}='all-day' AND substr(t.starts,1,10)>={day}) OR ({timing}='zoned' AND {ZONED_END_MS}>{at}) OR ({timing}='floating' AND {FLOATING_END}>{wall}))")
                        });
                        continue;
                    }
                }
                let time_window = time_window.or_else(|| {
                    (kind.id == "event" && base_name == "starts")
                        .then(|| minute_window(mapped))
                        .flatten()
                });
                if cmp.is_none()
                    && let Some((lo_wall, hi_wall)) = time_window
                {
                    let (lo_ms, hi_ms) = wall_minute_bounds(&lo_wall, &hi_wall, zone)?;
                    let lo_ms_b = bind(values, Bind::Int(lo_ms));
                    let hi_ms_b = bind(values, Bind::Int(hi_ms));
                    let lo_w_b = bind(values, Bind::Text(lo_wall));
                    let hi_w_b = bind(values, Bind::Text(hi_wall));
                    let s_b = bind(values, Bind::Text(lo_day.clone()));
                    let e_b = bind(
                        values,
                        Bind::Text(hi_incl_text.clone().unwrap_or_else(|| lo_day.clone())),
                    );
                    if kind.id == "event" && base_name == "starts" {
                        clauses.push(format!(
                            "(({timing}='all-day' AND substr(t.starts,1,10)>={s_b} AND substr(t.starts,1,10)<={e_b}) OR ({timing}='zoned' AND unixepoch(t.starts,'subsec')*1000<{hi_ms_b} AND {ZONED_END_MS}>{lo_ms_b}) OR ({timing}='floating' AND t.starts<{hi_w_b} AND {FLOATING_END}>{lo_w_b}))"
                        ));
                    } else {
                        clauses.push(format!(
                            "(({timing}='all_day' AND substr({expr},1,10)>={s_b} AND substr({expr},1,10)<={e_b}) OR ({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={lo_ms_b} AND unixepoch({expr},'subsec')*1000<{hi_ms_b}) OR ({timing}='floating' AND substr({expr},1,16)>={lo_w_b} AND substr({expr},1,16)<{hi_w_b}))"
                        ));
                    }
                    continue;
                }
                let lo_b = bind(values, Bind::Int(lo));
                let hi_b = bind(values, Bind::Int(hi));
                match hi_incl_text {
                    Some(end_day) => {
                        let s_b = bind(values, Bind::Text(lo_day));
                        let e_b = bind(values, Bind::Text(end_day));
                        match cmp {
                            Some('<') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000<{lo_b}) OR ({timing}!='zoned' AND substr({expr},1,10)<{s_b}))")),
                            Some('L') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000<{hi_b}) OR ({timing}!='zoned' AND substr({expr},1,10)<={e_b}))")),
                            Some('>') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={hi_b}) OR ({timing}!='zoned' AND substr({expr},1,10)>{e_b}))")),
                            Some('G') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={lo_b}) OR ({timing}!='zoned' AND substr({expr},1,10)>={s_b}))")),
                            Some('!') => clauses.push(format!("(({timing}='zoned' AND (unixepoch({expr},'subsec')*1000<{lo_b} OR unixepoch({expr},'subsec')*1000>={hi_b})) OR ({timing}!='zoned' AND (substr({expr},1,10)<{s_b} OR substr({expr},1,10)>{e_b})))")),
                            _ => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={lo_b} AND unixepoch({expr},'subsec')*1000<{hi_b}) OR ({timing}!='zoned' AND substr({expr},1,10)>={s_b} AND substr({expr},1,10)<={e_b}))")),
                        }
                    }
                    None => {
                        let prefix = mapped.get(..text_prefix_len).unwrap_or(mapped);
                        let m_b = bind(values, Bind::Text(prefix.into()));
                        match cmp {
                            Some('<') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000<{lo_b}) OR ({timing}!='zoned' AND substr({expr},1,{text_prefix_len})<{m_b}))")),
                            Some('L') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000<{hi_b}) OR ({timing}!='zoned' AND substr({expr},1,{text_prefix_len})<={m_b}))")),
                            Some('>') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={hi_b}) OR ({timing}!='zoned' AND substr({expr},1,{text_prefix_len})>{m_b}))")),
                            Some('G') => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={lo_b}) OR ({timing}!='zoned' AND substr({expr},1,{text_prefix_len})>={m_b}))")),
                            Some('!') => clauses.push(format!("(({timing}='zoned' AND (unixepoch({expr},'subsec')*1000<{lo_b} OR unixepoch({expr},'subsec')*1000>={hi_b})) OR ({timing}!='zoned' AND substr({expr},1,{text_prefix_len})!={m_b}))")),
                            _ => clauses.push(format!("(({timing}='zoned' AND unixepoch({expr},'subsec')*1000>={lo_b} AND unixepoch({expr},'subsec')*1000<{hi_b}) OR ({timing}!='zoned' AND substr({expr},1,{text_prefix_len})={m_b}))")),
                        }
                    }
                }
            } else {
                let sleep_next_day = kind.id == "measurement"
                    && base_name == "day"
                    && cmp.is_none()
                    && pred
                        .fields
                        .iter()
                        .any(|pf| pf.name == "metric" && pf.value.starts_with("sleep_"))
                    && mapped.len() >= 16
                    && mapped.as_bytes()[10] == b'T'
                    && mapped
                        .get(11..13)
                        .and_then(|h| h.parse::<u8>().ok())
                        .is_some_and(|h| h >= 18);
                let sleep_shifted = sleep_next_day
                    .then(|| {
                        parse_wall_iso(&mapped[..10]).map(|d| format_wall_day(add_wall_days(d, 1)))
                    })
                    .flatten();
                let text_prefix_len = if kind.id == "budget" {
                    7
                } else {
                    text_prefix_len
                };
                match hi_incl_text {
                    Some(end) if kind.id == "budget" => {
                        let mut month = |day: &str| bind(values, Bind::Text(day[..7].to_owned()));
                        clauses.push(match cmp {
                            Some('<') => format!("({expr}<{})", month(&lo_day)),
                            Some('L') => format!("({expr}<={})", month(&end)),
                            Some('>') => format!("({expr}>{})", month(&end)),
                            Some('G') => format!("({expr}>={})", month(&lo_day)),
                            Some('!') => format!(
                                "({expr} NOT BETWEEN {} AND {})",
                                month(&lo_day),
                                month(&end)
                            ),
                            _ => format!("({expr} BETWEEN {} AND {})", month(&lo_day), month(&end)),
                        });
                    }
                    Some(_) => {
                        let lo_s = bind(values, Bind::Text(lo_day));
                        let hi_s = bind(values, Bind::Text(hi_excl_day));
                        match cmp {
                            Some('<') => clauses.push(format!("({expr}<{lo_s})")),
                            Some('L') => clauses.push(format!("({expr}<{hi_s})")),
                            Some('>') => clauses.push(format!("({expr}>={hi_s})")),
                            Some('G') => clauses.push(format!("({expr}>={lo_s})")),
                            Some('!') => clauses.push(format!("({expr}<{lo_s} OR {expr}>={hi_s})")),
                            _ => clauses.push(format!("({expr}>={lo_s} AND {expr}<{hi_s})")),
                        }
                    }
                    None if text_prefix_len == 7 && kind.id != "budget" => {
                        let lo_s = bind(values, Bind::Text(lo_day));
                        let hi_s = bind(values, Bind::Text(hi_excl_day));
                        match cmp {
                            Some('<') => clauses.push(format!("({expr}<{lo_s})")),
                            Some('L') => clauses.push(format!("({expr}<{hi_s})")),
                            Some('>') => clauses.push(format!("({expr}>={hi_s})")),
                            Some('G') => clauses.push(format!("({expr}>={lo_s})")),
                            Some('!') => clauses.push(format!("({expr}<{lo_s} OR {expr}>={hi_s})")),
                            _ => clauses.push(format!("({expr}>={lo_s} AND {expr}<{hi_s})")),
                        }
                    }
                    None => {
                        let prefix = sleep_shifted
                            .as_deref()
                            .unwrap_or_else(|| mapped.get(..text_prefix_len).unwrap_or(mapped));
                        let m_b = bind(values, Bind::Text(prefix.into()));
                        let op = match cmp {
                            Some('<') => "<",
                            Some('L') => "<=",
                            Some('>') => ">",
                            Some('G') => ">=",
                            Some('!') => "!=",
                            _ => "=",
                        };
                        if (kind.id == "budget" && text_prefix_len == 7)
                            || (kind.id == "transaction"
                                && base_name == "posted_on"
                                && text_prefix_len == 10)
                        {
                            clauses.push(format!("({expr}){op}{m_b}"));
                        } else {
                            clauses.push(format!("substr({expr},1,{text_prefix_len}){op}{m_b}"));
                        }
                    }
                }
            }
            continue;
        }
        if f.ty == "text" && matches!(base_name, "query" | "text") {
            let normalized = normalize_query_text(kind, mapped);
            let tokens: Vec<&str> = normalized.split_whitespace().take(4).collect();
            let token_match = |tok: &str, values: &mut Vec<Bind>| -> String {
                let single = |term: &str, values: &mut Vec<Bind>| -> String {
                    let folded_tok = term
                        .replace(['\u{2019}', '\u{2018}'], "'")
                        .replace(['\u{201D}', '\u{201C}'], "\"");
                    let p = bind(values, Bind::Text(folded_tok));
                    if term.len() <= 3 && term.bytes().all(|b| b.is_ascii_alphabetic()) {
                        format!(
                            "instr(' ' || lower(replace(replace(replace(replace(replace({expr}, '''', ' '), '’', ' '), ',', ' '), '-', ' '), '.', ' ')) || ' ', ' ' || lower({p}) || ' ')>0"
                        )
                    } else {
                        format!(
                            "instr(lower(replace(replace(replace(replace({expr}, '’', ''''), '‘', ''''), '”', '\"'), '“', '\"')),lower({p}))>0"
                        )
                    }
                };
                let alt = if kind.id == "transaction" {
                    match tok.to_ascii_lowercase().as_str() {
                        "amazon" => Some("amzn"),
                        "amzn" => Some("amazon"),
                        "mcdonalds" => Some("mcd"),
                        "mcd" => Some("mcdonalds"),
                        _ => None,
                    }
                } else {
                    None
                };
                match alt {
                    Some(alias) => {
                        format!("({} OR {})", single(tok, values), single(alias, values))
                    }
                    None => single(tok, values),
                }
            };
            if tokens.len() >= 2 {
                let parts: Vec<String> = tokens
                    .into_iter()
                    .map(|tok| token_match(tok, values))
                    .collect();
                clauses.push(format!("({})", parts.join(" AND ")));
                continue;
            }
            clauses.push(token_match(&normalized, values));
            continue;
        }
        let arg = match f.ty {
            "number" => Bind::Real(
                mapped
                    .parse()
                    .map_err(|_| format!("Invalid number for {name}"))?,
            ),
            "bool" => Bind::Int(match mapped {
                "true" | "1" => 1,
                "false" | "0" => 0,
                _ => return Err(format!("Invalid boolean for {name}").into()),
            }),
            "money" => {
                let (number, code) = mapped
                    .split_once(' ')
                    .ok_or_else(|| format!("Supply a currency for {name}"))?;
                let currency = currency_of(kind)?;
                let code_bind = bind(values, Bind::Text(code.to_owned()));
                clauses.push(format!("{currency}={code_bind}"));
                Bind::Int(minor_value(
                    number,
                    centraid_ontology::money::minor_units(code),
                )?)
            }
            "text" if kind.id == "workout" && base_name == "kind" => {
                Bind::Text(crate::model::fold_label(mapped))
            }
            "text" => Bind::Text(
                mapped
                    .replace(['\u{2019}', '\u{2018}'], "'")
                    .replace(['\u{201D}', '\u{201C}'], "\""),
            ),
            _ => Bind::Text(mapped.into()),
        };
        let p = bind(values, arg);
        let op = match cmp {
            Some('<') => "<",
            Some('L') => "<=",
            Some('>') => ">",
            Some('G') => ">=",
            Some('!') => "!=",
            _ => "=",
        };
        let cond = match f.ty {
            "text" if kind.id == "workout" && base_name == "kind" => {
                format!(
                    "(SELECT k.key FROM grouping k WHERE k.id=t.type_id AND k.kind='workout_kind'){op}{p}"
                )
            }
            "text" if base_name == "currency" => format!("{expr}{op}upper({p})"),
            "text" => {
                let needle = format!(
                    "lower(replace(replace(replace(replace({expr}, '’', ''''), '‘', ''''), '”', '\"'), '“', '\"'))"
                );
                if op == "!=" {
                    format!("instr({needle},lower({p}))=0")
                } else {
                    format!("instr({needle},lower({p}))>0")
                }
            }
            "date" if mapped.len() == 10 => format!("substr({expr},1,10){op}{p}"),
            "money" if !mapped.trim_start().starts_with('-') => format!("abs({expr}){op}{p}"),
            _ => format!("({expr}){op}{p}"),
        };
        clauses.push(cond);
    }
    if let Some(ids) = &pred.only {
        let keys: Vec<String> = ids
            .iter()
            .map(|id| bind(values, Bind::Blob(id.clone())))
            .collect();
        clauses.push(match keys.as_slice() {
            [] => "0=1".into(),
            [key] => format!("{}={key}", source.key),
            // The + keeps several keys from driving the read, which would sort its rows again.
            _ => format!("+{} IN ({})", source.key, keys.join(",")),
        });
    }
    for raw in &pred.omitted {
        let p = bind(values, Bind::Blob(raw.clone()));
        clauses.push(format!("{}!={p}", source.key));
    }
    for except in &pred.except {
        let condition = predicate_sql(except, kind, source, values, depth + 1, None)?;
        clauses.push(format!("NOT coalesce(({condition}),0)"));
    }
    Ok(if clauses.is_empty() {
        "1".into()
    } else {
        clauses.join(" AND ")
    })
}

/// The rows a predicate matches: its `FROM … WHERE …` clause and that clause's binds.
pub struct Matched {
    filtered: Vec<String>,
    kind: &'static View,
    source: Source,
    from: String,
    condition: String,
    binds: Vec<Bind>,
    prefers_oldest_first: bool,
    txn: TransactionFilter,
    metric: Option<crate::lookups::ChatMetric>,
}

/// Compile a predicate to the rows it matches.
///
/// # Errors
/// The sentence for an unknown kind or filter, a malformed value, or a search too complex.
pub fn matched(predicate: &Predicate) -> Result<Matched> {
    let kind = kind(&predicate.kind)?;
    let mut metric = None;
    if kind.id == "measurement" {
        for field in &predicate.fields {
            if field.name == "metric" {
                if metric.is_some() {
                    return Err("Choose a single health metric.".into());
                }
                metric = Some(
                    crate::lookups::chat_metric(&field.value)
                        .ok_or("That health metric is unavailable in Chat.")?,
                );
            }
        }
    }
    let mut source = if metric.is_some_and(|m| m.timed) {
        Source::readings()
    } else {
        Source::of(kind)
    };
    let named = |name: &str| predicate.fields.iter().any(|f| f.name == name);
    let by_due = kind.id == "task" && named("status") && named("due_before");
    let by_start = kind.id == "event"
        && (named("starts")
            || named("starts_before")
            || named("starts_after")
            || named("upcoming"));
    let by_photo = kind.id == "photo";
    let by_txn = kind.id == "transaction";
    if by_due {
        source.stamp = "t.due";
        source.tie = "t.id";
    } else if by_start {
        source.stamp = "t.starts";
        source.tie = "t.id";
    } else if by_photo {
        source.stamp = "t.effective_at";
        source.tie = "t.id";
    } else if by_txn {
        source.stamp = "t.posted_on";
        source.tie = "t.id";
    }
    let by_parent = kind.id == "task"
        && predicate
            .fields
            .iter()
            .any(|f| f.name == "parent_id" && crate::id::parse_uuid_bytes(&f.value).is_some());
    if by_parent {
        source.stamp = "e.updated_at";
        source.tie = "e.id";
    }
    let mut binds = Vec::new();
    if kind.id == "person" {
        binds.push(Bind::Int(predicate.as_of_ms));
    }
    let mut txn = TransactionFilter::default();
    let clause = predicate_sql(predicate, kind, &source, &mut binds, 0, Some(&mut txn))?;
    let driven = if by_parent {
        "entity e INDEXED BY entity_by_home CROSS JOIN task t ON t.id=e.id".to_owned()
    } else if by_due {
        "task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id=t.id".to_owned()
    } else if by_start {
        "event t INDEXED BY event_by_start CROSS JOIN entity e ON e.id=t.id".to_owned()
    } else if by_photo {
        "photo t INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id=t.id".to_owned()
    } else if by_txn {
        "txn t INDEXED BY txn_by_day CROSS JOIN entity e ON e.id=t.id".to_owned()
    } else if source.entity {
        source.from.replacen(
            "entity e JOIN",
            "entity e INDEXED BY entity_by_updated CROSS JOIN",
            1,
        )
    } else {
        source.from.clone()
    };
    let from = txn.filtered_from(&driven, &clause);
    Ok(Matched {
        filtered: predicate.fields.iter().map(|f| f.name.clone()).collect(),
        kind,
        source,
        from,
        condition: clause,
        binds,
        prefers_oldest_first: by_start,
        txn,
        metric,
    })
}

impl Matched {
    fn amount_expr(&self) -> String {
        self.txn.amount()
    }

    fn facts(&self) -> std::borrow::Cow<'_, str> {
        if self.txn.parts.is_empty() {
            return self.source.facts.into();
        }
        self.source
            .facts
            .replacen("t.amount_minor", &self.amount_expr(), 1)
            .into()
    }

    #[must_use]
    pub fn kind(&self) -> &'static View {
        self.kind
    }

    #[must_use]
    pub fn prefers_oldest_first(&self) -> bool {
        self.prefers_oldest_first
    }

    /// How many rows match, read no further than `cap` rows: a count of `cap` means "at least".
    #[must_use]
    pub fn count(&self, cap: usize) -> Compiled {
        Compiled {
            sql: format!(
                "SELECT count(*) FROM (SELECT 1 {} ORDER BY {},{} LIMIT {cap})",
                self.from, self.source.stamp, self.source.tie
            ),
            binds: self.binds.clone(),
        }
    }

    /// Whether comparing amounts across the matched rows requires a currency conversion.
    ///
    /// # Errors
    /// The kind has no currency.
    pub fn mixed_currencies(&self) -> Result<Compiled> {
        let currency = currency_of(self.kind)?;
        Ok(Compiled {
            sql: format!(
                "SELECT min({currency}) IS NOT max({currency}) {}",
                self.from
            ),
            binds: self.binds.clone(),
        })
    }

    /// The newest `cap` keys, for a working set. Empty for a kind whose rows are not entities.
    #[must_use]
    pub fn ids(&self, cap: usize) -> Option<Compiled> {
        self.source.entity.then(|| Compiled {
            sql: format!(
                "SELECT {} {} ORDER BY {} DESC,{} DESC LIMIT {cap}",
                self.source.key, self.from, self.source.stamp, self.source.tie
            ),
            binds: self.binds.clone(),
        })
    }

    /// A page of `(key, stamp, title, facts)` rows after a boundary, `limit` rows long.
    ///
    /// # Errors
    /// The sentence for a boundary that is not one of this kind's.
    pub fn page(&self, after: Option<&Boundary>, sort: Sort, limit: usize) -> Result<Compiled> {
        let mut binds = self.binds.clone();
        let src = &self.source;
        if matches!(sort, Sort::By { .. }) {
            return self.ordered_page(after, sort, false, limit, None);
        }
        let back = sort == Sort::OldestFirst;
        let order = if back { "ASC" } else { "DESC" };
        let cmp = if back { ">" } else { "<" };
        let mut order_by = format!("{} {order},{} {order}", src.stamp, src.tie);
        let budget = self.kind.id == "budget";
        if budget {
            order_by.push_str(&format!(",t.currency {order}"));
        }
        let mut tail = String::new();
        if let Some(at) = after {
            let stamp = bind(&mut binds, at.stamp.bind()?);
            if budget {
                let key = budget_key(&at.key)?;
                if !matches!(&at.stamp, Stamp::Text(month) if month == key.month) {
                    return Err("Invalid saved cursor".into());
                }
                let category = bind(&mut binds, Bind::Blob(key.category.to_vec()));
                let currency = bind(&mut binds, Bind::Text(key.currency.into()));
                tail = format!(
                    " AND (t.month,t.category_id,t.currency) {cmp} ({stamp},{category},{currency})"
                );
            } else {
                let tie = bind(&mut binds, tie_of(self.kind, &at.key)?);
                tail = format!(" AND ({},{}) {cmp} ({stamp},{tie})", src.stamp, src.tie);
            }
        }
        Ok(Compiled {
            sql: format!(
                "SELECT {},{},{},{} {}{tail} ORDER BY {order_by} LIMIT {limit}",
                src.key,
                src.stamp,
                src.title,
                self.facts(),
                self.from
            ),
            binds,
        })
    }

    pub fn ordered_page(
        &self,
        after: Option<&Boundary>,
        sort: Sort,
        back: bool,
        limit: usize,
        today_mmdd: Option<&str>,
    ) -> Result<Compiled> {
        let (key, descending) = match sort {
            Sort::NewestFirst => (OrderKey::Chronological, true),
            Sort::OldestFirst => (OrderKey::Chronological, false),
            Sort::By { key, descending } => {
                if !table_from_kind(self.kind)
                    .columns
                    .iter()
                    .any(|c| c.order == Some(key))
                {
                    return Err("That order is unavailable for these records.".into());
                }
                (key, descending)
            }
        };
        let reversed = descending != back;
        if key == OrderKey::Chronological {
            let direction = if reversed {
                Sort::NewestFirst
            } else {
                Sort::OldestFirst
            };
            return self.page(after, direction, limit);
        }
        let src = &self.source;
        let mut binds = self.binds.clone();
        let mut from = self.from.clone();
        let mut title_tie = false;
        let expr = match key {
            OrderKey::Value => return self.ranked_measurement(after, descending, back, limit),
            OrderKey::Title => {
                if src.title == "e.title" {
                    from = self.ordered_from(&format!(
                        "entity e INDEXED BY entity_by_title_nocase CROSS JOIN {} t ON t.id=e.id",
                        self.kind.table
                    ));
                    title_tie = true;
                } else if src.title == "t.sort_title" {
                    from = self.ordered_from(
                        "note t INDEXED BY note_by_sort_title CROSS JOIN entity e ON e.id=t.id",
                    );
                }
                format!("{} COLLATE NOCASE", src.title)
            }
            OrderKey::Birthday => {
                let today = bind(
                    &mut binds,
                    Bind::Text(
                        today_mmdd
                            .ok_or("Birthday order needs today's date.")?
                            .to_owned(),
                    ),
                );
                let expr = format!(
                    "(SELECT min((substr(pd.date,-5)<{today}) || substr(pd.date,-5)) FROM person_date pd WHERE pd.person_id=e.id AND (lower(pd.kind)='birthday' OR lower(coalesce(pd.label,'')) LIKE '%birthday%'))"
                );
                from.push_str(&format!(" AND {expr} IS NOT NULL"));
                expr
            }
            OrderKey::Field(name) => {
                let value = field(self.kind, name, src)?.expr;
                match (self.kind.id, name) {
                    ("transaction", "amount") => format!("ABS({})", self.amount_expr()),
                    ("task", "priority") => "nullif(t.priority,0)".to_owned(),
                    (_, "created_at") => {
                        from = self.ordered_from(&format!(
                            "entity e INDEXED BY entity_by_created CROSS JOIN {} t ON t.id=e.id",
                            self.kind.table
                        ));
                        value
                    }
                    ("event", "starts") => {
                        from = self.ordered_from(
                            "event t INDEXED BY event_by_start CROSS JOIN entity e ON e.id=t.id",
                        );
                        value
                    }
                    ("workout", "starts") => {
                        from = self.ordered_from("activity t INDEXED BY activity_by_start CROSS JOIN entity e ON e.id=t.id");
                        from.push_str(" AND t.kind='workout'");
                        value
                    }
                    _ => value,
                }
            }
            OrderKey::Chronological | OrderKey::Computed => {
                return Err("This order requires a calculated view.".into());
            }
        };
        let dir = if reversed { "DESC" } else { "ASC" };
        let cmp = if reversed { "<" } else { ">" };
        let nulls = if back { "FIRST" } else { "LAST" };
        let id = if matches!(key, OrderKey::Field("starts"))
            || src.title == "t.sort_title" && key == OrderKey::Title
        {
            "t.id"
        } else {
            src.key
        };
        let mut order = format!("{expr} {dir} NULLS {nulls},{id} {dir}");
        let mut extra = "";
        if title_tie {
            order = format!("{expr} {dir},e.created_at {dir},{id} {dir}");
            extra = ",e.created_at";
        }
        if let Some(at) = after {
            let tie = bind(&mut binds, tie_of(self.kind, &at.key)?);
            let condition = match &at.stamp {
                Stamp::Title { text, created } if title_tie => {
                    let text = bind(&mut binds, Bind::Text(text.clone()));
                    let created = bind(&mut binds, Bind::Int(*created));
                    format!("({expr},e.created_at,{id}) {cmp} ({text},{created},{tie})")
                }
                _ if title_tie => return Err("Invalid saved cursor".into()),
                Stamp::Missing => {
                    let include = if back {
                        format!(" OR {expr} IS NOT NULL")
                    } else {
                        String::new()
                    };
                    format!("({expr} IS NULL AND {id}{cmp}{tie}){include}")
                }
                _ => {
                    let stamp = bind(&mut binds, at.stamp.bind()?);
                    let include = if back {
                        String::new()
                    } else {
                        format!(" OR {expr} IS NULL")
                    };
                    format!("({expr},{id}) {cmp} ({stamp},{tie}){include}")
                }
            };
            from.push_str(&format!(" AND ({condition})"));
        }
        Ok(Compiled {
            sql: format!(
                "SELECT {},{expr},{},{}{extra} {from} ORDER BY {order} LIMIT {limit}",
                src.key,
                src.title,
                self.facts()
            ),
            binds,
        })
    }

    fn ordered_from(&self, driver: &str) -> String {
        self.txn.filtered_from(driver, &self.condition)
    }

    pub fn ranked_measurement(
        &self,
        after: Option<&Boundary>,
        descending: bool,
        back: bool,
        limit: usize,
    ) -> Result<Compiled> {
        let metric = self
            .metric
            .ok_or("Choose a single health metric to compare values.")?;
        let src = &self.source;
        let mut binds = self.binds.clone();
        let mut tail = String::new();
        let lower = descending != back;
        if let Some(at) = after {
            let bad = || QueryError::from("Invalid saved measurement cursor");
            let Stamp::Text(stamp) = &at.stamp else {
                return Err(bad());
            };
            let (value, when) = stamp.split_once('|').ok_or_else(bad)?;
            let value = value
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(bad)?;
            let when = if metric.timed {
                Bind::Int(when.parse().map_err(|_| bad())?)
            } else {
                Bind::Text(when.to_owned())
            };
            let tie = tie_of(self.kind, &at.key)?;
            let value = bind(&mut binds, Bind::Real(value));
            let when = bind(&mut binds, when);
            let tie = bind(&mut binds, tie);
            let compare = if lower { "<" } else { ">" };
            let then = if back { ">" } else { "<" };
            tail = format!(
                " AND (t.value {compare} {value} OR (t.value={value} AND ({},{}) {then} ({when},{tie})))",
                src.stamp, src.tie
            );
        }
        let order = if lower { "DESC" } else { "ASC" };
        let then = if back { "ASC" } else { "DESC" };
        Ok(Compiled {
            sql: format!(
                "SELECT {},printf('%!.26g',t.value) || '|' || {},{},{} {}{tail} ORDER BY t.value {order},{} {then},{} {then} LIMIT {limit}",
                src.key, src.stamp, src.title, src.facts, self.from, src.stamp, src.tie
            ),
            binds,
        })
    }

    /// Transaction totals grouped by `category_id`, `account_id`, or `title` and currency, largest first.
    ///
    /// # Errors
    /// Returns an error if the kind is not `transaction` or the group column is unsupported.
    pub fn grouped_txn_sum(
        &self,
        group_by: &str,
        ascending: bool,
        limit: usize,
    ) -> Result<Compiled> {
        self.grouped_txn(group_by, ascending, limit, false)
    }

    pub fn grouped_txn_count(
        &self,
        group_by: &str,
        ascending: bool,
        limit: usize,
    ) -> Result<Compiled> {
        self.grouped_txn(group_by, ascending, limit, true)
    }

    fn grouped_txn(
        &self,
        group_by: &str,
        ascending: bool,
        limit: usize,
        count: bool,
    ) -> Result<Compiled> {
        if self.kind.id != "transaction" {
            return Err("Breakdown is only supported for transactions.".into());
        }
        let (key, label) = match group_by {
            "category_id" => (
                "s.category_id",
                "coalesce(nullif(c.title,''),'Uncategorized')",
            ),
            "account_id" => ("t.account_id", "coalesce(nullif(ae.title,''),'Account')"),
            "title" => (
                "e.title COLLATE NOCASE",
                "coalesce(nullif(min(e.title),''),'Untitled')",
            ),
            "month" => ("substr(t.posted_on,1,7)", "substr(t.posted_on,1,7)"),
            _ => return Err("Unsupported transaction grouping.".into()),
        };
        let lim = limit.clamp(1, 50);
        let dir = if ascending { "ASC" } else { "DESC" };
        let incoming = self.txn.outflow == Some(false);
        let mut parts = self.txn_parts();
        if incoming {
            parts.push_str(&format!(" AND {}>=0", self.txn.amount()));
        } else {
            parts.push_str(" AND (s.category_id IS NOT NULL OR t.amount_minor<0)");
        }
        let select = format!(
            "SELECT {key} AS group_key, {label} AS grp, a.currency AS cur, SUM(coalesce(s.amount_minor,t.amount_minor)) AS net {parts}"
        );
        let sql = if count {
            let direction = if incoming { ">=" } else { "<" };
            format!(
                "SELECT MIN(grp) AS name, count(*) AS payments
                 FROM ({select} GROUP BY t.posted_on,t.id,group_key HAVING net{direction}0)
                 GROUP BY group_key ORDER BY payments {dir},name,group_key LIMIT {lim}"
            )
        } else {
            let (amount, present) = if incoming {
                ("max(net,0)", "max(net)>=0")
            } else {
                ("max(-net,0)", "min(net)<=0")
            };
            format!(
                "SELECT MIN(grp) AS name, cur, SUM({amount}) AS total
                 FROM ({select} GROUP BY group_key, cur, substr(t.posted_on,1,7), s.category_id)
                 GROUP BY group_key,cur HAVING {present}
                 ORDER BY cur,total {dir},name,group_key LIMIT {lim}"
            )
        };
        Ok(Compiled {
            sql,
            binds: self.binds.clone(),
        })
    }

    fn txn_parts(&self) -> String {
        let mut parts = format!(
            "FROM txn t INDEXED BY txn_by_day
             CROSS JOIN entity e ON e.id=t.id
             CROSS JOIN account a ON a.id=t.account_id
             CROSS JOIN entity ae ON ae.id=a.id AND ae.deleted_at IS NULL
             LEFT JOIN txn_split s INDEXED BY split_by_txn_category ON s.txn_id=t.id
             LEFT JOIN entity c ON c.id=s.category_id
             WHERE {} AND c.deleted_at IS NULL",
            self.condition
        );
        if self.txn.outflow.is_none() {
            if !self
                .filtered
                .iter()
                .any(|f| matches!(f.as_str(), "status" | "status_not"))
            {
                parts.push_str(" AND t.status='posted'");
            }
            if !self
                .filtered
                .iter()
                .any(|f| matches!(f.as_str(), "transfer" | "transfer_not"))
            {
                parts.push_str(" AND ");
                parts.push_str(NOT_TRANSFER);
            }
        }
        if !self.txn.parts.is_empty() {
            parts.push_str(&format!(" AND ({})", self.txn.parts.join(" OR ")));
        }
        parts
    }

    pub fn task_status_counts(&self) -> Result<Compiled> {
        if self.kind.id != "task" {
            return Err("Only reminders have this status breakdown.".into());
        }
        let from =
            self.ordered_from("task t INDEXED BY task_by_due CROSS JOIN entity e ON e.id=t.id");
        Ok(Compiled {
            sql: format!(
                "SELECT t.status,count(*) {from} GROUP BY t.status ORDER BY t.status LIMIT 3"
            ),
            binds: self.binds.clone(),
        })
    }

    pub fn grouped_event_count(&self, ascending: bool, limit: usize) -> Result<Compiled> {
        if self.kind.id != "event" {
            return Err("Daily event counts are only supported for events.".into());
        }
        let lim = limit.clamp(1, 50);
        let dir = if ascending { "ASC" } else { "DESC" };
        Ok(Compiled {
            sql: format!(
                "SELECT substr(t.starts, 1, 10) AS grp, COUNT(*) AS cnt {} GROUP BY grp ORDER BY cnt {dir}, grp ASC LIMIT {lim}",
                self.from
            ),
            binds: self.binds.clone(),
        })
    }

    /// A sum, mean, max, or min of one numeric field over the matched rows.
    ///
    /// # Errors
    /// The sentence for a field that is unknown or not numeric.
    pub fn aggregate(&self, op: &Aggregate, now: &Window) -> Result<AggregateQuery> {
        let (agg, name, extreme_dir) = match op {
            Aggregate::Sum(name) => ("SUM", name, None),
            Aggregate::Avg(name) => ("AVG", name, None),
            Aggregate::Max(name) => ("MAX", name, Some("DESC")),
            Aggregate::Min(name) => ("MIN", name, Some("ASC")),
        };
        if !table_from_kind(self.kind).supports(
            Some(&agg.to_ascii_lowercase()),
            Some(name),
            None,
            None,
        ) {
            return Err("That calculation is unavailable for this field.".into());
        }
        let mut f = field(self.kind, name, &self.source)?;
        if self.kind.id == "measurement" {
            let metric = self
                .metric
                .ok_or("Choose a single health metric to compare values.")?;
            if matches!(op, Aggregate::Sum(_)) && !metric.additive() {
                return Err("This health figure cannot be added up.".into());
            }
            f.unit = Some(metric.display_unit());
        }
        if !matches!(f.ty, "money" | "number") {
            return Err(format!("{name} is not numeric.").into());
        }
        let mut binds = self.binds.clone();
        let spending = self.txn.outflow == Some(true) && matches!(op, Aggregate::Sum(_));
        let mut from = if spending {
            self.txn_parts()
        } else {
            self.from.clone()
        };
        let mut window = None;
        let named = |name: &str| self.filtered.iter().any(|f| f == name);
        match self.kind.id {
            "budget"
                if !self
                    .filtered
                    .iter()
                    .any(|f| f == "month" || f.starts_with("month_")) =>
            {
                let slot = bind(&mut binds, Bind::Text(now.month.clone()));
                from = format!("{from} AND t.month={slot}");
                window = Some(format!("for {}", now.month));
            }
            "transaction"
                if !self
                    .filtered
                    .iter()
                    .any(|f| f == "posted_on" || f.starts_with("posted_on_"))
                    && matches!(op, Aggregate::Sum(_)) =>
            {
                let lo = bind(&mut binds, Bind::Text(format!("{}-01", now.month)));
                let hi = bind(&mut binds, Bind::Text(format!("{}-01", now.next_month)));
                from = format!("{from} AND t.posted_on>={lo} AND t.posted_on<{hi}");
                window = Some("this month".to_owned());
            }
            "event" if !named("starts") => {
                let lo = bind(&mut binds, Bind::Text(format!("{}-01", now.month)));
                let hi = bind(&mut binds, Bind::Text(format!("{}-01", now.next_month)));
                from = format!("{from} AND t.starts>={lo} AND t.starts<{hi}");
                window = Some("this month".to_owned());
            }
            "workout" if !named("starts") => {
                let lo = bind(&mut binds, Bind::Int(now.since_ms));
                from = format!("{from} AND t.starts>={lo}");
                window = Some("in the last 30 days".to_owned());
            }
            _ => {}
        }
        if spending {
            return Ok(AggregateQuery {
                compiled: Compiled {
                    sql: format!("SELECT substr(t.posted_on,1,7),s.category_id,a.currency,coalesce(s.amount_minor,t.amount_minor)
                                  {from} AND (s.category_id IS NOT NULL OR t.amount_minor<0)
                                  ORDER BY t.posted_on,t.id"),
                    binds,
                },
                shape: AggregateShape::CategorySpending,
                window,
            });
        }
        let expr = if self.kind.id == "transaction" && name == "amount" {
            self.amount_expr()
        } else {
            f.expr
        };
        if let Some(dir) = extreme_dir {
            let src = &self.source;
            if self.kind.id == "budget" {
                return Ok(AggregateQuery {
                    compiled: Compiled {
                        sql: format!(
                            "SELECT {}, {}, t.currency, {expr} {from} ORDER BY t.month,t.category_id,t.currency",
                            src.key, src.title
                        ),
                        binds,
                    },
                    shape: AggregateShape::BudgetExtremes {
                        minimum: matches!(op, Aggregate::Min(_)),
                    },
                    window,
                });
            }
            if f.ty == "money" {
                let currency = currency_of(self.kind)?;
                return Ok(AggregateQuery {
                    compiled: Compiled {
                        sql: format!(
                            "SELECT {}, {}, {currency}, {expr} {from} ORDER BY ABS({expr}) {dir} LIMIT 1",
                            src.key, src.title
                        ),
                        binds,
                    },
                    shape: AggregateShape::Extreme {
                        is_money: true,
                        unit: None,
                    },
                    window,
                });
            }
            let extreme_title = if src.readings {
                "CAST(t.at AS TEXT)"
            } else if self.kind.id == "measurement" {
                "t.day"
            } else {
                src.title
            };
            let tie = if self.metric.is_some() {
                format!(", {} DESC, {} DESC", src.stamp, src.tie)
            } else {
                String::new()
            };
            return Ok(AggregateQuery {
                compiled: Compiled {
                    sql: format!(
                        "SELECT {}, {}, '', {expr} {from} AND {expr} IS NOT NULL ORDER BY {expr} {dir}{tie} LIMIT 1",
                        src.key, extreme_title
                    ),
                    binds,
                },
                shape: AggregateShape::Extreme {
                    is_money: false,
                    unit: f.unit,
                },
                window,
            });
        }
        if f.ty == "money" && matches!(self.kind.id, "account" | "budget") {
            return Ok(AggregateQuery {
                compiled: Compiled {
                    sql: format!("SELECT t.currency AS currency, {expr} {from}"),
                    binds,
                },
                shape: AggregateShape::PerRow {
                    mean: matches!(op, Aggregate::Avg(_)),
                },
                window,
            });
        }
        if f.ty == "money" {
            let from = if self.kind.id == "transaction" {
                from.replacen("INDEXED BY txn_by_day", "INDEXED BY txn_by_account_day", 1)
            } else {
                from
            };
            let slot = binds.len() + 1;
            return Ok(AggregateQuery {
                compiled: Compiled {
                    sql: format!("SELECT SUM({expr}), count(*) {from} AND t.account_id=?{slot}"),
                    binds,
                },
                shape: AggregateShape::PerAccount {
                    accounts: Compiled {
                        sql: format!(
                            "SELECT a.id, a.currency FROM entity e INDEXED BY entity_by_updated \
                             CROSS JOIN account a ON a.id=e.id \
                             WHERE e.kind='account' AND e.deleted_at IS NULL LIMIT {ACCOUNT_CAP}"
                        ),
                        binds: Vec::new(),
                    },
                    mean: matches!(op, Aggregate::Avg(_)),
                },
                window,
            });
        }
        Ok(AggregateQuery {
            compiled: Compiled {
                sql: format!("SELECT {agg}({expr}) {from}"),
                binds,
            },
            shape: AggregateShape::Total { unit: f.unit },
            window,
        })
    }
}

/// The days a date filter's value names, first to last, and its times of day when it has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaySpan {
    pub first: String,
    pub last: String,
    pub times: Option<(String, String)>,
}

#[must_use]
pub fn day_span(value: &str) -> Option<DaySpan> {
    let mut window = parse_date_window(value)?;
    window.time_window = window.time_window.or_else(|| minute_window(value));
    let after_last = parse_wall_iso(&window.hi_excl_day)?;
    Some(DaySpan {
        last: format_wall_day(add_wall_days(after_last, -1)),
        first: window.lo_day,
        times: window.time_window,
    })
}

/// Which events an occurrence-aware read asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventRows {
    /// Events that happen once, the whole predicate applied.
    Single { descending: bool, limit: usize },
    /// Repeating events, for a predicate that carries no date filter.
    Series { limit: usize },
    /// All-day events up to a week long that began on or after `low` and run into `first`.
    OngoingShort { low: String, first: String },
    /// Events longer than a week that began before `first` and run into it.
    OngoingLong { first: String },
}

/// The `(id, starts, ends, title, facts, availability, timing, cancelled)` of the events a predicate matches.
///
/// # Errors
/// The sentence for an unknown filter, a malformed value, or a search too complex.
pub fn event_rows(predicate: &Predicate, rows: &EventRows) -> Result<Compiled> {
    let kind = kind("event")?;
    let source = Source::of(kind);
    let mut binds = Vec::new();
    let clause = predicate_sql(predicate, kind, &source, &mut binds, 0, None)?;
    let (index, extra, order, limit) = match rows {
        EventRows::Single { descending, limit } => (
            "event_by_start",
            "t.rule IS NULL".to_owned(),
            if *descending { "DESC" } else { "ASC" },
            *limit,
        ),
        EventRows::Series { limit } => (
            "event_by_rule",
            "t.rule IS NOT NULL".to_owned(),
            "ASC",
            *limit,
        ),
        EventRows::OngoingShort { low, first } => {
            let low = bind(&mut binds, Bind::Text(low.clone()));
            let first = bind(&mut binds, Bind::Text(first.clone()));
            (
                "event_by_start",
                format!(
                    "t.starts>={low} AND t.starts<{first} AND t.rule IS NULL AND t.long IS NULL AND t.timing='all-day' AND ifnull(t.ends,t.starts)>={first}"
                ),
                "ASC",
                ACCOUNT_CAP,
            )
        }
        EventRows::OngoingLong { first } => {
            let first = bind(&mut binds, Bind::Text(first.clone()));
            (
                "event_long",
                format!(
                    "t.long=1 AND t.starts<{first} AND t.rule IS NULL AND ifnull(t.ends,t.starts)>={first}"
                ),
                "ASC",
                ACCOUNT_CAP,
            )
        }
    };
    let facts = source.facts;
    let title = source.title;
    Ok(Compiled {
        sql: format!(
            "SELECT e.id,t.starts,t.ends,{title},{facts},t.availability,t.timing,t.status='cancelled' FROM event t INDEXED BY {index} CROSS JOIN entity e ON e.id=t.id WHERE {clause} AND {extra} ORDER BY t.starts {order},t.id {order} LIMIT {limit}"
        ),
        binds,
    })
}

/// The `(id, position, title, facts)` of the tasks under one list or task that a predicate
/// matches, unordered: the caller sorts by position.
///
/// # Errors
/// The sentence for an unknown filter, a malformed value, or a search too complex.
pub fn child_rows(predicate: &Predicate, limit: usize) -> Result<Compiled> {
    let kind = kind("task")?;
    let source = Source::of(kind);
    let mut binds = Vec::new();
    let clause = predicate_sql(predicate, kind, &source, &mut binds, 0, None)?;
    Ok(Compiled {
        sql: format!(
            "SELECT e.id,t.position,{},{} FROM entity e INDEXED BY entity_by_home CROSS JOIN task t ON t.id=e.id WHERE {clause} LIMIT {limit}",
            source.title, source.facts
        ),
        binds,
    })
}

/// The `(title, facts)` of one row by key; `?1` is the key and, for entity kinds, `?2` the kind.
///
/// # Errors
/// The sentence for an unknown kind.
pub fn card(name: &str, key: Vec<u8>, as_of_ms: Option<i64>) -> Result<(&'static View, Compiled)> {
    let kind = kind(name)?;
    let src = if kind.id == "measurement" && reading_id(&key).is_some() {
        let code = std::str::from_utf8(&key)
            .ok()
            .and_then(|text| text.split_once(':'))
            .map(|(_, code)| code);
        if !code
            .and_then(crate::lookups::chat_metric)
            .is_some_and(|metric| metric.timed)
        {
            return Err("That health metric is unavailable in Chat.".into());
        }
        Source::readings()
    } else {
        Source::of(kind)
    };
    let mut binds = Vec::new();
    if kind.id == "person" {
        binds.push(Bind::Int(as_of_ms.ok_or("Missing time for a contact")?));
    }
    let key_slot = bind(&mut binds, Bind::Blob(key));
    let mut sql = format!(
        "SELECT {},{} FROM {} WHERE {}={key_slot}",
        src.title, src.facts, src.from, src.key
    );
    if src.entity {
        let kind_slot = bind(&mut binds, Bind::Text(kind.id.into()));
        sql.push_str(&format!(" AND e.kind={kind_slot} AND e.deleted_at IS NULL"));
    }
    Ok((kind, Compiled { sql, binds }))
}

pub fn named_section(list_id: Vec<u8>, title: &str) -> Compiled {
    Compiled {
        sql: "SELECT id FROM task_section INDEXED BY task_section_by_list WHERE list_id = ?1 AND title = ?2 COLLATE NOCASE LIMIT 2".to_owned(),
        binds: vec![Bind::Blob(list_id), Bind::Text(title.trim().to_owned())],
    }
}

pub fn named_chat_items(titles: &[String], trashed: bool) -> Compiled {
    let mut binds = Vec::new();
    let names = titles
        .iter()
        .take(32)
        .map(|title| bind(&mut binds, Bind::Text(title.clone())))
        .collect::<Vec<_>>()
        .join(",");
    let (source, order) = if trashed {
        (
            "entity INDEXED BY entity_trashed_title WHERE deleted_at IS NOT NULL AND kind NOT LIKE 'locker%' AND kind NOT LIKE 'cycle%'",
            "title COLLATE NOCASE, deleted_at DESC, n",
        )
    } else {
        (
            "entity INDEXED BY entity_by_title_nocase WHERE deleted_at IS NULL AND kind IN ('note','document')",
            "kind, title COLLATE NOCASE, created_at, id",
        )
    };
    Compiled {
        sql: format!(
            "SELECT id, kind, title FROM {source} AND title COLLATE NOCASE IN ({names}) ORDER BY {order} LIMIT 16"
        ),
        binds,
    }
}

pub fn recent_trashed(limit: usize) -> Compiled {
    Compiled {
        sql: format!(
            "SELECT id, kind, title FROM entity INDEXED BY entity_trashed \
             WHERE deleted_at IS NOT NULL AND kind NOT LIKE 'locker%' AND kind NOT LIKE 'cycle%' \
             ORDER BY deleted_at DESC LIMIT {limit}"
        ),
        binds: Vec::new(),
    }
}

pub fn person_linked_notes(person_id: Vec<u8>, limit: usize) -> Compiled {
    let lim = limit.clamp(1, 50);
    Compiled {
        sql: format!(
            "SELECT ne.title, coalesce(n.body, '') \
             FROM edge ed \
             JOIN entity ne ON ne.id = ed.from_id AND ne.kind = 'note' AND ne.deleted_at IS NULL \
             JOIN note n ON n.id = ne.id \
             WHERE ed.rel = 'about' AND ed.to_id = ?1 \
             ORDER BY ne.updated_at DESC LIMIT {lim}"
        ),
        binds: vec![Bind::Blob(person_id)],
    }
}

pub fn txn_amount_minor(txn_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT amount_minor FROM txn WHERE id = ?1 LIMIT 1".to_owned(),
        binds: vec![Bind::Blob(txn_id)],
    }
}

pub fn txn_mention_summary(txn_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT t.posted_on, t.amount_minor, a.currency \
              FROM txn t JOIN account a ON a.id = t.account_id \
              WHERE t.id = ?1 LIMIT 1"
            .to_owned(),
        binds: vec![Bind::Blob(txn_id)],
    }
}

pub fn live_categories(limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title FROM entity e INDEXED BY entity_by_updated \
              WHERE e.kind = 'category' AND e.deleted_at IS NULL \
              ORDER BY e.updated_at DESC LIMIT ?1"
            .to_owned(),
        binds: vec![Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(200))],
    }
}

pub fn recent_touches(limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title, coalesce(t.notes, ''), \
              coalesce((SELECT group_concat(pe.title, ', ') \
                        FROM edge w \
                        JOIN entity pe ON pe.id = w.to_id AND pe.deleted_at IS NULL \
                        WHERE w.from_id = e.id AND w.rel = 'with'), ''), \
              t.starts \
              FROM entity e INDEXED BY entity_by_updated \
              JOIN activity t ON t.id = e.id AND t.kind = 'touch' \
              WHERE e.kind = 'touch' AND e.deleted_at IS NULL \
              ORDER BY t.starts DESC LIMIT ?1"
            .to_owned(),
        binds: vec![Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(100))],
    }
}

pub fn touch_people_named(touch_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT coalesce(group_concat(pe.title, ', '), '') \
              FROM edge w \
              JOIN entity pe ON pe.id = w.to_id AND pe.deleted_at IS NULL \
              WHERE w.from_id = ?1 AND w.rel = 'with'"
            .to_owned(),
        binds: vec![Bind::Blob(touch_id)],
    }
}

pub fn empty_trash_count(kinds: &[String], due_before_ms: Option<i64>) -> Compiled {
    let (filter, binds) = trash_filter(kinds, due_before_ms);
    Compiled {
        sql: format!("SELECT COUNT(*) FROM entity WHERE {filter}"),
        binds,
    }
}

pub fn empty_trash_sample(kinds: &[String], due_before_ms: Option<i64>, limit: usize) -> Compiled {
    let (filter, binds) = trash_filter(kinds, due_before_ms);
    let lim = limit.clamp(1, 20);
    Compiled {
        sql: format!(
            "SELECT title, kind FROM entity WHERE {filter} ORDER BY deleted_at DESC LIMIT {lim}"
        ),
        binds,
    }
}

fn trash_filter(kinds: &[String], due_before_ms: Option<i64>) -> (String, Vec<Bind>) {
    let mut binds = Vec::with_capacity(kinds.len() + usize::from(due_before_ms.is_some()));
    let mut next_idx = 1usize;
    let due_clause = if let Some(ms) = due_before_ms {
        binds.push(Bind::Int(ms));
        next_idx += 1;
        "purge_at <= ?1 AND "
    } else {
        ""
    };
    let marks: Vec<String> = (next_idx..next_idx + kinds.len())
        .map(|i| format!("?{i}"))
        .collect();
    binds.extend(kinds.iter().cloned().map(Bind::Text));
    (
        format!(
            "deleted_at IS NOT NULL AND {due_clause}kind IN ({})",
            marks.join(",")
        ),
        binds,
    )
}

pub fn txn_context(txn_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT t.amount_minor, a.currency, t.posted_on, ae.title \
              FROM txn t \
              JOIN account a ON a.id = t.account_id \
              JOIN entity ae ON ae.id = a.id \
              WHERE t.id = ?1"
            .to_owned(),
        binds: vec![Bind::Blob(txn_id)],
    }
}

pub fn event_span(event_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT starts, ends FROM event WHERE id = ?1".to_owned(),
        binds: vec![Bind::Blob(event_id)],
    }
}

pub fn task_due(task_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT due FROM task WHERE id = ?1".to_owned(),
        binds: vec![Bind::Blob(task_id)],
    }
}

pub fn event_rule(event_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT rule, starts, timing, zone FROM event WHERE id = ?1".to_owned(),
        binds: vec![Bind::Blob(event_id)],
    }
}

pub fn person_date_owner(date_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title FROM person_date pd \
              JOIN entity e ON e.id = pd.person_id WHERE pd.id = ?1"
            .to_owned(),
        binds: vec![Bind::Blob(date_id)],
    }
}

pub fn contact_point_owner(point_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title FROM contact_point cp \
              JOIN entity e ON e.id = cp.person_id WHERE cp.id = ?1"
            .to_owned(),
        binds: vec![Bind::Blob(point_id)],
    }
}

pub fn touch_notes(touch_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT coalesce(notes, '') FROM activity WHERE id = ?1 AND kind = 'touch'".to_owned(),
        binds: vec![Bind::Blob(touch_id)],
    }
}

pub fn category_ids_by_title(title: &str) -> Compiled {
    Compiled {
        sql: "SELECT id FROM entity INDEXED BY entity_by_title_nocase \
              WHERE kind = 'category' AND title = ?1 COLLATE NOCASE AND deleted_at IS NULL \
              LIMIT 2"
            .to_owned(),
        binds: vec![Bind::Text(title.to_owned())],
    }
}

pub fn live_groupings(kind: &str, limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT c.id, e.title FROM grouping c INDEXED BY grouping_by_kind \
              JOIN entity e ON e.id = c.id \
              WHERE c.kind = ?1 AND e.deleted_at IS NULL \
              ORDER BY c.id ASC LIMIT ?2"
            .to_owned(),
        binds: vec![
            Bind::Text(kind.to_owned()),
            Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(200)),
        ],
    }
}

pub fn live_entities_of_kind(kind: &str, limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title FROM entity e INDEXED BY entity_by_updated \
              WHERE e.kind = ?1 AND e.deleted_at IS NULL \
              ORDER BY e.updated_at DESC LIMIT ?2"
            .to_owned(),
        binds: vec![
            Bind::Text(kind.to_owned()),
            Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(200)),
        ],
    }
}

pub fn live_places(limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title, coalesce(p.locality, '') \
              FROM entity e INDEXED BY entity_by_updated \
              JOIN place p ON p.id = e.id \
              WHERE e.kind = 'place' AND e.deleted_at IS NULL \
              ORDER BY e.updated_at DESC LIMIT ?1"
            .to_owned(),
        binds: vec![Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(200))],
    }
}

pub fn live_open_tasks(limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title FROM entity e INDEXED BY entity_by_updated \
              JOIN task t ON t.id = e.id \
              WHERE e.kind = 'task' AND e.deleted_at IS NULL AND t.done_at IS NULL \
              ORDER BY e.updated_at DESC LIMIT ?1"
            .to_owned(),
        binds: vec![Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(100))],
    }
}

pub fn recent_workouts(limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT e.id, e.title, a.starts, a.moving_s, a.distance_m, coalesce(a.notes, '') \
              FROM entity e INDEXED BY entity_by_updated \
              JOIN activity a ON a.id = e.id AND a.kind = 'workout' \
              WHERE e.kind = 'workout' AND e.deleted_at IS NULL \
              ORDER BY a.starts DESC LIMIT ?1"
            .to_owned(),
        binds: vec![Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(100))],
    }
}

pub fn workout_disambig(id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT starts, moving_s, distance_m FROM activity WHERE id = ?1 AND kind = 'workout'"
            .to_owned(),
        binds: vec![Bind::Blob(id)],
    }
}

pub fn photo_disambig(id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT coalesce(p.taken_at, p.effective_at), p.offset_min, coalesce(pe.title, '') \
              FROM photo p \
              LEFT JOIN entity pe ON pe.id = p.place_id AND pe.deleted_at IS NULL \
              WHERE p.id = ?1"
            .to_owned(),
        binds: vec![Bind::Blob(id)],
    }
}

pub fn category_month_net_minor(category_id: Vec<u8>, month: &str, currency: &str) -> Compiled {
    Compiled {
        sql: "SELECT COALESCE(SUM(s.amount_minor), 0) \
              FROM txn_split s INDEXED BY txn_split_by_category \
              JOIN txn t ON t.id = s.txn_id \
              JOIN entity e ON e.id = t.id \
              JOIN account a ON a.id = t.account_id \
              WHERE s.category_id = ?1 AND substr(t.posted_on, 1, 7) = ?2 AND a.currency = ?3 \
                AND t.status = 'posted' AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)"
            .to_owned(),
        binds: vec![
            Bind::Blob(category_id),
            Bind::Text(month.to_owned()),
            Bind::Text(currency.to_owned()),
        ],
    }
}

pub fn live_person_profiles(limit: usize) -> Compiled {
    let lim = limit.clamp(1, 500);
    Compiled {
        sql: format!(
            "SELECT e.id, e.title, coalesce(p.nickname, ''), coalesce(p.role, ''), \
                    coalesce(p.org, ''), coalesce(p.department, ''), \
                    coalesce((SELECT group_concat(coalesce(po.role, '') || ' ' || coalesce(po.org, '') || ' ' || coalesce(po.department, ''), ' ') \
                              FROM person_org po WHERE po.person_id = p.id), '') \
             FROM entity e INDEXED BY entity_by_updated \
             JOIN person p ON p.id = e.id \
             WHERE e.kind = 'person' AND e.deleted_at IS NULL \
             ORDER BY e.updated_at DESC LIMIT {lim}"
        ),
        binds: Vec::new(),
    }
}

pub fn entity_exists(id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT EXISTS(SELECT 1 FROM entity WHERE id = ?1)".to_owned(),
        binds: vec![Bind::Blob(id)],
    }
}

pub fn entity_is_trashed(id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT EXISTS(SELECT 1 FROM entity WHERE id = ?1 AND deleted_at IS NOT NULL)"
            .to_owned(),
        binds: vec![Bind::Blob(id)],
    }
}

pub fn entity_kind_and_title_any_state(id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT kind, title FROM entity WHERE id = ?1 AND kind NOT LIKE 'locker%' LIMIT 1"
            .to_owned(),
        binds: vec![Bind::Blob(id)],
    }
}

pub fn live_rules(limit: usize) -> Compiled {
    Compiled {
        sql: "SELECT r.id, r.match_text, coalesce(r.display_name, ''), coalesce(cat.title, ''), \
                     r.match_mode, r.scope, r.enabled \
              FROM rule r INDEXED BY rule_by_scope \
              JOIN entity cat ON cat.id = r.category_id AND cat.deleted_at IS NULL \
              WHERE r.scope = 'transaction' \
              ORDER BY r.scope DESC, r.id DESC LIMIT ?1"
            .to_owned(),
        binds: vec![Bind::Int(i64::try_from(limit.clamp(1, 500)).unwrap_or(200))],
    }
}

pub fn rule_by_id(rule_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT r.match_text, coalesce(r.display_name, ''), coalesce(cat.title, ''), \
                     r.match_mode, r.scope, r.enabled \
              FROM rule r \
              JOIN entity cat ON cat.id = r.category_id AND cat.deleted_at IS NULL \
              WHERE r.id = ?1 AND r.scope = 'transaction' LIMIT 1"
            .to_owned(),
        binds: vec![Bind::Blob(rule_id)],
    }
}

pub fn event_has_guest_person(event_id: Vec<u8>, person_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT EXISTS(SELECT 1 FROM event_guest WHERE event_id = ?1 AND person_id = ?2)"
            .to_owned(),
        binds: vec![Bind::Blob(event_id), Bind::Blob(person_id)],
    }
}

pub fn event_guest_address_for_person(event_id: Vec<u8>, person_id: Vec<u8>) -> Compiled {
    Compiled {
        sql: "SELECT g.address \
              FROM contact_point cp INDEXED BY contact_point_by_person \
              JOIN event_guest g ON g.event_id = ?1 AND g.address = cp.normalized COLLATE NOCASE \
              WHERE cp.person_id = ?2 AND cp.kind = 'email' AND g.address IS NOT NULL \
              LIMIT 1"
            .to_owned(),
        binds: vec![Bind::Blob(event_id), Bind::Blob(person_id)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_names_and_units_are_the_query_contract() {
        for view in KINDS.iter().filter(|v| v.app != "locker") {
            assert_eq!(kind(view.id).unwrap().id, view.id);
            let source = Source::of(view);
            let table = super::super::table_from_kind(view);
            assert_eq!(table.name, view.id);
            if let Some((name, _)) = view.date {
                assert_eq!(table.primary_date.as_deref(), Some(name));
                assert!(field(view, name, &source).is_ok(), "{}.{name}", view.id);
            }
            for declared in view.fields {
                let col = table
                    .columns
                    .iter()
                    .find(|c| c.name == declared.name)
                    .unwrap();
                assert_eq!(col.unit, declared.unit);
                assert!(
                    field(view, declared.name, &source).is_ok(),
                    "{}.{}",
                    view.id,
                    declared.name
                );
                if declared.kind == "money" {
                    assert_eq!(col.unit, Some("major"));
                    assert!(!col.name.ends_with("_minor"));
                }
            }
        }
        for former in [
            "txn",
            "transactions",
            "daily_figure",
            "list",
            "tasks",
            "reminder",
            "locker_item",
        ] {
            assert!(kind(former).is_err(), "{former}");
        }
        for (id, old) in [
            ("task", "completed"),
            ("note", "created"),
            ("transaction", "amount_minor"),
            ("workout", "distance"),
            ("person", "name"),
        ] {
            let view = kind(id).unwrap();
            assert!(field(view, old, &Source::of(view)).is_err(), "{id}.{old}");
        }
    }

    #[test]
    fn normalize_query_text_strips_trailing_kind_noun_only_on_multi_word_queries() {
        let note = kind("note").unwrap();
        let doc = kind("document").unwrap();
        let event = kind("event").unwrap();
        let task = kind("task").unwrap();

        assert_eq!(
            normalize_query_text(note, "interview prep notes"),
            "interview prep"
        );
        assert_eq!(
            normalize_query_text(note, "trip packing NOTE"),
            "trip packing"
        );
        assert_eq!(normalize_query_text(note, "notes"), "notes");
        assert_eq!(normalize_query_text(note, "tax"), "tax");
        assert_eq!(
            normalize_query_text(doc, "car insurance card doc"),
            "car insurance card"
        );
        assert_eq!(
            normalize_query_text(event, "physical therapy events"),
            "physical therapy"
        );
        assert_eq!(normalize_query_text(task, "buy milk task"), "buy milk");
    }

    #[test]
    fn date_ranges_and_months_compile_across_epoch_temporal_and_date_fields() {
        let week_tasks = matched(&Predicate {
            kind: "task".into(),
            fields: vec![Filter {
                name: "due".into(),
                value: "2026-12-07..2026-12-13".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = week_tasks.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.sql.contains("substr(t.due,1,10)>="));
        assert!(page.sql.contains("substr(t.due,1,10)<="));
        assert!(page.binds.contains(&Bind::Text("2026-12-07".into())));
        assert!(page.binds.contains(&Bind::Text("2026-12-13".into())));

        let month_txns = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "posted_on".into(),
                value: "2026-12".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = month_txns.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.sql.contains("t.posted_on>="));
        assert!(page.sql.contains("t.posted_on<"));
        assert!(page.binds.contains(&Bind::Text("2026-12-01".into())));
        assert!(page.binds.contains(&Bind::Text("2027-01-01".into())));

        let month_budget = matched(&Predicate {
            kind: "budget".into(),
            fields: vec![Filter {
                name: "month".into(),
                value: "2026-12".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = month_budget.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.sql.contains("(t.month)="));
        assert!(page.binds.contains(&Bind::Text("2026-12".into())));

        let week_notes = matched(&Predicate {
            kind: "note".into(),
            fields: vec![Filter {
                name: "updated_at".into(),
                value: "2026-12-07..2026-12-13".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = week_notes.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.sql.contains("e.updated_at>="));
        assert!(page.sql.contains("e.updated_at<"));
    }

    #[test]
    fn daily_figure_metric_phrases_normalize_to_stored_metric_keys() {
        let df = kind("measurement").unwrap();
        assert_eq!(
            normalize_query_text(df, "resting heart rate"),
            "resting_hr_bpm"
        );
        assert_eq!(normalize_query_text(df, "Sleep"), "sleep_min");
        assert_eq!(normalize_query_text(df, "step count"), "steps");
        let compiled = matched(&Predicate {
            kind: "measurement".into(),
            fields: vec![Filter {
                name: "query".into(),
                value: "resting heart rate".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = compiled.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.binds.contains(&Bind::Text("resting_hr_bpm".into())));
    }

    #[test]
    fn a_point_in_time_keeps_the_events_running_then() {
        let compiled = matched(&Predicate {
            kind: "event".into(),
            fields: vec![Filter {
                name: "starts".into(),
                value: "2026-12-15T12:00".into(),
                zone: "Asia/Kolkata".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = compiled.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.binds.contains(&Bind::Text("2026-12-15T12:00".into())));
        assert!(page.binds.contains(&Bind::Text("2026-12-15T12:01".into())));
        assert!(page.binds.contains(&Bind::Text("2026-12-15".into())));
    }

    #[test]
    fn sleep_last_night_evening_timestamp_reads_wake_day() {
        let sleep = matched(&Predicate {
            kind: "measurement".into(),
            fields: vec![
                Filter {
                    name: "metric".into(),
                    value: "sleep_min".into(),
                    zone: "Asia/Kolkata".into(),
                },
                Filter {
                    name: "day".into(),
                    value: "2026-12-16T20:00".into(),
                    zone: "Asia/Kolkata".into(),
                },
            ],
            ..Default::default()
        })
        .unwrap();
        let sleep_page = sleep.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(sleep_page.binds.contains(&Bind::Text("2026-12-17".into())));

        let steps = matched(&Predicate {
            kind: "measurement".into(),
            fields: vec![
                Filter {
                    name: "metric".into(),
                    value: "steps".into(),
                    zone: "Asia/Kolkata".into(),
                },
                Filter {
                    name: "day".into(),
                    value: "2026-12-16T20:00".into(),
                    zone: "Asia/Kolkata".into(),
                },
            ],
            ..Default::default()
        })
        .unwrap();
        let steps_page = steps.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(steps_page.binds.contains(&Bind::Text("2026-12-16".into())));
    }

    #[test]
    fn photo_query_searches_captions_and_upcoming_orders_chronologically() {
        let photo = matched(&Predicate {
            kind: "photo".into(),
            fields: vec![Filter {
                name: "query".into(),
                value: "food".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let photo_page = photo.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(photo_page.sql.contains("derivative"));
        assert!(photo_page.sql.contains("caption"));

        let upcoming = matched(&Predicate {
            kind: "event".into(),
            fields: vec![Filter {
                name: "upcoming".into(),
                value: "2026-12-17T09:00".into(),
                zone: "Asia/Kolkata".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        assert!(upcoming.prefers_oldest_first());
        let up_page = upcoming.page(None, Sort::OldestFirst, 6).unwrap();
        assert!(up_page.sql.contains("t.status!='cancelled'"));
        assert!(up_page.sql.contains("ORDER BY t.starts ASC"));
    }

    #[test]
    fn money_magnitude_and_grouped_event_count_compile_cleanly() {
        let txn = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "amount_after".into(),
                value: "200 USD".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let txn_page = txn.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(
            txn_page.sql.contains("abs(t.amount_minor)>"),
            "{}",
            txn_page.sql
        );
        assert!(txn_page.binds.contains(&Bind::Text("USD".into())));
        assert!(txn_page.binds.contains(&Bind::Int(20000)));

        let events = matched(&Predicate {
            kind: "event".into(),
            ..Default::default()
        })
        .unwrap();
        let grouped = events.grouped_event_count(false, 10).unwrap();
        assert!(
            grouped.sql.contains("substr(t.starts, 1, 10) AS grp"),
            "{}",
            grouped.sql
        );
        assert!(
            grouped.sql.contains("GROUP BY grp ORDER BY cnt DESC"),
            "{}",
            grouped.sql
        );
    }

    #[test]
    fn curly_quotes_leading_articles_and_budget_facts_compile_cleanly() {
        let txn = kind("transaction").unwrap();
        let event = kind("event").unwrap();
        assert_eq!(
            normalize_query_text(txn, "Nature\u{2019}s Basket"),
            "Nature's Basket"
        );
        assert_eq!(normalize_query_text(event, "the dentist"), "dentist");
        assert_eq!(
            normalize_query_text(event, "a dentist appointment"),
            "dentist"
        );

        let curly = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "query".into(),
                value: "Nature\u{2019}s Basket".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let page = curly.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(page.sql.contains("replace("), "{}", page.sql);
        assert!(page.binds.contains(&Bind::Text("Nature's".into())));

        let budget = matched(&Predicate {
            kind: "budget".into(),
            ..Default::default()
        })
        .unwrap();
        let bpage = budget.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(
            bpage
                .sql
                .contains("minor units ' || t.currency || ' · ' || t.month"),
            "{}",
            bpage.sql
        );
    }

    #[test]
    fn v28_virtual_filters_compile_cleanly() {
        let people_bday = matched(&Predicate {
            kind: "person".into(),
            fields: vec![
                Filter {
                    name: "birthday_month".into(),
                    value: "02".into(),
                    zone: "UTC".into(),
                },
                Filter {
                    name: "org".into(),
                    value: "Studio".into(),
                    zone: "UTC".into(),
                },
                Filter {
                    name: "phone".into(),
                    value: "98860".into(),
                    zone: "UTC".into(),
                },
                Filter {
                    name: "email".into(),
                    value: "example.com".into(),
                    zone: "UTC".into(),
                },
            ],
            ..Default::default()
        })
        .unwrap();
        let p_page = people_bday.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(
            p_page.sql.contains("substr(pd.date,-5)>="),
            "{}",
            p_page.sql
        );
        assert!(p_page.binds.contains(&Bind::Text("02-01".into())));
        assert!(p_page.binds.contains(&Bind::Text("02-31".into())));
        assert!(p_page.sql.contains("person_org"), "{}", p_page.sql);
        assert!(p_page.sql.contains("cp.kind='phone'"), "{}", p_page.sql);
        assert!(p_page.sql.contains("cp.kind='email'"), "{}", p_page.sql);

        let rep_tasks = matched(&Predicate {
            kind: "task".into(),
            fields: vec![Filter {
                name: "repeating".into(),
                value: "true".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let t_page = rep_tasks.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(t_page.sql.contains("t.rule IS NOT NULL"), "{}", t_page.sql);

        let uncat = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "category_id_null".into(),
                value: "true".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let u_page = uncat.page(None, Sort::NewestFirst, 6).unwrap();
        assert!(
            u_page.sql.contains("NOT EXISTS (SELECT 1 FROM txn_split"),
            "{}",
            u_page.sql
        );
    }

    fn test_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!(
            "../../../../contracts/migrations/001_baseline.sql"
        ))
        .unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn
    }

    fn bind_all(stmt: &mut rusqlite::Statement<'_>, binds: &[Bind]) {
        for (idx, value) in binds.iter().enumerate() {
            let slot = idx + 1;
            match value {
                Bind::Text(t) => stmt.raw_bind_parameter(slot, t).unwrap(),
                Bind::Int(i) => stmt.raw_bind_parameter(slot, i).unwrap(),
                Bind::Real(r) => stmt.raw_bind_parameter(slot, r).unwrap(),
                Bind::Blob(b) => stmt.raw_bind_parameter(slot, b).unwrap(),
            }
        }
    }

    fn query_per_account(
        conn: &rusqlite::Connection,
        agg: &AggregateQuery,
        account_id: &[u8],
    ) -> (Option<i64>, i64) {
        let mut binds = agg.compiled.binds.clone();
        binds.push(Bind::Blob(account_id.to_vec()));
        let mut stmt = conn.prepare(&agg.compiled.sql).unwrap();
        bind_all(&mut stmt, &binds);
        let mut rows = stmt.raw_query();
        let row = rows.next().unwrap().unwrap();
        (row.get(0).unwrap(), row.get(1).unwrap())
    }

    fn insert_entity(conn: &rusqlite::Connection, id: &[u8], kind: &str, title: &str) {
        conn.execute(
            "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES (?1, ?2, ?3, 1, 1)",
            rusqlite::params![id, kind, title],
        )
        .unwrap();
    }

    fn money_rows<T>(
        conn: &rusqlite::Connection,
        query: &Compiled,
        read: impl Fn(&rusqlite::Row<'_>) -> T,
    ) -> Vec<T> {
        let mut stmt = conn.prepare(&query.sql).unwrap();
        bind_all(&mut stmt, &query.binds);
        let mut rows = stmt.raw_query();
        let mut result = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            result.push(read(row));
        }
        result
    }

    fn money_match(kind: &str, filters: &[(&str, &str)]) -> Matched {
        matched(&Predicate {
            kind: kind.into(),
            fields: filters
                .iter()
                .map(|(name, value)| Filter {
                    name: (*name).into(),
                    value: (*value).into(),
                    zone: "UTC".into(),
                })
                .collect(),
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn budget_pages_keep_every_currency_in_both_directions() {
        let conn = test_db();
        insert_entity(&conn, &[0u8; 16], "person", "Owner");
        conn.execute_batch(
            "INSERT INTO person(id) VALUES(zeroblob(16));
            INSERT INTO vault(id,name,self_id,currency,created_at,match_secret)
            VALUES(1,'Test',zeroblob(16),'USD',1,randomblob(32));",
        )
        .unwrap();
        let category = crate::id::derive_id_bytes("category:food.groceries");
        for (code, amount) in [("USD", 7000), ("JPY", 9000), ("KWD", 12345)] {
            conn.execute("INSERT INTO budget (category_id, month, currency, amount_minor) VALUES (?1,'2026-12',?2,?3)",
                rusqlite::params![category, code, amount]).unwrap();
        }
        let budgets = money_match("budget", &[("month", "2026-12")]);
        let walk = |sort| {
            let mut at = None;
            let mut facts = Vec::new();
            for _ in 0..4 {
                let page = budgets.page(at.as_ref(), sort, 1).unwrap();
                let mut rows = money_rows(&conn, &page, |r| {
                    (
                        Boundary {
                            key: r.get(0).unwrap(),
                            stamp: Stamp::Text(r.get(1).unwrap()),
                        },
                        r.get::<_, String>(3).unwrap(),
                    )
                });
                let Some((next, fact)) = rows.pop() else {
                    return facts;
                };
                assert_ne!(at.as_ref(), Some(&next));
                at = Some(next);
                facts.push(fact);
            }
            panic!("budget page did not end")
        };
        let expected = [
            "9000 minor units JPY · 2026-12",
            "12345 minor units KWD · 2026-12",
            "7000 minor units USD · 2026-12",
        ];
        assert_eq!(walk(Sort::OldestFirst), expected);
        assert_eq!(
            walk(Sort::NewestFirst),
            expected.into_iter().rev().collect::<Vec<_>>()
        );
        for filters in [vec![("amount", "12.345 KWD")], vec![("currency", "KWD")]] {
            let page = money_match("budget", &filters)
                .page(None, Sort::NewestFirst, 5)
                .unwrap();
            assert_eq!(
                money_rows(&conn, &page, |r| r.get::<_, String>(3).unwrap()),
                [expected[1]]
            );
        }
        let agg = budgets
            .aggregate(
                &Aggregate::Sum("amount".into()),
                &Window {
                    month: "2026-12".into(),
                    next_month: "2027-01".into(),
                    since_ms: 0,
                },
            )
            .unwrap();
        let mut amounts = money_rows(&conn, &agg.compiled, |r| {
            (r.get::<_, String>(0).unwrap(), r.get::<_, i64>(1).unwrap())
        });
        amounts.sort();
        assert_eq!(
            amounts,
            [
                ("JPY".into(), 9000),
                ("KWD".into(), 12345),
                ("USD".into(), 7000)
            ]
        );
    }

    #[test]
    fn grouped_transactions_allocate_splits_and_count_payments_once() {
        let conn = test_db();
        let account = [10u8; 16];
        let purchase = [11u8; 16];
        insert_entity(&conn, &account, "account", "Everyday");
        conn.execute(
            "INSERT INTO account (id, type, currency) VALUES (?1,'checking','USD')",
            [account],
        )
        .unwrap();
        insert_entity(&conn, &purchase, "transaction", "Shop");
        conn.execute("INSERT INTO txn (id,account_id,posted_on,amount_minor) VALUES (?1,?2,'2026-12-01',-10000)", rusqlite::params![purchase,account]).unwrap();
        let groceries = crate::id::derive_id_bytes("category:food.groceries");
        let fuel = crate::id::derive_id_bytes("category:transport.fuel");
        conn.execute("INSERT INTO txn_split (txn_id,position,category_id,amount_minor) VALUES (?1,0,?2,-2000),(?1,1,?2,-4000),(?1,2,?3,-4000)",
            rusqlite::params![purchase,groceries,fuel]).unwrap();
        let all = money_match("transaction", &[]);
        let sums = |pred: &Matched, group: &str| {
            money_rows(
                &conn,
                &pred.grouped_txn_sum(group, false, 10).unwrap(),
                |r| {
                    (
                        r.get::<_, String>(0).unwrap(),
                        r.get::<_, String>(1).unwrap(),
                        r.get::<_, i64>(2).unwrap(),
                    )
                },
            )
        };
        assert_eq!(
            sums(&all, "category_id"),
            [
                ("Groceries".into(), "USD".into(), 6000),
                ("Fuel".into(), "USD".into(), 4000)
            ]
        );
        let counts = money_rows(
            &conn,
            &all.grouped_txn_count("category_id", false, 10).unwrap(),
            |r| (r.get::<_, String>(0).unwrap(), r.get::<_, i64>(1).unwrap()),
        );
        assert_eq!(counts, [("Fuel".into(), 1), ("Groceries".into(), 1)]);
        assert_eq!(
            money_rows(&conn, &all.count(10), |r| r.get::<_, i64>(0).unwrap()),
            [1]
        );
        for category in ["category:food", "category:food.groceries", "Groceries"] {
            let pred = money_match("transaction", &[("category_id", category)]);
            assert_eq!(
                sums(&pred, "category_id"),
                [("Groceries".into(), "USD".into(), 6000)]
            );
            for group in ["account_id", "month", "title"] {
                assert_eq!(sums(&pred, group)[0].2, 6000);
            }
        }
        let scoped = money_match(
            "transaction",
            &[("amount", "60 USD"), ("category_id", "category:food")],
        );
        let page = scoped.page(None, Sort::NewestFirst, 2).unwrap();
        assert_eq!(
            money_rows(&conn, &page, |r| r.get::<_, String>(3).unwrap()),
            ["-6000 minor units USD · 2026-12-01"]
        );
        let duplicate_category = [12u8; 16];
        insert_entity(&conn, &duplicate_category, "category", "Groceries");
        for (n, code) in [(13, "USD"), (14, "JPY")] {
            let id = [n; 16];
            insert_entity(&conn, &id, "account", "Everyday");
            conn.execute(
                "INSERT INTO account (id,type,currency) VALUES (?1,'checking',?2)",
                rusqlite::params![id, code],
            )
            .unwrap();
        }
        for (n, acct, amount, category) in [
            (20, 10, 1000, Some(groceries)),
            (21, 13, -700, Some(duplicate_category)),
            (22, 13, -600, None),
            (23, 13, 5000, None),
            (24, 14, -900, Some(fuel)),
            (25, 10, -2500, None),
            (26, 13, 2500, None),
            (27, 10, -8000, Some(groceries)),
            (28, 10, -2600, Some(groceries)),
        ] {
            let id = [n; 16];
            insert_entity(&conn, &id, "transaction", "Shop");
            conn.execute("INSERT INTO txn (id,account_id,posted_on,amount_minor,status) VALUES (?1,?2,'2026-12-02',?3,?4)",
                rusqlite::params![id,[acct as u8;16],amount,if n==27 {"pending"}else{"posted"}]).unwrap();
            if let Some(category) = category {
                conn.execute("INSERT INTO txn_split(txn_id,position,category_id,amount_minor) VALUES (?1,0,?2,?3)",
                    rusqlite::params![id,category,amount]).unwrap();
            }
        }
        conn.execute(
            "INSERT INTO transfer(outflow_id,inflow_id) VALUES (?1,?2)",
            rusqlite::params![[25_u8; 16], [26_u8; 16]],
        )
        .unwrap();
        conn.execute(
            "UPDATE entity SET deleted_at=2, purge_at=3 WHERE id=?1",
            [[28_u8; 16]],
        )
        .unwrap();
        let out = money_match("transaction", &[("flow", "out")]);
        let incoming = money_match("transaction", &[("flow", "in")]);
        for descending in [false, true] {
            let sort = Sort::By {
                key: OrderKey::Title,
                descending,
            };
            let page = out.ordered_page(None, sort, false, 20, None).unwrap();
            let mut ids = money_rows(&conn, &page, |row| row.get::<_, Vec<u8>>(0).unwrap()[0]);
            ids.sort_unstable();
            assert_eq!(ids, [11, 21, 22, 24]);
            let page = incoming.ordered_page(None, sort, false, 20, None).unwrap();
            let mut ids = money_rows(&conn, &page, |row| row.get::<_, Vec<u8>>(0).unwrap()[0]);
            ids.sort_unstable();
            assert_eq!(ids, [20, 23]);
        }
        for groups in [&all, &out] {
            assert_eq!(
                sums(groups, "category_id"),
                [
                    ("Fuel".into(), "JPY".into(), 900),
                    ("Groceries".into(), "USD".into(), 5000),
                    ("Fuel".into(), "USD".into(), 4000),
                    ("Groceries".into(), "USD".into(), 700),
                    ("Uncategorized".into(), "USD".into(), 600),
                ]
            );
            assert_eq!(
                sums(groups, "account_id"),
                [
                    ("Everyday".into(), "JPY".into(), 900),
                    ("Everyday".into(), "USD".into(), 9000),
                    ("Everyday".into(), "USD".into(), 1300),
                ]
            );
            let counts = money_rows(
                &conn,
                &groups.grouped_txn_count("category_id", false, 10).unwrap(),
                |r| (r.get::<_, String>(0).unwrap(), r.get::<_, i64>(1).unwrap()),
            );
            assert_eq!(
                counts,
                [
                    ("Fuel".into(), 2),
                    ("Groceries".into(), 1),
                    ("Groceries".into(), 1),
                    ("Uncategorized".into(), 1)
                ]
            );
        }
        assert_eq!(
            money_rows(&conn, &out.count(10), |r| r.get::<_, i64>(0).unwrap()),
            [4]
        );
        let parent = money_match(
            "transaction",
            &[("category_id", "category:food"), ("flow", "out")],
        );
        assert_eq!(
            sums(&parent, "category_id"),
            [("Groceries".into(), "USD".into(), 5000)]
        );
        let held = money_match("transaction", &[("status", "pending")]);
        assert_eq!(
            sums(&held, "category_id"),
            [("Groceries".into(), "USD".into(), 8000)]
        );
        let transfers = money_match("transaction", &[("transfer", "true")]);
        assert_eq!(
            sums(&transfers, "category_id"),
            [("Uncategorized".into(), "USD".into(), 2500)]
        );
    }

    #[test]
    fn exact_title_in_trash_outlives_the_recent_page_and_excludes_locker() {
        let conn = test_db();
        for n in 1_u128..=204 {
            let title = if n <= 3 {
                "Original draft"
            } else {
                "Newer trash"
            };
            let kind = if n == 2 { "locker_item" } else { "note" };
            let id = n.to_be_bytes();
            insert_entity(&conn, &id, kind, title);
            if n != 3 {
                conn.execute(
                    "UPDATE entity SET deleted_at = ?2, purge_at = ?2 + 1000 WHERE id = ?1",
                    rusqlite::params![id.as_slice(), i64::try_from(n).unwrap()],
                )
                .unwrap();
            }
        }
        for (trashed, expected) in [(true, 1_u128), (false, 3)] {
            let q = named_chat_items(&["original DRAFT".to_owned()], trashed);
            let mut stmt = conn.prepare(&q.sql).unwrap();
            bind_all(&mut stmt, &q.binds);
            let mut rows = stmt.raw_query();
            let id: Vec<u8> = rows.next().unwrap().unwrap().get(0).unwrap();
            assert_eq!(id, expected.to_be_bytes());
            assert!(rows.next().unwrap().is_none());
        }
    }

    #[test]
    fn money_views_use_unsigned_amounts_and_separate_transfer_direction() {
        let conn = test_db();
        let account = [10_u8; 16];
        insert_entity(&conn, &account, "account", "Checking");
        conn.execute(
            "INSERT INTO account (id, type, currency) VALUES (?1, 'checking', 'USD')",
            [account.as_slice()],
        )
        .unwrap();
        for (n, amount) in [(11_u8, -1245_i64), (12, 1245), (13, 0)] {
            let id = [n; 16];
            insert_entity(&conn, &id, "transaction", "Purchase");
            conn.execute("INSERT INTO txn (id, account_id, posted_on, amount_minor, status) VALUES (?1, ?2, '2026-12-10', ?3, 'posted')",
                rusqlite::params![id.as_slice(),account.as_slice(),amount]).unwrap();
        }
        let filter = |name: &str, value: &str| Filter {
            name: name.into(),
            value: value.into(),
            zone: "UTC".into(),
        };
        let selected = |fields| {
            matched(&Predicate {
                kind: "transaction".into(),
                fields,
                ..Default::default()
            })
        };
        let count = |fields| {
            let query = selected(fields).unwrap().count(10);
            let mut statement = conn.prepare(&query.sql).unwrap();
            bind_all(&mut statement, &query.binds);
            statement
                .raw_query()
                .next()
                .unwrap()
                .unwrap()
                .get::<_, i64>(0)
                .unwrap()
        };
        assert_eq!(
            count(vec![filter("flow", "out"), filter("amount", "12.45 USD")]),
            1
        );
        assert_eq!(count(vec![filter("flow", "in")]), 2);
        assert_eq!(count(vec![filter("flow_not", "in")]), 1);
        assert_eq!(count(vec![filter("transfer", "true")]), 0);
        assert!(selected(vec![filter("flow", "spending")]).is_err());
        assert!(selected(vec![filter("flow", "transfer")]).is_err());
        assert_eq!(
            money_fact("-1245 minor units USD · 2026-12-10"),
            Some((-1245, "USD", "2026-12-10"))
        );
        for key in ["account_id", "category_id"] {
            let grouped = selected(Vec::new())
                .unwrap()
                .grouped_txn_sum(key, false, 5)
                .unwrap();
            let mut stmt = conn.prepare(&grouped.sql).unwrap();
            bind_all(&mut stmt, &grouped.binds);
            let mut rows = stmt.raw_query();
            let row = rows.next().unwrap().unwrap();
            assert_eq!(row.get::<_, i64>(2).unwrap(), 1245);
            assert!(rows.next().unwrap().is_none());
            for flow in ["in", "out"] {
                let direction = selected(vec![filter("flow", flow)]).unwrap();
                let grouped = direction.grouped_txn_sum(key, false, 5).unwrap();
                assert_eq!(
                    money_rows(&conn, &grouped, |r| r.get::<_, i64>(2).unwrap()),
                    [1245]
                );
            }
        }
    }

    #[test]
    fn split_transaction_aggregates_matching_category_splits() {
        let conn = test_db();
        let account = vec![10u8; 16];
        let txn = vec![11u8; 16];
        let custom_cat =
            crate::id::parse_uuid_bytes("01890000-0000-7000-8000-0000000000aa").unwrap();
        let shopping = crate::id::derive_id_bytes("category:shopping.general");
        let health = crate::id::derive_id_bytes("category:health.care");

        insert_entity(&conn, &account, "account", "Checking");
        conn.execute(
            "INSERT INTO account (id, type, currency) VALUES (?1, 'checking', 'USD')",
            rusqlite::params![&account],
        )
        .unwrap();
        insert_entity(&conn, &txn, "transaction", "Pharmacy and Clothes");
        conn.execute(
            "INSERT INTO txn (id, account_id, posted_on, amount_minor, status) VALUES (?1, ?2, '2026-12-10', -289900, 'posted')",
            rusqlite::params![&txn, &account],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO txn_split (txn_id, position, category_id, amount_minor) VALUES (?1, 0, ?2, -200000), (?1, 1, ?3, -89900)",
            rusqlite::params![&txn, shopping.as_slice(), health.as_slice()],
        )
        .unwrap();

        let window = Window {
            month: "2026-12".into(),
            next_month: "2027-01".into(),
            since_ms: 0,
        };
        let sum = Aggregate::Sum("amount".into());

        let by_health = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "category_id".into(),
                value: "category:health.care".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let health_agg = by_health.aggregate(&sum, &window).unwrap();
        assert_eq!(
            query_per_account(&conn, &health_agg, &account),
            (Some(-89900), 1)
        );

        let group = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "category_id".into(),
                value: "category:health".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            query_per_account(&conn, &group.aggregate(&sum, &window).unwrap(), &account),
            (Some(-89900), 1)
        );

        let by_shopping = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "category_id".into(),
                value: "category:shopping.general".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let shopping_agg = by_shopping.aggregate(&sum, &window).unwrap();
        assert_eq!(
            query_per_account(&conn, &shopping_agg, &account),
            (Some(-200000), 1)
        );

        let by_related = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "related".into(),
                value: "clothes".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let related_agg = by_related.aggregate(&sum, &window).unwrap();
        assert_eq!(
            query_per_account(&conn, &related_agg, &account),
            (Some(-200000), 1)
        );

        let custom_txn = vec![12u8; 16];
        insert_entity(&conn, custom_cat.as_slice(), "category", "Supplements");
        conn.execute(
            "INSERT INTO grouping (id, kind, is_label, key) VALUES (?1, 'category', 1, 'health.supplements')",
            rusqlite::params![custom_cat.as_slice()],
        )
        .unwrap();
        insert_entity(&conn, &custom_txn, "transaction", "Store Run");
        conn.execute(
            "INSERT INTO txn (id, account_id, posted_on, amount_minor, status) VALUES (?1, ?2, '2026-12-12', -15000, 'posted')",
            rusqlite::params![&custom_txn, &account],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO txn_split (txn_id, position, category_id, amount_minor) VALUES (?1, 0, ?2, -10000), (?1, 1, ?3, -5000)",
            rusqlite::params![&custom_txn, custom_cat.as_slice(), health.as_slice()],
        )
        .unwrap();
        let by_uuid = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "category_id".into(),
                value: "01890000-0000-7000-8000-0000000000aa".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let uuid_agg = by_uuid.aggregate(&sum, &window).unwrap();
        assert_eq!(
            query_per_account(&conn, &uuid_agg, &account),
            (Some(-10000), 1)
        );

        let excluded = matched(&Predicate {
            kind: "transaction".into(),
            except: vec![Predicate {
                kind: "transaction".into(),
                fields: vec![Filter {
                    name: "category_id".into(),
                    value: "category:health.care".into(),
                    zone: "UTC".into(),
                }],
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
        let excluded_agg = excluded.aggregate(&sum, &window).unwrap();
        assert!(
            !excluded_agg
                .compiled
                .sql
                .contains("COALESCE(SUM(s.amount_minor), 0)"),
            "{}",
            excluded_agg.compiled.sql
        );
    }

    #[test]
    fn transaction_avg_min_max_span_all_months_while_sum_defaults_to_this_month() {
        let conn = test_db();
        let account = vec![20u8; 16];
        let oct_txn = vec![21u8; 16];
        let nov_txn = vec![22u8; 16];

        insert_entity(&conn, &account, "account", "Card");
        conn.execute(
            "INSERT INTO account (id, type, currency) VALUES (?1, 'credit_card', 'USD')",
            rusqlite::params![&account],
        )
        .unwrap();
        insert_entity(&conn, &oct_txn, "transaction", "Truffles");
        conn.execute(
            "INSERT INTO txn (id, account_id, posted_on, amount_minor, status) VALUES (?1, ?2, '2026-10-15', -1000, 'posted')",
            rusqlite::params![&oct_txn, &account],
        )
        .unwrap();
        insert_entity(&conn, &nov_txn, "transaction", "Truffles");
        conn.execute(
            "INSERT INTO txn (id, account_id, posted_on, amount_minor, status) VALUES (?1, ?2, '2026-11-15', -2000, 'posted')",
            rusqlite::params![&nov_txn, &account],
        )
        .unwrap();

        let truffles = matched(&Predicate {
            kind: "transaction".into(),
            fields: vec![Filter {
                name: "query".into(),
                value: "Truffles".into(),
                zone: "UTC".into(),
            }],
            ..Default::default()
        })
        .unwrap();
        let window = Window {
            month: "2026-12".into(),
            next_month: "2027-01".into(),
            since_ms: 0,
        };

        let avg = truffles
            .aggregate(&Aggregate::Avg("amount".into()), &window)
            .unwrap();
        assert_eq!(avg.window, None);
        assert_eq!(query_per_account(&conn, &avg, &account), (Some(-3000), 2));

        let min = truffles
            .aggregate(&Aggregate::Min("amount".into()), &window)
            .unwrap();
        assert_eq!(min.window, None);
        let mut min_stmt = conn.prepare(&min.compiled.sql).unwrap();
        bind_all(&mut min_stmt, &min.compiled.binds);
        let min_val: i64 = min_stmt
            .raw_query()
            .next()
            .unwrap()
            .unwrap()
            .get(3)
            .unwrap();
        assert_eq!(min_val, -1000);

        let max = truffles
            .aggregate(&Aggregate::Max("amount".into()), &window)
            .unwrap();
        assert_eq!(max.window, None);
        let mut max_stmt = conn.prepare(&max.compiled.sql).unwrap();
        bind_all(&mut max_stmt, &max.compiled.binds);
        let max_val: i64 = max_stmt
            .raw_query()
            .next()
            .unwrap()
            .unwrap()
            .get(3)
            .unwrap();
        assert_eq!(max_val, -2000);

        let sum = truffles
            .aggregate(&Aggregate::Sum("amount".into()), &window)
            .unwrap();
        assert_eq!(sum.window.as_deref(), Some("this month"));
        assert_eq!(query_per_account(&conn, &sum, &account), (None, 0));
    }

    #[test]
    fn people_query_searches_met_profile_contact_and_linked_notes() {
        let conn = test_db();
        let person = vec![30u8; 16];
        let org_row = vec![31u8; 16];
        let cp_row = vec![32u8; 16];
        let note = vec![33u8; 16];

        insert_entity(&conn, &person, "person", "Maya Nair");
        conn.execute(
            "INSERT INTO person (id, nickname, role, org, met) VALUES (?1, 'May', 'Architect', 'North Studio', 'Hostel in Goa')",
            rusqlite::params![&person],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO person_org (id, person_id, org, role, department) VALUES (?1, ?2, 'River Labs', 'Advisor', 'Acoustic')",
            rusqlite::params![&org_row, &person],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO contact_point (id, person_id, kind, value, normalized, label, position) VALUES (?1, ?2, 'email', 'maya@coast.example', 'maya@coast.example', 'Studio', 0)",
            rusqlite::params![&cp_row, &person],
        )
        .unwrap();
        insert_entity(&conn, &note, "note", "Trip Catchup");
        conn.execute(
            "INSERT INTO note (id, body) VALUES (?1, 'Loves Priya\u{2019}s sourdough recipe')",
            rusqlite::params![&note],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES (?1, 'about', ?2, 1)",
            rusqlite::params![&note, &person],
        )
        .unwrap();

        let matches_person = |term: &str| -> Vec<String> {
            let page = matched(&Predicate {
                kind: "person".into(),
                fields: vec![Filter {
                    name: "query".into(),
                    value: term.into(),
                    zone: "UTC".into(),
                }],
                ..Default::default()
            })
            .unwrap()
            .page(None, Sort::NewestFirst, 10)
            .unwrap();
            let mut stmt = conn.prepare(&page.sql).unwrap();
            bind_all(&mut stmt, &page.binds);
            let mut rows = stmt.raw_query();
            let mut titles = Vec::new();
            while let Some(row) = rows.next().unwrap() {
                titles.push(row.get(2).unwrap());
            }
            titles
        };

        for term in [
            "Hostel",
            "hostel",
            "May",
            "Architect",
            "North Studio",
            "River Labs",
            "Advisor",
            "Acoustic",
            "maya@coast.example",
            "Priya's sourdough",
        ] {
            assert_eq!(matches_person(term), vec!["Maya Nair"], "term={term}");
        }
        assert!(matches_person("nonexistent-person-term").is_empty());
    }
}
