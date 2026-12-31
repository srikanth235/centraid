use crate::error::Result;
use crate::model::Kind;
use rusqlite::{Connection, OptionalExtension};

pub const SEARCHABLE: [Kind; Kind::SEARCHABLE.len()] = Kind::SEARCHABLE;

#[derive(Default)]
pub(super) struct Fields {
    pub body: String,
    pub facets: String,
    pub context: String,
    pub date: String,
    pub summary: serde_json::Value,
}

pub(super) fn cells(connection: &Connection, sql: &str, id: &str) -> Result<String> {
    let bytes = crate::id::parse_id_bytes(id)?;
    let values = connection
        .prepare_cached(sql)?
        .query_map([bytes], |row| row.get::<_, Option<String>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(values
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty() && super::past::plain(s))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The day of a stored time in its own zone, or the day it names when it has none.
fn written_day(connection: &Connection, sql: &str, id: &str) -> Result<String> {
    let bytes = crate::id::parse_id_bytes(id)?;
    let stored: Option<(Option<String>, Option<String>)> = connection
        .prepare_cached(sql)?
        .query_row([bytes], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((Some(at), zone)) = stored else {
        return Ok(String::new());
    };
    let day = zone
        .and_then(|zone| crate::time::zone::day_in(Some(&zone), &at))
        .unwrap_or(at);
    Ok(day.get(..10).unwrap_or_default().to_owned())
}

pub(super) fn fields(connection: &Connection, id: &str, kind: Kind) -> Result<Fields> {
    let mut fields = Fields::default();
    let (body, facets) = match kind {
        Kind::Person => (
            "SELECT met FROM person WHERE id=?1 UNION ALL SELECT notes FROM person WHERE id=?1",
            "SELECT given FROM person WHERE id=?1 UNION ALL SELECT family FROM person WHERE id=?1 UNION ALL SELECT nickname FROM person WHERE id=?1 UNION ALL SELECT phonetic FROM person WHERE id=?1 UNION ALL SELECT prefix FROM person WHERE id=?1 UNION ALL SELECT middle FROM person WHERE id=?1 UNION ALL SELECT suffix FROM person WHERE id=?1 UNION ALL SELECT department FROM person WHERE id=?1 UNION ALL SELECT org FROM person WHERE id=?1 UNION ALL SELECT role FROM person WHERE id=?1 UNION ALL SELECT org FROM person_org WHERE person_id=?1 UNION ALL SELECT role FROM person_org WHERE person_id=?1 UNION ALL SELECT department FROM person_org WHERE person_id=?1 UNION ALL SELECT label FROM person_date WHERE person_id=?1 UNION ALL SELECT value FROM contact_point WHERE person_id=?1 UNION ALL SELECT label FROM contact_point WHERE person_id=?1 UNION ALL SELECT r.title FROM edge l JOIN entity r ON r.id=l.label_id AND r.deleted_at IS NULL WHERE l.from_id=?1 AND l.rel='related'",
        ),
        Kind::Place => (
            "SELECT address FROM place WHERE id=?1",
            "SELECT locality FROM place WHERE id=?1",
        ),
        Kind::Note => (
            "SELECT body FROM note WHERE id=?1",
            "SELECT mood FROM note WHERE id=?1",
        ),
        Kind::Event => (
            "SELECT description FROM event WHERE id=?1 UNION ALL SELECT url FROM event WHERE id=?1 UNION ALL SELECT conference_url FROM event WHERE id=?1",
            "SELECT location FROM event WHERE id=?1 UNION ALL SELECT p.title FROM event v JOIN entity p ON p.id=v.place_id AND p.deleted_at IS NULL WHERE v.id=?1 UNION ALL SELECT p.address FROM event v JOIN place p ON p.id=v.place_id JOIN entity live ON live.id=p.id AND live.deleted_at IS NULL WHERE v.id=?1 UNION ALL SELECT g.name FROM event_guest g WHERE g.event_id=?1 UNION ALL SELECT p.title FROM event_guest g JOIN entity p ON p.id=g.person_id AND p.deleted_at IS NULL WHERE g.event_id=?1 UNION ALL SELECT address FROM event_guest WHERE event_id=?1 UNION ALL SELECT title FROM event_attachment WHERE event_id=?1 UNION ALL SELECT url FROM event_attachment WHERE event_id=?1",
        ),
        Kind::Task => (
            "SELECT description FROM task WHERE id=?1 UNION ALL SELECT url FROM task WHERE id=?1",
            "SELECT location_name FROM task WHERE id=?1",
        ),
        Kind::Workout => (
            "SELECT notes FROM activity WHERE id=?1",
            "SELECT k.title FROM activity w JOIN entity k ON k.id=w.type_id AND k.deleted_at IS NULL WHERE w.id=?1 UNION ALL SELECT p.title FROM activity w JOIN entity p ON p.id=w.place_id AND p.deleted_at IS NULL WHERE w.id=?1 UNION ALL SELECT p.address FROM activity w JOIN place p ON p.id=w.place_id JOIN entity live ON live.id=p.id AND live.deleted_at IS NULL WHERE w.id=?1 UNION ALL SELECT p.locality FROM activity w JOIN place p ON p.id=w.place_id JOIN entity live ON live.id=p.id AND live.deleted_at IS NULL WHERE w.id=?1",
        ),
        Kind::Touch => (
            "SELECT notes FROM activity WHERE id=?1",
            "SELECT k.title FROM activity t JOIN entity k ON k.id=t.type_id AND k.deleted_at IS NULL WHERE t.id=?1 UNION ALL SELECT p.title FROM activity t JOIN entity p ON p.id=t.place_id AND p.deleted_at IS NULL WHERE t.id=?1",
        ),
        Kind::Account => (
            "SELECT title || ' ' || coalesce(memo, '') FROM (
             SELECT t.title, t.memo FROM money_repeat r
             JOIN money_repeat_term t ON t.repeat_id=r.id
             LEFT JOIN entity dest ON dest.id=r.to_account_id
             WHERE r.account_id=?1 AND r.stopped_on IS NULL AND dest.deleted_at IS NULL
               AND t.revision=(SELECT max(revision) FROM money_repeat_term v WHERE v.repeat_id=r.id)
               AND t.effective_on=(SELECT max(effective_on) FROM money_repeat_term v WHERE v.repeat_id=r.id))",
            "SELECT NULL WHERE ?1 IS NOT NULL",
        ),
        Kind::Transaction => (
            "SELECT memo FROM txn WHERE id=?1 UNION ALL SELECT memo FROM txn_split WHERE txn_id=?1",
            "SELECT c.title FROM txn_split s JOIN entity c ON c.id=s.category_id AND c.deleted_at IS NULL WHERE s.txn_id=?1 UNION ALL SELECT a.title FROM txn t JOIN entity a ON a.id=t.account_id AND a.deleted_at IS NULL WHERE t.id=?1 UNION ALL SELECT check_number FROM txn WHERE id=?1 UNION ALL SELECT stated_title FROM source WHERE entity_id=?1",
        ),
        Kind::Photo => (
            "SELECT d.text FROM photo p JOIN derivative d ON d.blob=p.blob WHERE p.id=?1 AND d.variant='caption'",
            "SELECT e.title FROM photo p JOIN entity e ON e.id=p.place_id AND e.deleted_at IS NULL WHERE p.id=?1 UNION ALL SELECT l.address FROM photo p JOIN place l ON l.id=p.place_id JOIN entity live ON live.id=l.id AND live.deleted_at IS NULL WHERE p.id=?1 UNION ALL SELECT l.locality FROM photo p JOIN place l ON l.id=p.place_id JOIN entity live ON live.id=l.id AND live.deleted_at IS NULL WHERE p.id=?1",
        ),
        Kind::LockerItem => (
            "SELECT value_text FROM locker_item_field WHERE item_id=?1 AND value_text IS NOT NULL AND value_text NOT LIKE 'lk1:%' ORDER BY position,id",
            "SELECT rp_id FROM locker_item_passkey WHERE item_id=?1",
        ),
        _ => (
            "SELECT NULL WHERE ?1 IS NOT NULL",
            "SELECT NULL WHERE ?1 IS NOT NULL",
        ),
    };
    fields.body = cells(connection, body, id)?;
    fields.facets = cells(connection, facets, id)?;
    if kind == Kind::Note {
        let (words, named) = crate::rich_text::search_words(&fields.body);
        fields.body = words;
        fields.facets.push_str(&format!("\n{named}"));
    }
    fields.context = cells(
        connection,
        "SELECT p.title FROM entity e JOIN entity p ON p.id=e.parent_id AND p.deleted_at IS NULL WHERE e.id=?1 UNION ALL SELECT h.title FROM edge e JOIN entity h ON h.id=e.from_id AND h.deleted_at IS NULL AND h.kind<>'locker_item' WHERE e.rel IN ('contains','attached') AND e.to_id=?1 UNION ALL SELECT t.title FROM edge e JOIN entity t ON t.id=e.to_id AND t.deleted_at IS NULL WHERE e.rel IN ('tagged','about') AND e.from_id=?1 AND t.kind<>'locker_item' ORDER BY 1",
        id,
    )?;
    let linked = cells(
        connection,
        "SELECT p.title FROM edge l JOIN entity p ON p.id=l.to_id AND p.deleted_at IS NULL WHERE l.from_id=?1 AND l.rel IN ('with','depicts') ORDER BY p.title,p.id",
        id,
    )?;
    fields.facets.push_str(&format!("\n{linked}"));
    let date_sql = match kind {
        Kind::Photo => {
            "SELECT strftime('%Y-%m-%d',taken_at/1000+coalesce(offset_min,0)*60,'unixepoch') FROM photo WHERE id=?1"
        }
        Kind::Note => "SELECT journal_on FROM note WHERE id=?1",
        Kind::Transaction => "SELECT posted_on FROM txn WHERE id=?1",
        Kind::Workout | Kind::Touch => {
            "SELECT strftime('%Y-%m-%d',starts/1000+coalesce(offset_min,0)*60,'unixepoch') FROM activity WHERE id=?1"
        }
        _ => "SELECT NULL WHERE ?1 IS NOT NULL",
    };
    fields.date = match kind {
        Kind::Event => written_day(connection, "SELECT starts,zone FROM event WHERE id=?1", id)?,
        Kind::Task => written_day(
            connection,
            "SELECT coalesce(due,scheduled_on),zone FROM task WHERE id=?1",
            id,
        )?,
        _ => cells(connection, date_sql, id)?,
    };
    fields.facets.push_str(&date_words(&fields.date));
    if kind == Kind::Person || kind == Kind::LockerItem {
        let sql = if kind == Kind::Person {
            "SELECT value FROM contact_point WHERE person_id=?1 AND kind='phone'"
        } else {
            "SELECT value_text FROM locker_item_field WHERE item_id=?1 AND field_key='phone'"
        };
        fields
            .facets
            .push_str(&format!("\n{}", phone_digits(connection, sql, id)?));
    }
    if kind == Kind::Transaction {
        let bytes = crate::id::parse_id_bytes(id)?;
        let row:Option<(i64,String,String)> = connection.query_row("SELECT t.amount_minor,a.currency,e.title FROM txn t JOIN account a ON a.id=t.account_id JOIN entity e ON e.id=a.id WHERE t.id=?1", [bytes], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let Some((minor, currency, account)) = row else {
            return Ok(fields);
        };
        fields
            .facets
            .push_str(&centraid_ontology::money::search_forms(minor, &currency));
        fields.summary = serde_json::json!({"date":fields.date,"amount_minor":minor,"currency":currency,"account":account,"category":cells(connection,"SELECT e.title FROM txn_split t JOIN entity e ON e.id=t.category_id WHERE t.txn_id=?1 ORDER BY e.title",id)?,"stated_title":cells(connection,"SELECT stated_title FROM source WHERE entity_id=?1",id)?});
    } else if kind == Kind::Photo {
        fields.summary = serde_json::json!({"date":fields.date,"context":fields.context,"people":linked,"place":cells(connection,"SELECT e.title FROM photo p JOIN entity e ON e.id=p.place_id AND e.deleted_at IS NULL WHERE p.id=?1",id)?});
    } else {
        fields.summary = serde_json::json!({"date":fields.date,"context":fields.context});
    }
    let tags = cells(
        connection,
        "SELECT t.title FROM edge e JOIN entity t ON t.id=e.to_id AND t.deleted_at IS NULL WHERE e.from_id=?1 AND e.rel='tagged' ORDER BY t.title,t.id",
        id,
    )?;
    if !tags.is_empty() {
        fields.summary["tags"] = tags.lines().collect();
    }
    Ok(fields)
}

pub fn text_of(connection: &Connection, id: &str, kind: Kind) -> Result<Option<String>> {
    if !SEARCHABLE.contains(&kind) {
        return Ok(None);
    }
    let fields = fields(connection, id, kind)?;
    Ok(Some(
        [fields.body, fields.facets, fields.context].join("\n"),
    ))
}

fn phone_digits(connection: &Connection, sql: &str, id: &str) -> Result<String> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut statement = connection.prepare_cached(sql)?;
    let values = statement
        .query_map([id_bytes], |row| row.get::<_, Option<String>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(phone_digits_from_values(values.into_iter().flatten()))
}

fn phone_digits_from_values(values: impl IntoIterator<Item = String>) -> String {
    let mut forms: Vec<String> = Vec::new();
    for value in values {
        let digits: String = value.chars().filter(char::is_ascii_digit).collect();
        if digits.len() < MIN_PHONE_DIGITS {
            continue;
        }
        let mut add = |form: &str| {
            if !forms.iter().any(|held| held == form) {
                forms.push(form.to_owned());
            }
        };
        add(&digits);
        if value.trim_start().starts_with('+') {
            for country in 1..=3 {
                if digits.len() >= country + MIN_PHONE_DIGITS {
                    add(&digits[country..]);
                }
            }
        }
    }
    forms.join("\n")
}

/// The fewest digits a number needs to have a digit-only form of its own: a
/// shorter run is an extension or a code, found as the words it is written as.
pub const MIN_PHONE_DIGITS: usize = 5;

/// The day an untitled photograph was taken, or `None` for one that has a title.
struct Day {
    taken: Option<(i32, u32, u32)>,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

impl Day {
    /// `Photo · 12 Mar 2026`; `Photo` when no day is known.
    fn label(&self) -> String {
        match self.taken {
            Some((year, month, day)) => {
                format!("Photo · {day} {} {year}", &MONTHS[month as usize - 1][..3])
            }
            None => "Photo".to_owned(),
        }
    }
}

/// The day of a photograph with an empty title; `None` when it has a title.
fn untitled_photo(connection: &Connection, id: &str) -> Result<Option<Day>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let row: Option<(String, Option<i64>,i64)> = connection
        .query_row(
            "SELECT e.title, p.taken_at, coalesce(p.offset_min,0) FROM photo p JOIN entity e ON e.id = p.id WHERE p.id = ?1",
            [id_bytes],
            |row| Ok((row.get(0)?, row.get(1)?,row.get(2)?)),
        )
        .optional()?;
    Ok(row
        .filter(|(title, _, _)| title.trim().is_empty())
        .map(|(_, taken_at, offset)| Day {
            taken: taken_at
                .and_then(|ms| day_of(&crate::clock::format_iso_ms(ms + offset * 60_000))),
        }))
}

/// `(year, month, day)` of the date a stored instant starts with.
fn day_of(text: &str) -> Option<(i32, u32, u32)> {
    let date = text.get(..10)?;
    let mut parts = date.split('-');
    let year = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
}

/// The label a search answers an untitled photograph under (`Photo · 12 Mar
/// 2026`), or `None` for any other entity or a photograph that has a title.
/// The door asks it so that every reader of a hit gets a readable row.
///
/// # Errors
/// Whatever SQLite refused.
pub fn untitled_label(connection: &Connection, id: &str, kind: Kind) -> Result<Option<String>> {
    if kind != Kind::Photo {
        return Ok(None);
    }
    Ok(untitled_photo(connection, id)?.map(|day| day.label()))
}

/// The name the phone shows for a workout whose title is only its kind.
pub(super) fn workout_name(
    connection: &Connection,
    id: &str,
    title: &str,
) -> Result<Option<String>> {
    let bytes = crate::id::parse_id_bytes(id)?;
    let found: Option<(String, u32)> = connection
        .prepare_cached(
            "SELECT k.title, CAST(strftime('%H',w.starts/1000+coalesce(w.offset_min,0)*60,'unixepoch') AS INTEGER)
             FROM activity w JOIN entity k ON k.id=w.type_id WHERE w.id=?1",
        )?
        .query_row([bytes], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok(found
        .filter(|(kind, _)| title.trim().is_empty() || title.eq_ignore_ascii_case(kind))
        .map(|(kind, hour)| centraid_ontology::strings::search::workout_name(&kind, hour)))
}

pub(super) fn date_words(date: &str) -> String {
    day_of(date).map_or_else(String::new, |(year, month, day)| {
        let month = MONTHS[month as usize - 1];
        format!("\n{day} {month} {} {year}", &month[..3])
    })
}
