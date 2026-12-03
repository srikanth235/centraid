//! Reads over `entity` that no one app owns: a kind's starred rows, what a home holds, and how
//! how many of each kind it holds for delete confirmation.

use rusqlite::Row;

use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc_id, desc_int, param,
    read,
};

use super::{Held, Item, Titled, id, instant, opt_id, opt_instant};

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

/// The live member-owned counts Home shows, across every parent. The founding person and trusted
/// teaching notes are excluded by their stored provenance, never by title.
pub const LIVE_COUNTS_BY_KIND: Read<Held> = read(
    ReadDecl {
        name: "entity.live_counts_by_kind",
        shape: Shape::Aggregate,
        sql: "SELECT e.kind AS kind, count(*) AS count \
              FROM entity e INDEXED BY entity_live_kind \
              LEFT JOIN note n ON e.kind = 'note' AND n.id = e.id \
              WHERE e.deleted_at IS NULL AND e.kind > '' \
                AND NOT (e.kind = 'person' AND e.id = (SELECT self_id FROM vault WHERE id = 1)) \
                AND NOT (e.kind = 'note' AND n.teaching_starter = 1) \
              GROUP BY e.kind",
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
                FROM edge x JOIN entity e ON e.id = x.to_id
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
        sql: "SELECT x.to_id AS id FROM edge x \
              WHERE x.from_id = :id AND x.rel = 'linked' \
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = x.to_id AND e.deleted_at IS NULL) \
              ORDER BY x.to_id LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    |row| id(row, "id"),
);

/// Where an item sits in time and place, for "Around this" (D3, #1219): the one fact the
/// suggestions are asked from. Only the kinds that have a time or a place answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AroundAnchor {
    pub kind: String,
    /// An event's start or a payment's day, as written.
    pub text: Option<String>,
    /// A photograph's, workout's or catch-up's instant, in milliseconds.
    pub ms: Option<i64>,
    pub place: Option<String>,
}

pub const AROUND_ANCHOR: Read<AroundAnchor> = read(
    ReadDecl {
        name: "entity.around_anchor",
        shape: Shape::BoundedChild,
        sql: "SELECT kind, t_text, t_ms, place FROM (SELECT 'event' AS kind, v.starts AS t_text, \
                     NULL AS t_ms, v.place_id AS place FROM event v WHERE v.id = :id \
              UNION ALL SELECT 'txn', t.posted_on, NULL, NULL FROM txn t WHERE t.id = :id \
              UNION ALL SELECT 'photo', NULL, p.effective_at, p.place_id FROM photo p WHERE p.id = :id \
              UNION ALL SELECT 'workout', NULL, w.starts, w.place_id FROM workout w WHERE w.id = :id \
              UNION ALL SELECT 'touch', NULL, u.starts, u.place_id FROM touch u WHERE u.id = :id) LIMIT 2",
        params: &[param("id", ParamTy::Id)],
        reads: &["event", "txn", "photo", "workout", "touch"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(AroundAnchor {
            kind: row.get("kind")?,
            text: row.get("t_text")?,
            ms: row.get("t_ms")?,
            place: opt_id(row, "place")?,
        })
    },
);

/// One suggestion: an item and why it is around the page's item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AroundCandidate {
    pub id: String,
    /// `person`, `place` or `time`.
    pub why: &'static str,
}

/// The wrapper every "Around this" read ends in: live items that are not the page's item, not a
/// Locker item, not already linked to it and not a pair the member hid. Each is a seek of a primary
/// key, so the candidates (at most a dozen per branch) are the whole cost.
macro_rules! around_filter {
    ($why:literal, $limit:literal, $inner:literal) => {
        concat!(
            "SELECT c.id AS id, '",
            $why,
            "' AS why FROM (",
            $inner,
            ") c JOIN entity ce ON ce.id = c.id \
              WHERE ce.deleted_at IS NULL AND ce.kind <> 'locker_item' AND c.id <> :id \
                AND NOT EXISTS (SELECT 1 FROM edge l WHERE l.from_id = :id AND l.rel = 'linked' AND l.to_id = c.id) \
                AND NOT EXISTS (SELECT 1 FROM around_hidden h \
                                 WHERE h.a_id = CASE WHEN c.id < :id THEN c.id ELSE :id END \
                                   AND h.b_id = CASE WHEN c.id < :id THEN :id ELSE c.id END) LIMIT ",
            $limit
        )
    };
}

pub const AROUND_PEOPLE: Read<AroundCandidate> = read(
    ReadDecl {
        name: "entity.around_people",
        shape: Shape::BoundedChild,
        sql: around_filter!(
            "person",
            "49",
            "SELECT * FROM (SELECT y.from_id AS id FROM edge x JOIN edge y ON y.to_id = x.to_id \
                              AND y.rel IN ('with', 'depicts') \
                            WHERE x.from_id = :id AND x.rel IN ('with', 'depicts') LIMIT 12) \
             UNION ALL SELECT * FROM (SELECT g.event_id FROM edge x \
                            JOIN event_guest g INDEXED BY event_guest_by_person ON g.person_id = x.to_id \
                            WHERE x.from_id = :id AND x.rel IN ('with', 'depicts') LIMIT 12) \
             UNION ALL SELECT * FROM (SELECT g2.event_id FROM event_guest g1 \
                            JOIN event_guest g2 INDEXED BY event_guest_by_person \
                              ON g2.person_id = g1.person_id \
                            WHERE g1.event_id = :id AND g1.person_id IS NOT NULL LIMIT 12) \
             UNION ALL SELECT * FROM (SELECT y.from_id FROM event_guest g1 \
                            JOIN edge y ON y.to_id = g1.person_id AND y.rel IN ('with', 'depicts') \
                            WHERE g1.event_id = :id AND g1.person_id IS NOT NULL LIMIT 12)"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "event_guest", "around_hidden"],
        across: &["entity"],
        bound: 48,
        cursor: &[],
    },
    |row| {
        Ok(AroundCandidate {
            id: id(row, "id")?,
            why: "person",
        })
    },
);

pub const AROUND_PLACE: Read<AroundCandidate> = read(
    ReadDecl {
        name: "entity.around_place",
        shape: Shape::BoundedChild,
        sql: around_filter!(
            "place",
            "25",
            "SELECT * FROM (SELECT o.id AS id FROM event o INDEXED BY event_by_place \
                            WHERE o.place_id = :place ORDER BY o.starts DESC LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM workout o INDEXED BY workout_by_place \
                            WHERE o.place_id = :place ORDER BY o.starts DESC LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM touch o INDEXED BY touch_by_place \
                            WHERE o.place_id = :place ORDER BY o.starts DESC LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM photo o INDEXED BY photo_by_place \
                            WHERE o.place_id = :place ORDER BY o.effective_at DESC LIMIT 6)"
        ),
        params: &[param("id", ParamTy::Id), param("place", ParamTy::Id)],
        reads: &[
            "event",
            "workout",
            "touch",
            "photo",
            "edge",
            "around_hidden",
        ],
        across: &["entity"],
        bound: 24,
        cursor: &[],
    },
    |row| {
        Ok(AroundCandidate {
            id: id(row, "id")?,
            why: "place",
        })
    },
);

pub const AROUND_TIME: Read<AroundCandidate> = read(
    ReadDecl {
        name: "entity.around_time",
        shape: Shape::BoundedChild,
        sql: around_filter!(
            "time",
            "31",
            "SELECT * FROM (SELECT a.id AS id FROM entity a WHERE a.id = :id AND a.id <> :id) \
             UNION ALL SELECT * FROM (SELECT o.id FROM event o INDEXED BY event_by_start \
                            WHERE o.starts >= :from_text AND o.starts < :to_text LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM txn o INDEXED BY txn_by_day \
                            WHERE o.posted_on >= :from_day AND o.posted_on <= :to_day LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM photo o INDEXED BY photo_by_effective \
                            WHERE o.effective_at >= :from_ms AND o.effective_at < :to_ms LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM workout o INDEXED BY workout_by_start \
                            WHERE o.starts >= :from_ms AND o.starts < :to_ms LIMIT 6) \
             UNION ALL SELECT * FROM (SELECT o.id FROM touch o INDEXED BY touch_by_start \
                            WHERE o.starts >= :from_ms AND o.starts < :to_ms LIMIT 6)"
        ),
        params: &[
            param("id", ParamTy::Id),
            param("from_text", ParamTy::Text),
            param("to_text", ParamTy::Text),
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
            param("from_ms", ParamTy::Int),
            param("to_ms", ParamTy::Int),
        ],
        reads: &[
            "event",
            "txn",
            "photo",
            "workout",
            "touch",
            "edge",
            "around_hidden",
        ],
        across: &["entity"],
        bound: 30,
        cursor: &[],
    },
    |row| {
        Ok(AroundCandidate {
            id: id(row, "id")?,
            why: "time",
        })
    },
);

/// The items the member hid from this page's "Around this": the other end of each hidden pair,
/// for the page that undoes it.
pub const AROUND_HIDDEN: Read<Titled> = read(
    ReadDecl {
        name: "entity.around_hidden",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id AS id, e.title AS title FROM ( \
                SELECT h.b_id AS other FROM around_hidden h WHERE h.a_id = :id \
                UNION ALL SELECT h.a_id FROM around_hidden h INDEXED BY around_hidden_by_b WHERE h.b_id = :id) o \
              JOIN entity e ON e.id = o.other WHERE e.deleted_at IS NULL LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["around_hidden"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    |row| {
        Ok(Titled {
            id: id(row, "id")?,
            title: row.get("title")?,
        })
    },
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
            asc_int("created_at", "after_created_at"),
            asc_id("id", "after_id"),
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
        cursor: &[asc_id("id", "after_id")],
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
            at: instant(row, "at")?,
            actor: row.get("actor")?,
            origin_id: opt_id(row, "origin_id")?,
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
    AROUND_ANCHOR.decl,
    AROUND_PEOPLE.decl,
    AROUND_PLACE.decl,
    AROUND_TIME.decl,
    AROUND_HIDDEN.decl,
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
