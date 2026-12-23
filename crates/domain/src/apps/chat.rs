use rusqlite::Row;

use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, desc_id, desc_int, desc_real, param, read,
};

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
}

impl ThreadDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            scope: row.get("scope")?,
            updated_at: instant(row, "updated_at")?,
            pinned: row.get("pinned")?,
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
    /// On a question that heads a group of versions: how many later versions it has.
    pub revisions: i64,
    /// On such a question: the newest version's ordinal; on any other row, its own.
    pub newest: i64,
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
            revisions: row.get("revisions")?,
            newest: row.get("newest")?,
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
              WHERE e.kind = 'thread' AND e.deleted_at IS NULL AND e.starred_at IS NULL \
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
              WHERE e.kind = 'thread' AND e.deleted_at IS NULL AND e.starred_at IS NOT NULL \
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

pub const TRASH_COUNT: Read<i64> = read(
    ReadDecl {
        name: "chat.trash_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM entity INDEXED BY entity_by_updated \
              WHERE kind = 'thread' AND deleted_at > 0 AND trashed_by IS NULL",
        params: &[],
        reads: &["entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

pub const THREAD_BY_ID: Read<ThreadDetail> = read(
    ReadDecl {
        name: "chat.thread_by_id",
        shape: Shape::ByKey,
        sql: "SELECT thread.id, entity.title, thread.scope, entity.updated_at, entity.starred_at IS NOT NULL AS pinned \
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

/// The thread's exchanges, newest first: one per question as asked first, so a group of versions
/// is never split across pages and no earlier version is a turn of its own. A group's later
/// versions are `revisions` and `newest` here, and the exchange itself is [`EXCHANGE`].
pub const MESSAGES: Read<MessageRow> = read(
    ReadDecl {
        name: "chat.messages",
        shape: Shape::PagedList,
        sql: "SELECT thread_id, ordinal, role, text, outcome, refusal, notice, created_at, \
                     CASE WHEN role = 'user' THEN (SELECT count(*) FROM message v \
                       WHERE v.thread_id = message.thread_id AND v.role = 'user' \
                         AND v.version_group = message.ordinal AND v.revises IS NOT NULL) \
                       ELSE 0 END AS revisions, \
                     CASE WHEN role = 'user' THEN (SELECT max(v.ordinal) FROM message v \
                       WHERE v.thread_id = message.thread_id AND v.role = 'user' \
                         AND v.version_group = message.ordinal) \
                       ELSE ordinal END AS newest \
              FROM message \
              WHERE thread_id = :thread_id \
              AND ordinal < :before AND ordinal < :last_ordinal AND revises IS NULL \
              AND NOT (role = 'assistant' AND EXISTS (SELECT 1 FROM message u \
                WHERE u.thread_id = message.thread_id AND u.ordinal = message.ordinal - 1 \
                  AND u.revises IS NOT NULL)) \
              ORDER BY ordinal DESC LIMIT :n",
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

/// One exchange, the question and its answer, from the question's ordinal `first` up to `before`.
pub const EXCHANGE: Read<MessageRow> = read(
    ReadDecl {
        name: "chat.exchange",
        shape: Shape::BoundedChild,
        sql: "SELECT thread_id, ordinal, role, text, outcome, refusal, notice, created_at, \
                     0 AS revisions, ordinal AS newest \
              FROM message \
              WHERE thread_id = :thread_id AND ordinal >= :first AND ordinal < :before \
              ORDER BY ordinal LIMIT 3",
        params: &[
            param("thread_id", ParamTy::Id),
            param("first", ParamTy::Int),
            param("before", ParamTy::Int),
        ],
        reads: &["message"],
        across: &[],
        bound: 2,
        cursor: &[],
    },
    MessageRow::of,
);

/// The ordinals of one question's versions, oldest first.
pub const VERSIONS: Read<i64> = read(
    ReadDecl {
        name: "chat.versions",
        shape: Shape::BoundedChild,
        sql: "SELECT ordinal FROM message \
              WHERE thread_id = :thread_id AND role = 'user' AND version_group = :head \
              ORDER BY ordinal LIMIT 201",
        params: &[param("thread_id", ParamTy::Id), param("head", ParamTy::Int)],
        reads: &["message"],
        across: &[],
        bound: 200,
        cursor: &[],
    },
    |row| row.get("ordinal"),
);

/// The group of versions a question belongs to: the ordinal of the first version's question.
pub const VERSION_GROUP: Read<i64> = read(
    ReadDecl {
        name: "chat.version_group",
        shape: Shape::ByKey,
        sql: "SELECT version_group AS head FROM message \
              WHERE thread_id = :thread_id AND ordinal = :ordinal AND role = 'user'",
        params: &[
            param("thread_id", ParamTy::Id),
            param("ordinal", ParamTy::Int),
        ],
        reads: &["message"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("head"),
);

/// The apps an answer read, in the order it read them, over a range of messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageApp {
    pub ordinal: i64,
    pub app: String,
}

/// One write a confirmed change made, with the item's name as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageStep {
    pub ordinal: i64,
    pub verb: String,
    pub entity_kind: Option<String>,
    pub entity_title: Option<String>,
    pub entity_deleted_at: Option<String>,
}

pub const MESSAGE_STEPS: Read<MessageStep> = read(
    ReadDecl {
        name: "chat.message_steps",
        shape: Shape::BoundedChild,
        sql: "SELECT s.ordinal, s.qualifier AS verb, e.kind AS entity_kind, \
                     e.title AS entity_title, e.deleted_at AS entity_deleted_at \
              FROM message_part s LEFT JOIN entity e ON e.id = s.entity_id \
              WHERE s.thread_id = :thread_id AND s.part = 'step' \
                AND s.ordinal >= :first AND s.ordinal < :before \
              ORDER BY s.ordinal, s.position LIMIT 201",
        params: &[
            param("thread_id", ParamTy::Id),
            param("first", ParamTy::Int),
            param("before", ParamTy::Int),
        ],
        reads: &["message_part"],
        across: &["entity"],
        bound: 200,
        cursor: &[],
    },
    |row| {
        Ok(MessageStep {
            ordinal: row.get("ordinal")?,
            verb: row.get("verb")?,
            entity_kind: row.get("entity_kind")?,
            entity_title: row.get("entity_title")?,
            entity_deleted_at: opt_instant(row, "entity_deleted_at")?,
        })
    },
);

pub const MESSAGE_APPS: Read<MessageApp> = read(
    ReadDecl {
        name: "chat.message_apps",
        shape: Shape::BoundedChild,
        sql: "SELECT ordinal, qualifier AS app FROM message_part \
              WHERE thread_id = :thread_id AND part = 'app' \
                AND ordinal >= :first AND ordinal < :before \
              ORDER BY ordinal, position LIMIT 201",
        params: &[
            param("thread_id", ParamTy::Id),
            param("first", ParamTy::Int),
            param("before", ParamTy::Int),
        ],
        reads: &["message_part"],
        across: &[],
        bound: 200,
        cursor: &[],
    },
    |row| {
        Ok(MessageApp {
            ordinal: row.get("ordinal")?,
            app: row.get("app")?,
        })
    },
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
        sql: "SELECT c.thread_id, c.ordinal, c.position, c.entity_id, c.qualifier, \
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
            desc_real("position", "last_slot"),
        ],
    },
    MessageCardRow::of,
);

pub const MESSAGE_ATTACHMENTS: Read<MessageAttachmentRow> = read(
    ReadDecl {
        name: "chat.message_attachments",
        shape: Shape::PagedList,
        sql: "SELECT a.thread_id, a.ordinal, a.position, a.form, a.label, a.entity_id, a.thumb, \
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
            desc_real("position", "last_slot"),
        ],
    },
    MessageAttachmentRow::of,
);

pub const CONCEPTS_BY_KIND: Read<ConceptRow> = read(
    ReadDecl {
        name: "chat.concepts_by_kind",
        shape: Shape::PagedList,
        sql: "SELECT c.id, c.kind, c.key, e.title \
              FROM grouping c JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL AND c.key > :after_key \
              ORDER BY c.key ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["grouping"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("key", "after_key")],
    },
    ConceptRow::of,
);

pub const READS: &[ReadDecl] = &[
    THREADS.decl,
    PINNED.decl,
    RECENT.decl,
    THREAD_BY_ID.decl,
    TRASH_COUNT.decl,
    MESSAGES.decl,
    EXCHANGE.decl,
    VERSIONS.decl,
    VERSION_GROUP.decl,
    MESSAGE_APPS.decl,
    MESSAGE_STEPS.decl,
    PROPOSAL_TURN.decl,
    MESSAGE_CARDS.decl,
    MESSAGE_ATTACHMENTS.decl,
    CONCEPTS_BY_KIND.decl,
];
