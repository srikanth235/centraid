//! Reads over `entity` that no one app owns: a kind's starred rows, what a home holds, and how
//! how many of each kind it holds for delete confirmation.

use rusqlite::Row;

use crate::read::{
    DEFAULT_PAGE, Param, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc_id, desc_int,
    param, read,
};

use super::{Held, Item, Titled, id, instant, opt_blob_hash, opt_id, opt_instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInfo {
    pub name: String,
    pub self_id: String,
}

impl VaultInfo {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            name: row.get("name")?,
            self_id: id(row, "self_id")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionHead {
    pub seq: i64,
    pub count: i64,
}

impl RevisionHead {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            seq: row.get("seq")?,
            count: row.get("count")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionRow {
    pub seq: i64,
    pub at: String,
    pub actor: String,
    pub cause: String,
}

impl RevisionRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            seq: row.get("seq")?,
            at: instant(row, "at")?,
            actor: row.get("actor")?,
            cause: row.get("cause")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityMeta {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub created_at: String,
}

impl EntityMeta {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            created_at: instant(row, "created_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRow {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub media_type: String,
    pub size: Option<i64>,
}

impl AttachmentRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            media_type: row.get("media_type")?,
            size: row.get("size")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitySearchRow {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub at: String,
}

impl EntitySearchRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            at: instant(row, "at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerRow {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

impl ContainerRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
        })
    }
}

pub const STARRED: Read<Item> = read(STARRED_DECL, Item::of);

pub const STARRED_DECL: ReadDecl = ReadDecl {
    name: "entity.starred",
    shape: Shape::PagedList,
    sql: "SELECT id, title, starred_at AS at FROM entity \
          WHERE kind = :kind AND starred_at IS NOT NULL AND deleted_at IS NULL \
            AND (starred_at, id) < (:a, :b) \
          ORDER BY starred_at DESC, id DESC LIMIT :n",
    params: &[param("kind", ParamTy::Text)],
    reads: &["entity"],
    across: &[],
    bound: DEFAULT_PAGE,
    cursor: &[desc_int("at", "a"), desc_id("id", "b")],
};

pub const IN_HOME: Read<Item> = read(
    ReadDecl {
        name: "entity.in_home",
        shape: Shape::PagedList,
        sql: "SELECT id, title, updated_at AS at FROM entity \
              WHERE parent_id = :home AND kind = :kind AND deleted_at IS NULL \
                AND (updated_at, id) < (:a, :b) \
              ORDER BY updated_at DESC, id DESC LIMIT :n",
        params: &[param("home", ParamTy::Id), param("kind", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    Item::of,
);

pub const HELD_COUNTS: Read<Held> = read(
    ReadDecl {
        name: "entity.held_counts",
        shape: Shape::Aggregate,
        sql: "SELECT kind, count(*) AS count FROM entity \
              WHERE parent_id = :home AND deleted_at IS NULL GROUP BY kind",
        params: &[param("home", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: 25,
        cursor: &[],
    },
    Held::of,
);

macro_rules! live_member_rows {
    () => {
        "FROM entity e INDEXED BY entity_live_kind \
         LEFT JOIN note n ON e.kind = 'note' AND n.id = e.id \
         WHERE e.deleted_at IS NULL \
           AND NOT (e.kind = 'person' AND e.id = (SELECT self_id FROM vault WHERE id = 1)) \
           AND NOT (e.kind = 'note' AND n.teaching_starter = 1)"
    };
}

pub const HAS_LIVE_MEMBER_ITEM: Read<bool> = read(
    ReadDecl {
        name: "entity.has_live_member_item",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT count(*) > 0 FROM (SELECT 1 ",
            live_member_rows!(),
            " AND e.kind = :kind LIMIT 1)"
        ),
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity", "note"],
        across: &["vault"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

/// The live member-owned counts Home shows, across every parent. The founding person and trusted
/// teaching notes are excluded by their stored provenance, never by title.
pub const LIVE_COUNTS_BY_KIND: Read<Held> = read(
    ReadDecl {
        name: "entity.live_counts_by_kind",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT e.kind AS kind, count(*) AS count ",
            live_member_rows!(),
            " AND e.kind > '' GROUP BY e.kind"
        ),
        params: &[],
        reads: &["entity", "note"],
        across: &["vault"],
        bound: 25,
        cursor: &[],
    },
    Held::of,
);

/// How many items of one kind are not in Trash, wherever they are kept.
pub const LIVE_OF_KIND: Read<i64> = read(
    ReadDecl {
        name: "entity.live_of_kind",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FROM entity INDEXED BY entity_live_kind \
              WHERE kind = :kind AND deleted_at IS NULL",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

/// The latest import of each way in: one row for items that arrived from a file (a statement, a
/// vCard, a calendar file, a Markdown note, an Apple Health export) and still live, one for statements
/// followed into Money. `at` is empty where there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastImport {
    pub label: Option<String>,
    pub at: Option<i64>,
}

impl LastImport {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            label: row.get("label")?,
            at: row.get("at")?,
        })
    }
}

pub const LAST_IMPORTS: Read<LastImport> = read(
    ReadDecl {
        name: "entity.last_imports",
        shape: Shape::Aggregate,
        sql: "SELECT e.arrived_label AS label, max(e.created_at) AS at \
              FROM entity e INDEXED BY entity_by_arrival \
              WHERE e.arrived_via IN ('csv', 'ics', 'vcard', 'markdown', 'apple_health') \
                AND e.deleted_at IS NULL \
              UNION ALL \
              SELECT o.label AS label, max(o.created_at) AS at \
              FROM origin o WHERE o.system = 'statement'",
        params: &[],
        reads: &["entity", "origin"],
        across: &[],
        bound: 2,
        cursor: &[],
    },
    LastImport::of,
);

pub const HELD: Read<String> = read(
    ReadDecl {
        name: "entity.held",
        shape: Shape::ByKey,
        sql: "SELECT id FROM entity WHERE id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| id(row, "id"),
);

pub const VAULT_INFO: Read<VaultInfo> = read(
    ReadDecl {
        name: "entity.vault_info",
        shape: Shape::ByKey,
        sql: "SELECT name, self_id FROM vault WHERE id = 1",
        params: &[],
        reads: &["vault"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    VaultInfo::of,
);

pub const REVISION_HEAD: Read<RevisionHead> = read(
    ReadDecl {
        name: "entity.revision_head",
        shape: Shape::Aggregate,
        sql: "SELECT coalesce((SELECT e.edit_version FROM entity e WHERE e.id = :id), 0) AS seq, \
                     count(*) AS count \
              FROM revision WHERE entity_id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["revision", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    RevisionHead::of,
);

pub const REVISIONS: Read<RevisionRow> = read(
    ReadDecl {
        name: "entity.revisions",
        shape: Shape::BoundedChild,
        sql: "SELECT seq, at, actor, cause FROM revision \
              WHERE entity_id = :id ORDER BY seq DESC LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["revision"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    RevisionRow::of,
);

/// What a preview of an item needs to know of its row: its kind, its edit counter and its marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityMarks {
    pub kind: String,
    pub version: i64,
    pub trashed: bool,
    pub starred: bool,
    pub archived: bool,
}

impl EntityMarks {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            kind: row.get("kind")?,
            version: row.get("version")?,
            trashed: row.get("trashed")?,
            starred: row.get("starred")?,
            archived: row.get("archived")?,
        })
    }
}

pub const MARKS: Read<EntityMarks> = read(
    ReadDecl {
        name: "entity.marks",
        shape: Shape::ByKey,
        sql: "SELECT kind, edit_version AS version, deleted_at IS NOT NULL AS trashed, \
                     starred_at IS NOT NULL AS starred, \
                     archived_at IS NOT NULL AS archived \
              FROM entity WHERE id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    EntityMarks::of,
);

/// A live row the assistant may name: its kind and title. Locker items and threads are never one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nameable {
    pub kind: String,
    pub title: String,
}

impl Nameable {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    }
}

pub const NAMEABLE: Read<Nameable> = read(
    ReadDecl {
        name: "entity.nameable",
        shape: Shape::ByKey,
        sql: "SELECT kind, title FROM entity \
              WHERE id = :id AND deleted_at IS NULL AND kind NOT IN ('locker_item', 'thread')",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    Nameable::of,
);

pub const META_BY_ID: Read<EntityMeta> = read(
    ReadDecl {
        name: "entity.meta_by_id",
        shape: Shape::ByKey,
        sql: "SELECT id, kind, title, parent_id, starred_at, arrived_via, arrived_label, created_at \
              FROM entity WHERE id = :id AND deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    EntityMeta::of,
);

pub const ATTACHMENTS: Read<AttachmentRow> = read(
    ReadDecl {
        name: "entity.attachments",
        shape: Shape::BoundedChild,
        sql: "SELECT id, kind, title, media_type, size FROM (
                SELECT e.id AS id, e.kind AS kind, e.title AS title,
                       COALESCE(d.media_type, '') AS media_type, COALESCE(bd.size, bp.size) AS size
                FROM entity e INDEXED BY entity_by_home
                LEFT JOIN document d ON d.id = e.id LEFT JOIN blob bd ON bd.hash = d.blob
                LEFT JOIN photo p ON p.id = e.id LEFT JOIN blob bp ON bp.hash = p.blob
                WHERE e.parent_id = :id AND e.parent_kind <> 'folder' AND e.kind IN ('document','photo')
                  AND e.deleted_at IS NULL LIMIT 41
              ) UNION ALL
              SELECT id, kind, title, media_type, size FROM (
                SELECT e.id AS id, e.kind AS kind, e.title AS title,
                       COALESCE(d.media_type, '') AS media_type, COALESCE(bd.size, bp.size) AS size
                FROM edge x JOIN entity e ON e.id = x.to_id
                LEFT JOIN document d ON d.id = e.id LEFT JOIN blob bd ON bd.hash = d.blob
                LEFT JOIN photo p ON p.id = e.id LEFT JOIN blob bp ON bp.hash = p.blob
                WHERE x.from_id = :id AND x.rel = 'attached' AND e.deleted_at IS NULL
                  AND (e.parent_id IS NOT :id OR e.parent_kind = 'folder')
                LIMIT 41
              ) LIMIT 41",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &["entity", "document", "photo", "blob"],
        bound: 40,
        cursor: &[],
    },
    AttachmentRow::of,
);

/// The people one item names by `rel`: who a document is about, who a photograph shows.
pub const PEOPLE_ON: Read<(String, String)> = read(
    ReadDecl {
        name: "entity.people_on",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id AS id, e.title AS title FROM edge x JOIN entity e ON e.id = x.to_id \
              WHERE x.from_id = :id AND x.rel = :rel AND e.kind = 'person' AND e.deleted_at IS NULL \
              ORDER BY x.to_id LIMIT 51",
        params: &[param("id", ParamTy::Id), param("rel", ParamTy::Text)],
        reads: &["edge"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    |row| Ok((id(row, "id")?, row.get("title")?)),
);

pub const LINKED: Read<String> = read(
    ReadDecl {
        name: "entity.linked",
        shape: Shape::PagedList,
        sql: "SELECT x.to_id AS id FROM edge x \
              WHERE x.from_id = :id AND x.rel = 'linked' AND x.to_id > :after_id \
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = x.to_id AND e.deleted_at IS NULL) \
              ORDER BY x.to_id LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    |row| id(row, "id"),
);

/// When an item is dated, for "Around this" (D3, #1219): its own day or instant. Only the kinds
/// that have a date of their own answer; any other item is dated by when it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AroundAnchor {
    /// An event's start or a payment's day, as written.
    pub text: Option<String>,
    /// A photograph's, workout's or catch-up's instant, in milliseconds.
    pub ms: Option<i64>,
}

pub const AROUND_ANCHOR: Read<AroundAnchor> = read(
    ReadDecl {
        name: "entity.around_anchor",
        shape: Shape::BoundedChild,
        sql: "SELECT t_text, t_ms FROM (SELECT v.starts AS t_text, NULL AS t_ms FROM event v WHERE v.id = :id \
              UNION ALL SELECT t.posted_on, NULL FROM txn t WHERE t.id = :id \
              UNION ALL SELECT NULL, p.effective_at FROM photo p WHERE p.id = :id \
              UNION ALL SELECT NULL, w.starts FROM activity w WHERE w.kind = 'workout' AND w.id = :id \
              UNION ALL SELECT NULL, u.starts FROM activity u WHERE u.kind = 'touch' AND u.id = :id) LIMIT 2",
        params: &[param("id", ParamTy::Id)],
        reads: &["event", "txn", "photo", "activity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(AroundAnchor {
            text: row.get("t_text")?,
            ms: row.get("t_ms")?,
        })
    },
);

/// One item dated on the day: what it is, so the page can open it, and when it is dated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameDay {
    pub id: String,
    /// An event's start as written; a day alone for an all-day event.
    pub at_text: Option<String>,
    /// An event's end as written.
    pub until_text: Option<String>,
    /// A photograph's, workout's, catch-up's, note's or document's instant, in milliseconds.
    pub at_ms: Option<i64>,
    /// An event's timing: `zoned`, `floating` or `all-day`.
    pub timing: Option<String>,
}

impl SameDay {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            at_text: row.get("at_text")?,
            until_text: row.get("until_text")?,
            at_ms: row.get("at_ms")?,
            timing: row.get("timing")?,
        })
    }
}

const AROUND_ID: Param = param("id", ParamTy::Id);
const AROUND_DAY_PARAMS: &[Param] = &[AROUND_ID, param("day", ParamTy::Day)];
const AROUND_DAY_NEXT: &[Param] = &[
    AROUND_ID,
    param("day", ParamTy::Day),
    param("next", ParamTy::Day),
];
const AROUND_PREV_DAY: &[Param] = &[
    AROUND_ID,
    param("prev", ParamTy::Day),
    param("day", ParamTy::Day),
];
const AROUND_SPAN: &[Param] = &[
    AROUND_ID,
    param("from_ms", ParamTy::Int),
    param("to_ms", ParamTy::Int),
];

/// One kind's share of what else is dated on one civil day: live items other than the page's own,
/// not a Locker item and not already linked to it, paged in the index's own order. Read-only and
/// never stored.
macro_rules! around {
    ($name:literal, $from:literal, $filter:literal, $key:literal, $cols:literal, $params:expr, $cursor:expr, $reads:expr, $across:expr, $bound:expr, $cmp:literal, $dir:literal) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::PagedList,
                sql: concat!(
                    "SELECT o.id AS id, ",
                    $key,
                    " AS k, ",
                    $cols,
                    " FROM ",
                    $from,
                    " JOIN entity ce ON ce.id = o.id WHERE ",
                    $filter,
                    " AND ce.deleted_at IS NULL AND ce.kind <> 'locker_item' AND o.id <> :id \
                     AND NOT EXISTS (SELECT 1 FROM edge l WHERE l.from_id = :id \
                                     AND l.rel = 'linked' AND l.to_id = o.id) \
                     AND (",
                    $key,
                    ", o.id) ",
                    $cmp,
                    " (:a, :b) ORDER BY ",
                    $key,
                    $dir,
                    ", o.id",
                    $dir,
                    " LIMIT :n"
                ),
                params: $params,
                reads: $reads,
                across: $across,
                bound: $bound,
                cursor: $cursor,
            },
            SameDay::of,
        )
    };
}

const BY_TEXT: &[crate::read::Key] = &[asc("k", "a"), asc_id("id", "b")];
const BY_MS: &[crate::read::Key] = &[asc_int("k", "a"), asc_id("id", "b")];
const BY_MS_BACK: &[crate::read::Key] = &[desc_int("k", "a"), desc_id("id", "b")];
const AROUND_AT_TO: &[Param] = &[
    AROUND_ID,
    param("at", ParamTy::Int),
    param("to_ms", ParamTy::Int),
];
const AROUND_FROM_AT: &[Param] = &[
    AROUND_ID,
    param("from_ms", ParamTy::Int),
    param("at", ParamTy::Int),
];
const NEAR_BOUND: usize = 4;

pub const AROUND_FIRST_TASK: Read<SameDay> = around!(
    "entity.around_first_task",
    "task o INDEXED BY task_by_scheduled",
    "o.scheduled_on = :day",
    "o.scheduled_on",
    "NULL AS at_text, NULL AS until_text, NULL AS at_ms, NULL AS timing",
    AROUND_DAY_PARAMS,
    BY_TEXT,
    &["task", "edge"],
    &["entity"],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_FIRST_TXN: Read<SameDay> = around!(
    "entity.around_first_txn",
    "txn o INDEXED BY txn_by_day",
    "o.posted_on = :day",
    "o.posted_on",
    "NULL AS at_text, NULL AS until_text, NULL AS at_ms, NULL AS timing",
    AROUND_DAY_PARAMS,
    BY_TEXT,
    &["txn", "edge"],
    &["entity"],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_AFTER_PHOTO: Read<SameDay> = around!(
    "entity.around_after_photo",
    "photo o INDEXED BY photo_by_effective",
    "o.effective_at >= :at AND o.effective_at < :to_ms",
    "o.effective_at",
    "NULL AS at_text, NULL AS until_text, o.effective_at AS at_ms, NULL AS timing",
    AROUND_AT_TO,
    BY_MS,
    &["photo", "edge"],
    &["entity"],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_BEFORE_PHOTO: Read<SameDay> = around!(
    "entity.around_before_photo",
    "photo o INDEXED BY photo_by_effective",
    "o.effective_at >= :from_ms AND o.effective_at < :at",
    "o.effective_at",
    "NULL AS at_text, NULL AS until_text, o.effective_at AS at_ms, NULL AS timing",
    AROUND_FROM_AT,
    BY_MS_BACK,
    &["photo", "edge"],
    &["entity"],
    NEAR_BOUND,
    "<",
    " DESC"
);

pub const AROUND_AFTER_WORKOUT: Read<SameDay> = around!(
    "entity.around_after_workout",
    "activity o INDEXED BY activity_by_start",
    "o.kind = 'workout' AND o.starts >= :at AND o.starts < :to_ms",
    "o.starts",
    "NULL AS at_text, NULL AS until_text, o.starts AS at_ms, NULL AS timing",
    AROUND_AT_TO,
    BY_MS,
    &["activity", "edge"],
    &["entity"],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_BEFORE_WORKOUT: Read<SameDay> = around!(
    "entity.around_before_workout",
    "activity o INDEXED BY activity_by_start",
    "o.kind = 'workout' AND o.starts >= :from_ms AND o.starts < :at",
    "o.starts",
    "NULL AS at_text, NULL AS until_text, o.starts AS at_ms, NULL AS timing",
    AROUND_FROM_AT,
    BY_MS_BACK,
    &["activity", "edge"],
    &["entity"],
    NEAR_BOUND,
    "<",
    " DESC"
);

pub const AROUND_AFTER_TOUCH: Read<SameDay> = around!(
    "entity.around_after_touch",
    "activity o INDEXED BY activity_by_start",
    "o.kind = 'touch' AND o.starts >= :at AND o.starts < :to_ms",
    "o.starts",
    "NULL AS at_text, NULL AS until_text, o.starts AS at_ms, NULL AS timing",
    AROUND_AT_TO,
    BY_MS,
    &["activity", "edge"],
    &["entity"],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_BEFORE_TOUCH: Read<SameDay> = around!(
    "entity.around_before_touch",
    "activity o INDEXED BY activity_by_start",
    "o.kind = 'touch' AND o.starts >= :from_ms AND o.starts < :at",
    "o.starts",
    "NULL AS at_text, NULL AS until_text, o.starts AS at_ms, NULL AS timing",
    AROUND_FROM_AT,
    BY_MS_BACK,
    &["activity", "edge"],
    &["entity"],
    NEAR_BOUND,
    "<",
    " DESC"
);

pub const AROUND_AFTER_NOTE: Read<SameDay> = around!(
    "entity.around_after_note",
    "entity o INDEXED BY entity_by_created",
    "o.kind = 'note' AND o.created_at >= :at AND o.created_at < :to_ms",
    "o.created_at",
    "NULL AS at_text, NULL AS until_text, o.created_at AS at_ms, NULL AS timing",
    AROUND_AT_TO,
    BY_MS,
    &["entity", "edge"],
    &[],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_BEFORE_NOTE: Read<SameDay> = around!(
    "entity.around_before_note",
    "entity o INDEXED BY entity_by_created",
    "o.kind = 'note' AND o.created_at >= :from_ms AND o.created_at < :at",
    "o.created_at",
    "NULL AS at_text, NULL AS until_text, o.created_at AS at_ms, NULL AS timing",
    AROUND_FROM_AT,
    BY_MS_BACK,
    &["entity", "edge"],
    &[],
    NEAR_BOUND,
    "<",
    " DESC"
);

pub const AROUND_AFTER_DOCUMENT: Read<SameDay> = around!(
    "entity.around_after_document",
    "entity o INDEXED BY entity_by_created",
    "o.kind = 'document' AND o.created_at >= :at AND o.created_at < :to_ms",
    "o.created_at",
    "NULL AS at_text, NULL AS until_text, o.created_at AS at_ms, NULL AS timing",
    AROUND_AT_TO,
    BY_MS,
    &["entity", "edge"],
    &[],
    NEAR_BOUND,
    ">",
    ""
);

pub const AROUND_BEFORE_DOCUMENT: Read<SameDay> = around!(
    "entity.around_before_document",
    "entity o INDEXED BY entity_by_created",
    "o.kind = 'document' AND o.created_at >= :from_ms AND o.created_at < :at",
    "o.created_at",
    "NULL AS at_text, NULL AS until_text, o.created_at AS at_ms, NULL AS timing",
    AROUND_FROM_AT,
    BY_MS_BACK,
    &["entity", "edge"],
    &[],
    NEAR_BOUND,
    "<",
    " DESC"
);

pub const AROUND_TASK: Read<SameDay> = around!(
    "entity.around_task",
    "task o INDEXED BY task_by_scheduled",
    "o.scheduled_on = :day",
    "o.scheduled_on",
    "NULL AS at_text, NULL AS until_text, NULL AS at_ms, NULL AS timing",
    AROUND_DAY_PARAMS,
    BY_TEXT,
    &["task", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_EVENT: Read<SameDay> = around!(
    "entity.around_event",
    "event o INDEXED BY event_by_start",
    "o.starts >= :day AND o.starts < :next",
    "o.starts",
    "o.starts AS at_text, o.ends AS until_text, NULL AS at_ms, o.timing AS timing",
    AROUND_DAY_NEXT,
    BY_TEXT,
    &["event", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

/// An event that began the day before and runs into this one.
pub const AROUND_EVENT_FROM_PREV: Read<SameDay> = around!(
    "entity.around_event_from_prev",
    "event o INDEXED BY event_by_start",
    "o.starts >= :prev AND o.starts < :day AND o.ends >= :day",
    "o.starts",
    "o.starts AS at_text, o.ends AS until_text, NULL AS at_ms, o.timing AS timing",
    AROUND_PREV_DAY,
    BY_TEXT,
    &["event", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

/// An event that began before the day before and is still running.
pub const AROUND_EVENT_LONG: Read<SameDay> = around!(
    "entity.around_event_long",
    "event o INDEXED BY event_long",
    "o.long = 1 AND o.starts < :prev AND o.ends >= :day",
    "o.starts",
    "o.starts AS at_text, o.ends AS until_text, NULL AS at_ms, o.timing AS timing",
    AROUND_PREV_DAY,
    BY_TEXT,
    &["event", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_TXN: Read<SameDay> = around!(
    "entity.around_txn",
    "txn o INDEXED BY txn_by_day",
    "o.posted_on >= :day AND o.posted_on < :next",
    "o.posted_on",
    "NULL AS at_text, NULL AS until_text, NULL AS at_ms, NULL AS timing",
    AROUND_DAY_NEXT,
    BY_TEXT,
    &["txn", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_PHOTO: Read<SameDay> = around!(
    "entity.around_photo",
    "photo o INDEXED BY photo_by_effective",
    "o.effective_at >= :from_ms AND o.effective_at < :to_ms",
    "o.effective_at",
    "NULL AS at_text, NULL AS until_text, o.effective_at AS at_ms, NULL AS timing",
    AROUND_SPAN,
    BY_MS,
    &["photo", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_WORKOUT: Read<SameDay> = around!(
    "entity.around_workout",
    "activity o INDEXED BY activity_by_start",
    "o.kind = 'workout' AND o.starts >= :from_ms AND o.starts < :to_ms",
    "o.starts",
    "NULL AS at_text, NULL AS until_text, o.starts AS at_ms, NULL AS timing",
    AROUND_SPAN,
    BY_MS,
    &["activity", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_TOUCH: Read<SameDay> = around!(
    "entity.around_touch",
    "activity o INDEXED BY activity_by_start",
    "o.kind = 'touch' AND o.starts >= :from_ms AND o.starts < :to_ms",
    "o.starts",
    "NULL AS at_text, NULL AS until_text, o.starts AS at_ms, NULL AS timing",
    AROUND_SPAN,
    BY_MS,
    &["activity", "edge"],
    &["entity"],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_NOTE: Read<SameDay> = around!(
    "entity.around_note",
    "entity o INDEXED BY entity_by_created",
    "o.kind = 'note' AND o.created_at >= :from_ms AND o.created_at < :to_ms",
    "o.created_at",
    "NULL AS at_text, NULL AS until_text, o.created_at AS at_ms, NULL AS timing",
    AROUND_SPAN,
    BY_MS,
    &["entity", "edge"],
    &[],
    DEFAULT_PAGE,
    ">",
    ""
);

pub const AROUND_DOCUMENT: Read<SameDay> = around!(
    "entity.around_document",
    "entity o INDEXED BY entity_by_created",
    "o.kind = 'document' AND o.created_at >= :from_ms AND o.created_at < :to_ms",
    "o.created_at",
    "NULL AS at_text, NULL AS until_text, o.created_at AS at_ms, NULL AS timing",
    AROUND_SPAN,
    BY_MS,
    &["entity", "edge"],
    &[],
    DEFAULT_PAGE,
    ">",
    ""
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mentioning {
    pub id: String,
    pub kind: String,
    pub title: String,
}

pub const MENTIONED_IN: Read<Mentioning> = read(
    ReadDecl {
        name: "entity.mentioned_in",
        shape: Shape::PagedList,
        sql: "SELECT m.source_id AS id, e.kind AS kind, e.title AS title \
              FROM mention_match m INDEXED BY match_by_target CROSS JOIN mention t ON t.token_id=m.token_id CROSS JOIN entity e ON e.id = m.source_id \
              WHERE m.target_id = :id AND t.token_index IS NOT NULL AND e.deleted_at IS NULL \
                AND m.source_id < :before_id \
              GROUP BY m.source_id ORDER BY m.source_id DESC LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["mention", "mention_match"],
        across: &["entity"],
        bound: 20,
        cursor: &[desc_id("id", "before_id")],
    },
    |row| {
        Ok(Mentioning {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    },
);

/// The one live item `id` when its own words write `title` out plain, in a text that takes
/// mentions, and no mention of `target` is there yet: what an unlinked mention is.
pub const NAMES_PLAINLY: Read<Titled> = read(
    ReadDecl {
        name: "entity.names_plainly",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id AS id, e.title AS title FROM entity e \
              WHERE e.id = :id AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM mention_match m JOIN mention t ON t.token_id=m.token_id WHERE m.source_id = e.id AND m.target_id = :target AND t.token_index IS NOT NULL) \
                AND (EXISTS (SELECT 1 FROM note x WHERE x.id = e.id AND instr(x.body, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM event x WHERE x.id = e.id AND instr(x.description, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM task x WHERE x.id = e.id AND instr(x.description, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM activity x WHERE x.kind = 'touch' AND x.id = e.id AND instr(x.notes, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM activity x WHERE x.kind = 'workout' AND x.id = e.id AND instr(x.notes, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM txn x WHERE x.id = e.id AND instr(x.memo, :title) > 0)) LIMIT 2",
        params: &[
            param("id", ParamTy::Id),
            param("title", ParamTy::Text),
            param("target", ParamTy::Id),
        ],
        reads: &["entity"],
        across: &[
            "mention",
            "mention_match",
            "note",
            "event",
            "task",
            "activity",
            "txn",
        ],
        bound: 1,
        cursor: &[],
    },
    Titled::of,
);

pub const BY_KIND_RECENT: Read<EntitySearchRow> = read(
    ReadDecl {
        name: "entity.by_kind_recent",
        shape: Shape::PagedList,
        sql: "SELECT id, kind, title, updated_at AS at FROM entity \
              WHERE kind = :kind AND deleted_at IS NULL \
                AND (updated_at, id) < (:a, :b) \
              ORDER BY updated_at DESC, id DESC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    EntitySearchRow::of,
);

/// Keyset pages for kinds deliberately outside FTS, ordered by the vault's title index. Callers
/// fold and compare each bounded page with the same Unicode normalizer as the text index.
pub const TITLES_BY_KIND_PAGE: Read<EntitySearchRow> = read(
    ReadDecl {
        name: "entity.titles_by_kind_page",
        shape: Shape::PagedList,
        sql: "SELECT id, kind, title, created_at, created_at AS at \
              FROM entity INDEXED BY entity_by_title_nocase \
              WHERE kind = :kind AND deleted_at IS NULL \
                AND (title COLLATE NOCASE, created_at, id) > (:after_title, :after_created_at, :after_id) \
              ORDER BY title COLLATE NOCASE ASC, created_at ASC, id ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("title", "after_title"),
            asc_int("created_at", "after_created_at"),
            asc_id("id", "after_id"),
        ],
    },
    EntitySearchRow::of,
);

/// One keyset page of the containers of a kind, for pickers that can continue past the first
/// window without loading every container into a room.
pub const CONTAINERS_BY_KIND: Read<ContainerRow> = read(
    ReadDecl {
        name: "entity.containers_by_kind",
        shape: Shape::PagedList,
        sql: "SELECT c.id, c.kind, e.title, c.color, c.icon \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["grouping"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    ContainerRow::of,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedStoreRow {
    pub id: String,
    pub system: String,
    pub r#ref: String,
    pub label: String,
    pub device_id: Option<String>,
    pub fills: Option<String>,
    pub fills_kind: Option<String>,
    pub cursor: Option<String>,
    pub created_at: String,
    pub retired_at: Option<String>,
    pub read_at: Option<String>,
}

impl FollowedStoreRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            system: row.get("system")?,
            r#ref: row.get("ref")?,
            label: row.get("label")?,
            device_id: row.get("device_id")?,
            fills: opt_id(row, "fills")?,
            fills_kind: row.get("fills_kind")?,
            cursor: row.get("cursor")?,
            created_at: instant(row, "created_at")?,
            retired_at: opt_instant(row, "retired_at")?,
            read_at: opt_instant(row, "read_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneDifferenceRow {
    pub id: String,
    pub origin_id: String,
    pub system: String,
    pub external_id: String,
    pub stated: String,
    pub stated_title: Option<String>,
    pub seen_at: String,
    pub origin_label: String,
}

impl PhoneDifferenceRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            origin_id: id(row, "origin_id")?,
            system: row.get("system")?,
            external_id: row.get("external_id")?,
            stated: row.get("stated")?,
            stated_title: row.get("stated_title")?,
            seen_at: instant(row, "seen_at")?,
            origin_label: row.get("origin_label")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierVersionRow {
    pub seq: i64,
    pub at: String,
    /// The last save folded into this version's editing session, when there was one.
    pub touched_at: Option<String>,
    pub actor: String,
    pub origin_id: Option<String>,
    pub cause: String,
    pub state: String,
    pub body: Option<String>,
    pub autosave: bool,
    /// The bytes a document's version held, and how many.
    pub blob: Option<String>,
    pub blob_size: Option<i64>,
}

impl EarlierVersionRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            seq: row.get("seq")?,
            at: instant(row, "at")?,
            touched_at: opt_instant(row, "touched_at")?,
            actor: row.get("actor")?,
            origin_id: opt_id(row, "origin_id")?,
            cause: row.get("cause")?,
            state: row.get("state")?,
            body: row.get("body")?,
            autosave: row.get::<_, i64>("autosave")? != 0,
            blob: opt_blob_hash(row, "blob")?,
            blob_size: row.get("blob_size")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginCursorRow {
    pub id: String,
    pub system: String,
    pub r#ref: String,
    pub label: String,
    pub device_id: Option<String>,
    pub fills: Option<String>,
    pub cursor: Option<String>,
    pub retired_at: Option<String>,
}

/// The item a followed record became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntity {
    pub entity_id: String,
}

impl SourceEntity {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            entity_id: id(row, "entity_id")?,
        })
    }
}

/// The items one origin's record named `external_id` became (one per device that stated it).
pub const SOURCE_ENTITY: Read<SourceEntity> = read(
    ReadDecl {
        name: "entity.source_entity",
        shape: Shape::BoundedChild,
        sql: "SELECT entity_id FROM source \
              WHERE origin_id = :origin AND external_id = :external_id AND entity_id IS NOT NULL \
              LIMIT 3",
        params: &[
            param("origin", ParamTy::Id),
            param("external_id", ParamTy::Text),
        ],
        reads: &["source"],
        across: &[],
        bound: 2,
        cursor: &[],
    },
    SourceEntity::of,
);

/// One stable external key known to a followed Files origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedExternalId {
    pub external_id: String,
}

impl FollowedExternalId {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            external_id: row.get("external_id")?,
        })
    }
}

impl OriginCursorRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            system: row.get("system")?,
            r#ref: row.get("ref")?,
            label: row.get("label")?,
            device_id: row.get("device_id")?,
            fills: opt_id(row, "fills")?,
            cursor: row.get("cursor")?,
            retired_at: opt_instant(row, "retired_at")?,
        })
    }
}

pub const FILES_FOLLOWED: Read<FollowedStoreRow> = read(
    ReadDecl {
        name: "entity.files_followed",
        shape: Shape::BoundedChild,
        sql: "SELECT id, system, ref, label, device_id, fills, fills_kind, cursor, created_at, retired_at, read_at \
              FROM origin WHERE system = 'files' ORDER BY ref ASC LIMIT 51",
        params: &[],
        reads: &["origin"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    FollowedStoreRow::of,
);

pub const FOLLOWED_STORES: Read<FollowedStoreRow> = read(
    ReadDecl {
        name: "entity.followed_stores",
        shape: Shape::BoundedChild,
        sql: "SELECT id, system, ref, label, device_id, fills, fills_kind, cursor, created_at, retired_at, read_at \
              FROM origin WHERE system = :system ORDER BY ref ASC LIMIT 51",
        params: &[param("system", ParamTy::Text)],
        reads: &["origin"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    FollowedStoreRow::of,
);

/// What the vault holds from a store's live origins: a count, under a part where the kind has one
/// (a photo's form, a reading's metric). Trashed rows and retired origins are left out, and a row two
/// origins state counts once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreHeld {
    pub part: String,
    pub count: i64,
}

impl StoreHeld {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            part: row.get("part")?,
            count: row.get("count")?,
        })
    }
}

macro_rules! from_live_origin {
    ($id:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM source s INDEXED BY source_by_entity \
                     JOIN origin o ON o.id = s.origin_id \
                     WHERE s.entity_id = ",
            $id,
            " AND o.system = :system AND o.retired_at IS NULL)"
        )
    };
}

pub const STORE_HELD: Read<StoreHeld> = read(
    ReadDecl {
        name: "entity.store_held",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT '' AS part, count(*) AS count FROM entity e INDEXED BY entity_live_kind \
             WHERE e.kind = :kind AND e.deleted_at IS NULL AND ",
            from_live_origin!("e.id")
        ),
        params: &[param("system", ParamTy::Text), param("kind", ParamTy::Text)],
        reads: &["entity", "source", "origin"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    StoreHeld::of,
);

pub const STORE_PHOTO_FORMS: Read<StoreHeld> = read(
    ReadDecl {
        name: "entity.store_photo_forms",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT p.form AS part, count(*) AS count FROM photo p INDEXED BY photo_by_form \
             JOIN entity e ON e.id = p.id \
             WHERE p.form > '' AND e.deleted_at IS NULL AND ",
            from_live_origin!("p.id"),
            " GROUP BY p.form"
        ),
        params: &[param("system", ParamTy::Text)],
        reads: &["photo", "entity", "source", "origin"],
        across: &[],
        bound: 16,
        cursor: &[],
    },
    StoreHeld::of,
);

pub const STORE_READING_METRICS: Read<StoreHeld> = read(
    ReadDecl {
        name: "entity.store_reading_metrics",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT r.metric AS part, count(*) AS count FROM reading r INDEXED BY reading_by_metric \
             JOIN entity e ON e.id = r.id \
             WHERE r.metric > '' AND e.deleted_at IS NULL AND ",
            from_live_origin!("r.id"),
            " GROUP BY r.metric"
        ),
        params: &[param("system", ParamTy::Text)],
        reads: &["reading", "entity", "source", "origin"],
        across: &[],
        bound: 64,
        cursor: &[],
    },
    StoreHeld::of,
);

pub const PHONE_DIFFERENCES: Read<PhoneDifferenceRow> = read(
    ReadDecl {
        name: "entity.phone_differences",
        shape: Shape::BoundedChild,
        sql: "SELECT s.id, s.origin_id, s.system, s.external_id, s.stated, s.stated_title, s.seen_at, o.label AS origin_label \
              FROM source s JOIN origin o ON o.id = s.origin_id \
              WHERE s.entity_id = :id LIMIT 21",
        params: &[param("id", ParamTy::Id)],
        reads: &["source", "origin"],
        across: &[],
        bound: 20,
        cursor: &[],
    },
    PhoneDifferenceRow::of,
);

pub const EARLIER_VERSIONS: Read<EarlierVersionRow> = read(
    ReadDecl {
        name: "entity.earlier_versions",
        shape: Shape::BoundedChild,
        sql: "SELECT r.seq, r.at, r.touched_at, r.actor, r.origin_id, r.cause, r.state, r.body, \
                     r.autosave, rb.blob AS blob, b.size AS blob_size \
              FROM revision r \
              LEFT JOIN revision_blob rb ON rb.entity_id = r.entity_id AND rb.seq = r.seq \
                                        AND rb.slot = 'blob' \
              LEFT JOIN blob b ON b.hash = rb.blob \
              WHERE r.entity_id = :id ORDER BY r.seq DESC LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["revision", "revision_blob", "blob"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    EarlierVersionRow::of,
);

pub const ORIGIN_CURSOR: Read<OriginCursorRow> = read(
    ReadDecl {
        name: "entity.origin_cursor",
        shape: Shape::ByKey,
        sql: "SELECT id, system, ref, label, device_id, fills, cursor, retired_at \
              FROM origin WHERE system = :system AND ref = :ref",
        params: &[param("system", ParamTy::Text), param("ref", ParamTy::Text)],
        reads: &["origin"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    OriginCursorRow::of,
);

/// Keyset pages of stable file IDs already associated with one Files origin. The origin's device
/// pins the source rows, so each external ID is unique on this walk without a deduplicating sort.
pub const FILE_SOURCE_IDS: Read<FollowedExternalId> = read(
    ReadDecl {
        name: "entity.file_source_ids",
        shape: Shape::PagedList,
        sql: "SELECT s.external_id AS external_id \
              FROM origin o CROSS JOIN source s INDEXED BY source_key ON s.origin_id = o.id \
              WHERE o.system = 'files' AND o.ref = :ref AND s.device_id = o.device_id \
                AND s.external_id > :a \
              ORDER BY s.external_id ASC LIMIT :n",
        params: &[param("ref", ParamTy::Text)],
        reads: &["origin", "source"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("external_id", "a")],
    },
    FollowedExternalId::of,
);

pub const CALENDAR_SOURCE_IDS: Read<FollowedExternalId> = read(
    ReadDecl {
        name: "entity.calendar_source_ids",
        shape: Shape::PagedList,
        sql: "SELECT s.external_id AS external_id \
              FROM origin o CROSS JOIN source s INDEXED BY source_key ON s.origin_id = o.id \
              JOIN entity e ON e.id = s.entity_id JOIN event v ON v.id = s.entity_id \
              WHERE o.system = 'calendar' AND o.ref = :ref AND s.device_id = o.device_id \
                AND s.gone_at IS NULL AND e.deleted_at IS NULL \
                AND (v.rule IS NOT NULL OR (substr(v.starts, 1, 10) <= :to \
                     AND substr(coalesce(v.ends, v.starts), 1, 10) >= :from)) \
                AND s.external_id > :a \
              ORDER BY s.external_id ASC LIMIT :n",
        params: &[
            param("ref", ParamTy::Text),
            param("from", ParamTy::Text),
            param("to", ParamTy::Text),
        ],
        reads: &["origin", "source", "entity", "event"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("external_id", "a")],
    },
    FollowedExternalId::of,
);

pub const READS: &[ReadDecl] = &[
    STARRED.decl,
    IN_HOME.decl,
    HELD_COUNTS.decl,
    LIVE_COUNTS_BY_KIND.decl,
    LIVE_OF_KIND.decl,
    HAS_LIVE_MEMBER_ITEM.decl,
    LAST_IMPORTS.decl,
    HELD.decl,
    VAULT_INFO.decl,
    REVISION_HEAD.decl,
    REVISIONS.decl,
    MARKS.decl,
    NAMEABLE.decl,
    SOURCE_ENTITY.decl,
    META_BY_ID.decl,
    ATTACHMENTS.decl,
    LINKED.decl,
    PEOPLE_ON.decl,
    MENTIONED_IN.decl,
    NAMES_PLAINLY.decl,
    AROUND_ANCHOR.decl,
    AROUND_FIRST_TASK.decl,
    AROUND_FIRST_TXN.decl,
    AROUND_AFTER_PHOTO.decl,
    AROUND_BEFORE_PHOTO.decl,
    AROUND_AFTER_WORKOUT.decl,
    AROUND_BEFORE_WORKOUT.decl,
    AROUND_AFTER_TOUCH.decl,
    AROUND_BEFORE_TOUCH.decl,
    AROUND_AFTER_NOTE.decl,
    AROUND_BEFORE_NOTE.decl,
    AROUND_AFTER_DOCUMENT.decl,
    AROUND_BEFORE_DOCUMENT.decl,
    AROUND_TASK.decl,
    AROUND_EVENT.decl,
    AROUND_EVENT_FROM_PREV.decl,
    AROUND_EVENT_LONG.decl,
    AROUND_TXN.decl,
    AROUND_PHOTO.decl,
    AROUND_WORKOUT.decl,
    AROUND_TOUCH.decl,
    AROUND_NOTE.decl,
    AROUND_DOCUMENT.decl,
    BY_KIND_RECENT.decl,
    CONTAINERS_BY_KIND.decl,
    TITLES_BY_KIND_PAGE.decl,
    FILES_FOLLOWED.decl,
    FOLLOWED_STORES.decl,
    STORE_HELD.decl,
    STORE_PHOTO_FORMS.decl,
    STORE_READING_METRICS.decl,
    PHONE_DIFFERENCES.decl,
    EARLIER_VERSIONS.decl,
    ORIGIN_CURSOR.decl,
    FILE_SOURCE_IDS.decl,
    CALENDAR_SOURCE_IDS.decl,
];
