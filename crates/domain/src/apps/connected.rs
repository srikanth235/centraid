//! What an item's page is connected to: what the member linked, and what the vault noticed around it.

use rusqlite::Row;

use crate::read::{
    DEFAULT_PAGE, Param, ParamTy, Read, ReadDecl, Shape, asc_id, desc_id, param, read,
};

use super::{id, instant, opt_id};

/// The most people one item shares with what is around it.
pub const PEOPLE: usize = 3;
/// The most items whose words are tried for an item's exact name.
pub const NAMED: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// The first person a touch was with, whose page it opens on.
    pub who: Option<String>,
    pub who_id: Option<String>,
}

impl Connection {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            who: row.get("who")?,
            who_id: opt_id(row, "who_id")?,
        })
    }
}

macro_rules! shown {
    ($item:literal) => {
        concat!(
            "CASE WHEN ",
            $item,
            ".title <> '' THEN ",
            $item,
            ".title \
              WHEN ",
            $item,
            ".kind = 'note' THEN \
                (SELECT ns.sort_title FROM note ns WHERE ns.id = ",
            $item,
            ".id) \
              WHEN ",
            $item,
            ".kind IN ('touch', 'workout') THEN \
                (SELECT ak.title FROM activity av JOIN entity ak ON ak.id = av.type_id \
                  WHERE av.id = ",
            $item,
            ".id) \
              ELSE '' END AS title, \
             CASE WHEN ",
            $item,
            ".kind = 'touch' THEN \
                (SELECT wp.title FROM edge we JOIN entity wp ON wp.id = we.to_id \
                  WHERE we.from_id = ",
            $item,
            ".id AND we.rel = 'with' LIMIT 1) END AS who, \
             CASE WHEN ",
            $item,
            ".kind = 'touch' THEN \
                COALESCE((SELECT wi.to_id FROM edge wi \
                  WHERE wi.from_id = ",
            $item,
            ".id AND wi.rel = 'with' AND wi.to_id = :id), \
                 (SELECT wd.to_id FROM edge wd \
                  WHERE wd.from_id = ",
            $item,
            ".id AND wd.rel = 'with' LIMIT 1)) END AS who_id"
        )
    };
}

/// The items linked by hand, one page at a time. Photos are read apart, so many of them are one row.
pub const LINKED: Read<Connection> = read(
    ReadDecl {
        name: "connected.linked",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT x.to_id AS id, e.kind AS kind, ",
            shown!("e"),
            " FROM edge x CROSS JOIN entity e ON e.id = x.to_id \
              WHERE x.from_id = :id AND x.rel = 'linked' AND x.to_id > :after_id \
                AND e.deleted_at IS NULL AND e.kind NOT IN ('photo', 'locker_item') \
              ORDER BY x.to_id LIMIT :n"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &["entity", "note", "activity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    Connection::of,
);

/// The photos linked by hand, a page at a time, newest link target first.
pub const LINKED_PHOTOS: Read<(String, String)> = read(
    ReadDecl {
        name: "connected.linked_photos",
        shape: Shape::PagedList,
        sql: "SELECT x.to_id AS id, e.title AS title FROM edge x CROSS JOIN entity e ON e.id = x.to_id \
              WHERE x.from_id = :id AND x.rel = 'linked' AND x.to_id < :before_id \
                AND e.deleted_at IS NULL AND e.kind = 'photo' \
              ORDER BY x.to_id DESC LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &["entity"],
        bound: 100,
        cursor: &[desc_id("id", "before_id")],
    },
    |row| Ok((id(row, "id")?, row.get("title")?)),
);

/// The items whose own text names this one, latest first.
pub const NAMED_IN: Read<Connection> = read(
    ReadDecl {
        name: "connected.named_in",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT m.source_id AS id, e.kind AS kind, ",
            shown!("e"),
            " FROM mention_match m INDEXED BY match_by_target \
              CROSS JOIN mention t ON t.token_id = m.token_id \
              CROSS JOIN entity e ON e.id = m.source_id \
              WHERE m.target_id = :id AND t.token_index IS NOT NULL AND e.deleted_at IS NULL \
                AND e.kind <> 'locker_item' AND m.source_id < :before_id \
              GROUP BY m.source_id ORDER BY m.source_id DESC LIMIT :n"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["mention", "mention_match"],
        across: &["entity", "note", "activity", "edge"],
        bound: 20,
        cursor: &[desc_id("id", "before_id")],
    },
    Connection::of,
);

/// The items this one's own text names, from the first of its mentions on.
pub const NAMED_HERE: Read<Connection> = read(
    ReadDecl {
        name: "connected.named_here",
        shape: Shape::BoundedChild,
        sql: concat!(
            "SELECT id, kind, title, who, who_id FROM (SELECT m.target_id AS id, e.kind AS kind, ",
            shown!("e"),
            " FROM mention t INDEXED BY sqlite_autoindex_mention_2 \
              CROSS JOIN mention_match m ON m.token_id = t.token_id \
              CROSS JOIN entity e ON e.id = m.target_id \
              WHERE t.source_id = :id AND t.token_index IS NOT NULL AND e.deleted_at IS NULL \
                AND e.kind <> 'locker_item' LIMIT 200) LIMIT 201"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["mention", "mention_match"],
        across: &["entity", "note", "activity", "edge"],
        bound: 200,
        cursor: &[],
    },
    Connection::of,
);

/// How many items are linked with this one, each counted once.
pub const COUNT: Read<u64> = read(
    ReadDecl {
        name: "connected.count",
        shape: Shape::Aggregate,
        sql: "SELECT (SELECT count(*) FROM edge x JOIN entity e ON e.id = x.to_id \
                        WHERE x.from_id = :id AND x.rel = 'linked' AND e.deleted_at IS NULL \
                          AND e.kind <> 'locker_item') \
                   + (SELECT count(*) FROM (SELECT m.source_id AS source_id \
                        FROM mention_match m INDEXED BY match_by_target \
                        CROSS JOIN mention t ON t.token_id = m.token_id \
                        CROSS JOIN entity e ON e.id = m.source_id \
                        WHERE m.target_id = :id AND t.token_index IS NOT NULL AND e.deleted_at IS NULL \
                          AND e.kind <> 'locker_item' \
                          AND NOT EXISTS (SELECT 1 FROM edge l WHERE l.from_id = :id AND l.rel = 'linked' \
                                            AND l.to_id = m.source_id) GROUP BY m.source_id)) \
                   + (SELECT count(*) FROM mention f \
                        CROSS JOIN mention_match o ON o.token_id = f.token_id \
                        CROSS JOIN entity e ON e.id = o.target_id \
                        WHERE f.source_id = :id AND f.token_index IS NOT NULL AND e.deleted_at IS NULL \
                          AND e.kind <> 'locker_item' \
                          AND NOT EXISTS (SELECT 1 FROM edge h WHERE h.from_id = :id AND h.rel = 'linked' \
                                            AND h.to_id = o.target_id) \
                          AND NOT EXISTS (SELECT 1 FROM mention_match q INDEXED BY match_by_target \
                                            CROSS JOIN mention qt ON qt.token_id = q.token_id \
                                            WHERE q.target_id = o.target_id AND q.source_id = :id \
                                              AND q.token_id < o.token_id AND qt.token_index IS NOT NULL) \
                          AND NOT EXISTS (SELECT 1 FROM mention_match n INDEXED BY match_by_target \
                                            CROSS JOIN mention nt ON nt.token_id = n.token_id \
                                            WHERE n.target_id = :id AND n.source_id = o.target_id \
                                              AND nt.token_index IS NOT NULL)) AS count",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "mention", "mention_match"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| Ok(row.get::<_, i64>("count")?.unsigned_abs()),
);

/// What an item is and the moment it happened at, when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub kind: String,
    pub title: String,
    pub place_text: Option<String>,
    /// An event's start, a payment's or a journal entry's day, a reminder's date, as written.
    pub starts: Option<String>,
    pub timing: Option<String>,
    /// A photo's capture, a workout's or a touch's start.
    pub at_ms: Option<i64>,
    pub made_at: String,
    pub owner: String,
}

pub const SUBJECT: Read<Subject> = read(
    ReadDecl {
        name: "connected.subject",
        shape: Shape::BoundedChild,
        sql: "SELECT e.kind AS kind, e.title AS title, v.location AS place_text, \
                     COALESCE(v.starts, t.posted_on, n.journal_on, k.due, k.scheduled_on) AS starts, \
                     COALESCE(v.timing, k.due_timing, 'all-day') AS timing, \
                     COALESCE(p.taken_at, a.starts) AS at_ms, e.created_at AS made_at, \
                     o.self_id AS owner \
              FROM entity e JOIN vault o ON o.id = 1 \
              LEFT JOIN event v ON v.id = e.id LEFT JOIN txn t ON t.id = e.id \
              LEFT JOIN note n ON n.id = e.id LEFT JOIN task k ON k.id = e.id \
              LEFT JOIN photo p ON p.id = e.id LEFT JOIN activity a ON a.id = e.id \
              WHERE e.id = :id AND e.deleted_at IS NULL LIMIT 2",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity"],
        across: &["event", "txn", "note", "task", "photo", "activity", "vault"],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(Subject {
            kind: row.get("kind")?,
            title: row.get("title")?,
            place_text: row.get("place_text")?,
            starts: row.get("starts")?,
            timing: row.get("timing")?,
            at_ms: row.get("at_ms")?,
            made_at: instant(row, "made_at")?,
            owner: id(row, "owner")?,
        })
    },
);

/// A person or a place an item has: what something around it can share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tie {
    pub id: String,
    pub kind: String,
    pub title: String,
}

pub const TIES: Read<Tie> = read(
    ReadDecl {
        name: "connected.ties",
        shape: Shape::BoundedChild,
        sql: "SELECT id, kind, title FROM (\
                SELECT e.id AS id, e.kind AS kind, e.title AS title \
                FROM edge x CROSS JOIN entity e ON e.id = x.to_id \
                WHERE x.from_id = :id AND x.rel IN ('with', 'depicts', 'about', 'linked') \
                  AND e.kind IN ('person', 'place') AND e.deleted_at IS NULL LIMIT 8) \
              UNION ALL SELECT id, kind, title FROM (\
                SELECT e.id AS id, e.kind AS kind, e.title AS title \
                FROM event_guest g INDEXED BY event_guest_by_event \
                CROSS JOIN entity e ON e.id = g.person_id \
                WHERE g.event_id = :id AND e.deleted_at IS NULL LIMIT 8) \
              UNION ALL SELECT id, kind, title FROM (\
                SELECT e.id AS id, e.kind AS kind, e.title AS title \
                FROM mention t CROSS JOIN mention_match m ON m.token_id = t.token_id \
                CROSS JOIN entity e ON e.id = m.target_id \
                WHERE t.source_id = :id AND t.token_index IS NOT NULL \
                  AND e.kind IN ('person', 'place') AND e.deleted_at IS NULL LIMIT 8) \
              UNION ALL SELECT e.id, e.kind, e.title FROM event v JOIN entity e ON e.id = v.place_id \
                WHERE v.id = :id AND e.deleted_at IS NULL \
              UNION ALL SELECT e.id, e.kind, e.title FROM activity a JOIN entity e ON e.id = a.place_id \
                WHERE a.id = :id AND e.deleted_at IS NULL \
              UNION ALL SELECT e.id, e.kind, e.title FROM photo p JOIN entity e ON e.id = p.place_id \
                WHERE p.id = :id AND e.deleted_at IS NULL \
              LIMIT 28",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge"],
        across: &[
            "entity",
            "event_guest",
            "mention",
            "mention_match",
            "event",
            "activity",
            "photo",
        ],
        bound: 27,
        cursor: &[],
    },
    |row| {
        Ok(Tie {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    },
);

/// Something around an item: when it happened and what it shares with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Near {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub who: Option<String>,
    pub who_id: Option<String>,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub timing: Option<String>,
    pub at_ms: Option<i64>,
    pub amount_minor: Option<i64>,
    pub currency: Option<String>,
    /// The shared person or place, when there is one.
    pub person: Option<String>,
    pub place: Option<String>,
    /// Whether the vault may hold more of this kind than were read.
    pub more: bool,
}

impl Near {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
            who: row.get("who")?,
            who_id: opt_id(row, "who_id")?,
            starts: row.get("starts")?,
            ends: row.get("ends")?,
            timing: row.get("timing")?,
            at_ms: row.get("at_ms")?,
            amount_minor: row.get("amount_minor")?,
            currency: row.get("currency")?,
            person: opt_id(row, "person")?,
            place: opt_id(row, "place")?,
            more: row.get("more")?,
        })
    }
}

macro_rules! candidates {
    ($cols:literal, $person:expr, $kinds:literal, $limit:literal, $($part:expr),+) => {
        concat!(
            "SELECT e.id AS id, e.kind AS kind, ",
            shown!("e"),
            ", ",
            $cols,
            ", ",
            $person,
            " AS person, by_place AS place, more FROM (",
            $($part),+,
            ") CROSS JOIN entity e ON e.id = hit \
              WHERE e.deleted_at IS NULL AND e.archived_at IS NULL AND e.id <> :id AND e.kind IN (",
            $kinds,
            ") AND (e.parent_kind IS NULL OR e.parent_kind IN ('calendar', 'task_list', 'notebook', 'folder')) \
              AND NOT EXISTS (SELECT 1 FROM edge l WHERE l.from_id = :id AND l.rel IN ('linked', 'attached') \
                                AND l.to_id = hit) \
              AND NOT EXISTS (SELECT 1 FROM edge o WHERE o.from_id = hit AND o.rel = 'attached' AND o.to_id = :id) \
              AND NOT EXISTS (SELECT 1 FROM mention_match i INDEXED BY match_by_target \
                                JOIN mention it ON it.token_id = i.token_id \
                                WHERE i.target_id = :id AND i.source_id = hit AND it.token_index IS NOT NULL) \
              AND NOT EXISTS (SELECT 1 FROM mention_match u INDEXED BY match_by_target \
                                JOIN mention ut ON ut.token_id = u.token_id \
                                WHERE u.target_id = hit AND u.source_id = :id AND ut.token_index IS NOT NULL) \
              LIMIT ",
            $limit
        )
    };
}

macro_rules! on_day {
    ($from:literal, $where:literal, $cols:literal, $limit:literal) => {
        concat!(
            "SELECT *, count(*) OVER () >= ",
            $limit,
            " AS more FROM (SELECT o.id AS hit, ",
            $cols,
            " FROM ",
            $from,
            " CROSS JOIN entity d ON d.id = o.id WHERE ",
            $where,
            " AND d.deleted_at IS NULL AND d.id <> :id LIMIT ",
            $limit,
            ")"
        )
    };
}

/// What else happened on one civil day, a few of each kind: an item with no moment of its own is
/// never here, whenever it was added.
pub const ON_DAY: Read<Near> = read(
    ReadDecl {
        name: "connected.on_day",
        shape: Shape::BoundedChild,
        sql: candidates!(
            "starts, ends, timing, at_ms, amount_minor, currency",
            "COALESCE((SELECT se.to_id FROM edge se WHERE se.from_id = hit \
                         AND se.rel IN ('with', 'depicts', 'about', 'linked') \
                         AND se.to_id IN (:p1, :p2, :p3) LIMIT 1), \
                      (SELECT sg.person_id FROM event_guest sg INDEXED BY event_guest_by_event \
                         WHERE sg.event_id = hit AND sg.person_id IN (:p1, :p2, :p3) LIMIT 1), \
                      (SELECT sm.target_id FROM mention_match sm INDEXED BY match_by_target \
                         WHERE sm.target_id IN (:p1, :p2, :p3) AND sm.source_id = hit LIMIT 1))",
            "'event', 'photo', 'transaction', 'workout', 'touch', 'note', 'task'",
            "201",
            on_day!(
                "txn o INDEXED BY txn_by_day",
                "o.posted_on = :day",
                "o.posted_on AS starts, NULL AS ends, 'all-day' AS timing, NULL AS at_ms, \
                 o.amount_minor AS amount_minor, \
                 (SELECT c.currency FROM account c WHERE c.id = o.account_id) AS currency, \
                 CASE WHEN :spot <> '' AND d.title = :spot COLLATE NOCASE THEN d.id END AS by_place",
                "24"
            ),
            " UNION ALL ",
            on_day!(
                "event o INDEXED BY event_by_start",
                "o.starts >= :week AND o.starts < :after AND CASE o.timing WHEN 'zoned' \
                 THEN o.starts < :to_text AND (o.starts >= :from_text OR o.ends > :from_text) \
                 WHEN 'floating' THEN o.starts < :next AND (o.starts >= :day OR o.ends > :day || 'T00:00') \
                 ELSE o.starts < :next AND (o.starts >= :day OR o.ends >= :day) END",
                "o.starts, o.ends, o.timing, NULL, NULL, NULL, \
                 CASE WHEN o.place_id = :place THEN o.place_id END",
                "16"
            ),
            " UNION ALL ",
            on_day!(
                "event o INDEXED BY event_long",
                "o.long = 1 AND o.starts < :week AND o.ends >= :day",
                "o.starts, o.ends, o.timing, NULL, NULL, NULL, \
                 CASE WHEN o.place_id = :place THEN o.place_id END",
                "4"
            ),
            " UNION ALL ",
            on_day!(
                "photo o INDEXED BY photo_by_effective",
                "o.effective_at >= :from_ms AND o.effective_at < :to_ms AND o.taken_at IS NOT NULL",
                "NULL, NULL, NULL, o.taken_at, NULL, NULL, \
                 CASE WHEN o.place_id = :place THEN o.place_id END",
                "100"
            ),
            " UNION ALL ",
            on_day!(
                "activity o INDEXED BY activity_by_start",
                "o.kind = 'workout' AND o.starts >= :from_ms AND o.starts < :to_ms",
                "NULL, NULL, NULL, o.starts, NULL, NULL, \
                 CASE WHEN o.place_id = :place THEN o.place_id END",
                "8"
            ),
            " UNION ALL ",
            on_day!(
                "activity o INDEXED BY activity_by_start",
                "o.kind = 'touch' AND o.starts >= :from_ms AND o.starts < :to_ms",
                "NULL, NULL, NULL, o.starts, NULL, NULL, \
                 CASE WHEN o.place_id = :place THEN o.place_id END",
                "16"
            ),
            " UNION ALL ",
            on_day!(
                "note o INDEXED BY note_by_journal",
                "o.journal_on = :day",
                "o.journal_on, NULL, 'all-day', NULL, NULL, NULL, NULL",
                "4"
            ),
            " UNION ALL ",
            on_day!(
                "task o INDEXED BY task_by_due",
                "o.status IN ('open', 'done') AND o.due >= :day AND o.due < :after \
                 AND CASE o.due_timing WHEN 'zoned' THEN o.due >= :from_text AND o.due < :to_text \
                          ELSE o.due < :next END",
                "o.due, NULL, o.due_timing, NULL, NULL, NULL, NULL",
                "24"
            ),
            " UNION ALL ",
            on_day!(
                "task o INDEXED BY task_by_scheduled",
                "o.scheduled_on = :day AND o.due IS NULL AND o.status IN ('open', 'done')",
                "o.scheduled_on, NULL, 'all-day', NULL, NULL, NULL, NULL",
                "4"
            )
        ),
        params: &[
            param("id", ParamTy::Id),
            param("day", ParamTy::Day),
            param("next", ParamTy::Day),
            param("week", ParamTy::Day),
            param("after", ParamTy::Day),
            param("from_ms", ParamTy::Int),
            param("to_ms", ParamTy::Int),
            param("from_text", ParamTy::Text),
            param("to_text", ParamTy::Text),
            param("p1", ParamTy::OptId),
            param("p2", ParamTy::OptId),
            param("p3", ParamTy::OptId),
            param("place", ParamTy::OptId),
            param("spot", ParamTy::Text),
        ],
        reads: &["activity", "event", "note", "photo", "task", "txn"],
        across: &[
            "account",
            "edge",
            "entity",
            "event_guest",
            "mention",
            "mention_match",
        ],
        bound: 200,
        cursor: &[],
    },
    Near::of,
);

macro_rules! by_edge {
    ($tie:literal, $rel:literal, $person:literal, $place:literal) => {
        concat!(
            "SELECT *, count(*) OVER () >= 24 AS more FROM (SELECT x.from_id AS hit, ",
            $person,
            " AS by_person, ",
            $place,
            " AS by_place FROM edge x INDEXED BY edge_reverse WHERE x.to_id = ",
            $tie,
            " AND x.rel = '",
            $rel,
            "' ORDER BY x.from_id DESC LIMIT 24)"
        )
    };
}

macro_rules! by_words {
    ($tie:literal, $person:literal, $place:literal) => {
        concat!(
            "SELECT *, count(*) OVER () >= 24 AS more FROM (SELECT m.source_id AS hit, ",
            $person,
            " AS by_person, ",
            $place,
            " AS by_place FROM mention_match m INDEXED BY match_by_target WHERE m.target_id = ",
            $tie,
            " ORDER BY m.source_id DESC LIMIT 24)"
        )
    };
}

macro_rules! by_guest {
    ($tie:literal) => {
        concat!(
            "SELECT *, count(*) OVER () >= 24 AS more FROM (SELECT g.event_id AS hit, ",
            $tie,
            " AS by_person, NULL AS by_place FROM event_guest g INDEXED BY event_guest_by_person \
              WHERE g.person_id = ",
            $tie,
            " ORDER BY g.event_id DESC LIMIT 24)"
        )
    };
}

macro_rules! said_of {
    ($tie:literal, $person:literal, $place:literal) => {
        concat!(
            by_edge!($tie, "about", $person, $place),
            " UNION ALL ",
            by_edge!($tie, "linked", $person, $place),
            " UNION ALL ",
            by_words!($tie, $person, $place)
        )
    };
}

macro_rules! done_with {
    ($tie:literal) => {
        concat!(
            by_edge!($tie, "with", $tie, "NULL"),
            " UNION ALL ",
            by_edge!($tie, "depicts", $tie, "NULL"),
            " UNION ALL ",
            by_guest!($tie)
        )
    };
}

macro_rules! happened_at {
    ($from:literal) => {
        concat!(
            "SELECT *, count(*) OVER () >= 24 AS more FROM (SELECT o.id AS hit, NULL AS by_person, o.place_id AS by_place FROM ",
            $from,
            " WHERE o.place_id = :place LIMIT 24)"
        )
    };
}

const SHARED: &[Param] = &[
    param("id", ParamTy::Id),
    param("p1", ParamTy::OptId),
    param("p2", ParamTy::OptId),
    param("p3", ParamTy::OptId),
    param("place", ParamTy::OptId),
];

macro_rules! sharing {
    ($name:literal, $kinds:literal, $reads:expr, $across:expr, $bound:literal, $limit:literal, $($part:expr),+) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::BoundedChild,
                sql: candidates!(
                    "NULL AS starts, NULL AS ends, NULL AS timing, NULL AS at_ms, \
                     (SELECT ta.amount_minor FROM txn ta WHERE ta.id = hit) AS amount_minor, \
                     (SELECT tc.currency FROM txn tt JOIN account tc ON tc.id = tt.account_id \
                        WHERE tt.id = hit) AS currency",
                    "by_person",
                    $kinds,
                    $limit,
                    $($part),+
                ),
                params: SHARED,
                reads: $reads,
                across: $across,
                bound: $bound,
                cursor: &[],
            },
            Near::of,
        )
    };
}

/// The notes, documents and reminders with no moment of their own that share a person or the place:
/// what a dated item's page shows beside its day.
pub const UNDATED_SHARING: Read<Near> = sharing!(
    "connected.undated_sharing",
    "'note', 'document', 'task') AND NOT EXISTS (SELECT 1 FROM note j WHERE j.id = hit AND j.journal_on IS NOT NULL) \
      AND NOT EXISTS (SELECT 1 FROM task k WHERE k.id = hit AND COALESCE(k.due, k.scheduled_on) IS NOT NULL) AND e.kind IN ('note', 'document', 'task'",
    &["edge", "mention_match"],
    &[
        "account", "activity", "entity", "mention", "note", "task", "txn"
    ],
    200,
    "201",
    said_of!(":p1", ":p1", "NULL"),
    " UNION ALL ",
    said_of!(":p2", ":p2", "NULL"),
    " UNION ALL ",
    said_of!(":p3", ":p3", "NULL"),
    " UNION ALL ",
    said_of!(":place", "NULL", ":place")
);

/// Everything that shares a person or the place, latest first: what an item with no moment of its
/// own shows.
pub const SHARING: Read<Near> = sharing!(
    "connected.sharing",
    "'event', 'photo', 'transaction', 'workout', 'touch', 'note', 'document', 'task'",
    &[
        "edge",
        "event",
        "event_guest",
        "mention_match",
        "photo",
        "activity"
    ],
    &["account", "entity", "mention", "note", "txn"],
    200,
    "201",
    said_of!(":p1", ":p1", "NULL"),
    " UNION ALL ",
    done_with!(":p1"),
    " UNION ALL ",
    said_of!(":p2", ":p2", "NULL"),
    " UNION ALL ",
    done_with!(":p2"),
    " UNION ALL ",
    said_of!(":p3", ":p3", "NULL"),
    " UNION ALL ",
    done_with!(":p3"),
    " UNION ALL ",
    said_of!(":place", "NULL", ":place"),
    " UNION ALL ",
    happened_at!("event o INDEXED BY event_by_place"),
    " UNION ALL ",
    happened_at!("activity o INDEXED BY activity_by_place"),
    " UNION ALL ",
    happened_at!("photo o INDEXED BY photo_by_place")
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: String,
    pub kind: String,
    pub title: String,
}

/// Which of a few items write `title` out in a text that takes a mention, and are not joined to it.
pub const NAMING: Read<Named> = read(
    ReadDecl {
        name: "connected.naming",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id AS id, e.kind AS kind, \
                     CASE WHEN e.title <> '' THEN e.title ELSE \
                       COALESCE((SELECT s.sort_title FROM note s WHERE s.id = e.id), '') END AS title \
              FROM entity e \
              WHERE e.id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8) AND e.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM edge l WHERE l.from_id = e.id AND l.rel IN ('linked', 'attached') AND l.to_id = :id) \
                AND NOT EXISTS (SELECT 1 FROM mention_match i INDEXED BY match_by_target JOIN mention it ON it.token_id = i.token_id \
                                WHERE i.target_id = :id AND i.source_id = e.id AND it.token_index IS NOT NULL) \
                AND (EXISTS (SELECT 1 FROM note x WHERE x.id = e.id AND instr(x.body, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM event x WHERE x.id = e.id AND instr(x.description, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM task x WHERE x.id = e.id AND instr(x.description, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM activity x WHERE x.id = e.id AND instr(x.notes, :title) > 0) \
                  OR EXISTS (SELECT 1 FROM txn x WHERE x.id = e.id AND instr(x.memo, :title) > 0)) \
              LIMIT 9",
        params: &[
            param("id", ParamTy::Id),
            param("title", ParamTy::Text),
            param("h1", ParamTy::OptId),
            param("h2", ParamTy::OptId),
            param("h3", ParamTy::OptId),
            param("h4", ParamTy::OptId),
            param("h5", ParamTy::OptId),
            param("h6", ParamTy::OptId),
            param("h7", ParamTy::OptId),
            param("h8", ParamTy::OptId),
        ],
        reads: &["entity"],
        across: &[
            "note",
            "event",
            "task",
            "activity",
            "txn",
            "edge",
            "mention",
            "mention_match",
        ],
        bound: NAMED,
        cursor: &[],
    },
    |row| {
        Ok(Named {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            title: row.get("title")?,
        })
    },
);

pub const READS: &[ReadDecl] = &[
    COUNT.decl,
    LINKED.decl,
    LINKED_PHOTOS.decl,
    NAMED_HERE.decl,
    NAMED_IN.decl,
    NAMING.decl,
    ON_DAY.decl,
    SHARING.decl,
    SUBJECT.decl,
    TIES.decl,
    UNDATED_SHARING.decl,
];
