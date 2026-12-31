//! Each app declares its kinds and reads. Actions belong to kinds, and each read is confined to
//! its declared tables by the authorizer.

use rusqlite::Row;

use crate::kind::KindDecl;
use crate::read::ReadDecl;

pub mod calendar;
pub mod cards;
pub mod chat;
pub mod connected;
pub mod docs;
pub mod entity;
pub mod health;
pub mod known_places;
pub mod locker;
pub mod moments;
pub mod money;
pub mod notes;
pub mod people;
pub mod photos;
pub mod reminder_filters;
pub mod reminders;
pub mod shared;
pub mod tags;
pub mod widgets;

pub(crate) fn instant(row: &Row<'_>, col: &str) -> rusqlite::Result<String> {
    let ms: i64 = row.get(col)?;
    Ok(centraid_vault::clock::format_iso_ms(ms))
}

pub(crate) fn opt_instant(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<String>> {
    let ms: Option<i64> = row.get(col)?;
    Ok(ms.map(centraid_vault::clock::format_iso_ms))
}

pub(crate) fn instant_or_text(row: &Row<'_>, col: &str) -> rusqlite::Result<String> {
    match row.get_ref(col)? {
        rusqlite::types::ValueRef::Integer(ms) => Ok(centraid_vault::clock::format_iso_ms(ms)),
        rusqlite::types::ValueRef::Text(bytes) => Ok(String::from_utf8_lossy(bytes).into_owned()),
        other => Err(rusqlite::Error::InvalidColumnType(
            0,
            col.to_owned(),
            other.data_type(),
        )),
    }
}

pub(crate) fn blob_hash(row: &Row<'_>, col: &str) -> rusqlite::Result<String> {
    let bytes: Vec<u8> = row.get(col)?;
    Ok(centraid_vault::blob::encode_hash(&bytes))
}

pub(crate) fn opt_blob_hash(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<String>> {
    let bytes: Option<Vec<u8>> = row.get(col)?;
    Ok(bytes.map(|b| centraid_vault::blob::encode_hash(&b)))
}

pub(crate) fn id(row: &Row<'_>, col: &str) -> rusqlite::Result<String> {
    centraid_vault::id::get_id_by_name(row, col)
}

pub(crate) fn opt_id(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<String>> {
    centraid_vault::id::get_opt_id_by_name(row, col)
}

/// A row of a list: what a screen draws before it opens one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub title: String,
    /// The instant the list is ordered by.
    pub at: String,
}

impl Item {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            at: instant_or_text(row, "at")?,
        })
    }
}

/// An id and a title: a row of a person's timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Titled {
    pub id: String,
    pub title: String,
}

impl Titled {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
        })
    }
}

/// A row of a Trash list: only rows trashed on their own, never a capture that went with its item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub deleted_at: String,
    pub purge_at: String,
    /// The row number, the order's unique last term.
    pub n: i64,
    /// What went to the trash with it, by kind.
    pub went: Vec<Held>,
    /// A trashed account cannot be erased while any of its transactions are live.
    pub protected_account: bool,
    /// Videos share the photo entity kind but need their own name and preview in Trash.
    pub is_video: bool,
}

impl Trashed {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            deleted_at: instant(row, "deleted_at")?,
            purge_at: instant(row, "purge_at")?,
            n: row.get("n")?,
            went: went(&row.get::<_, String>("went")?),
            protected_account: row.get("protected_account")?,
            is_video: row.get("is_video")?,
        })
    }
}

/// `note:6,photo:2`: the counts [`kind_counts`] joins, none for a kind that did not go.
pub(crate) fn went(joined: &str) -> Vec<Held> {
    joined
        .split(',')
        .filter_map(|part| {
            let (kind, count) = part.split_once(':')?;
            Some(Held {
                kind: kind.to_owned(),
                count: count.parse().ok().filter(|count| *count > 0)?,
            })
        })
        .collect()
}

macro_rules! went_sql {
    () => {
        concat!(
            "(",
            $crate::apps::kind_counts!(),
            " FROM entity h INDEXED BY entity_by_trashed_by WHERE h.trashed_by = t.id) AS went"
        )
    };
}
pub(crate) use went_sql;

macro_rules! kind_counts {
    () => {
        "SELECT 'event:' || count(*) FILTER (WHERE h.kind = 'event') || \
                 ',task:' || count(*) FILTER (WHERE h.kind = 'task') || \
                 ',note:' || count(*) FILTER (WHERE h.kind = 'note') || \
                 ',notebook:' || count(*) FILTER (WHERE h.kind = 'notebook') || \
                 ',transaction:' || count(*) FILTER (WHERE h.kind = 'transaction') || \
                 ',document:' || count(*) FILTER (WHERE h.kind = 'document') || \
                 ',folder:' || count(*) FILTER (WHERE h.kind = 'folder') || \
                 ',photo:' || count(*) FILTER (WHERE h.kind = 'photo') || \
                 ',touch:' || count(*) FILTER (WHERE h.kind = 'touch') AS went"
    };
}
pub(crate) use kind_counts;

/// How many of one kind a holder holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub kind: String,
    pub count: i64,
}

impl Held {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            kind: row.get("kind")?,
            count: row.get("count")?,
        })
    }
}

macro_rules! trash_title_sql {
    () => {
        "CASE WHEN t.kind = 'note' AND t.title = '' THEN (SELECT n.sort_title FROM note n WHERE n.id = t.id) ELSE t.title END"
    };
}
pub(crate) use trash_title_sql;

/// A Trash list over the kinds named, as `'a', 'b'`: `entity_trashed` in the order the trash is
/// emptied, newest first, ending in the row number.
macro_rules! trash {
    ($name:literal, $kinds:literal) => {
        $crate::apps::trash!($name, $kinds, "t.title")
    };
    ($name:literal, $kinds:literal, $title:expr $(, $table:literal)*) => {
        $crate::apps::trash!(@read $name, $kinds, $title, "0" $(, $table)*)
    };
    (@read $name:literal, $kinds:literal, $title:expr, $protected:expr $(, $table:literal)*) => {
        $crate::read::read(
            $crate::read::ReadDecl {
                name: $name,
                shape: $crate::read::Shape::PagedList,
                sql: concat!(
                    "SELECT t.id, t.kind, ", $title, " AS title, t.deleted_at, t.purge_at, t.n, ",
                    $protected, " AS protected_account, 0 AS is_video, ",
                    $crate::apps::went_sql!(),
                    " FROM entity t INDEXED BY entity_trashed \
                     WHERE t.deleted_at IS NOT NULL AND t.trashed_by IS NULL AND t.kind IN (",
                    $kinds,
                    ") AND (t.deleted_at, t.n) < (:a, :b) \
                     ORDER BY t.deleted_at DESC, t.n DESC LIMIT :n"
                ),
                params: &[],
                reads: &["entity" $(, $table)*],
                across: &[],
                bound: $crate::read::DEFAULT_PAGE,
                cursor: &[
                    $crate::read::desc_int("deleted_at", "a"),
                    $crate::read::desc_int("n", "b"),
                ],
            },
            $crate::apps::Trashed::of,
        )
    };
}
pub(crate) use trash;

/// Every read the apps declare.
pub const READS: &[ReadDecl] = crate::concat_slices!(
    ReadDecl, entity::STARRED_DECL;
    calendar::READS,
    cards::READS,
    chat::READS,
    connected::READS,
    docs::READS,
    entity::READS,
    health::READS,
    known_places::READS,
    locker::READS,
    moments::READS,
    money::READS,
    notes::READS,
    people::READS,
    photos::READS,
    reminder_filters::READS,
    reminders::READS,
    shared::READS,
    widgets::READS,
    tags::READS,
);

/// Every kind the apps declare.
pub const KINDS: &[KindDecl] = crate::concat_slices!(
    KindDecl, calendar::KINDS[0];
    calendar::KINDS,
    docs::KINDS,
    health::KINDS,
    locker::KINDS,
    money::KINDS,
    notes::KINDS,
    people::KINDS,
    photos::KINDS,
    reminders::KINDS,
    shared::KINDS,
    widgets::KINDS,
);
