//! Reads over `entity` that no one app owns: a kind's starred rows, what a home holds, and how
//! how many of each kind it holds for delete confirmation.

use rusqlite::Row;

use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc_id, desc_int, param,
    read,
};

use super::{Held, Item, id, instant, opt_blob_hash, opt_id, opt_instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInfo {
    pub name: String,
    pub self_id: String,
    /// The member has added or imported something, even if all of it is in Trash now.
    pub started: bool,
}

impl VaultInfo {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            name: row.get("name")?,
            self_id: id(row, "self_id")?,
            started: row.get("started")?,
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
    pub title: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    /// The name of what it sits in itself.
    pub home: Option<String>,
    /// How many live items of the asked kind it holds.
    pub held: i64,
}

impl ContainerRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
            home: row.get("home")?,
            held: row.get("held")?,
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

/// Whether Trash holds something of one kind that was moved there itself.
pub const HAS_TRASHED: Read<bool> = read(
    ReadDecl {
        name: "entity.has_trashed",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) > 0 FROM (SELECT 1 FROM entity INDEXED BY entity_trashed \
              WHERE deleted_at IS NOT NULL AND trashed_by IS NULL AND kind = :kind LIMIT 1)",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

macro_rules! not_only_a_phone_copy {
    () => {
        " AND (NOT EXISTS (SELECT 1 FROM source s WHERE s.entity_id = e.id AND s.bound = 1) \
           OR EXISTS (SELECT 1 FROM revision r WHERE r.entity_id = e.id AND r.actor <> 'store'))"
    };
}

/// Whether the member put something of their own in the vault, live or in Trash: an item that is only
/// a copy of what the phone's own apps hold, and that nobody changed here, is not theirs alone.
pub const HAS_OWN_ITEM: Read<bool> = read(
    ReadDecl {
        name: "entity.has_own_item",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT count(*) > 0 FROM (SELECT 1 FROM (SELECT 1 ",
            live_member_rows!(),
            " AND e.kind > '' AND e.kind NOT IN (SELECT code FROM concept_kind) \
              AND e.kind NOT IN ('notebook', 'folder', 'album', 'list', 'task_list', 'calendar')",
            not_only_a_phone_copy!(),
            " LIMIT 1) UNION ALL SELECT 1 FROM (SELECT 1 FROM entity e INDEXED BY entity_trashed \
               LEFT JOIN note n ON e.kind = 'note' AND n.id = e.id \
               WHERE e.deleted_at > 0 AND e.trashed_by IS NULL \
                 AND NOT (e.kind = 'note' AND n.teaching_starter = 1)",
            not_only_a_phone_copy!(),
            " LIMIT 1))"
        ),
        params: &[],
        reads: &["entity", "note"],
        across: &["vault", "concept_kind", "source", "revision"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

/// Kinds shown by Home, setup, People or the replacement warning.
macro_rules! displayed_kinds {
    () => {
        "('person','event','task','photo','transaction','account','document','workout','reading','touch','note','locker_item')"
    };
}

/// The live member-owned counts Home shows, across every parent. The founding person and trusted
/// teaching notes are excluded by their stored provenance, never by title.
pub const LIVE_COUNTS_BY_KIND: Read<Held> = read(
    ReadDecl {
        name: "entity.live_counts_by_kind",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT e.kind AS kind, count(*) AS count ",
            live_member_rows!(),
            " AND e.kind IN ",
            displayed_kinds!(),
            " GROUP BY e.kind"
        ),
        params: &[],
        reads: &["entity", "note"],
        across: &["vault"],
        bound: 25,
        cursor: &[],
    },
    Held::of,
);

/// The rest of the shelf's inventory. Cycle entries stay private to Health.
pub const OTHER_LIVE_COUNTS_BY_KIND: Read<Held> = read(
    ReadDecl {
        name: "entity.other_live_counts_by_kind",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT e.kind AS kind, count(*) AS count ",
            live_member_rows!(),
            " AND e.kind > '' AND e.kind <> 'cycle_day' AND e.kind NOT IN ",
            displayed_kinds!(),
            " GROUP BY e.kind"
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
        sql: "SELECT name, self_id, first_member_item_at IS NOT NULL AS started \
              FROM vault WHERE id = 1",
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
    pub edit_version: i64,
    pub trashed: bool,
    pub starred: bool,
    pub archived: bool,
}

impl EntityMarks {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            kind: row.get("kind")?,
            edit_version: row.get("edit_version")?,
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
        sql: "SELECT kind, edit_version, deleted_at IS NOT NULL AS trashed, \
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

pub const ACTION_SUBJECT: Read<(String, String)> = read(
    ReadDecl {
        name: "entity.action_subject",
        shape: Shape::ByKey,
        sql: "SELECT CASE WHEN kind = 'photo' AND (SELECT form FROM photo WHERE id = :id) = 'video' \
                          THEN 'video' ELSE kind END AS kind, title \
              FROM entity WHERE id = :id AND deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "photo"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| Ok((row.get("kind")?, row.get("title")?)),
);

pub const CREATION_PLACE: Read<centraid_vault::creation_place::CreationPlace> = read(
    ReadDecl {
        name: "entity.creation_place",
        shape: Shape::ByKey,
        sql: "SELECT lat_e2, lon_e2 FROM creation_place \
              CROSS JOIN entity ON entity.id=creation_place.entity_id AND entity.kind=creation_place.entity_kind \
              WHERE creation_place.entity_id=:id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["creation_place", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(centraid_vault::creation_place::CreationPlace {
            lat_e2: row.get("lat_e2")?,
            lon_e2: row.get("lon_e2")?,
        })
    },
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

/// What a few chosen items are and where they sit.
pub const METAS: Read<EntityMeta> = read(
    ReadDecl {
        name: "entity.metas",
        shape: Shape::BoundedChild,
        sql: "SELECT id, kind, title, parent_id, starred_at, arrived_via, arrived_label, created_at \
              FROM entity \
              WHERE id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) \
                AND deleted_at IS NULL LIMIT 11",
        params: super::cards::IDS,
        reads: &["entity"],
        across: &[],
        bound: super::cards::BATCH,
        cursor: &[],
    },
    EntityMeta::of,
);

/// An item by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: String,
    pub title: String,
}

/// The live item of a kind with the asked name, in any case, where `own` sits (at the top when
/// `own` is empty).
pub const SAME_NAME: Read<Named> = read(
    ReadDecl {
        name: "entity.same_name",
        shape: Shape::BoundedChild,
        sql: "SELECT id, title FROM entity INDEXED BY entity_by_title_nocase \
              WHERE kind = :kind AND title = :title COLLATE NOCASE AND deleted_at IS NULL \
                AND id <> :own AND parent_id IS (SELECT parent_id FROM entity WHERE id = :own) \
              LIMIT 2",
        params: &[
            param("kind", ParamTy::Text),
            param("title", ParamTy::Text),
            param("own", ParamTy::OptId),
        ],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(Named {
            id: id(row, "id")?,
            title: row.get("title")?,
        })
    },
);

/// Homed files use the home index, followed by references in edge order. A cursor in
/// the second group skips the first. A file that is also a reference appears once.
pub const ATTACHMENTS: Read<AttachmentRow> = read(
    ReadDecl {
        name: "entity.attachments",
        shape: Shape::PagedList,
        sql: "SELECT linked, at, id, kind, title, media_type, size FROM (
                SELECT 0 AS linked, e.updated_at AS at, e.id AS id, e.kind AS kind, e.title AS title,
                       COALESCE(d.media_type, p.media_type, '') AS media_type, COALESCE(bd.size, bp.size) AS size
                FROM entity e INDEXED BY entity_by_home
                LEFT JOIN document d ON d.id = e.id LEFT JOIN blob bd ON bd.hash = d.blob
                LEFT JOIN photo p ON p.id = e.id LEFT JOIN blob bp ON bp.hash = p.blob
                WHERE :after_linked <= 0 AND e.parent_id = :id AND e.parent_kind <> 'folder'
                  AND e.kind IN ('document','photo') AND e.deleted_at IS NULL
                  AND (e.kind, e.updated_at, e.id) > (:after_kind, :after_at, :after_id)
                ORDER BY e.kind, e.updated_at, e.id LIMIT :n
              ) UNION ALL
              SELECT linked, at, id, kind, title, media_type, size FROM (
                SELECT 1 AS linked, 0 AS at, x.to_id AS id, e.kind AS kind, e.title AS title,
                       COALESCE(d.media_type, p.media_type, '') AS media_type, COALESCE(bd.size, bp.size) AS size
                FROM edge x CROSS JOIN entity e ON e.id = x.to_id
                LEFT JOIN document d ON d.id = e.id LEFT JOIN blob bd ON bd.hash = d.blob
                LEFT JOIN photo p ON p.id = e.id LEFT JOIN blob bp ON bp.hash = p.blob
                WHERE x.from_id = :id AND x.rel = 'attached' AND e.deleted_at IS NULL
                  AND x.to_id > CASE WHEN :after_linked = 1 THEN :after_id ELSE x'' END
                  AND (e.parent_id IS NOT :id OR e.parent_kind = 'folder')
                ORDER BY x.to_id LIMIT :n
              ) LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &["entity", "document", "photo", "blob"],
        bound: 40,
        cursor: &[
            asc_int("linked", "after_linked"),
            asc("kind", "after_kind"),
            asc_int("at", "after_at"),
            asc_id("id", "after_id"),
        ],
    },
    AttachmentRow::of,
);

/// The people one item names by `rel`: who a document is about, who a photograph shows.
pub const PEOPLE_ON: Read<(String, String)> = read(
    ReadDecl {
        name: "entity.people_on",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id, e.title AS title FROM edge x JOIN entity e ON e.id = x.to_id \
              WHERE x.from_id = :id AND x.rel = :rel AND e.kind = 'person' AND e.deleted_at IS NULL \
              AND x.to_id > :after_id ORDER BY x.to_id LIMIT :n",
        params: &[param("id", ParamTy::Id), param("rel", ParamTy::Text)],
        reads: &["edge"],
        across: &["entity"],
        bound: 50,
        cursor: &[asc_id("id", "after_id")],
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

/// When an item happened: its own day or instant. Only the kinds that have one answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// An event's start or a payment's day, as written.
    pub text: Option<String>,
    /// A photograph's, workout's or catch-up's instant, in milliseconds.
    pub ms: Option<i64>,
}

pub const MOMENT: Read<Moment> = read(
    ReadDecl {
        name: "entity.moment",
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
        Ok(Moment {
            text: row.get("t_text")?,
            ms: row.get("t_ms")?,
        })
    },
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
        sql: "SELECT c.id, e.title, c.color, c.icon, \
                     (SELECT h.title FROM entity h WHERE h.id = e.parent_id) AS home, \
                     (SELECT COUNT(*) FROM entity i WHERE i.kind = :member \
                         AND i.parent_id = c.id AND i.deleted_at IS NULL) AS held \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text), param("member", ParamTy::Text)],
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
        shape: Shape::PagedList,
        sql: "SELECT r.seq, r.at, r.touched_at, r.actor, r.origin_id, r.cause, r.state, r.body, \
                     r.autosave, rb.blob AS blob, b.size AS blob_size \
              FROM revision r \
              LEFT JOIN revision_blob rb ON rb.entity_id = r.entity_id AND rb.seq = r.seq \
                                        AND rb.slot = 'blob' \
              LEFT JOIN blob b ON b.hash = rb.blob \
              WHERE r.entity_id = :id AND r.seq < :before_seq ORDER BY r.seq DESC LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["revision", "revision_blob", "blob"],
        across: &[],
        bound: 50,
        cursor: &[desc_int("seq", "before_seq")],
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

pub const OUTSIDE_LIBRARY: Read<i64> = read(
    ReadDecl {
        name: "entity.outside_library",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) + (SELECT count(*) FROM entity INDEXED BY entity_archived \
                                  WHERE :kind = 'photo' AND kind = 'photo' AND archived_at IS NOT NULL \
                                    AND deleted_at IS NULL AND parent_id IS NULL) \
              FROM entity INDEXED BY entity_live_kind \
              WHERE kind = :kind AND deleted_at IS NULL AND parent_id IS NOT NULL \
                AND (:kind = 'photo' OR parent_kind <> 'folder')",
        params: &[param("kind", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const READS: &[ReadDecl] = &[
    STARRED.decl,
    IN_HOME.decl,
    HELD_COUNTS.decl,
    LIVE_COUNTS_BY_KIND.decl,
    OTHER_LIVE_COUNTS_BY_KIND.decl,
    OUTSIDE_LIBRARY.decl,
    LIVE_OF_KIND.decl,
    HAS_LIVE_MEMBER_ITEM.decl,
    HAS_TRASHED.decl,
    HAS_OWN_ITEM.decl,
    LAST_IMPORTS.decl,
    HELD.decl,
    VAULT_INFO.decl,
    REVISION_HEAD.decl,
    REVISIONS.decl,
    MARKS.decl,
    NAMEABLE.decl,
    SOURCE_ENTITY.decl,
    ACTION_SUBJECT.decl,
    CREATION_PLACE.decl,
    META_BY_ID.decl,
    SAME_NAME.decl,
    ATTACHMENTS.decl,
    LINKED.decl,
    PEOPLE_ON.decl,
    MOMENT.decl,
    BY_KIND_RECENT.decl,
    CONTAINERS_BY_KIND.decl,
    METAS.decl,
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
