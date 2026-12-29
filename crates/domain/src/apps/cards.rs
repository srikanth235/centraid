//! The rows a few chosen items have in their own apps' lists, for the pages that draw items of
//! every app together: search results and a tag's page.

use rusqlite::Row;

use crate::read::{Args, Param, ParamTy, Read, ReadDecl, Shape, param, read};

use super::docs::DocRow;
use super::health::WorkoutSummary;
use super::money::TxnSummary;
use super::notes::NoteRow;
use super::people::PersonSummary;
use super::reminders::TaskSummary;
use super::{blob_hash, id, opt_id, opt_instant};

/// The most items one read answers for.
pub const BATCH: usize = 10;

const NAMES: [&str; BATCH] = ["h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8", "h9", "h10"];
pub(crate) const IDS: &[Param] = &[
    param("h1", ParamTy::OptId),
    param("h2", ParamTy::OptId),
    param("h3", ParamTy::OptId),
    param("h4", ParamTy::OptId),
    param("h5", ParamTy::OptId),
    param("h6", ParamTy::OptId),
    param("h7", ParamTy::OptId),
    param("h8", ParamTy::OptId),
    param("h9", ParamTy::OptId),
    param("h10", ParamTy::OptId),
];

/// The arguments for up to [`BATCH`] items.
#[must_use]
pub fn args(ids: &[String]) -> Args {
    NAMES
        .iter()
        .enumerate()
        .fold(Args::new(), |args, (at, name)| {
            args.text(name, ids.get(at).map_or("", String::as_str))
        })
}

macro_rules! cards {
    ($name:literal, $table:literal, $of:expr, $across:expr, $select:literal) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::BoundedChild,
                sql: concat!(
                    $select,
                    " WHERE e.id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) \
                        AND e.deleted_at IS NULL LIMIT 11"
                ),
                params: IDS,
                reads: &[$table, "entity"],
                across: $across,
                bound: BATCH,
                cursor: &[],
            },
            $of,
        )
    };
}

/// An item and the title of what it is filed in.
#[derive(Debug, Clone, PartialEq)]
pub struct Filed<T> {
    pub row: T,
    pub home: Option<String>,
}

pub const TASKS: Read<Filed<TaskSummary>> = cards!(
    "cards.tasks",
    "task",
    |row| Ok(Filed {
        row: TaskSummary::of(row)?,
        home: row.get("home")?
    }),
    &[],
    "SELECT t.id, e.title, e.parent_id, t.status, t.priority, t.due, t.due_timing, t.zone, \
            t.scheduled_on, t.done_at, t.cancelled_at, t.rule, t.anchor, t.series_id, t.section_id, \
            t.position, e.starred_at, e.updated_at AS at, \
            (SELECT h.title FROM entity h WHERE h.id = e.parent_id) AS home \
       FROM entity e CROSS JOIN task t ON t.id = e.id"
);

pub const NOTES: Read<Filed<NoteRow>> = cards!(
    "cards.notes",
    "note",
    |row| Ok(Filed {
        row: NoteRow::of(row)?,
        home: row.get("home")?
    }),
    &["edge"],
    "SELECT e.id, n.sort_title AS title, e.parent_id, e.updated_at AS at, \
            e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
            (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
              WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
              ORDER BY x.to_id LIMIT 1) AS about_title, \
            (SELECT h.title FROM entity h WHERE h.id = e.parent_id) AS home \
       FROM entity e CROSS JOIN note n ON n.id = e.id"
);

pub const DOCS: Read<DocRow> = cards!(
    "cards.docs",
    "document",
    DocRow::of,
    &["blob", "derivative"],
    "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, e.starred_at IS NOT NULL AS starred, \
            d.blob, d.media_type, d.file_created_at, b.size, \
            (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
       FROM entity e CROSS JOIN document d ON d.id = e.id CROSS JOIN blob b ON b.hash = d.blob"
);

/// A file whose pages can go into a PDF: a document or a photograph, with the revision it is read at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSource {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub document: bool,
    pub media_type: String,
    pub blob: String,
    pub rev: i64,
}

pub const PAGE_SOURCES: Read<PageSource> = cards!(
    "cards.page_sources",
    "document",
    |row: &Row<'_>| Ok(PageSource {
        id: id(row, "id")?,
        title: row.get("title")?,
        parent_id: opt_id(row, "parent_id")?,
        document: row.get("document")?,
        media_type: row.get("media_type")?,
        blob: blob_hash(row, "blob")?,
        rev: row.get("rev")?,
    }),
    &["photo", "blob"],
    "SELECT e.id, e.title, e.parent_id, d.id IS NOT NULL AS document, e.edit_version AS rev, \
            coalesce(d.media_type, p.media_type) AS media_type, coalesce(d.blob, p.blob) AS blob \
       FROM entity e LEFT JOIN document d ON d.id = e.id LEFT JOIN photo p ON p.id = e.id \
       JOIN blob b ON b.hash = coalesce(d.blob, p.blob)"
);

pub const PAYMENTS: Read<TxnSummary> = cards!(
    "cards.payments",
    "txn",
    TxnSummary::of,
    &["account", "txn_split", "transfer", "money_repeat_day"],
    "SELECT t.id AS id, e.title AS title, t.account_id AS account_id, ae.title AS account_title, \
            a.currency AS currency, t.posted_on AS posted_on, t.amount_minor AS amount_minor, \
            t.status AS status, t.entered AS entered, (t.entered='hand' AND (EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.txn_id=t.id AND d.decision='auto') OR EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.other_id=t.id AND d.decision='auto'))) AS expected, t.memo AS memo, e.starred_at AS starred_at, \
            (SELECT s.category_id FROM txn_split s WHERE s.txn_id = t.id \
              ORDER BY s.position LIMIT 1) AS category_id, \
            (SELECT ce.title FROM txn_split s JOIN entity ce ON ce.id = s.category_id \
              WHERE s.txn_id = t.id ORDER BY s.position LIMIT 1) AS category_title, \
            (EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
             OR EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id)) AS transfer \
       FROM entity e CROSS JOIN txn t ON t.id = e.id \
       CROSS JOIN account a ON a.id = t.account_id CROSS JOIN entity ae ON ae.id = a.id"
);

pub const WORKOUTS: Read<WorkoutSummary> = cards!(
    "cards.workouts",
    "activity",
    WorkoutSummary::of,
    &[],
    "SELECT w.id, e.title, w.type_id, te.title AS type_title, w.starts, w.ends, w.offset_min, \
            w.moving_s, w.distance_m, w.energy_kcal, w.heart_bpm, w.climb_m, e.starred_at \
       FROM entity e CROSS JOIN activity w ON w.id = e.id CROSS JOIN entity te ON te.id = w.type_id"
);

pub const PEOPLE: Read<PersonSummary> = cards!(
    "cards.people",
    "person",
    PersonSummary::of,
    &[],
    "SELECT p.id, e.title, p.role, p.org, e.starred_at, p.cadence_days, p.form \
       FROM entity e CROSS JOIN person p ON p.id = e.id"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventCard {
    pub id: String,
    pub title: String,
    pub starts: String,
    pub ends: Option<String>,
    pub timing: String,
    pub place: Option<String>,
    pub starred_at: Option<String>,
}

pub const EVENTS: Read<EventCard> = cards!(
    "cards.events",
    "event",
    |row: &Row<'_>| Ok(EventCard {
        id: id(row, "id")?,
        title: row.get("title")?,
        starts: row.get("starts")?,
        ends: row.get("ends")?,
        timing: row.get("timing")?,
        place: row.get("place")?,
        starred_at: opt_instant(row, "starred_at")?,
    }),
    &[],
    "SELECT v.id, e.title, v.starts, v.ends, v.timing, e.starred_at, \
            COALESCE((SELECT p.title FROM entity p WHERE p.id = v.place_id), v.location) AS place \
       FROM entity e CROSS JOIN event v ON v.id = e.id"
);

pub const READS: &[ReadDecl] = &[
    TASKS.decl,
    NOTES.decl,
    DOCS.decl,
    PAGE_SOURCES.decl,
    PAYMENTS.decl,
    WORKOUTS.decl,
    PEOPLE.decl,
    EVENTS.decl,
];
