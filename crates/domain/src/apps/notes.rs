use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc, desc_id, desc_int,
    param, read,
};

use super::{Trashed, blob_hash, id, instant, instant_or_text, opt_id, trash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub at: String,
    pub starred: bool,
    pub journal_on: Option<String>,
    /// A journal entry's mood.
    pub mood: Option<String>,
    /// The body's first 600 characters, for the row's snippet and checklist tally.
    pub head: String,
}

impl NoteRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            at: instant_or_text(row, "at")?,
            starred: row.get("starred")?,
            journal_on: row.get("journal_on")?,
            mood: row.get("mood")?,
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
}

impl MentionRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            ordinal: row.get("ordinal")?,
            wikilink: row.get("wikilink")?,
            to_id: opt_id(row, "to_id")?,
            target_title: row.get("target_title")?,
            target_kind: row.get("target_kind")?,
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
    pub color: Option<String>,
}

impl TagRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            key: row.get("key")?,
            color: row.get("color")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestCandidate {
    pub id: String,
    pub kind: String,
    pub title: String,
}

impl SuggestCandidate {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    }
}

pub const LIST: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.list",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND n.journal_on IS NULL AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "note"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

/// Notes in global display-title order (`note.sort_title`, indexed by `note_by_sort_title`).
pub const LIST_BY_TITLE: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.list_by_title",
        shape: Shape::PagedList,
        sql: "SELECT n.id, n.sort_title AS title, n.sort_title AS title_key, \
                     e.parent_id, e.updated_at AS at, e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
              FROM note n INDEXED BY note_by_sort_title CROSS JOIN entity e ON e.id = n.id \
              WHERE e.kind = 'note' AND n.journal_on IS NULL AND e.deleted_at IS NULL \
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

/// Starred notes in global display-title order (`note.sort_title`).
pub const STARRED_BY_TITLE: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.starred_by_title",
        shape: Shape::PagedList,
        sql: "SELECT n.id, n.sort_title AS title, n.sort_title AS title_key, \
                     e.parent_id, e.starred_at AS at, 1 AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
              FROM note n INDEXED BY note_by_sort_title CROSS JOIN entity e ON e.id = n.id \
              WHERE e.kind = 'note' AND e.starred_at IS NOT NULL AND n.journal_on IS NULL AND e.deleted_at IS NULL \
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

/// Journal notes in global display-title order (`note.sort_title`).
pub const JOURNAL_BY_TITLE: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.journal_by_title",
        shape: Shape::PagedList,
        sql: "SELECT n.id, n.sort_title AS title, n.sort_title AS title_key, \
                     e.parent_id, n.journal_on AS at, e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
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
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.starred_at AS at, \
                     1 AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.kind = 'note' AND e.starred_at IS NOT NULL AND n.journal_on IS NULL AND e.deleted_at IS NULL \
                AND (e.starred_at, e.id) < (:a, :b) \
              ORDER BY e.starred_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "note"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    NoteRow::of,
);

pub const IN_NOTEBOOK: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.in_notebook",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
              FROM entity e JOIN note n ON n.id = e.id \
              WHERE e.parent_id = :notebook AND e.kind = 'note' AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("notebook", ParamTy::Id)],
        reads: &["entity", "note"],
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
                     substr(n.body, 1, 600) AS head \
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
                     note.body, note.format, note.journal_on, note.mood \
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
        shape: Shape::BoundedChild,
        sql: "SELECT id, note_id, blob, name, media_type, position \
              FROM note_asset \
              WHERE note_id = :id \
              ORDER BY position ASC, id ASC LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["note_asset"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    NoteAsset::of,
);

pub const MENTIONS: Read<MentionRow> = read(
    ReadDecl {
        name: "notes.mentions",
        shape: Shape::BoundedChild,
        sql: "SELECT m.ordinal, m.wikilink, m.to_id, \
                     e.title AS target_title, e.kind AS target_kind \
              FROM mention m LEFT JOIN entity e ON e.id = m.to_id AND e.deleted_at IS NULL \
              WHERE m.source_id = :id AND m.slot = '' \
              ORDER BY m.ordinal ASC LIMIT 101",
        params: &[param("id", ParamTy::Id)],
        reads: &["mention"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    MentionRow::of,
);

pub const NOTEBOOKS: Read<NotebookRow> = read(
    ReadDecl {
        name: "notes.notebooks",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, e.title, e.parent_id, c.color, c.icon \
              FROM container c INDEXED BY container_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'notebook' AND e.deleted_at IS NULL \
              ORDER BY c.id ASC LIMIT 101",
        params: &[],
        reads: &["container", "entity"],
        across: &[],
        bound: 100,
        cursor: &[],
    },
    NotebookRow::of,
);

pub const TAGS: Read<TagRow> = read(
    ReadDecl {
        name: "notes.tags",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, e.title, c.key, c.color \
              FROM concept c JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'tag' AND e.deleted_at IS NULL \
              ORDER BY c.key ASC LIMIT 201",
        params: &[],
        reads: &["concept", "entity"],
        across: &[],
        bound: 200,
        cursor: &[],
    },
    TagRow::of,
);

/// A keyset-paged tag list for pickers whose lists must reach every tag.
pub const TAGS_PAGE: Read<TagRow> = read(
    ReadDecl {
        name: "notes.tags_page",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.key, c.color \
              FROM concept c JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'tag' AND e.deleted_at IS NULL \
                AND (c.key, c.id) > (:after_key, :after_id) \
              ORDER BY c.key ASC, c.id ASC LIMIT :n",
        params: &[],
        reads: &["concept", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("key", "after_key"), asc_id("id", "after_id")],
    },
    TagRow::of,
);

pub const TAG_BY_ID: Read<TagRow> = read(
    ReadDecl {
        name: "notes.tag_by_id",
        shape: Shape::ByKey,
        sql: "SELECT concept.id, entity.title, concept.key, concept.color \
              FROM concept JOIN entity ON entity.id = concept.id \
              WHERE concept.id = :id AND concept.kind = 'tag' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["concept", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    TagRow::of,
);

pub const BY_TAG: Read<NoteRow> = read(
    ReadDecl {
        name: "notes.by_tag",
        shape: Shape::PagedList,
        sql: "SELECT e.id, COALESCE(NULLIF(e.title, ''), COALESCE(NULLIF(substr(substr(n.body, 1, instr(n.body || char(10), char(10)) - 1), 1, 200), ''), 'Untitled')) AS title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, n.journal_on, n.mood, \
                     substr(n.body, 1, 600) AS head \
              FROM edge x JOIN entity e ON e.id = x.from_id JOIN note n ON n.id = e.id \
              WHERE x.to_id = :tag AND x.rel = 'tagged' AND e.kind = 'note' \
                AND e.deleted_at IS NULL AND x.from_id < :after \
              ORDER BY x.from_id DESC LIMIT :n",
        params: &[param("tag", ParamTy::Id)],
        reads: &["edge", "entity", "note"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "after")],
    },
    NoteRow::of,
);

pub const NOTE_TAGS: Read<TagRow> = read(
    ReadDecl {
        name: "notes.note_tags",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, e.title, c.key, c.color \
              FROM edge x JOIN concept c ON c.id = x.to_id JOIN entity e ON e.id = c.id \
              WHERE x.from_id = :id AND x.rel = 'tagged' AND c.kind = 'tag' AND e.deleted_at IS NULL \
              ORDER BY x.to_id ASC LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "concept", "entity"],
        across: &[],
        bound: 50,
        cursor: &[],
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
                     substr(n.body, 1, 600) AS head \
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

/// The rows of one kind the `@` sheet takes: the first page of a prefix, however many match.
pub const MENTION_PAGE: usize = 5;

pub const MENTION_SUGGEST: Read<SuggestCandidate> = read(
    ReadDecl {
        name: "notes.mention_suggest",
        shape: Shape::PagedList,
        sql: "SELECT id, kind, title, title AS title_key, created_at AS sort_key FROM entity \
              WHERE kind = :kind AND deleted_at IS NULL \
                AND title >= :prefix COLLATE NOCASE AND title < :upper COLLATE NOCASE \
                AND ((title COLLATE NOCASE), created_at, id) > (:a COLLATE NOCASE, :b, :c) \
              ORDER BY title COLLATE NOCASE ASC, created_at ASC, id ASC LIMIT :n",
        params: &[
            param("kind", ParamTy::Text),
            param("prefix", ParamTy::Text),
            param("upper", ParamTy::Text),
        ],
        reads: &["entity"],
        across: &[],
        bound: MENTION_PAGE,
        cursor: &[
            asc("title_key", "a"),
            asc_int("sort_key", "b"),
            asc_id("id", "c"),
        ],
    },
    SuggestCandidate::of,
);

/// The kinds the `@` sheet offers. Never a Locker item: those are linked by typing `[[title]]`.
pub const MENTION_KINDS: &[&str] = &[
    "person", "place", "event", "task", "workout", "touch", "note", "document", "photo", "account",
    "txn",
];

pub const TRASH: Read<Trashed> = trash!("notes.trash", "'note', 'notebook', 'list'");

pub const READS: &[ReadDecl] = &[
    LIST.decl,
    LIST_BY_TITLE.decl,
    STARRED.decl,
    STARRED_BY_TITLE.decl,
    IN_NOTEBOOK.decl,
    JOURNAL.decl,
    JOURNAL_BY_TITLE.decl,
    BY_ID.decl,
    ASSETS.decl,
    MENTIONS.decl,
    NOTEBOOKS.decl,
    TAGS.decl,
    TAGS_PAGE.decl,
    TAG_BY_ID.decl,
    BY_TAG.decl,
    NOTE_TAGS.decl,
    ABOUT.decl,
    ABOUT_KIND.decl,
    MENTION_SUGGEST.decl,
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
    KindDecl::new(
        "list",
        "notes",
        "list",
        "lists",
        Trash::Listed("notes.trash"),
    ),
];
