//! People, catch-ups, and each person's "With" page.
//!
//! Each "With" section is paged on an existing index. `:person` names the person, and cursor
//! values follow the section's declared order.

use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc_id, desc_int, param,
    read,
};

use super::{Held, Titled, Trashed, id, instant, opt_blob_hash, opt_instant, photos, trash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonSummary {
    pub id: String,
    pub title: String,
    pub role: Option<String>,
    pub org: Option<String>,
    pub starred_at: Option<String>,
    pub cadence_days: Option<i64>,
    pub form: String,
}

impl PersonSummary {
    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            role: row.get("role")?,
            org: row.get("org")?,
            starred_at: opt_instant(row, "starred_at")?,
            cadence_days: row.get("cadence_days")?,
            form: row.get("form")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonDetail {
    pub id: String,
    pub title: String,
    pub form: String,
    pub prefix: Option<String>,
    pub given: Option<String>,
    pub middle: Option<String>,
    pub family: Option<String>,
    pub suffix: Option<String>,
    pub nickname: Option<String>,
    pub role: Option<String>,
    pub department: Option<String>,
    pub org: Option<String>,
    pub met: Option<String>,
    pub notes: Option<String>,
    pub avatar: Option<String>,
    pub cadence_days: Option<i64>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub updated_at: String,
    pub last_touch_at: Option<String>,
    pub created_at: String,
}

impl PersonDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            form: row.get("form")?,
            prefix: row.get("prefix")?,
            given: row.get("given")?,
            middle: row.get("middle")?,
            family: row.get("family")?,
            suffix: row.get("suffix")?,
            nickname: row.get("nickname")?,
            role: row.get("role")?,
            department: row.get("department")?,
            org: row.get("org")?,
            met: row.get("met")?,
            notes: row.get("notes")?,
            avatar: opt_blob_hash(row, "avatar")?,
            cadence_days: row.get("cadence_days")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            updated_at: instant(row, "updated_at")?,
            last_touch_at: opt_instant(row, "last_touch_at")?,
            created_at: instant(row, "created_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContactPoint {
    pub id: String,
    pub kind: String,
    pub value: String,
    pub label: Option<String>,
    pub preferred: bool,
    pub position: f64,
}

impl ContactPoint {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            value: row.get("value")?,
            label: row.get("label")?,
            preferred: row.get::<_, i64>("preferred")? != 0,
            position: row.get("position")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonDate {
    pub id: String,
    pub kind: String,
    pub label: Option<String>,
    pub date: String,
    pub reminder_id: Option<String>,
    pub offset_min: Option<i64>,
}

impl PersonDate {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            kind: row.get("kind")?,
            label: row.get("label")?,
            date: row.get("date")?,
            reminder_id: None,
            offset_min: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonDateReminder {
    pub date_id: String,
    pub reminder_id: String,
    pub offset_min: i64,
}

impl PersonDateReminder {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            date_id: id(row, "date_id")?,
            reminder_id: id(row, "reminder_id")?,
            offset_min: row.get("offset_min")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    pub id: String,
    pub name: String,
    /// What they are to the person, or empty when nobody has said.
    pub relation: String,
    /// What the person is to them, or empty when nobody has said.
    pub back: String,
}

impl Relation {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            name: row.get("name")?,
            relation: row.get("relation")?,
            back: row.get("back")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PersonOrg {
    pub id: String,
    pub org: String,
    pub role: Option<String>,
    pub department: Option<String>,
    pub position: f64,
}

impl PersonOrg {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            org: row.get("org")?,
            role: row.get("role")?,
            department: row.get("department")?,
            position: row.get("position")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleList {
    pub id: String,
    pub title: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub held: i64,
}

impl PeopleList {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
            held: row.get("held")?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub i64);

impl Count {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self(row.get("count")?))
    }
}

macro_rules! held_by {
    ($list:literal) => {
        concat!(
            "(SELECT count(*) FROM edge x JOIN entity m ON m.id = x.to_id \
              WHERE x.from_id = ",
            $list,
            " AND x.rel = 'contains' AND m.deleted_at IS NULL) AS held "
        )
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub starts: String,
}

impl Event {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            starts: row.get("starts")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Id(pub String);

impl Id {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self(id(row, "id")?))
    }
}

const PERSON: &[crate::read::Param] = &[param("person", ParamTy::Id)];
const BY_ID_PARAM: &[crate::read::Param] = &[param("id", ParamTy::Id)];
const LIST_PARAM: &[crate::read::Param] = &[param("list", ParamTy::Id)];

/// One person in the roster window: what the roster and Touch fold (last touch, cadence, starred).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterPerson {
    pub id: String,
    pub title: String,
    pub role: Option<String>,
    pub starred_at: Option<String>,
    pub cadence_days: Option<i64>,
    pub created_at: String,
    /// The last contact: the member's logged touch, or, once the screens have folded in
    /// [`DERIVED_CONTACTS`], a newer event, payment or photograph.
    pub last_touch_at: Option<String>,
    /// What `last_touch_at` came from when it is not a logged touch: `event`, `payment` or `photo`.
    pub contact_via: Option<&'static str>,
}

impl RosterPerson {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            role: row.get("role")?,
            starred_at: opt_instant(row, "starred_at")?,
            cadence_days: row.get("cadence_days")?,
            created_at: instant(row, "created_at")?,
            last_touch_at: opt_instant(row, "last_touch_at")?,
            contact_via: None,
        })
    }
}

/// A logged touch across the whole circle, newest first, with the person it was with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentTouch {
    pub id: String,
    pub starts: String,
    pub notes: Option<String>,
    pub kind: Option<String>,
    pub person_id: String,
    pub person_name: String,
}

impl RecentTouch {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            starts: instant(row, "starts")?,
            notes: row.get("notes")?,
            kind: row.get("kind")?,
            person_id: id(row, "person_id")?,
            person_name: row.get("person_name")?,
        })
    }
}

pub const ROSTER: Read<RosterPerson> = read(
    ReadDecl {
        name: "people.roster",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT e.id AS id, e.title AS title, p.role AS role, e.starred_at AS starred_at, \
                     p.cadence_days AS cadence_days, e.created_at AS created_at, \
                     ",
            last_touch_at!("p", ":now"),
            " AS last_touch_at \
              FROM entity e INDEXED BY entity_by_title_nocase JOIN person p ON p.id = e.id \
              WHERE e.kind = 'person' AND e.deleted_at IS NULL \
                AND (e.title,e.created_at,e.id) > (:a COLLATE NOCASE,:b,:c) \
              ORDER BY e.title COLLATE NOCASE ASC, e.created_at ASC, e.id ASC LIMIT :n"
        ),
        params: &[param("now", ParamTy::Int)],
        reads: &["person", "edge", "activity"],
        across: &["entity"],
        bound: 200,
        cursor: &[
            asc("title", "a"),
            asc_int("created_at", "b"),
            asc_id("id", "c"),
        ],
    },
    RosterPerson::of,
);

/// What a person has been in besides a touch the member logged: the latest of a past event they
/// were a guest at, a payment with them, a photograph they are in and a note about them. R6 (#1219): the roster and a
/// person's page name whichever is newest as the last contact. One row per person in the roster's
/// order, so the roster's rows and these zip; each date is the source's own day or instant in
/// text or milliseconds, only ever up to now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedContact {
    pub id: String,
    pub event: Option<String>,
    pub zoned_event: Option<String>,
    pub payment: Option<String>,
    pub photo: Option<String>,
    pub note: Option<String>,
}

impl DerivedContact {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            event: row.get("event_at")?,
            zoned_event: row.get("zoned_event_at")?,
            payment: row.get("payment_on")?,
            photo: opt_instant(row, "photo_at")?,
            note: opt_instant(row, "note_at")?,
        })
    }
}

use centraid_vault::alerts::birthdays::Rule;
use centraid_vault::{contact_dates, last_touch_at};

pub const DERIVED_CONTACTS: Read<DerivedContact> = read(
    ReadDecl {
        name: "people.derived_contacts",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT e.id AS id, e.title AS title, e.created_at AS created_at, ",
            contact_dates!(),
            " FROM entity e INDEXED BY entity_by_title_nocase \
              WHERE e.kind = 'person' AND e.deleted_at IS NULL \
                AND (e.title,e.created_at,e.id) > (:a COLLATE NOCASE,:b,:c) \
              ORDER BY e.title COLLATE NOCASE ASC, e.created_at ASC, e.id ASC LIMIT :n"
        ),
        params: &[
            param("now", ParamTy::Int),
            param("now_utc", ParamTy::Text),
            param("now_text", ParamTy::Text),
            param("today", ParamTy::Day),
        ],
        reads: &["event_guest", "edge"],
        across: &["entity", "event", "txn", "photo"],
        bound: 200,
        cursor: &[
            asc("title", "a"),
            asc_int("created_at", "b"),
            asc_id("id", "c"),
        ],
    },
    DerivedContact::of,
);

pub const DERIVED_CONTACT: Read<DerivedContact> = read(
    ReadDecl {
        name: "people.derived_contact",
        shape: Shape::BoundedChild,
        sql: concat!(
            "SELECT e.id AS id, ",
            contact_dates!(),
            " FROM entity e WHERE e.id = :person AND e.kind = 'person' AND e.deleted_at IS NULL LIMIT 2"
        ),
        params: &[
            param("now", ParamTy::Int),
            param("now_utc", ParamTy::Text),
            param("now_text", ParamTy::Text),
            param("today", ParamTy::Day),
            param("person", ParamTy::Id),
        ],
        reads: &["event_guest", "edge"],
        across: &["entity", "event", "txn", "photo"],
        bound: 1,
        cursor: &[],
    },
    DerivedContact::of,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconnectCount {
    pub due: i64,
    pub next_cadence: Option<i64>,
}

// Compare every contact with the same local midnight. MAX gives 1 for a
// recent contact, 0 for older ones, and -1 only when creation is the fallback.
pub const RECONNECT_COUNT: Read<ReconnectCount> = read(
    ReadDecl {
        name: "people.reconnect_count",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT COUNT(*) AS due, \
                    (SELECT MIN(cadence_days) FROM person INDEXED BY person_by_cadence \
                      WHERE cadence_days > :cadence) AS next_cadence \
             FROM (SELECT e.created_at, ",
            last_touch_at!("p", ":now"),
            " AS last_touch_at, ",
            contact_dates!(),
            " FROM person p INDEXED BY person_by_cadence \
              CROSS JOIN entity e ON e.id = p.id \
              WHERE p.cadence_days = :cadence AND e.deleted_at IS NULL) \
             WHERE CASE MAX(IFNULL(last_touch_at >= :cutoff, -1), \
                            IFNULL(event_at >= :cutoff_day, -1), \
                            IFNULL(zoned_event_at >= :cutoff_utc, -1), \
                            IFNULL(payment_on >= :cutoff_day, -1), \
                            IFNULL(photo_at >= :cutoff, -1), \
                            IFNULL(note_at >= :cutoff, -1)) \
                     WHEN -1 THEN created_at < :cutoff \
                     WHEN 0 THEN 1 ELSE 0 END"
        ),
        params: &[
            param("now", ParamTy::Int),
            param("now_utc", ParamTy::Text),
            param("now_text", ParamTy::Text),
            param("today", ParamTy::Day),
            param("cadence", ParamTy::Int),
            param("cutoff", ParamTy::Int),
            param("cutoff_day", ParamTy::Day),
            param("cutoff_utc", ParamTy::Text),
        ],
        reads: &["person", "event_guest", "edge", "activity"],
        across: &["entity", "event", "txn", "photo"],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(ReconnectCount {
            due: row.get("due")?,
            next_cadence: row.get("next_cadence")?,
        })
    },
);

pub const RECONNECT_PEOPLE: Read<(RosterPerson, DerivedContact)> = read(
    ReadDecl {
        name: "people.reconnect_people",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT e.id AS id, e.title AS title, p.role AS role, e.starred_at AS starred_at, \
                    p.cadence_days AS cadence_days, e.created_at AS created_at, ",
            last_touch_at!("p", ":now"),
            " AS last_touch_at, ",
            contact_dates!(),
            " FROM entity e INDEXED BY entity_by_title_nocase JOIN person p ON p.id = e.id \
              WHERE e.kind = 'person' AND e.deleted_at IS NULL AND p.cadence_days > 0 \
                AND ((e.title COLLATE NOCASE),e.created_at,e.id) > (:a COLLATE NOCASE,:b,:c) \
              ORDER BY e.title COLLATE NOCASE ASC, e.created_at ASC, e.id ASC LIMIT :n"
        ),
        params: &[
            param("now", ParamTy::Int),
            param("now_utc", ParamTy::Text),
            param("now_text", ParamTy::Text),
            param("today", ParamTy::Day),
        ],
        reads: &["person", "event_guest", "edge", "activity"],
        across: &["entity", "event", "txn", "photo"],
        bound: 200,
        cursor: &[
            asc("title", "a"),
            asc_int("created_at", "b"),
            asc_id("id", "c"),
        ],
    },
    |row| Ok((RosterPerson::of(row)?, DerivedContact::of(row)?)),
);

/// Dates with a reminder on whose month-day (`MM-DD`) falls in `[:from_md, :to_md]`, for Touch's
/// Upcoming; a window across the new year is asked as two ranges.
pub const UPCOMING_DATES: Read<super::calendar::PersonDateOnDay> = read(
    ReadDecl {
        name: "people.upcoming_dates",
        shape: Shape::PagedList,
        sql: "WITH dates AS NOT MATERIALIZED ( \
              SELECT d.id, d.person_id, e.title AS person_name, d.kind, d.label, d.date, \
                     substr(d.date, -5) AS md, d.rowid AS date_row \
              FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id \
              WHERE substr(d.date, -5) <= :to_md \
                AND e.deleted_at IS NULL \
                AND (EXISTS (SELECT 1 FROM reminder r INDEXED BY reminder_key \
                             WHERE r.entity_id = d.person_id AND r.date_id = d.id) \
                     OR (d.kind = 'birthday' \
                         AND EXISTS (SELECT 1 FROM birthday_alert WHERE id = 1 AND is_on = 1) \
                         AND d.person_id IS NOT (SELECT self_id FROM vault WHERE id = 1) \
                         AND NOT EXISTS (SELECT 1 FROM birthday_alert_off o WHERE o.person_id = d.person_id))) \
              ) \
              SELECT * FROM (SELECT * FROM dates WHERE md = max(:from_md, :after_md) \
                             AND (person_id, date_row) > (:after_person, :after_row) \
                             ORDER BY person_id, date_row LIMIT :n) \
              UNION ALL \
              SELECT * FROM (SELECT * FROM dates WHERE md > max(:from_md, :after_md) \
                             ORDER BY md, person_id, date_row LIMIT :n) \
              LIMIT :n",
        params: &[
            param("from_md", ParamTy::Text),
            param("to_md", ParamTy::Text),
        ],
        reads: &["reminder", "birthday_alert", "birthday_alert_off"],
        across: &["person_date", "entity", "vault"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("md", "after_md"),
            asc_id("person_id", "after_person"),
            asc_int("date_row", "after_row"),
        ],
    },
    super::calendar::PersonDateOnDay::of,
);

/// The one choice that alerts for every birthday; no row is off.
pub const BIRTHDAY_ALERT: Read<Rule> = read(
    ReadDecl {
        name: "people.birthday_alert",
        shape: Shape::BoundedChild,
        sql: "SELECT is_on, minute, before_days FROM birthday_alert WHERE id = 1 LIMIT 2",
        params: &[],
        reads: &["birthday_alert"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(Rule {
            on: row.get("is_on")?,
            minute: row.get("minute")?,
            before_days: row.get("before_days")?,
        })
    },
);

/// Whether a person is left out of [`BIRTHDAY_ALERT`]: a row when they are.
pub const BIRTHDAY_LEFT_OUT: Read<()> = read(
    ReadDecl {
        name: "people.birthday_left_out",
        shape: Shape::BoundedChild,
        sql: "SELECT 1 FROM birthday_alert_off WHERE person_id = :person LIMIT 2",
        params: PERSON,
        reads: &["birthday_alert_off"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |_| Ok(()),
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Birthday {
    pub person_id: String,
    pub name: String,
    pub date: String,
    pub left_out: bool,
    /// A reminder set by hand, which stands in for the choice.
    pub own_reminder: bool,
}

/// Everyone's birthday whose month-day falls in `[:from_md, :to_md]`, the member's own left out.
pub const BIRTHDAYS: Read<Birthday> = read(
    ReadDecl {
        name: "people.birthdays",
        shape: Shape::PagedList,
        sql: "SELECT d.person_id, e.title AS name, d.date, substr(d.date, -5) AS md, \
                     EXISTS (SELECT 1 FROM birthday_alert_off o WHERE o.person_id = d.person_id) AS left_out, \
                     EXISTS (SELECT 1 FROM reminder r WHERE r.date_id = d.id) AS own_reminder \
              FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id \
              WHERE substr(d.date, -5) >= :from_md AND substr(d.date, -5) <= :to_md \
                AND (substr(d.date, -5), d.person_id) > (:after_md, :after_person) \
                AND d.kind = 'birthday' AND e.deleted_at IS NULL \
                AND d.person_id IS NOT (SELECT self_id FROM vault WHERE id = 1) \
              ORDER BY substr(d.date, -5) ASC, d.person_id ASC LIMIT :n",
        params: &[
            param("from_md", ParamTy::Text),
            param("to_md", ParamTy::Text),
        ],
        reads: &["birthday_alert_off", "reminder"],
        across: &["person_date", "entity", "vault"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("md", "after_md"), asc_id("person_id", "after_person")],
    },
    |row| {
        Ok(Birthday {
            person_id: id(row, "person_id")?,
            name: row.get("name")?,
            date: row.get("date")?,
            left_out: row.get("left_out")?,
            own_reminder: row.get("own_reminder")?,
        })
    },
);

/// How many people [`BIRTHDAYS`] holds in a year.
pub const BIRTHDAY_COUNT: Read<i64> = read(
    ReadDecl {
        name: "people.birthday_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS n \
              FROM person_date d INDEXED BY person_date_by_kind CROSS JOIN entity e ON e.id = d.person_id \
              WHERE d.kind = 'birthday' AND e.deleted_at IS NULL \
                AND d.person_id IS NOT (SELECT self_id FROM vault WHERE id = 1)",
        params: &[],
        reads: &["person_date"],
        across: &["entity", "vault"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("n"),
);

/// The newest touches across the circle (main's `RECENT_TOUCH_ROWS`), each with its person and
/// its kind's title.
pub const RECENT_TOUCHES: Read<RecentTouch> = read(
    ReadDecl {
        name: "people.recent_touches",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, t.starts AS starts, t.notes AS notes, k.title AS kind, \
                     x.to_id AS person_id, pe.title AS person_name \
              FROM activity t INDEXED BY activity_by_start \
              CROSS JOIN edge x ON x.from_id = t.id AND x.rel = 'with' \
              CROSS JOIN entity te ON te.id = t.id \
              CROSS JOIN entity pe ON pe.id = x.to_id \
              LEFT JOIN entity k ON k.id = t.type_id \
              WHERE t.kind = 'touch' AND (t.starts, t.id) <= (:a, :b) AND (t.starts, t.id, x.to_id) < (:a, :b, :c) \
                AND te.deleted_at IS NULL AND pe.kind = 'person' AND pe.deleted_at IS NULL \
              ORDER BY t.starts DESC, t.id DESC, x.to_id DESC LIMIT :n",
        params: &[],
        reads: &["activity", "edge"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc_int("starts", "a"),
            desc_id("id", "b"),
            desc_id("person_id", "c"),
        ],
    },
    RecentTouch::of,
);

/// One touch, once for each live person it was with.
pub const TOUCH_BY_ID: Read<RecentTouch> = read(
    ReadDecl {
        name: "people.touch_by_id",
        shape: Shape::PagedList,
        sql: "SELECT t.id AS id, t.starts AS starts, t.notes AS notes, k.title AS kind, \
                     x.to_id AS person_id, pe.title AS person_name \
              FROM activity t \
              CROSS JOIN edge x ON x.from_id = t.id AND x.rel = 'with' \
              CROSS JOIN entity te ON te.id = t.id \
              CROSS JOIN entity pe ON pe.id = x.to_id \
              LEFT JOIN entity k ON k.id = t.type_id \
              WHERE t.id = :id AND t.kind = 'touch' AND te.deleted_at IS NULL \
                AND pe.kind = 'person' AND pe.deleted_at IS NULL \
                AND x.to_id > :after_person \
              ORDER BY x.to_id LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["activity", "edge"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("person_id", "after_person")],
    },
    RecentTouch::of,
);

pub const BY_ID: Read<PersonDetail> = read(
    ReadDecl {
        name: "people.by_id",
        shape: Shape::ByKey,
        sql: concat!(
            "SELECT entity.id AS id, entity.title AS title, person.form AS form, \
                     person.prefix AS prefix, person.given AS given, person.middle AS middle, \
                     person.family AS family, person.suffix AS suffix, person.nickname AS nickname, \
                     person.role AS role, person.department AS department, person.org AS org, \
                     person.met AS met, person.notes AS notes, person.avatar AS avatar, \
                     person.cadence_days AS cadence_days, entity.starred_at AS starred_at, \
                     entity.arrived_via AS arrived_via, entity.arrived_label AS arrived_label, \
                     entity.updated_at AS updated_at, ",
            last_touch_at!("person", ":now"),
            " AS last_touch_at, \
                     entity.created_at AS created_at \
              FROM entity JOIN person ON person.id = entity.id \
              WHERE entity.id = :id AND entity.deleted_at IS NULL"
        ),
        params: &[param("id", ParamTy::Id), param("now", ParamTy::Int)],
        reads: &["person", "edge", "activity"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    PersonDetail::of,
);

pub const CONTACT_VALUE: Read<String> = read(
    ReadDecl {
        name: "people.contact_value",
        shape: Shape::ByKey,
        sql: "SELECT value FROM contact_point WHERE id = :point AND person_id = :person",
        params: &[param("point", ParamTy::Id), param("person", ParamTy::Id)],
        reads: &["contact_point"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("value"),
);

pub const CONTACT_POINTS: Read<ContactPoint> = read(
    ReadDecl {
        name: "people.contact_points",
        shape: Shape::PagedList,
        sql: "SELECT id, kind, value, label, preferred, position, normalized \
              FROM contact_point INDEXED BY contact_point_by_person \
              WHERE person_id = :person AND (kind, normalized, id) > (:a, :b, :c) \
              ORDER BY kind ASC, normalized ASC, id ASC LIMIT :n",
        params: PERSON,
        reads: &["contact_point"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("kind", "a"), asc("normalized", "b"), asc_id("id", "c")],
    },
    ContactPoint::of,
);

pub const DATES: Read<PersonDate> = read(
    ReadDecl {
        name: "people.dates",
        shape: Shape::PagedList,
        sql: "SELECT d.id AS id, d.kind AS kind, d.label AS label, d.date AS date, \
                     printf('%!.17g', d.position) AS position_key \
              FROM person_date d INDEXED BY person_date_by_person \
              WHERE d.person_id = :person \
                AND (d.position, d.id) > \
                    (coalesce(CAST(NULLIF(:a, '') AS REAL), -1e999), :b) \
              ORDER BY d.position ASC, d.id ASC LIMIT :n",
        params: PERSON,
        reads: &["person_date"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("position_key", "a"), asc_id("id", "b")],
    },
    PersonDate::of,
);

/// The person’s opt-in, independent of any birthday or anniversary alerts.
pub const CADENCE_REMINDER: Read<(String, i64)> = read(
    ReadDecl {
        name: "people.cadence_reminder",
        shape: Shape::BoundedChild,
        sql: "SELECT id, cadence_from FROM reminder INDEXED BY reminder_by_cadence \
              WHERE entity_id = :person AND cadence_from IS NOT NULL LIMIT 2",
        params: PERSON,
        reads: &["reminder"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| Ok((id(row, "id")?, row.get("cadence_from")?)),
);

pub const DATE_REMINDERS: Read<PersonDateReminder> = read(
    ReadDecl {
        name: "people.date_reminders",
        shape: Shape::PagedList,
        sql: "SELECT r.date_id AS date_id, r.id AS reminder_id, r.offset_min AS offset_min, \
                     ifnull(r.date_id, x'') AS cursor_date \
              FROM reminder r INDEXED BY reminder_key \
              WHERE r.entity_id = :person AND r.date_id IS NOT NULL AND ifnull(r.field_id, x'') = x'' \
                AND (ifnull(r.date_id, x''), r.offset_min) > (:after_date, :after_offset) \
              ORDER BY r.entity_id ASC, ifnull(r.date_id, x'') ASC, \
                       ifnull(r.field_id, x'') ASC, r.offset_min ASC LIMIT :n",
        params: PERSON,
        reads: &["reminder"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc_id("cursor_date", "after_date"),
            asc_int("offset_min", "after_offset"),
        ],
    },
    PersonDateReminder::of,
);

/// A kind of catch-up or a relation, with how many people a relation names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindRow {
    pub id: String,
    pub title: String,
    pub people: i64,
}

pub const LABELS: Read<KindRow> = read(
    ReadDecl {
        name: "people.labels",
        shape: Shape::PagedList,
        sql: "SELECT c.id, c.key, e.title, \
                     (SELECT count(*) FROM edge x JOIN entity t ON t.id = x.to_id \
                       WHERE x.label_id = c.id AND x.rel = 'related' AND t.deleted_at IS NULL \
                         AND NOT EXISTS (SELECT 1 FROM edge y WHERE y.to_id = x.to_id \
                                           AND y.rel = 'related' AND y.from_id < x.from_id \
                                           AND y.label_id = c.id)) AS people \
              FROM grouping c JOIN entity e ON e.id = c.id \
              WHERE c.kind = :kind AND e.deleted_at IS NULL AND c.key > :after_key \
                AND NOT (c.kind = 'relation' AND c.key = 'related') \
              ORDER BY c.key ASC LIMIT :n",
        params: &[param("kind", ParamTy::Text)],
        reads: &["grouping", "edge"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("key", "after_key")],
    },
    |row| {
        Ok(KindRow {
            id: id(row, "id")?,
            title: row.get("title")?,
            people: row.get("people")?,
        })
    },
);

pub const RELATIONS: Read<Relation> = read(
    ReadDecl {
        name: "people.relations",
        shape: Shape::PagedList,
        sql: "SELECT x.to_id AS id, t.title AS name, \
                     CASE WHEN c.key = 'related' THEN '' ELSE l.title END AS relation, \
                     COALESCE((SELECT bl.title FROM edge y \
                                 JOIN grouping b ON b.id = y.label_id \
                                 JOIN entity bl ON bl.id = b.id \
                                WHERE y.from_id = x.to_id AND y.rel = 'related' \
                                  AND y.to_id = x.from_id AND b.key <> 'related' LIMIT 1), '') AS back \
              FROM edge x \
              JOIN entity t ON t.id = x.to_id \
              JOIN grouping c ON c.id = x.label_id \
              JOIN entity l ON l.id = c.id \
              WHERE x.from_id = :person AND x.rel = 'related' AND t.deleted_at IS NULL \
              AND x.to_id > :after_id ORDER BY x.to_id LIMIT :n",
        params: PERSON,
        reads: &["edge", "grouping"],
        across: &["entity"],
        bound: 50,
        cursor: &[asc_id("id", "after_id")],
    },
    Relation::of,
);

pub const ORGS: Read<PersonOrg> = read(
    ReadDecl {
        name: "people.orgs",
        shape: Shape::BoundedChild,
        sql: "SELECT id, org, role, department, position \
              FROM person_org INDEXED BY person_org_by_person \
              WHERE person_id = :person \
              ORDER BY position ASC, id ASC LIMIT 51",
        params: PERSON,
        reads: &["person_org"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    PersonOrg::of,
);

pub const LISTS: Read<PeopleList> = read(
    ReadDecl {
        name: "people.lists",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT e.id AS id, e.title AS title, c.color AS color, c.icon AS icon, ",
            held_by!("e.id"),
            "FROM entity e INDEXED BY entity_by_title \
              CROSS JOIN grouping c INDEXED BY grouping_by_kind ON c.kind = 'list' AND c.id = e.id \
              WHERE e.kind = 'list' AND e.deleted_at IS NULL \
                AND (e.title, e.id) > (:after_title, :after_id) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n"
        ),
        params: &[],
        reads: &["grouping", "edge"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "after_title"), asc_id("id", "after_id")],
    },
    PeopleList::of,
);

pub const LIST_BY_ID: Read<PeopleList> = read(
    ReadDecl {
        name: "people.list_by_id",
        shape: Shape::BoundedChild,
        sql: concat!(
            "SELECT entity.id AS id, entity.title AS title, grouping.color AS color, \
                    grouping.icon AS icon, ",
            held_by!("entity.id"),
            "FROM entity CROSS JOIN grouping INDEXED BY sqlite_autoindex_grouping_1 \
                ON grouping.id = entity.id \
              WHERE entity.id = :id AND entity.kind = 'list' AND entity.deleted_at IS NULL \
              LIMIT 2"
        ),
        params: BY_ID_PARAM,
        reads: &["grouping", "edge"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    PeopleList::of,
);

pub const LIST_MEMBERS: Read<PersonSummary> = read(
    ReadDecl {
        name: "people.list_members",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id, e.title AS title, p.role AS role, p.org AS org, \
                     e.starred_at AS starred_at, p.cadence_days AS cadence_days, p.form AS form \
              FROM edge x \
              JOIN entity e ON e.id = x.to_id \
              JOIN person p ON p.id = e.id \
              WHERE x.from_id = :list AND x.rel = 'contains' AND e.deleted_at IS NULL \
                AND x.to_id > :after_id \
              ORDER BY x.to_id ASC LIMIT :n",
        params: LIST_PARAM,
        reads: &["edge", "person"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    PersonSummary::of,
);

/// Someone a picker offers, with one number or address that tells two of one name apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub id: String,
    pub title: String,
    pub reach: Option<String>,
}

impl Pick {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            reach: row.get("reach")?,
        })
    }
}

macro_rules! pick {
    ($index:literal, $rest:literal) => {
        concat!(
            "SELECT e.id, e.title, e.created_at, COALESCE( \
                (SELECT c.value FROM contact_point c WHERE c.person_id = e.id AND c.kind = 'phone' LIMIT 1), \
                (SELECT c.value FROM contact_point c WHERE c.person_id = e.id AND c.kind = 'email' LIMIT 1), \
                (SELECT c.value FROM contact_point c WHERE c.person_id = e.id LIMIT 1)) AS reach \
              FROM entity e ",
            $index,
            " WHERE e.kind = 'person' AND e.deleted_at IS NULL ",
            $rest
        )
    };
}

/// Everyone a picker offers, by name.
pub const PICKS: Read<Pick> = read(
    ReadDecl {
        name: "people.picks",
        shape: Shape::PagedList,
        sql: pick!(
            "INDEXED BY entity_by_title_nocase",
            "AND ((e.title COLLATE NOCASE),e.created_at,e.id) > (:a COLLATE NOCASE,:b,:c) \
              ORDER BY e.title COLLATE NOCASE ASC, e.created_at ASC, e.id ASC LIMIT :n"
        ),
        params: &[],
        reads: &["entity", "contact_point"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("title", "a"),
            asc_int("created_at", "b"),
            asc_id("id", "c"),
        ],
    },
    Pick::of,
);

/// A few chosen people as [`PICKS`] shows them.
pub const PICKS_OF: Read<Pick> = read(
    ReadDecl {
        name: "people.picks_of",
        shape: Shape::BoundedChild,
        sql: pick!(
            "",
            "AND e.id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) LIMIT 11"
        ),
        params: super::cards::IDS,
        reads: &["entity", "contact_point"],
        across: &[],
        bound: super::cards::BATCH,
        cursor: &[],
    },
    Pick::of,
);

/// Two people of one name, who may be one person twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Double {
    /// Who was here first.
    pub held: String,
    pub twin: String,
    pub title: String,
}

/// Pairs of one name. The member's own card is left out: it is never merged away.
pub const DOUBLES: Read<Double> = read(
    ReadDecl {
        name: "people.doubles",
        shape: Shape::PagedList,
        sql: "SELECT a.id AS held, b.id AS twin, a.title AS title, \
                     a.created_at AS held_at, a.n AS held_row, b.created_at AS twin_at \
              FROM entity a INDEXED BY entity_by_title_nocase \
              CROSS JOIN entity b INDEXED BY entity_by_title_nocase \
                ON b.kind = 'person' AND b.title = a.title COLLATE NOCASE \
               AND (b.created_at, b.id) > (a.created_at, a.id) AND b.deleted_at IS NULL \
              WHERE a.kind = 'person' AND a.deleted_at IS NULL AND a.title <> '' \
                AND (a.title, a.created_at, a.id, a.n, b.created_at, b.id) \
                  > (:after_title COLLATE NOCASE, :after_at, :after_id, :after_row, :twin_at, :twin_id) \
                AND NOT EXISTS (SELECT 1 FROM vault v WHERE v.id = 1 AND v.self_id IN (a.id, b.id)) \
              ORDER BY a.title COLLATE NOCASE, a.created_at, a.id, a.n, b.created_at, b.id LIMIT :n",
        params: &[],
        reads: &["entity", "vault"],
        across: &[],
        bound: 50,
        cursor: &[
            asc("title", "after_title"),
            asc_int("held_at", "after_at"),
            asc_id("held", "after_id"),
            asc_int("held_row", "after_row"),
            asc_int("twin_at", "twin_at"),
            asc_id("twin", "twin_id"),
        ],
    },
    |row| {
        Ok(Double {
            held: id(row, "held")?,
            twin: id(row, "twin")?,
            title: row.get("title")?,
        })
    },
);

/// The people last starred, whom a picker puts first.
pub const LAST_STARRED: Read<Id> = read(
    ReadDecl {
        name: "people.last_starred",
        shape: Shape::BoundedChild,
        sql: "SELECT id FROM entity INDEXED BY entity_starred \
              WHERE kind = 'person' AND starred_at IS NOT NULL AND deleted_at IS NULL \
              ORDER BY starred_at DESC, id DESC LIMIT 6",
        params: &[],
        reads: &["entity"],
        across: &[],
        bound: 5,
        cursor: &[],
    },
    Id::of,
);

/// Others who can be reached where `:person` can: likely the same person twice.
/// The pictures of up to [`photos::TILES_AT_ONCE`] people, by the person's id: the file's hash.
pub const AVATARS: Read<(String, Option<String>)> = read(
    ReadDecl {
        name: "people.avatars",
        sql: concat!(
            "SELECT id, avatar FROM person WHERE id IN (",
            photos::requested_ids!(),
            ") AND avatar IS NOT NULL LIMIT 51"
        ),
        reads: &["person"],
        ..photos::TILES.decl
    },
    |row| Ok((id(row, "id")?, opt_blob_hash(row, "avatar")?)),
);

/// The photos, not videos, of a person: the ones they are marked in, and the ones linked by hand.
macro_rules! their_pictures {
    ($past_seen:literal, $past_linked:literal) => {
        concat!(
            "SELECT x.from_id AS id FROM edge x INDEXED BY edge_reverse CROSS JOIN photo p ON p.id = x.from_id \
              CROSS JOIN entity e ON e.id = p.id \
              WHERE x.to_id = :person AND x.rel = 'depicts'",
            $past_seen,
            " AND p.form = 'photo' AND e.deleted_at IS NULL AND e.parent_id IS NULL \
             UNION ALL \
             SELECT l.to_id AS id FROM edge l CROSS JOIN photo p ON p.id = l.to_id \
              CROSS JOIN entity e ON e.id = p.id \
              WHERE l.from_id = :person AND l.rel = 'linked'",
            $past_linked,
            " AND p.form = 'photo' AND e.deleted_at IS NULL AND e.parent_id IS NULL \
              AND NOT EXISTS (SELECT 1 FROM edge d \
                              WHERE d.from_id = l.to_id AND d.rel = 'depicts' AND d.to_id = :person)"
        )
    };
}

pub const PICTURES: Read<Id> = read(
    ReadDecl {
        name: "people.pictures",
        shape: Shape::PagedList,
        sql: concat!(
            their_pictures!(" AND x.from_id < :after", " AND l.to_id < :after"),
            " ORDER BY id DESC LIMIT :n"
        ),
        params: PERSON,
        reads: &["edge", "photo"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "after")],
    },
    Id::of,
);

pub const PICTURES_COUNT: Read<Count> = read(
    ReadDecl {
        name: "people.pictures_count",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT count(*) AS count FROM (",
            their_pictures!("", ""),
            ")"
        ),
        params: PERSON,
        reads: &["edge", "photo"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

pub const SAME_REACH: Read<Id> = read(
    ReadDecl {
        name: "people.same_reach",
        shape: Shape::BoundedChild,
        sql: "SELECT o.person_id AS id \
              FROM contact_point m CROSS JOIN contact_point o INDEXED BY contact_point_by_value \
                ON o.kind = m.kind AND o.normalized = m.normalized AND o.person_id <> m.person_id \
              CROSS JOIN entity e ON e.id = o.person_id AND e.deleted_at IS NULL \
              WHERE m.person_id = :person AND m.kind IN ('phone', 'email') LIMIT 11",
        params: PERSON,
        reads: &["contact_point", "entity"],
        across: &[],
        bound: 10,
        cursor: &[],
    },
    Id::of,
);

pub const LINKED: Read<Id> = read(
    ReadDecl {
        name: "people.linked",
        shape: Shape::BoundedChild,
        sql: "SELECT x.to_id AS id FROM edge x \
              WHERE x.from_id = :person AND x.rel = 'linked' \
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = x.to_id AND e.deleted_at IS NULL) \
              ORDER BY x.to_id LIMIT 51",
        params: PERSON,
        reads: &["edge"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    Id::of,
);

pub const REVISIONS_COUNT: Read<Count> = read(
    ReadDecl {
        name: "people.revisions_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM revision WHERE entity_id = :person",
        params: PERSON,
        reads: &["revision"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

pub const SELF_ID: Read<Id> = read(
    ReadDecl {
        name: "people.self_id",
        shape: Shape::ByKey,
        sql: "SELECT self_id AS id FROM vault WHERE id = 1",
        params: &[],
        reads: &["vault"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    Id::of,
);

pub const EVENTS: Read<Event> = read(
    ReadDecl {
        name: "people.with_events",
        shape: Shape::PagedList,
        sql: "SELECT ev.id AS id, e.title AS title, ev.starts AS starts \
              FROM event_guest g JOIN event ev ON ev.id = g.event_id JOIN entity e ON e.id = ev.id \
              WHERE g.person_id = :person AND e.deleted_at IS NULL \
                AND g.event_id < :after_id \
              ORDER BY g.event_id DESC LIMIT :n",
        params: PERSON,
        reads: &["event_guest"],
        across: &["event", "entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "after_id")],
    },
    Event::of,
);

macro_rules! by_edge {
    ($name:literal, $rel:literal, $extra:literal) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::PagedList,
                sql: concat!(
                    "SELECT e.id AS id, e.title AS title FROM edge x JOIN entity e ON e.id = x.from_id \
                     WHERE x.to_id = :person AND x.rel = '",
                    $rel,
                    "' AND e.deleted_at IS NULL",
                    $extra,
                    " AND x.from_id < :after ORDER BY x.from_id DESC LIMIT :n"
                ),
                params: PERSON,
                reads: &["edge"],
                across: &["entity"],
                bound: DEFAULT_PAGE,
                cursor: &[desc_id("id", "after")],
            },
            Titled::of,
        )
    };
}

pub const PAYMENTS: Read<Titled> = by_edge!(
    "people.with_payments",
    "with",
    " AND e.kind = 'transaction'"
);
pub const WORKOUTS: Read<Titled> =
    by_edge!("people.with_workouts", "with", " AND e.kind = 'workout'");
pub const CATCH_UPS: Read<Titled> =
    by_edge!("people.with_catch_ups", "with", " AND e.kind = 'touch'");
pub const PHOTOS: Read<Titled> =
    by_edge!("people.with_photos", "depicts", " AND e.parent_id IS NULL");
pub const DOCS: Read<Titled> = by_edge!(
    "people.with_docs",
    "about",
    " AND e.kind = 'document' AND (e.parent_id IS NULL OR e.parent_kind = 'folder')"
);

pub const NOTES: Read<Titled> = read(
    ReadDecl {
        name: "people.with_notes",
        shape: Shape::PagedList,
        sql: "SELECT x.source_id AS id,e.title AS title FROM mention_match x INDEXED BY match_by_target CROSS JOIN mention m ON x.token_id=m.token_id \
              CROSS JOIN entity e ON e.id=x.source_id \
              WHERE x.target_id=:person AND m.token_index IS NOT NULL AND x.source_id < :after AND e.deleted_at IS NULL \
              AND x.token_id=(SELECT v.token_id FROM mention_match v INDEXED BY match_by_target CROSS JOIN mention mm ON mm.token_id=v.token_id WHERE v.target_id=:person AND v.source_id=x.source_id AND mm.token_index IS NOT NULL ORDER BY v.token_id LIMIT 1) \
              UNION ALL \
              SELECT a.from_id AS id,e.title AS title FROM edge a INDEXED BY edge_reverse \
              CROSS JOIN entity e ON e.id=a.from_id \
              WHERE a.to_id=:person AND a.rel='about' AND a.from_id<:after AND e.kind='note' AND e.deleted_at IS NULL \
              AND NOT EXISTS (SELECT 1 FROM mention_match x INDEXED BY match_by_target CROSS JOIN mention m ON x.token_id=m.token_id WHERE x.target_id=:person AND m.token_index IS NOT NULL AND x.source_id=a.from_id) \
              ORDER BY id DESC LIMIT :n",
        params: PERSON,
        reads: &["mention", "mention_match", "edge"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "after")],
    },
    Titled::of,
);

fn touches(row: &Row<'_>) -> rusqlite::Result<Held> {
    Ok(Held {
        kind: "touch".to_owned(),
        count: row.get("count")?,
    })
}

pub const TOUCHES_HELD: Read<Held> = read(
    ReadDecl {
        name: "people.touches_held",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM edge e JOIN entity f ON f.id = e.from_id \
              WHERE e.to_id = :person AND e.rel IN ('about', 'with') \
                AND f.kind = 'touch' AND f.deleted_at IS NULL \
                AND NOT EXISTS (SELECT 1 FROM edge o WHERE o.from_id = e.from_id \
                                  AND o.rel IN ('about', 'with') AND o.to_id <> :person)",
        params: PERSON,
        reads: &["edge"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    touches,
);

pub const TRASH: Read<Trashed> = trash!("people.trash", "'person', 'touch', 'list'");

pub const READS: &[ReadDecl] = &[
    ROSTER.decl,
    DERIVED_CONTACTS.decl,
    DERIVED_CONTACT.decl,
    RECONNECT_COUNT.decl,
    RECONNECT_PEOPLE.decl,
    UPCOMING_DATES.decl,
    BIRTHDAY_ALERT.decl,
    BIRTHDAY_LEFT_OUT.decl,
    BIRTHDAYS.decl,
    BIRTHDAY_COUNT.decl,
    RECENT_TOUCHES.decl,
    TOUCH_BY_ID.decl,
    BY_ID.decl,
    CONTACT_POINTS.decl,
    CONTACT_VALUE.decl,
    DATES.decl,
    DATE_REMINDERS.decl,
    CADENCE_REMINDER.decl,
    RELATIONS.decl,
    ORGS.decl,
    LISTS.decl,
    LIST_BY_ID.decl,
    LIST_MEMBERS.decl,
    PICKS.decl,
    PICKS_OF.decl,
    LAST_STARRED.decl,
    AVATARS.decl,
    PICTURES.decl,
    PICTURES_COUNT.decl,
    SAME_REACH.decl,
    DOUBLES.decl,
    LABELS.decl,
    LINKED.decl,
    REVISIONS_COUNT.decl,
    SELF_ID.decl,
    EVENTS.decl,
    PAYMENTS.decl,
    WORKOUTS.decl,
    CATCH_UPS.decl,
    PHOTOS.decl,
    DOCS.decl,
    NOTES.decl,
    TOUCHES_HELD.decl,
    TRASH.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        centraid_vault::model::Kind::Person,
        "people",
        "person",
        "people",
        Trash::Listed("people.trash"),
    )
    .takes_captures()
    .holds(
        &["touch", "photo", "document"],
        &["entity.held_counts", "people.touches_held"],
    )
    .footers(&[
        Footer::Attachments,
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
        Footer::Says,
    ])
    .exports(Export::File {
        header: "centraid.people.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        centraid_vault::model::Kind::Touch,
        "people",
        "catch-up",
        "catch-ups",
        Trash::Listed("people.trash"),
    )
    .footers(&[Footer::Linked, Footer::MentionedIn])
    .shares(Share::Payload(plain)),
    KindDecl::new(
        centraid_vault::model::Kind::List,
        "people",
        "list",
        "lists",
        Trash::Listed("people.trash"),
    ),
    KindDecl::new(
        centraid_vault::model::Kind::TouchKind,
        "people",
        "catch-up type",
        "catch-up types",
        Trash::Purged("a type is purged outright; a catch-up cannot sit on one that is gone"),
    ),
    KindDecl::new(
        centraid_vault::model::Kind::Relation,
        "people",
        "relationship",
        "relationships",
        Trash::Purged("a relationship is purged outright; the people it joined stay"),
    ),
];
