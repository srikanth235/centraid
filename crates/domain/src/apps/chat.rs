use rusqlite::Row;

use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, desc_id, desc_int, param, read};

use super::{id, instant, opt_blob_hash, opt_id, opt_instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSummary {
    pub id: String,
    pub title: String,
    pub scope: Option<String>,
    pub at: String,
}

impl ThreadSummary {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            scope: row.get("scope")?,
            at: instant(row, "at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadDetail {
    pub id: String,
    pub title: String,
    pub scope: Option<String>,
    pub updated_at: String,
    pub pinned: bool,
    pub archived: bool,
}

impl ThreadDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            scope: row.get("scope")?,
            updated_at: instant(row, "updated_at")?,
            pinned: row.get("pinned")?,
            archived: row.get("archived")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub thread_id: String,
    pub ordinal: i64,
    pub role: String,
    pub text: String,
    pub outcome: String,
    pub refusal: Option<String>,
    pub notice: Option<String>,
    pub created_at: String,
}

impl MessageRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            thread_id: id(row, "thread_id")?,
            ordinal: row.get("ordinal")?,
            role: row.get("role")?,
            text: row.get("text")?,
            outcome: row.get("outcome")?,
            refusal: row.get("refusal")?,
            notice: row.get("notice")?,
            created_at: instant(row, "created_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MessageCardRow {
    pub thread_id: String,
    pub ordinal: i64,
    pub position: f64,
    pub entity_id: Option<String>,
    pub qualifier: Option<String>,
    pub entity_kind: Option<String>,
    pub entity_title: Option<String>,
    pub entity_deleted_at: Option<String>,
}

impl MessageCardRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            thread_id: id(row, "thread_id")?,
            ordinal: row.get("ordinal")?,
            position: row.get("position")?,
            entity_id: opt_id(row, "entity_id")?,
            qualifier: row.get("qualifier")?,
            entity_kind: row.get("entity_kind")?,
            entity_title: row.get("entity_title")?,
            entity_deleted_at: opt_instant(row, "entity_deleted_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MessageAttachmentRow {
    pub thread_id: String,
    pub ordinal: i64,
    pub position: f64,
    pub form: String,
    pub label: Option<String>,
    pub entity_id: Option<String>,
    pub thumb: Option<String>,
    pub entity_kind: Option<String>,
    pub entity_title: Option<String>,
    pub entity_deleted_at: Option<String>,
}

impl MessageAttachmentRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            thread_id: id(row, "thread_id")?,
            ordinal: row.get("ordinal")?,
            position: row.get("position")?,
            form: row.get("form")?,
            label: row.get("label")?,
            entity_id: opt_id(row, "entity_id")?,
            thumb: opt_blob_hash(row, "thumb")?,
            entity_kind: row.get("entity_kind")?,
            entity_title: row.get("entity_title")?,
            entity_deleted_at: opt_instant(row, "entity_deleted_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptRow {
    pub id: String,
    pub kind: String,
    pub key: String,
    pub title: String,
}

impl ConceptRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            key: row.get("key")?,
            title: row.get("title")?,
        })
    }
}

pub const THREADS: Read<ThreadSummary> = read(
    ReadDecl {
        name: "chat.threads",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, t.scope, e.updated_at AS at \
              FROM entity e JOIN thread t ON t.id = e.id \
              WHERE e.kind = 'thread' AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["thread"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    ThreadSummary::of,
);

pub const RECENT: Read<ThreadSummary> = read(
    ReadDecl {
        name: "chat.recent",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, t.scope, e.updated_at AS at, e.updated_at AS stamp \
              FROM entity e JOIN thread t ON t.id = e.id \
              WHERE e.kind = 'thread' AND e.deleted_at IS NULL AND e.starred_at IS NULL AND e.archived_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["thread"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("stamp", "a"), desc_id("id", "b")],
    },
    ThreadSummary::of,
);

pub const PINNED: Read<ThreadSummary> = read(
    ReadDecl {
        name: "chat.pinned",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, t.scope, e.updated_at AS at, e.starred_at AS stamp \
              FROM entity e JOIN thread t ON t.id = e.id \
              WHERE e.kind = 'thread' AND e.deleted_at IS NULL AND e.starred_at IS NOT NULL AND e.archived_at IS NULL \
                AND (e.starred_at, e.id) < (:a, :b) \
              ORDER BY e.starred_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["thread"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("stamp", "a"), desc_id("id", "b")],
    },
    ThreadSummary::of,
);

pub const ARCHIVED: Read<ThreadSummary> = read(
    ReadDecl {
        name: "chat.archived",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, t.scope, e.updated_at AS at, e.archived_at AS stamp \
              FROM entity e JOIN thread t ON t.id = e.id \
              WHERE e.kind = 'thread' AND e.deleted_at IS NULL AND e.archived_at IS NOT NULL \
                AND (e.archived_at, e.id) < (:a, :b) \
              ORDER BY e.archived_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["thread"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("stamp", "a"), desc_id("id", "b")],
    },
    ThreadSummary::of,
);

pub const THREAD_BY_ID: Read<ThreadDetail> = read(
    ReadDecl {
        name: "chat.thread_by_id",
        shape: Shape::ByKey,
        sql: "SELECT thread.id, entity.title, thread.scope, entity.updated_at, entity.starred_at IS NOT NULL AS pinned, entity.archived_at IS NOT NULL AS archived \
              FROM thread JOIN entity ON entity.id = thread.id \
              WHERE thread.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["thread"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    ThreadDetail::of,
);

pub const MESSAGES: Read<MessageRow> = read(
    ReadDecl {
        name: "chat.messages",
        shape: Shape::PagedList,
        sql: "SELECT thread_id, ordinal, role, text, outcome, refusal, notice, created_at \
              FROM message \
              WHERE thread_id = :thread_id \
              AND ordinal < :before AND ordinal < :last_ordinal ORDER BY ordinal DESC LIMIT :n",
        params: &[
            param("thread_id", ParamTy::Id),
            param("before", ParamTy::Int),
        ],
        reads: &["message"],
        across: &[],
        bound: 50,
        cursor: &[desc_int("ordinal", "last_ordinal")],
    },
    MessageRow::of,
);

/// A turn of a live thread as a proposal's snapshot keeps it: its outcome, its instant and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalTurn {
    pub outcome: String,
    pub created_at: i64,
    pub text: String,
}

impl ProposalTurn {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            outcome: row.get("outcome")?,
            created_at: row.get("created_at")?,
            text: row.get("text")?,
        })
    }
}

pub const PROPOSAL_TURN: Read<ProposalTurn> = read(
    ReadDecl {
        name: "chat.proposal_turn",
        shape: Shape::ByKey,
        sql: "SELECT message.outcome, message.created_at, message.text \
              FROM message JOIN entity ON entity.id = message.thread_id \
                                      AND entity.kind = 'thread' AND entity.deleted_at IS NULL \
              WHERE message.thread_id = :thread AND message.ordinal = :ordinal",
        params: &[param("thread", ParamTy::Id), param("ordinal", ParamTy::Int)],
        reads: &["message"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    ProposalTurn::of,
);

pub const MESSAGE_CARDS: Read<MessageCardRow> = read(
    ReadDecl {
        name: "chat.message_cards",
        shape: Shape::PagedList,
        sql: "SELECT c.thread_id, c.ordinal, c.position, CAST(c.position AS INTEGER) AS slot, c.entity_id, c.qualifier, \
                     e.kind AS entity_kind, e.title AS entity_title, e.deleted_at AS entity_deleted_at \
              FROM message_part c LEFT JOIN entity e ON e.id = c.entity_id \
              WHERE c.part = 'card' AND c.thread_id = :thread_id \
              AND c.ordinal >= :first AND c.ordinal < :before \
              AND (c.ordinal, c.position) < (:last_ordinal, :last_slot) \
              ORDER BY c.ordinal DESC, c.position DESC LIMIT :n",
        params: &[
            param("thread_id", ParamTy::Id),
            param("first", ParamTy::Int),
            param("before", ParamTy::Int),
        ],
        reads: &["message_part"],
        across: &["entity"],
        bound: 200,
        cursor: &[
            desc_int("ordinal", "last_ordinal"),
            desc_int("slot", "last_slot"),
        ],
    },
    MessageCardRow::of,
);

pub const MESSAGE_ATTACHMENTS: Read<MessageAttachmentRow> = read(
    ReadDecl {
        name: "chat.message_attachments",
        shape: Shape::PagedList,
        sql: "SELECT a.thread_id, a.ordinal, a.position, CAST(a.position AS INTEGER) AS slot, a.form, a.label, a.entity_id, a.thumb, \
                     e.kind AS entity_kind, e.title AS entity_title, e.deleted_at AS entity_deleted_at \
              FROM message_part a LEFT JOIN entity e ON e.id = a.entity_id \
              WHERE a.part = 'attachment' AND a.thread_id = :thread_id \
              AND a.ordinal >= :first AND a.ordinal < :before \
              AND (a.ordinal, a.position) < (:last_ordinal, :last_slot) \
              ORDER BY a.ordinal DESC, a.position DESC LIMIT :n",
        params: &[
            param("thread_id", ParamTy::Id),
            param("first", ParamTy::Int),
            param("before", ParamTy::Int),
        ],
        reads: &["message_part"],
        across: &["entity"],
        bound: 200,
        cursor: &[
            desc_int("ordinal", "last_ordinal"),
            desc_int("slot", "last_slot"),
        ],
    },
    MessageAttachmentRow::of,
);

pub const CONCEPTS_BY_KIND: Read<ConceptRow> = read(
    ReadDecl {
        name: "chat.concepts_by_kind",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, c.kind, c.key, e.title \
              FROM grouping c JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL \
              ORDER BY c.key ASC LIMIT 101",
        params: &[param("kind", ParamTy::Text)],
        reads: &["grouping"],
        across: &["entity"],
        bound: 100,
        cursor: &[],
    },
    ConceptRow::of,
);

pub const READS: &[ReadDecl] = &[
    THREADS.decl,
    ARCHIVED.decl,
    PINNED.decl,
    RECENT.decl,
    THREAD_BY_ID.decl,
    MESSAGES.decl,
    PROPOSAL_TURN.decl,
    MESSAGE_CARDS.decl,
    MESSAGE_ATTACHMENTS.decl,
    CONCEPTS_BY_KIND.decl,
];
