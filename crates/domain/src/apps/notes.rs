use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, MAX_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_real, desc, desc_id,
    desc_int, param, read,
};

use super::{Item, Trashed, blob_hash, id, instant, instant_or_text, opt_id, trash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub at: String,
    pub starred: bool,
    pub teaching_starter: bool,
    pub journal_on: Option<String>,
    /// A journal entry's mood.
    pub mood: Option<String>,
    /// The body's first 600 characters, for the row's snippet and checklist tally.
    pub head: String,
    pub markdown: bool,
    pub about_title: Option<String>,
}

impl NoteRow {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            at: instant_or_text(row, "at")?,
            starred: row.get("starred")?,
            teaching_starter: row.get("teaching_starter")?,
            journal_on: row.get("journal_on")?,
            mood: row.get("mood")?,
            about_title: row.get("about_title")?,
            markdown: row.get("markdown")?,
            head: row.get::<_, Option<String>>("head")?.unwrap_or_default(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteDetail {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub starred: bool,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub body: String,
    pub format: String,
    pub journal_on: Option<String>,
    pub mood: Option<String>,
    pub properties: Option<String>,
}

impl NoteDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            created_at: instant(row, "created_at")?,
            updated_at: instant(row, "updated_at")?,
            starred: row.get("starred")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            body: row.get("body")?,
            format: row.get("format")?,
            journal_on: row.get("journal_on")?,
            mood: row.get("mood")?,
            properties: row.get("properties")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoteAsset {
    pub id: String,
    pub note_id: String,
    pub blob: String,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub position: f64,
}

impl NoteAsset {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            note_id: id(row, "note_id")?,
            blob: blob_hash(row, "blob")?,
            name: row.get("name")?,
            media_type: row.get("media_type")?,
            size: row.get("size")?,
            position: row.get("position")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionRow {
    pub ordinal: i64,
    pub wikilink: String,
    pub to_id: Option<String>,
    pub target_title: Option<String>,
    pub target_kind: Option<String>,
    pub in_trash: bool,
}

impl MentionRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            ordinal: row.get("ordinal")?,
            wikilink: row.get("wikilink")?,
            to_id: opt_id(row, "to_id")?,
            target_title: row.get("target_title")?,
            target_kind: row.get("target_kind")?,
            in_trash: row.get("in_trash")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
}

impl NotebookRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRow {
    pub id: String,
    pub title: String,
    pub key: String,
    /// The live items that wear it (read by the tag lists only; 0 elsewhere).
    pub uses: i64,
}

/// An item wearing a tag, of any kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WearerRow {
    pub id: String,
}

impl TagRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            key: row.get("key")?,
            uses: row.get("uses")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestCandidate {
    pub id: String,
    pub kind: String,
    pub title: String,
}

pub const LIST: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.list",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
                     (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
                      WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
                      ORDER BY x.to_id LIMIT 1) AS about_title \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND n.journal_on IS NULL AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

/// The notes that are the member's own: neither a journal entry nor a starter note nobody touched.
/// Home and Notes both say this number.
pub const OWN_COUNT: Read<i64> = read(
    ReadDecl {
        name: "notes.own_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FROM entity e INDEXED BY entity_live_kind CROSS JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND e.deleted_at IS NULL \
                AND n.journal_on IS NULL AND n.teaching_starter = 0",
        params: &[],
        reads: &["entity", "note"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const STARRED_COUNT: Read<i64> = read(
    ReadDecl {
        name: "notes.starred_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FROM entity e INDEXED BY entity_starred \
              WHERE e.kind = 'note' AND e.starred_at IS NOT NULL AND e.deleted_at IS NULL",
        params: &[],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const JOURNAL_COUNT: Read<i64> = read(
    ReadDecl {
        name: "notes.journal_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FROM note n INDEXED BY note_by_journal CROSS JOIN entity e ON e.id = n.id \
              WHERE n.journal_on IS NOT NULL AND e.deleted_at IS NULL",
        params: &[],
        reads: &["note", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

/// How many notes [`ABOUT_KIND`] pages through.
pub const ABOUT_KIND_COUNT: Read<i64> = read(
    ReadDecl {
        name: "notes.about_kind_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FROM entity e INDEXED BY entity_live_kind CROSS JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND n.journal_on IS NULL AND e.deleted_at IS NULL \
                AND EXISTS (SELECT 1 FROM edge x JOIN entity t ON t.id = x.to_id \
                            WHERE x.from_id = e.id AND x.rel = 'about' AND t.kind = :kind \
                              AND t.deleted_at IS NULL)",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

/// The note last put in Trash under this title: what a `[[link]]` that names nothing may mean.
pub const TRASHED_BY_TITLE: Read<Item> = read(
    ReadDecl {
        name: "notes.trashed_by_title",
        shape: Shape::BoundedChild,
        sql: "SELECT id, title, deleted_at AS at FROM entity INDEXED BY entity_by_title \
              WHERE kind = 'note' AND deleted_at IS NOT NULL AND title = :title COLLATE NOCASE \
              ORDER BY deleted_at DESC, title DESC, id DESC LIMIT 2",
        params: &[param("title", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    Item::of,
);

/// The newest of [`OWN_COUNT`]'s notes, for Home's card.
pub const NEWEST_OWN: Read<Item> = read(
    ReadDecl {
        name: "notes.newest_own",
        shape: Shape::PagedList,
        sql: "SELECT e.id, n.sort_title AS title, e.updated_at AS at \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND e.deleted_at IS NULL \
                AND n.journal_on IS NULL AND n.teaching_starter = 0 \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "note"],
        across: &[],
        bound: 1,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    Item::of,
);

/// Notes in global display-title order (`note.sort_title`, indexed by `note_by_sort_title`).
pub const LIST_BY_TITLE: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.list_by_title",
        shape: Shape::PagedList,
        sql: "SELECT n.id, n.sort_title AS title, n.sort_title AS title_key, \
                     e.parent_id, e.updated_at AS at, e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
                     (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
                      WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
                      ORDER BY x.to_id LIMIT 1) AS about_title \
              FROM note n INDEXED BY note_by_sort_title CROSS JOIN entity e ON e.id = n.id \
              WHERE e.kind = 'note' AND n.journal_on IS NULL AND e.deleted_at IS NULL \
                AND n.sort_title COLLATE NOCASE >= :a COLLATE NOCASE \
                AND ((n.sort_title COLLATE NOCASE), n.id) > (:a COLLATE NOCASE, :b) \
              ORDER BY n.sort_title COLLATE NOCASE ASC, n.id ASC LIMIT :n",
        params: &[],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title_key", "a"), asc_id("id", "b")],
    },
    NoteRow::of,
);

/// Starred notes in global display-title order (`note.sort_title`).
pub const STARRED_BY_TITLE: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.starred_by_title",
        shape: Shape::PagedList,
        sql: "SELECT n.id, n.sort_title AS title, n.sort_title AS title_key, \
                     e.parent_id, e.updated_at AS at, 1 AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
                     (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
                      WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
                      ORDER BY x.to_id LIMIT 1) AS about_title \
              FROM note n INDEXED BY note_by_sort_title CROSS JOIN entity e ON e.id = n.id \
              WHERE e.kind = 'note' AND e.starred_at IS NOT NULL AND e.deleted_at IS NULL \
                AND n.sort_title COLLATE NOCASE >= :a COLLATE NOCASE \
                AND ((n.sort_title COLLATE NOCASE), n.id) > (:a COLLATE NOCASE, :b) \
              ORDER BY n.sort_title COLLATE NOCASE ASC, n.id ASC LIMIT :n",
        params: &[],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title_key", "a"), asc_id("id", "b")],
    },
    NoteRow::of,
);

/// Journal notes in global display-title order (`note.sort_title`).
pub const JOURNAL_BY_TITLE: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.journal_by_title",
        shape: Shape::PagedList,
        sql: "SELECT n.id, n.sort_title AS title, n.sort_title AS title_key, \
                     e.parent_id, n.journal_on AS at, e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, NULL AS about_title \
              FROM note n INDEXED BY note_by_sort_title CROSS JOIN entity e ON e.id = n.id \
              WHERE e.kind = 'note' AND n.journal_on IS NOT NULL AND e.deleted_at IS NULL \
                AND n.sort_title COLLATE NOCASE >= :a COLLATE NOCASE \
                AND ((n.sort_title COLLATE NOCASE), n.id) > (:a COLLATE NOCASE, :b) \
              ORDER BY n.sort_title COLLATE NOCASE ASC, n.id ASC LIMIT :n",
        params: &[],
        reads: &["entity", "note"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title_key", "a"), asc_id("id", "b")],
    },
    NoteRow::of,
);

pub const STARRED: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.starred",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, e.starred_at AS sort_key, \
                     1 AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
                     (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
                      WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
                      ORDER BY x.to_id LIMIT 1) AS about_title \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND e.starred_at IS NOT NULL AND e.deleted_at IS NULL \
                AND (e.starred_at, e.id) < (:a, :b) \
              ORDER BY e.starred_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("sort_key", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

pub const IN_NOTEBOOK: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.in_notebook",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
                     (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
                      WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
                      ORDER BY x.to_id LIMIT 1) AS about_title \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.parent_id = :notebook AND e.kind = 'note' AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("notebook", ParamTy::Id)],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

pub const JOURNAL: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.journal",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, n.journal_on AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, NULL AS about_title \
              FROM note n INDEXED BY note_by_journal CROSS JOIN entity e ON e.id = n.id \
              WHERE n.journal_on IS NOT NULL AND e.deleted_at IS NULL \
                AND (n.journal_on, n.id) < (:a, :b) \
              ORDER BY n.journal_on DESC, n.id DESC LIMIT :n",
        params: &[],
        reads: &["note", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc("at", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

pub const BY_ID: Read<NoteDetail> = read(
    ReadDecl {
        name: "notes.by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id, entity.title, entity.parent_id, entity.created_at, entity.updated_at, \
                     entity.starred_at IS NOT NULL AS starred, entity.arrived_via, entity.arrived_label, \
                     note.body, note.format, note.journal_on, note.mood, note.properties \
              FROM entity JOIN note ON note.id = entity.id \
              WHERE entity.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "note"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    NoteDetail::of,
);

pub const ASSETS: Read<NoteAsset> = read(
    ReadDecl {
        name: "notes.assets",
        shape: Shape::PagedList,
        sql: "SELECT a.id, a.note_id, a.blob, a.name, a.media_type, a.position, b.size \
              FROM note_asset a INDEXED BY note_asset_by_note \
              JOIN entity e ON e.id = a.note_id JOIN blob b ON b.hash = a.blob \
              WHERE a.note_id = :id AND e.kind = 'note' AND e.deleted_at IS NULL \
                AND (a.position, a.id) > (:after_position, :after_id) \
              ORDER BY a.position ASC, a.id ASC LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["note_asset", "entity", "blob"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc_real("position", "after_position"),
            asc_id("id", "after_id"),
        ],
    },
    NoteAsset::of,
);

/// Revalidate the live note and attachment together when a rendered file is opened.
pub const ASSET: Read<NoteAsset> = read(
    ReadDecl {
        name: "notes.asset",
        shape: Shape::ByKey,
        sql: "SELECT note_asset.id, note_asset.note_id, note_asset.blob, note_asset.name, \
                     note_asset.media_type, note_asset.position, blob.size \
              FROM note_asset JOIN entity ON entity.id = note_asset.note_id \
              JOIN blob ON blob.hash = note_asset.blob \
              WHERE note_asset.id = :asset AND note_asset.note_id = :id \
                AND entity.kind = 'note' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id), param("asset", ParamTy::Id)],
        reads: &["note_asset", "entity", "blob"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    NoteAsset::of,
);

pub const MENTIONS: Read<MentionRow> = read(
    ReadDecl {
        name: "notes.mentions",
        shape: Shape::BoundedChild,
        sql: "SELECT m.token_index AS ordinal, m.wikilink, x.target_id AS to_id, \
                     e.title AS target_title, e.kind AS target_kind, \
                     e.deleted_at IS NOT NULL AS in_trash \
              FROM mention m LEFT JOIN mention_match x ON x.token_id=m.token_id LEFT JOIN entity e ON e.id = x.target_id \
              WHERE m.source_id = :id AND m.slot = '' AND m.token_index IS NOT NULL \
              ORDER BY m.token_index ASC LIMIT 201",
        params: &[param("id", ParamTy::Id)],
        reads: &["mention", "mention_match"],
        across: &["entity"],
        bound: 200,
        cursor: &[],
    },
    MentionRow::of,
);

pub const NOTEBOOKS: Read<NotebookRow> = read(
    ReadDecl {
        name: "notes.notebooks",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, e.parent_id, c.color, c.icon \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'notebook' AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &["grouping", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    NotebookRow::of,
);

pub const TAGS: Read<TagRow> = read(
    ReadDecl {
        name: "notes.tags",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.key, \
                     (SELECT COUNT(*) FROM edge x JOIN entity w ON w.id = x.from_id \
                       WHERE x.to_id = c.id AND x.rel = 'tagged' AND w.deleted_at IS NULL \
                         AND w.kind <> 'locker_item') AS uses \
              FROM grouping c JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'tag' AND e.deleted_at IS NULL AND c.key > :after_key \
              ORDER BY c.key ASC LIMIT :n",
        params: &[],
        reads: &["grouping", "entity", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("key", "after_key")],
    },
    TagRow::of,
);

pub const TAG_BY_ID: Read<TagRow> = read(
    ReadDecl {
        name: "notes.tag_by_id",
        shape: Shape::ByKey,
        sql: "SELECT grouping.id, entity.title, grouping.key, 0 AS uses \
              FROM grouping JOIN entity ON entity.id = grouping.id \
              WHERE grouping.id = :id AND grouping.kind = 'tag' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["grouping", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    TagRow::of,
);

/// Every live item wearing a tag, whatever its kind: what deleting the tag takes it off.
pub const TAG_WEARERS: Read<WearerRow> = read(
    ReadDecl {
        name: "notes.tag_wearers",
        shape: Shape::PagedList,
        sql: "SELECT e.id \
              FROM edge x JOIN entity e ON e.id = x.from_id \
              WHERE x.to_id = :tag AND x.rel = 'tagged' AND e.deleted_at IS NULL \
                AND x.from_id > :after_id \
              ORDER BY x.from_id ASC LIMIT :n",
        params: &[param("tag", ParamTy::Id)],
        reads: &["edge", "entity"],
        across: &[],
        bound: MAX_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    |row| Ok(WearerRow { id: id(row, "id")? }),
);

pub const NOTE_TAGS: Read<TagRow> = read(
    ReadDecl {
        name: "notes.note_tags",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.key, 0 AS uses \
              FROM edge x JOIN grouping c ON c.id = x.to_id JOIN entity e ON e.id = c.id \
              WHERE x.from_id = :id AND x.rel = 'tagged' AND c.kind = 'tag' AND e.deleted_at IS NULL \
                AND x.to_id > :after_id \
              ORDER BY x.to_id ASC LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "grouping", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    TagRow::of,
);

/// What a note is about: a person or an event the member pointed it at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutRow {
    pub id: String,
    pub kind: String,
    pub title: String,
}

impl AboutRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    }
}

/// The first thing one note is about, for its row's "About · …" and its editor line.
pub const ABOUT: Read<AboutRow> = read(
    ReadDecl {
        name: "notes.about",
        shape: Shape::BoundedChild,
        sql: "SELECT t.id, t.kind, t.title \
              FROM edge x JOIN entity t ON t.id = x.to_id \
              WHERE x.from_id = :id AND x.rel = 'about' AND t.deleted_at IS NULL \
              ORDER BY x.to_id ASC LIMIT 2",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    AboutRow::of,
);

/// Notes about something of one kind (`person`, `event`), most recently edited first: the
/// Show menu's About people and About events.
pub const ABOUT_KIND: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.about_kind",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     n.teaching_starter, n.format='markdown' AS markdown, substr(n.body, 1, 600) AS head, \
                     (SELECT t.title FROM edge x JOIN entity t ON t.id = x.to_id \
                      WHERE x.from_id = e.id AND x.rel = 'about' AND t.deleted_at IS NULL \
                      ORDER BY x.to_id LIMIT 1) AS about_title \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND n.journal_on IS NULL AND e.deleted_at IS NULL \
                AND EXISTS (SELECT 1 FROM edge x JOIN entity t ON t.id = x.to_id \
                            WHERE x.from_id = e.id AND x.rel = 'about' AND t.kind = :kind \
                              AND t.deleted_at IS NULL) \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity", "note", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

pub const TRASH: Read<Trashed> = trash!(
    "notes.trash",
    "'note', 'notebook'",
    super::trash_title_sql!(),
    "note"
);

pub const READS: &[ReadDecl] = &[
    LIST.decl,
    OWN_COUNT.decl,
    STARRED_COUNT.decl,
    JOURNAL_COUNT.decl,
    ABOUT_KIND_COUNT.decl,
    TRASHED_BY_TITLE.decl,
    NEWEST_OWN.decl,
    LIST_BY_TITLE.decl,
    STARRED.decl,
    STARRED_BY_TITLE.decl,
    IN_NOTEBOOK.decl,
    JOURNAL.decl,
    JOURNAL_BY_TITLE.decl,
    BY_ID.decl,
    ASSETS.decl,
    ASSET.decl,
    MENTIONS.decl,
    NOTEBOOKS.decl,
    TAGS.decl,
    TAG_BY_ID.decl,
    TAG_WEARERS.decl,
    NOTE_TAGS.decl,
    ABOUT.decl,
    ABOUT_KIND.decl,
    TRASH.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        "note",
        "notes",
        "note",
        "notes",
        Trash::Listed("notes.trash"),
    )
    .sits_in(&["notebook"])
    .takes_captures()
    .holds(&["photo", "document"], &["entity.held_counts"])
    .footers(&[
        Footer::Attachments,
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
    ])
    .exports(Export::File {
        header: "centraid.notes.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        "notebook",
        "notes",
        "notebook",
        "notebooks",
        Trash::Listed("notes.trash"),
    )
    .sits_in(&["notebook"])
    .holds(&["note", "notebook"], &["entity.held_counts"])
    .exports(Export::Within("note")),
];
