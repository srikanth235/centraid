//! What no one app owns: the labels any item may wear, the chats, and one item in the trash.

use rusqlite::Row;

use crate::kind::{KindDecl, Trash};
use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc_int, param, read};

use super::{Held, Trashed, blob_hash, kind_counts, opt_id, opt_instant, trash, went, went_sql};

/// Chats in the trash.
pub const TRASH: Read<Trashed> = trash!("shared.trash", "'thread'");

/// One item in the trash, whichever app's it is.
pub const TRASHED: Read<Trashed> = read(
    ReadDecl {
        name: "shared.trashed",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT t.id, t.kind, t.title, t.deleted_at, t.purge_at, t.n, ",
            went_sql!(),
            " FROM entity t WHERE t.id = :id AND t.deleted_at IS NOT NULL"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    Trashed::of,
);

/// How many items one app's trash lists. An app keeps at most three kinds there.
pub const TRASH_COUNT: Read<i64> = read(
    ReadDecl {
        name: "shared.trash_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM entity INDEXED BY entity_trashed \
              WHERE deleted_at IS NOT NULL AND trashed_by IS NULL \
                AND kind IN (:first, :second, :third)",
        params: &[
            param("first", ParamTy::Text),
            param("second", ParamTy::Text),
            param("third", ParamTy::Text),
        ],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

/// One item that went to the trash with its holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WentWith {
    pub kind: String,
    pub title: String,
    pub n: i64,
}

pub const PURGED_WITH: Read<Vec<Held>> = read(
    ReadDecl {
        name: "shared.purged_with",
        shape: Shape::Aggregate,
        sql: concat!(
            kind_counts!(),
            " FROM entity h WHERE h.id IN (\
                SELECT id FROM entity WHERE trashed_by = :id \
                UNION ALL SELECT id FROM entity WHERE parent_id = :id \
                UNION ALL SELECT id FROM txn WHERE account_id = :id)"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &["txn"],
        bound: 1,
        cursor: &[],
    },
    |row| Ok(went(&row.get::<_, String>("went")?)),
);

pub const TRASHED_WITH: Read<WentWith> = read(
    ReadDecl {
        name: "shared.trashed_with",
        shape: Shape::PagedList,
        sql: "SELECT kind, title, n FROM entity INDEXED BY entity_by_trashed_by \
              WHERE trashed_by = :id AND n > :a ORDER BY n LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_int("n", "a")],
    },
    |row| {
        Ok(WentWith {
            kind: row.get("kind")?,
            title: row.get("title")?,
            n: row.get("n")?,
        })
    },
);

/// What a trashed item holds, enough to know it by. A Locker item has none here: only Locker reads
/// its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrashedState {
    pub body: String,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub timing: Option<String>,
    pub location: Option<String>,
    pub due: Option<String>,
    pub due_timing: Option<String>,
    pub rule: Option<String>,
    pub priority: Option<i64>,
    pub nickname: Option<String>,
    pub role: Option<String>,
    pub department: Option<String>,
    pub org: Option<String>,
    pub met: Option<String>,
    pub done_at: Option<String>,
    pub distance_m: Option<f64>,
    pub moving_s: Option<i64>,
    pub amount_minor: Option<i64>,
    pub posted_on: Option<String>,
    pub memo: Option<String>,
    pub currency: Option<String>,
    pub account_id: Option<String>,
    pub at: Option<String>,
    pub address: Option<String>,
}

impl TrashedState {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            body: row.get::<_, Option<String>>("body")?.unwrap_or_default(),
            starts: row.get("starts")?,
            ends: row.get("ends")?,
            timing: row.get("timing")?,
            location: row.get("location")?,
            due: row.get("due")?,
            due_timing: row.get("due_timing")?,
            rule: row.get("rule")?,
            priority: row.get("priority")?,
            nickname: row.get("nickname")?,
            role: row.get("role")?,
            department: row.get("department")?,
            org: row.get("org")?,
            met: row.get("met")?,
            done_at: opt_instant(row, "done_at")?,
            distance_m: row.get("distance_m")?,
            moving_s: row.get("moving_s")?,
            amount_minor: row.get("amount_minor")?,
            posted_on: row.get("posted_on")?,
            memo: row.get("memo")?,
            currency: row.get("currency")?,
            account_id: opt_id(row, "account_id")?,
            at: opt_instant(row, "at")?,
            address: row.get("address")?,
        })
    }
}

pub const TRASHED_STATE: Read<TrashedState> = read(
    ReadDecl {
        name: "shared.trashed_state",
        shape: Shape::BoundedChild,
        sql: "SELECT coalesce(note.body, event.description, task.description, person.notes, activity.notes) AS body, \
                     event.starts, event.ends, event.timing, event.location, \
                     task.due, task.due_timing, coalesce(task.rule, event.rule) AS rule, task.priority, \
                     person.nickname, person.role, person.department, person.org, person.met, \
                     activity.starts AS done_at, activity.distance_m, activity.moving_s, \
                     txn.amount_minor, txn.posted_on, txn.memo, account.currency, txn.account_id, \
                     reading.at, place.address \
              FROM entity \
              LEFT JOIN note ON note.id = entity.id \
              LEFT JOIN event ON event.id = entity.id \
              LEFT JOIN task ON task.id = entity.id \
              LEFT JOIN person ON person.id = entity.id \
              LEFT JOIN activity ON activity.id = entity.id \
              LEFT JOIN txn ON txn.id = entity.id \
              LEFT JOIN account ON account.id = txn.account_id \
              LEFT JOIN reading ON reading.id = entity.id \
              LEFT JOIN place ON place.id = entity.id \
              WHERE entity.id = :id AND +entity.deleted_at IS NOT NULL ORDER BY entity.n LIMIT 2",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &[
            "note", "event", "task", "person", "activity", "txn", "account", "reading", "place",
        ],
        bound: 1,
        cursor: &[],
    },
    TrashedState::of,
);

/// The file of a trashed document, and its text where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedFile {
    pub blob: String,
    pub media_type: String,
    pub size: i64,
    pub body: String,
}

pub const TRASHED_FILE: Read<TrashedFile> = read(
    ReadDecl {
        name: "shared.trashed_file",
        shape: Shape::ByKey,
        sql: "SELECT document.blob, document.media_type, blob.size, \
                     (SELECT text FROM derivative WHERE blob = document.blob AND variant = 'text') AS body \
              FROM entity JOIN document ON document.id = entity.id JOIN blob ON blob.hash = document.blob \
              WHERE entity.id = :id AND +entity.deleted_at IS NOT NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "document", "blob", "derivative"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(TrashedFile {
            blob: blob_hash(row, "blob")?,
            media_type: row.get("media_type")?,
            size: row.get("size")?,
            body: row.get::<_, Option<String>>("body")?.unwrap_or_default(),
        })
    },
);

pub const READS: &[ReadDecl] = &[
    TRASH.decl,
    TRASHED.decl,
    TRASH_COUNT.decl,
    PURGED_WITH.decl,
    TRASHED_WITH.decl,
    TRASHED_STATE.decl,
    TRASHED_FILE.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        "tag",
        "shared",
        "tag",
        "tags",
        Trash::Purged("a tag is purged outright; the items that wore it keep everything else"),
    )
    .sits_in(&["tag"]),
    KindDecl::new(
        "thread",
        "shared",
        "chat",
        "chats",
        Trash::Listed("shared.trash"),
    ),
];
