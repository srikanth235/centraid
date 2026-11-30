//! Reads over `entity` that no one app owns: a kind's starred rows, what a home holds, and how
//! how many of each kind it holds for delete confirmation.

use rusqlite::Row;

use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, desc, param, read};

use super::{Held, Item, Titled};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInfo {
    pub name: String,
    pub self_id: String,
}

impl VaultInfo {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            name: row.get("name")?,
            self_id: row.get("self_id")?,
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
            at: row.get("at")?,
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
            id: row.get("id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            parent_id: row.get("parent_id")?,
            starred_at: row.get("starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            created_at: row.get("created_at")?,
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
            id: row.get("id")?,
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
            id: row.get("id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            at: row.get("at")?,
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
            id: row.get("id")?,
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
    cursor: &[desc("at", "a"), desc("id", "b")],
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
        cursor: &[desc("at", "a"), desc("id", "b")],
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

/// The live member-owned counts Home shows, across every parent. The founding person and trusted
/// teaching notes are excluded by their stored provenance, never by title.
pub const LIVE_COUNTS_BY_KIND: Read<Held> = read(
    ReadDecl {
        name: "entity.live_counts_by_kind",
        shape: Shape::Aggregate,
        sql: "SELECT 'person' AS kind, count(*) - count(CASE \
                WHEN id = (SELECT self_id FROM vault WHERE id = 1) THEN 1 END) AS count \
              FROM entity INDEXED BY entity_by_title_nocase \
              WHERE kind = 'person' AND deleted_at IS NULL \
              UNION ALL SELECT 'place', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'place' AND deleted_at IS NULL \
              UNION ALL SELECT 'event', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'event' AND deleted_at IS NULL \
              UNION ALL SELECT 'task', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'task' AND deleted_at IS NULL \
              UNION ALL SELECT 'workout', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'workout' AND deleted_at IS NULL \
              UNION ALL SELECT 'touch', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'touch' AND deleted_at IS NULL \
              UNION ALL SELECT 'reading', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'reading' AND deleted_at IS NULL \
              UNION ALL SELECT 'note', count(*) FROM entity e INDEXED BY entity_by_title_nocase \
                JOIN note n ON n.id = e.id \
                WHERE e.kind = 'note' AND e.deleted_at IS NULL AND n.teaching_starter = 0 \
              UNION ALL SELECT 'document', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'document' AND deleted_at IS NULL \
              UNION ALL SELECT 'photo', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'photo' AND deleted_at IS NULL \
              UNION ALL SELECT 'account', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'account' AND deleted_at IS NULL \
              UNION ALL SELECT 'txn', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'txn' AND deleted_at IS NULL \
              UNION ALL SELECT 'thread', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'thread' AND deleted_at IS NULL \
              UNION ALL SELECT 'locker_item', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'locker_item' AND deleted_at IS NULL \
              UNION ALL SELECT 'tag', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'tag' AND deleted_at IS NULL \
              UNION ALL SELECT 'category', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'category' AND deleted_at IS NULL \
              UNION ALL SELECT 'workout_kind', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'workout_kind' AND deleted_at IS NULL \
              UNION ALL SELECT 'touch_kind', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'touch_kind' AND deleted_at IS NULL \
              UNION ALL SELECT 'relation', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'relation' AND deleted_at IS NULL \
              UNION ALL SELECT 'notebook', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'notebook' AND deleted_at IS NULL \
              UNION ALL SELECT 'folder', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'folder' AND deleted_at IS NULL \
              UNION ALL SELECT 'album', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'album' AND deleted_at IS NULL \
              UNION ALL SELECT 'list', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'list' AND deleted_at IS NULL \
              UNION ALL SELECT 'task_list', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'task_list' AND deleted_at IS NULL \
              UNION ALL SELECT 'calendar', count(*) FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'calendar' AND deleted_at IS NULL",
        params: &[],
        reads: &["entity", "note"],
        across: &["vault"],
        bound: 25,
        cursor: &[],
    },
    Held::of,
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
    |row| row.get("id"),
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
        sql: "SELECT coalesce(max(seq), 0) AS seq, count(*) AS count \
              FROM revision WHERE entity_id = :id",
        params: &[param("id", ParamTy::Id)],
        reads: &["revision"],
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
                WHERE e.parent_id = :id AND e.kind IN ('photo', 'document')
                  AND e.deleted_at IS NULL LIMIT 41
              ) UNION ALL
              SELECT id, kind, title, media_type, size FROM (
                SELECT e.id AS id, e.kind AS kind, e.title AS title,
                       COALESCE(d.media_type, '') AS media_type, COALESCE(bd.size, bp.size) AS size
                FROM edge x INDEXED BY edge_key JOIN entity e ON e.id = x.to_id
                LEFT JOIN document d ON d.id = e.id LEFT JOIN blob bd ON bd.hash = d.blob
                LEFT JOIN photo p ON p.id = e.id LEFT JOIN blob bp ON bp.hash = p.blob
                WHERE x.from_id = :id AND x.rel = 'attached' AND e.deleted_at IS NULL
                  AND (e.parent_id IS NOT :id OR e.kind NOT IN ('photo', 'document'))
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

pub const LINKED: Read<String> = read(
    ReadDecl {
        name: "entity.linked",
        shape: Shape::BoundedChild,
        sql: "SELECT l.b AS id FROM link l \
              WHERE l.a = :id \
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = l.b AND e.deleted_at IS NULL) \
              UNION \
              SELECT l.a AS id FROM link l \
              WHERE l.b = :id \
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = l.a AND e.deleted_at IS NULL) \
              ORDER BY id LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["link"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    |row| row.get("id"),
);

pub const MENTIONED_IN: Read<Titled> = read(
    ReadDecl {
        name: "entity.mentioned_in",
        shape: Shape::BoundedChild,
        sql: "SELECT m.note_id AS id, e.title AS title \
              FROM mention m JOIN entity e ON e.id = m.note_id \
              WHERE m.to_id = :id AND e.deleted_at IS NULL \
              ORDER BY m.note_id DESC LIMIT 21",
        params: &[param("id", ParamTy::Id)],
        reads: &["mention"],
        across: &["entity"],
        bound: 20,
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
        cursor: &[desc("at", "a"), desc("id", "b")],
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
            asc("created_at", "after_created_at"),
            asc("id", "after_id"),
        ],
    },
    EntitySearchRow::of,
);

/// Unicode-folded substring search over a kind's titles. Filtering happens before the bounded
/// keyset page, so matches after any number of nonmatching rows remain reachable.
pub const TITLE_MATCHES_BY_KIND_PAGE: Read<EntitySearchRow> = read(
    ReadDecl {
        name: "entity.title_matches_by_kind_page",
        shape: Shape::PagedList,
        sql: "SELECT id, kind, title, created_at, created_at AS at FROM entity INDEXED BY entity_by_title_nocase \
              WHERE kind = :kind AND deleted_at IS NULL \
                AND centraid_title_matches(title, :query) \
                AND (title COLLATE NOCASE, created_at, id) > (:after_title, :after_created_at, :after_id) \
              ORDER BY title COLLATE NOCASE ASC, created_at ASC, id ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text), param("query", ParamTy::Text)],
        reads: &["entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("title", "after_title"),
            asc("created_at", "after_created_at"),
            asc("id", "after_id"),
        ],
    },
    EntitySearchRow::of,
);

pub const CONTAINERS_BY_KIND: Read<ContainerRow> = read(
    ReadDecl {
        name: "entity.containers_by_kind",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, c.kind, e.title, c.color, c.icon \
              FROM container c INDEXED BY container_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL \
              ORDER BY c.id ASC LIMIT 101",
        params: &[param("kind", ParamTy::Text)],
        reads: &["container"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    ContainerRow::of,
);

/// One keyset page of the containers of a kind, for pickers that can continue past the first
/// window without loading every container into a room.
pub const CONTAINERS_BY_KIND_PAGE: Read<ContainerRow> = read(
    ReadDecl {
        name: "entity.containers_by_kind_page",
        shape: Shape::PagedList,
        sql: "SELECT c.id, c.kind, e.title, c.color, c.icon \
              FROM container c INDEXED BY container_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["container"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("id", "after_id")],
    },
    ContainerRow::of,
);

/// Unicode-folded substring search over a kind's container titles. The id keyset is unique and
/// filtering happens before the page limit.
pub const CONTAINER_MATCHES_BY_KIND_PAGE: Read<ContainerRow> = read(
    ReadDecl {
        name: "entity.container_matches_by_kind_page",
        shape: Shape::PagedList,
        sql: "SELECT c.id, c.kind, e.title, c.color, c.icon \
              FROM container c INDEXED BY container_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL \
                AND centraid_title_matches(e.title, :query) AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text), param("query", ParamTy::Text)],
        reads: &["container"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("id", "after_id")],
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
}

impl FollowedStoreRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            system: row.get("system")?,
            r#ref: row.get("ref")?,
            label: row.get("label")?,
            device_id: row.get("device_id")?,
            fills: row.get("fills")?,
            fills_kind: row.get("fills_kind")?,
            cursor: row.get("cursor")?,
            created_at: row.get("created_at")?,
            retired_at: row.get("retired_at")?,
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
            id: row.get("id")?,
            origin_id: row.get("origin_id")?,
            system: row.get("system")?,
            external_id: row.get("external_id")?,
            stated: row.get("stated")?,
            stated_title: row.get("stated_title")?,
            seen_at: row.get("seen_at")?,
            origin_label: row.get("origin_label")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierVersionRow {
    pub seq: i64,
    pub at: String,
    pub actor: String,
    pub origin_id: Option<String>,
    pub cause: String,
    pub state: String,
    pub body: Option<String>,
    pub autosave: bool,
}

impl EarlierVersionRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            seq: row.get("seq")?,
            at: row.get("at")?,
            actor: row.get("actor")?,
            origin_id: row.get("origin_id")?,
            cause: row.get("cause")?,
            state: row.get("state")?,
            body: row.get("body")?,
            autosave: row.get::<_, i64>("autosave")? != 0,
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
            id: row.get("id")?,
            system: row.get("system")?,
            r#ref: row.get("ref")?,
            label: row.get("label")?,
            device_id: row.get("device_id")?,
            fills: row.get("fills")?,
            cursor: row.get("cursor")?,
            retired_at: row.get("retired_at")?,
        })
    }
}

pub const FILES_FOLLOWED: Read<FollowedStoreRow> = read(
    ReadDecl {
        name: "entity.files_followed",
        shape: Shape::BoundedChild,
        sql: "SELECT id, system, ref, label, device_id, fills, fills_kind, cursor, created_at, retired_at \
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
        sql: "SELECT id, system, ref, label, device_id, fills, fills_kind, cursor, created_at, retired_at \
              FROM origin WHERE system = :system ORDER BY ref ASC LIMIT 51",
        params: &[param("system", ParamTy::Text)],
        reads: &["origin"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    FollowedStoreRow::of,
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
        sql: "SELECT seq, at, actor, origin_id, cause, state, body, autosave \
              FROM revision WHERE entity_id = :id ORDER BY seq DESC LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["revision"],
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

pub const READS: &[ReadDecl] = &[
    STARRED.decl,
    IN_HOME.decl,
    HELD_COUNTS.decl,
    LIVE_COUNTS_BY_KIND.decl,
    HELD.decl,
    VAULT_INFO.decl,
    REVISION_HEAD.decl,
    REVISIONS.decl,
    META_BY_ID.decl,
    ATTACHMENTS.decl,
    LINKED.decl,
    MENTIONED_IN.decl,
    BY_KIND_RECENT.decl,
    CONTAINERS_BY_KIND.decl,
    CONTAINERS_BY_KIND_PAGE.decl,
    CONTAINER_MATCHES_BY_KIND_PAGE.decl,
    TITLES_BY_KIND_PAGE.decl,
    TITLE_MATCHES_BY_KIND_PAGE.decl,
    FILES_FOLLOWED.decl,
    FOLLOWED_STORES.decl,
    PHONE_DIFFERENCES.decl,
    EARLIER_VERSIONS.decl,
    ORIGIN_CURSOR.decl,
    FILE_SOURCE_IDS.decl,
];
