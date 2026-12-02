//! What each kind is found by: the one function the index is written from.
//!
//! [`text_of`] is the entity's own row and children, then the words that
//! **label** it (the tags and flags on it, the lists and albums that hold it,
//! the notebook, folder, project, section, calendar, account or category it is
//! filed under), then the live notes `about` it. The entity's own title is the
//! index's `title` column and is never in this text.
//!
//! ## The census of text columns
//!
//! Every `TEXT` column of the baseline is one of: the entity's own text, text
//! folded into what it labels, or not indexed. The rule is that a column a
//! member types, or a title that names a group a thing belongs to, is findable
//! through the thing; the table below is checked against the baseline by
//! `every_text_column_is_findable_folded_into_what_it_labels_or_argued_out` in
//! `crates/vault/tests/commitments.rs`, which also holds the table.
//!
//! A link a member pasted on an event, an occurrence or a task is findable by
//! its words (`zoom` finds `https://zoom.us/j/123`), like a Locker item's.
//! What a note's links say (`mention.wikilink`, the title in the words) is a copy of
//! words in `note.body`, which is indexed, so the column adds nothing.
//!
//! **Earlier versions are searched too** (#1185: every field a member typed is
//! findable, and note history has no exemption). The words of a kept version
//! (`revision.body` for a note, and the typed columns of the saved state,
//! [`crate::index::EARLIER_COLUMNS`]) are not in this text: they are rows of the
//! separate `search_past` index (`crate::index::past`), keyed to the live item, so
//! a search that reads what an item says now never reads them, and the door
//! answers the item once, flagged when only an earlier version matched. A Locker
//! item's sealed values are masked in history and are not indexed; its plain fields are searchable
//! in the live row and in earlier versions.
//!
//! A renamed or removed labelling entity re-indexes what it labelled:
//! [`crate::index::reindex`] asks the question in the other direction.

use rusqlite::{Connection, OptionalExtension};

use crate::error::Result;
use crate::model::Kind;

/// The kinds a member searches for: every kind [`text_of`] has an answer for.
/// A flag, a calendar, a category or an account is not in the index as itself:
/// its title is part of the text of what it labels, so a member finds a
/// transaction by its category and an event by its calendar. A Locker item is
/// found by its plain fields only ([`text_of`]); a sealed cell is never text.
pub const SEARCHABLE: [Kind; 16] = Kind::SEARCHABLE;

/// The text a kind is found by, beside its title: its own row and children, the
/// words that label it, and the live notes `about` it. `None` is a kind nobody
/// searches. The title is the entity's own and is indexed beside this, never in
/// it.
///
/// Public so a reader that wants a snippet can ask the same question the index
/// was written from: the index is contentless and cannot say which words matched.
///
/// # Errors
/// Whatever SQLite refused.
pub fn text_of(connection: &Connection, id: &str, kind: Kind) -> Result<Option<String>> {
    let own = match kind {
        Kind::Person => joined(
            connection,
            "SELECT nickname FROM person WHERE id = ?1
             UNION ALL SELECT given FROM person WHERE id = ?1
             UNION ALL SELECT family FROM person WHERE id = ?1
             UNION ALL SELECT phonetic FROM person WHERE id = ?1
             UNION ALL SELECT org FROM person WHERE id = ?1
             UNION ALL SELECT label FROM person_date WHERE person_id = ?1
             UNION ALL SELECT role FROM person WHERE id = ?1
             UNION ALL SELECT met FROM person WHERE id = ?1
             UNION ALL SELECT value FROM contact_point WHERE person_id = ?1
             UNION ALL SELECT label FROM contact_point WHERE person_id = ?1
             UNION ALL SELECT r.title FROM edge l
               JOIN entity r ON r.id = l.label_id AND r.deleted_at IS NULL
               WHERE l.from_id = ?1 AND l.rel = 'related'",
            id,
        )?,
        Kind::Place => joined(
            connection,
            "SELECT address FROM place WHERE id = ?1
             UNION ALL SELECT locality FROM place WHERE id = ?1",
            id,
        )?,
        Kind::Event => joined(
            connection,
            "SELECT description FROM event WHERE id = ?1
             UNION ALL SELECT url FROM event WHERE id = ?1
             UNION ALL SELECT p.title FROM event v JOIN entity p ON p.id = v.place_id AND p.deleted_at IS NULL WHERE v.id = ?1
             UNION ALL SELECT pl.address FROM event v JOIN place pl ON pl.id = v.place_id
               JOIN entity pe ON pe.id = pl.id AND pe.deleted_at IS NULL WHERE v.id = ?1
             UNION ALL SELECT c.title FROM event v JOIN entity ev ON ev.id = v.id JOIN entity c ON c.id = ev.parent_id AND c.deleted_at IS NULL WHERE v.id = ?1
             UNION ALL SELECT location FROM event WHERE id = ?1
             UNION ALL SELECT name FROM event_guest
               WHERE event_id = ?1 AND name IS NOT NULL AND name NOT LIKE 'lk1:%'
             UNION ALL SELECT address FROM event_guest
               WHERE event_id = ?1 AND address IS NOT NULL AND address NOT LIKE 'lk1:%'
             UNION ALL SELECT title FROM (
                 SELECT title FROM occurrence WHERE series_id = ?1 AND title IS NOT NULL
                  ORDER BY original_start)
             UNION ALL SELECT description FROM (
                 SELECT description FROM occurrence WHERE series_id = ?1 AND description IS NOT NULL
                  ORDER BY original_start)
             UNION ALL SELECT url FROM (
                 SELECT url FROM occurrence WHERE series_id = ?1 AND url IS NOT NULL
                  ORDER BY original_start)
             UNION ALL SELECT location FROM (
                 SELECT location FROM occurrence WHERE series_id = ?1 AND location IS NOT NULL
                  ORDER BY original_start)",
            id,
        )?,
        Kind::Task => joined(
            connection,
            "SELECT description FROM task WHERE id = ?1
             UNION ALL SELECT url FROM task WHERE id = ?1
             UNION ALL SELECT p.title FROM entity t JOIN entity p ON p.id = t.parent_id AND p.deleted_at IS NULL WHERE t.id = ?1",
            id,
        )?,
        // A workout and a touch are found by their kind, their place and their own words (L1).
        Kind::Workout => joined(
            connection,
            "SELECT k.title FROM workout a JOIN entity k ON k.id = a.type_id AND k.deleted_at IS NULL WHERE a.id = ?1
             UNION ALL SELECT notes FROM workout WHERE id = ?1
             UNION ALL SELECT p.title FROM workout a JOIN entity p ON p.id = a.place_id AND p.deleted_at IS NULL WHERE a.id = ?1
             UNION ALL SELECT pl.address FROM workout a JOIN place pl ON pl.id = a.place_id
               JOIN entity pe ON pe.id = pl.id AND pe.deleted_at IS NULL WHERE a.id = ?1
             UNION ALL SELECT pl.locality FROM workout a JOIN place pl ON pl.id = a.place_id
               JOIN entity pe ON pe.id = pl.id AND pe.deleted_at IS NULL WHERE a.id = ?1",
            id,
        )?,
        Kind::Touch => joined(
            connection,
            "SELECT k.title FROM touch a JOIN entity k ON k.id = a.type_id AND k.deleted_at IS NULL WHERE a.id = ?1
             UNION ALL SELECT notes FROM touch WHERE id = ?1
             UNION ALL SELECT p.title FROM touch a JOIN entity p ON p.id = a.place_id AND p.deleted_at IS NULL WHERE a.id = ?1",
            id,
        )?,
        Kind::Note => joined(
            connection,
            "SELECT body FROM note WHERE id = ?1
             UNION ALL SELECT mood FROM note WHERE id = ?1
             UNION ALL SELECT b.title FROM note n JOIN entity ne ON ne.id = n.id JOIN entity b ON b.id = ne.parent_id AND b.deleted_at IS NULL WHERE n.id = ?1",
            id,
        )?,
        Kind::Document => joined(
            connection,
            "SELECT d.text FROM document c JOIN derivative d ON d.blob = c.blob
              WHERE c.id = ?1 AND d.variant = 'text'
             UNION ALL SELECT f.title FROM document c JOIN entity ce ON ce.id = c.id JOIN entity f ON f.id = ce.parent_id AND f.deleted_at IS NULL
              WHERE c.id = ?1",
            id,
        )?,
        Kind::Photo => joined(
            connection,
            "SELECT d.text FROM photo c JOIN derivative d ON d.blob = c.blob
              WHERE c.id = ?1 AND d.variant = 'caption'
             UNION ALL SELECT p.title FROM photo v JOIN entity p ON p.id = v.place_id AND p.deleted_at IS NULL WHERE v.id = ?1
             UNION ALL SELECT pl.address FROM photo v JOIN place pl ON pl.id = v.place_id
               JOIN entity pe ON pe.id = pl.id AND pe.deleted_at IS NULL WHERE v.id = ?1
             UNION ALL SELECT pl.locality FROM photo v JOIN place pl ON pl.id = v.place_id
               JOIN entity pe ON pe.id = pl.id AND pe.deleted_at IS NULL WHERE v.id = ?1",
            id,
        )?,
        Kind::Txn => joined(
            connection,
            "SELECT c.title FROM txn_split s JOIN entity c ON c.id = s.category_id AND c.deleted_at IS NULL WHERE s.txn_id = ?1
             UNION ALL SELECT memo FROM txn WHERE id = ?1
             UNION ALL SELECT memo FROM txn_split WHERE txn_id = ?1
             UNION ALL SELECT a.title FROM txn t JOIN entity a ON a.id = t.account_id AND a.deleted_at IS NULL WHERE t.id = ?1",
            id,
        )?,
        Kind::Thread => joined(
            connection,
            "SELECT text FROM message WHERE thread_id = ?1 AND role = 'user' ORDER BY ordinal",
            id,
        )?,
        // A container is found by the container it nests in: a project by its
        // area, a folder or notebook by the one above it.
        Kind::Notebook | Kind::Folder | Kind::TaskList => joined(
            connection,
            "SELECT p.title FROM entity c JOIN entity p ON p.id = c.parent_id AND p.deleted_at IS NULL WHERE c.id = ?1",
            id,
        )?,
        Kind::Album => String::new(),
        // A Locker item is found by what it shows in the clear: its title (the
        // index's own column), its memo, its plain built-in fields in
        // `locker_item_field`, its aliases and extra addresses, then the tags
        // and notes folded in below like any other kind. **Never a sealed cell**
        // (`value_sealed`), or a passkey's key: the plaintext gate hunts for
        // each in the index and its word list.
        Kind::LockerItem => joined(
            connection,
            "SELECT value_text FROM (
                 SELECT value_text FROM locker_item_field
                  WHERE item_id = ?1 AND value_text IS NOT NULL AND value_text NOT LIKE 'lk1:%'
                  ORDER BY position, id)
             UNION ALL SELECT rp_id FROM (
                 SELECT rp_id FROM locker_item_passkey WHERE item_id = ?1 ORDER BY id)",
            id,
        )?,
        _ => return Ok(None),
    };
    // Held by a list or an album, and tagged or flagged: the words of the
    // groups it belongs to. Tags and flags are in title order so that the text
    // is the same however the edges were added.
    let held = joined(
        connection,
        "SELECT h.title FROM edge e JOIN entity h ON h.id = e.from_id AND h.deleted_at IS NULL
          WHERE e.rel = 'contains' AND e.to_id = ?1
          ORDER BY h.title, h.id",
        id,
    )?;
    let labelled = joined(
        connection,
        "SELECT t.title FROM edge e JOIN entity t ON t.id = e.to_id AND t.deleted_at IS NULL
          WHERE e.rel = 'tagged' AND e.from_id = ?1
          ORDER BY t.title, t.id",
        id,
    )?;
    let notes = if kind == Kind::Note {
        String::new()
    } else {
        joined(
            connection,
            "SELECT n.body FROM edge e
               JOIN entity ne ON ne.id = e.from_id AND ne.deleted_at IS NULL
               JOIN note n ON n.id = e.from_id
              WHERE e.rel = 'about' AND e.to_id = ?1
              ORDER BY ne.created_at, ne.id",
            id,
        )?
    };
    // A person is also found by what was written about a touch that was with them.
    let touches = if kind == Kind::Person {
        joined(
            connection,
            "SELECT t.notes FROM edge w
               JOIN touch t ON t.id = w.from_id
               JOIN entity te ON te.id = t.id AND te.deleted_at IS NULL
              WHERE w.rel = 'with' AND w.to_id = ?1 AND t.notes IS NOT NULL
              ORDER BY te.created_at, te.id",
            id,
        )?
    } else {
        String::new()
    };
    // What the kinds that carry a telephone number add: the number's digits
    // alone, so it is found without its punctuation.
    let digits = match kind {
        Kind::Person => phone_digits(
            connection,
            "SELECT value FROM contact_point WHERE person_id = ?1 AND kind = 'phone'",
            id,
        )?,
        Kind::LockerItem => phone_digits(
            connection,
            "SELECT value_text FROM locker_item_field WHERE item_id = ?1 AND field_key = 'phone'",
            id,
        )?,
        _ => String::new(),
    };
    // A photograph with no title is found by the day it was taken.
    let dated = if kind == Kind::Photo {
        untitled_photo(connection, id)?
            .map(|day| day.words())
            .unwrap_or_default()
    } else {
        String::new()
    };
    Ok(Some(
        [own, dated, digits, held, labelled, notes, touches]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

/// The non-empty text cells of a one-parameter query, one per line.
fn joined(connection: &Connection, sql: &str, id: &str) -> Result<String> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut statement = connection.prepare_cached(sql)?;
    let cells = statement
        .query_map([id_bytes], |row| row.get::<_, Option<String>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(cells
        .into_iter()
        .flatten()
        .filter(|cell| !cell.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The digit-only forms of each telephone number a one-parameter query returns,
/// one per line: all the digits, and, for a number written with a leading `+`,
/// the digits after a country code of one, two or three digits. A member types
/// the national part (`5551234` for `+1 (555) 123-4567`) and the index finds
/// words by their start, so the national part has to start a word of its own.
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

    /// What the index holds for it: the label's words and the full month name.
    fn words(&self) -> String {
        match self.taken {
            Some((year, month, day)) => format!(
                "{}\n{day} {} {year}",
                self.label(),
                MONTHS[month as usize - 1]
            ),
            None => self.label(),
        }
    }
}

/// The day of a photograph with an empty title; `None` when it has a title.
fn untitled_photo(connection: &Connection, id: &str) -> Result<Option<Day>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let row: Option<(String, Option<i64>)> = connection
        .query_row(
            "SELECT e.title, p.taken_at FROM photo p JOIN entity e ON e.id = p.id WHERE p.id = ?1",
            [id_bytes],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(row
        .filter(|(title, _)| title.trim().is_empty())
        .map(|(_, taken_at)| Day {
            taken: taken_at.and_then(|ms| day_of(&crate::clock::format_iso_ms(ms))),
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

/// One live searchable entity in a [`super::rebuild`] chunk.
pub(super) struct RebuildEntity {
    pub(super) n: i64,
    pub(super) id: Vec<u8>,
    pub(super) kind: Kind,
    pub(super) title: String,
}

fn push_cell(target: &mut Vec<String>, value: Option<String>) {
    if let Some(cell) = value
        && !cell.trim().is_empty()
    {
        target.push(cell);
    }
}

/// Compute the exact [`text_of`] body for every entity in `chunk` (which must already be loaded
/// into `temp.centraid_index_rebuild_chunk`) using bounded set-based queries per present kind.
#[allow(clippy::too_many_lines)]
pub(super) fn bodies_for_chunk(
    connection: &Connection,
    chunk: &[RebuildEntity],
) -> Result<Vec<String>> {
    use std::collections::HashMap;

    let count = chunk.len();
    let mut index_of: HashMap<i64, usize> = HashMap::with_capacity(count);
    let mut has_person = false;
    let mut has_place = false;
    let mut has_event = false;
    let mut has_task = false;
    let mut has_workout = false;
    let mut has_touch = false;
    let mut has_note = false;
    let mut has_document = false;
    let mut has_photo = false;
    let mut has_txn = false;
    let mut has_thread = false;
    let mut has_container = false;
    let mut has_locker = false;

    for (idx, entity) in chunk.iter().enumerate() {
        index_of.insert(entity.n, idx);
        match entity.kind {
            Kind::Person => has_person = true,
            Kind::Place => has_place = true,
            Kind::Event => has_event = true,
            Kind::Task => has_task = true,
            Kind::Workout => has_workout = true,
            Kind::Touch => has_touch = true,
            Kind::Note => has_note = true,
            Kind::Document => has_document = true,
            Kind::Photo => has_photo = true,
            Kind::Txn => has_txn = true,
            Kind::Thread => has_thread = true,
            Kind::Notebook | Kind::Folder | Kind::TaskList => has_container = true,
            Kind::LockerItem => has_locker = true,
            _ => {}
        }
    }

    let mut own: Vec<Vec<String>> = vec![Vec::new(); count];
    let mut dated: Vec<String> = vec![String::new(); count];
    let mut digits: Vec<String> = vec![String::new(); count];
    let mut held: Vec<Vec<String>> = vec![Vec::new(); count];
    let mut labelled: Vec<Vec<String>> = vec![Vec::new(); count];
    let mut notes: Vec<Vec<String>> = vec![Vec::new(); count];
    let mut touches: Vec<Vec<String>> = vec![Vec::new(); count];

    if has_person {
        let mut head: HashMap<usize, [Option<String>; 5]> = HashMap::new();
        let mut tail: HashMap<usize, [Option<String>; 2]> = HashMap::new();
        let mut dates: HashMap<usize, Vec<String>> = HashMap::new();
        let mut cp_values: HashMap<usize, Vec<String>> = HashMap::new();
        let mut cp_labels: HashMap<usize, Vec<String>> = HashMap::new();
        let mut phone_vals: HashMap<usize, Vec<String>> = HashMap::new();
        let mut related: HashMap<usize, Vec<String>> = HashMap::new();

        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, p.nickname, p.given, p.family, p.phonetic, p.org, p.role, p.met
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN person p ON p.id = c.id
                  WHERE c.kind = 'person'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                head.insert(
                    idx,
                    [
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ],
                );
                tail.insert(idx, [row.get(6)?, row.get(7)?]);
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, d.label
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN person_date d ON d.person_id = c.id
                  WHERE c.kind = 'person'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(dates.entry(idx).or_default(), row.get(1)?);
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, cp.kind, cp.value, cp.label
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN contact_point cp ON cp.person_id = c.id
                  WHERE c.kind = 'person'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                let kind: String = row.get(1)?;
                let value: Option<String> = row.get(2)?;
                let label: Option<String> = row.get(3)?;
                if kind == "phone"
                    && let Some(ref v) = value
                {
                    phone_vals.entry(idx).or_default().push(v.clone());
                }
                push_cell(cp_values.entry(idx).or_default(), value);
                push_cell(cp_labels.entry(idx).or_default(), label);
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, r.title
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN edge l ON l.from_id = c.id AND l.rel = 'related'
                   JOIN entity r ON r.id = l.label_id AND r.deleted_at IS NULL
                  WHERE c.kind = 'person'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(related.entry(idx).or_default(), row.get(1)?);
            }
        }
        for (idx, entity) in chunk.iter().enumerate() {
            if entity.kind != Kind::Person {
                continue;
            }
            if let Some(cols) = head.remove(&idx) {
                for col in cols {
                    push_cell(&mut own[idx], col);
                }
            }
            if let Some(list) = dates.remove(&idx) {
                own[idx].extend(list);
            }
            if let Some(cols) = tail.remove(&idx) {
                for col in cols {
                    push_cell(&mut own[idx], col);
                }
            }
            if let Some(list) = cp_values.remove(&idx) {
                own[idx].extend(list);
            }
            if let Some(list) = cp_labels.remove(&idx) {
                own[idx].extend(list);
            }
            if let Some(list) = related.remove(&idx) {
                own[idx].extend(list);
            }
            if let Some(vals) = phone_vals.remove(&idx) {
                digits[idx] = phone_digits_from_values(vals);
            }
        }
    }

    if has_place {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, p.address, p.locality
               FROM temp.centraid_index_rebuild_chunk c
               JOIN place p ON p.id = c.id
              WHERE c.kind = 'place'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut own[idx], row.get(1)?);
            push_cell(&mut own[idx], row.get(2)?);
        }
    }

    if has_event {
        let mut guest_names: HashMap<usize, Vec<String>> = HashMap::new();
        let mut guest_addrs: HashMap<usize, Vec<String>> = HashMap::new();
        let mut occ_titles: HashMap<usize, Vec<String>> = HashMap::new();
        let mut occ_descs: HashMap<usize, Vec<String>> = HashMap::new();
        let mut occ_urls: HashMap<usize, Vec<String>> = HashMap::new();
        let mut occ_locs: HashMap<usize, Vec<String>> = HashMap::new();

        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, v.description, v.url, p.title,
                        CASE WHEN p.id IS NOT NULL THEN pl.address END,
                        par.title, v.location
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN event v ON v.id = c.id
                   JOIN entity ev ON ev.id = v.id
                   LEFT JOIN entity p ON p.id = v.place_id AND p.deleted_at IS NULL
                   LEFT JOIN place pl ON pl.id = p.id
                   LEFT JOIN entity par ON par.id = ev.parent_id AND par.deleted_at IS NULL
                  WHERE c.kind = 'event'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                for col in 1..=6 {
                    push_cell(&mut own[idx], row.get(col)?);
                }
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, g.name, g.address
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN event_guest g ON g.event_id = c.id
                  WHERE c.kind = 'event'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                let name: Option<String> = row.get(1)?;
                if let Some(name) = name
                    && !name.starts_with(crate::custody::locker_key::LOCKER_CIPHERTEXT_PREFIX)
                {
                    push_cell(guest_names.entry(idx).or_default(), Some(name));
                }
                let addr: Option<String> = row.get(2)?;
                if let Some(addr) = addr
                    && !addr.starts_with(crate::custody::locker_key::LOCKER_CIPHERTEXT_PREFIX)
                {
                    push_cell(guest_addrs.entry(idx).or_default(), Some(addr));
                }
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, o.title, o.description, o.url, o.location
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN occurrence o ON o.series_id = c.id
                  WHERE c.kind = 'event'
                  ORDER BY c.n, o.original_start",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(occ_titles.entry(idx).or_default(), row.get(1)?);
                push_cell(occ_descs.entry(idx).or_default(), row.get(2)?);
                push_cell(occ_urls.entry(idx).or_default(), row.get(3)?);
                push_cell(occ_locs.entry(idx).or_default(), row.get(4)?);
            }
        }
        for (idx, entity) in chunk.iter().enumerate() {
            if entity.kind != Kind::Event {
                continue;
            }
            for map in [
                &mut guest_names,
                &mut guest_addrs,
                &mut occ_titles,
                &mut occ_descs,
                &mut occ_urls,
                &mut occ_locs,
            ] {
                if let Some(list) = map.remove(&idx) {
                    own[idx].extend(list);
                }
            }
        }
    }

    if has_task {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, t.description, t.url, p.title
               FROM temp.centraid_index_rebuild_chunk c
               JOIN task t ON t.id = c.id
               JOIN entity te ON te.id = t.id
               LEFT JOIN entity p ON p.id = te.parent_id AND p.deleted_at IS NULL
              WHERE c.kind = 'task'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut own[idx], row.get(1)?);
            push_cell(&mut own[idx], row.get(2)?);
            push_cell(&mut own[idx], row.get(3)?);
        }
    }

    if has_workout {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, k.title, a.notes, p.title,
                    CASE WHEN p.id IS NOT NULL THEN pl.address END,
                    CASE WHEN p.id IS NOT NULL THEN pl.locality END
               FROM temp.centraid_index_rebuild_chunk c
               JOIN workout a ON a.id = c.id
               LEFT JOIN entity k ON k.id = a.type_id AND k.deleted_at IS NULL
               LEFT JOIN entity p ON p.id = a.place_id AND p.deleted_at IS NULL
               LEFT JOIN place pl ON pl.id = p.id
              WHERE c.kind = 'workout'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            for col in 1..=5 {
                push_cell(&mut own[idx], row.get(col)?);
            }
        }
    }

    if has_touch {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, k.title, a.notes, p.title
               FROM temp.centraid_index_rebuild_chunk c
               JOIN touch a ON a.id = c.id
               LEFT JOIN entity k ON k.id = a.type_id AND k.deleted_at IS NULL
               LEFT JOIN entity p ON p.id = a.place_id AND p.deleted_at IS NULL
              WHERE c.kind = 'touch'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut own[idx], row.get(1)?);
            push_cell(&mut own[idx], row.get(2)?);
            push_cell(&mut own[idx], row.get(3)?);
        }
    }

    if has_note {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, n.body, b.title
               FROM temp.centraid_index_rebuild_chunk c
               JOIN note n ON n.id = c.id
               JOIN entity ne ON ne.id = n.id
               LEFT JOIN entity b ON b.id = ne.parent_id AND b.deleted_at IS NULL
              WHERE c.kind = 'note'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut own[idx], row.get(1)?);
            push_cell(&mut own[idx], row.get(2)?);
        }
    }

    if has_document {
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, d.text
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN document doc ON doc.id = c.id
                   JOIN derivative d ON d.blob = doc.blob AND d.variant = 'text'
                  WHERE c.kind = 'document'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(&mut own[idx], row.get(1)?);
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, f.title
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN document doc ON doc.id = c.id
                   JOIN entity ce ON ce.id = doc.id
                   JOIN entity f ON f.id = ce.parent_id AND f.deleted_at IS NULL
                  WHERE c.kind = 'document'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(&mut own[idx], row.get(1)?);
            }
        }
    }

    if has_photo {
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, d.text
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN photo ph ON ph.id = c.id
                   JOIN derivative d ON d.blob = ph.blob AND d.variant = 'caption'
                  WHERE c.kind = 'photo'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(&mut own[idx], row.get(1)?);
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, p.title,
                        CASE WHEN p.id IS NOT NULL THEN pl.address END,
                        CASE WHEN p.id IS NOT NULL THEN pl.locality END,
                        v.taken_at
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN photo v ON v.id = c.id
                   LEFT JOIN entity p ON p.id = v.place_id AND p.deleted_at IS NULL
                   LEFT JOIN place pl ON pl.id = p.id
                  WHERE c.kind = 'photo'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(&mut own[idx], row.get(1)?);
                push_cell(&mut own[idx], row.get(2)?);
                push_cell(&mut own[idx], row.get(3)?);
                if chunk[idx].title.trim().is_empty() {
                    let taken_at: Option<i64> = row.get(4)?;
                    dated[idx] = Day {
                        taken: taken_at.and_then(|ms| day_of(&crate::clock::format_iso_ms(ms))),
                    }
                    .words();
                }
            }
        }
    }

    if has_txn {
        let mut split_cats: HashMap<usize, Vec<String>> = HashMap::new();
        let mut split_memos: HashMap<usize, Vec<String>> = HashMap::new();
        let mut txn_rows: HashMap<usize, (Option<String>, Option<String>)> = HashMap::new();
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, cat.title, s.memo
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN txn_split s ON s.txn_id = c.id
                   LEFT JOIN entity cat ON cat.id = s.category_id AND cat.deleted_at IS NULL
                  WHERE c.kind = 'txn'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(split_cats.entry(idx).or_default(), row.get(1)?);
                push_cell(split_memos.entry(idx).or_default(), row.get(2)?);
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, t.memo, a.title
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN txn t ON t.id = c.id
                   LEFT JOIN entity a ON a.id = t.account_id AND a.deleted_at IS NULL
                  WHERE c.kind = 'txn'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                txn_rows.insert(idx, (row.get(1)?, row.get(2)?));
            }
        }
        for (idx, entity) in chunk.iter().enumerate() {
            if entity.kind != Kind::Txn {
                continue;
            }
            if let Some(cats) = split_cats.remove(&idx) {
                own[idx].extend(cats);
            }
            let (memo, account) = txn_rows.remove(&idx).unwrap_or((None, None));
            push_cell(&mut own[idx], memo);
            if let Some(memos) = split_memos.remove(&idx) {
                own[idx].extend(memos);
            }
            push_cell(&mut own[idx], account);
        }
    }

    if has_thread {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, m.text
               FROM temp.centraid_index_rebuild_chunk c
               JOIN message m ON m.thread_id = c.id AND m.role = 'user'
              WHERE c.kind = 'thread'
              ORDER BY c.n, m.ordinal",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut own[idx], row.get(1)?);
        }
    }

    if has_container {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, p.title
               FROM temp.centraid_index_rebuild_chunk c
               JOIN entity e ON e.id = c.id
               JOIN entity p ON p.id = e.parent_id AND p.deleted_at IS NULL
              WHERE c.kind IN ('notebook', 'folder', 'task_list')",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut own[idx], row.get(1)?);
        }
    }

    if has_locker {
        let mut phone_vals: HashMap<usize, Vec<String>> = HashMap::new();
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, f.value_text, f.field_key
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN locker_item_field f ON f.item_id = c.id
                  WHERE c.kind = 'locker_item' AND f.value_text IS NOT NULL
                  ORDER BY c.n, f.position, f.id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                let value: String = row.get(1)?;
                let field_key: Option<String> = row.get(2)?;
                if field_key.as_deref() == Some("phone") {
                    phone_vals.entry(idx).or_default().push(value.clone());
                }
                if !value.starts_with(crate::custody::locker_key::LOCKER_CIPHERTEXT_PREFIX) {
                    push_cell(&mut own[idx], Some(value));
                }
            }
        }
        {
            let mut stmt = connection.prepare_cached(
                "SELECT c.n, pk.rp_id
                   FROM temp.centraid_index_rebuild_chunk c
                   JOIN locker_item_passkey pk ON pk.item_id = c.id
                  WHERE c.kind = 'locker_item'
                  ORDER BY c.n, pk.id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                    continue;
                };
                push_cell(&mut own[idx], row.get(1)?);
            }
        }
        for (idx, vals) in phone_vals {
            digits[idx] = phone_digits_from_values(vals);
        }
    }

    // Shared edge & note queries for the chunk.
    {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, h.title
               FROM temp.centraid_index_rebuild_chunk c
               JOIN edge e ON e.to_id = c.id AND e.rel = 'contains'
               JOIN entity h ON h.id = e.from_id AND h.deleted_at IS NULL
              ORDER BY c.n, h.title, h.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut held[idx], row.get(1)?);
        }
    }
    {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, t.title
               FROM temp.centraid_index_rebuild_chunk c
               JOIN edge e ON e.from_id = c.id AND e.rel = 'tagged'
               JOIN entity t ON t.id = e.to_id AND t.deleted_at IS NULL
              ORDER BY c.n, t.title, t.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut labelled[idx], row.get(1)?);
        }
    }
    {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, n.body
               FROM temp.centraid_index_rebuild_chunk c
               JOIN edge e ON e.to_id = c.id AND e.rel = 'about'
               JOIN entity ne ON ne.id = e.from_id AND ne.deleted_at IS NULL
               JOIN note n ON n.id = e.from_id
              WHERE c.kind <> 'note'
              ORDER BY c.n, ne.created_at, ne.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut notes[idx], row.get(1)?);
        }
    }
    if has_person {
        let mut stmt = connection.prepare_cached(
            "SELECT c.n, t.notes
               FROM temp.centraid_index_rebuild_chunk c
               JOIN edge w ON w.to_id = c.id AND w.rel = 'with'
               JOIN touch t ON t.id = w.from_id
               JOIN entity te ON te.id = t.id AND te.deleted_at IS NULL
              WHERE c.kind = 'person' AND t.notes IS NOT NULL
              ORDER BY c.n, te.created_at, te.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&idx) = index_of.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            push_cell(&mut touches[idx], row.get(1)?);
        }
    }

    let mut bodies = Vec::with_capacity(count);
    for idx in 0..count {
        let parts = [
            own[idx].join("\n"),
            std::mem::take(&mut dated[idx]),
            std::mem::take(&mut digits[idx]),
            held[idx].join("\n"),
            labelled[idx].join("\n"),
            notes[idx].join("\n"),
            touches[idx].join("\n"),
        ];
        bodies.push(
            parts
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    Ok(bodies)
}
