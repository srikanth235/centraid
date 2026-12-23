//! Locker: items whose sensitive values are sealed.

use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported};
use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, desc_id, desc_int, param, read};

use super::{Trashed, id, instant, opt_instant, trash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerItemSummary {
    pub id: String,
    pub title: String,
    pub item_type: String,
    pub compromised: bool,
    pub reprompt: bool,
    pub last_used_at: Option<String>,
    pub starred_at: Option<String>,
    pub at: String,
    pub username: Option<String>,
    pub has_code: bool,
    pub card_expiry: Option<String>,
}

impl LockerItemSummary {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            item_type: row.get("item_type")?,
            compromised: row.get::<_, i64>("compromised")? != 0,
            reprompt: row.get::<_, i64>("reprompt")? != 0,
            last_used_at: opt_instant(row, "last_used_at")?,
            starred_at: opt_instant(row, "starred_at")?,
            at: instant(row, "at")?,
            username: row.get("username")?,
            has_code: row.get::<_, i64>("has_code")? != 0,
            card_expiry: row.get("card_expiry")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerItemDetail {
    pub id: String,
    pub title: String,
    pub item_type: String,
    pub compromised: bool,
    pub reprompt: bool,
    pub last_used_at: Option<String>,
    pub starred_at: Option<String>,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl LockerItemDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            item_type: row.get("item_type")?,
            compromised: row.get::<_, i64>("compromised")? != 0,
            reprompt: row.get::<_, i64>("reprompt")? != 0,
            last_used_at: opt_instant(row, "last_used_at")?,
            starred_at: opt_instant(row, "starred_at")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            created_at: instant(row, "created_at")?,
            updated_at: instant(row, "updated_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LockerFieldMeta {
    pub id: String,
    pub item_id: String,
    pub field_key: Option<String>,
    pub kind: String,
    pub section: String,
    pub label: String,
    pub value_text: Option<String>,
    pub match_mode: Option<String>,
    pub value_set_at: Option<String>,
    pub position: f64,
}

impl LockerFieldMeta {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            item_id: id(row, "item_id")?,
            field_key: row.get("field_key")?,
            kind: row.get("kind")?,
            section: row.get("section")?,
            label: row.get("label")?,
            value_text: row.get("value_text")?,
            match_mode: row.get("match_mode")?,
            value_set_at: opt_instant(row, "value_set_at")?,
            position: row.get("position")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerPasskeyMeta {
    pub id: String,
    pub item_id: String,
    pub rp_id: String,
    pub rp_name: Option<String>,
    pub user_handle: Option<String>,
    pub user_name: Option<String>,
    pub display_name: Option<String>,
    pub sign_count: i64,
    pub created_at: String,
}

impl LockerPasskeyMeta {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            item_id: id(row, "item_id")?,
            rp_id: row.get("rp_id")?,
            rp_name: row.get("rp_name")?,
            user_handle: row.get("user_handle")?,
            user_name: row.get("user_name")?,
            display_name: row.get("display_name")?,
            sign_count: row.get("sign_count")?,
            created_at: instant(row, "created_at")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerExpiryAlert {
    pub id: String,
    pub item_id: String,
    pub field_id: String,
    pub offset_min: i64,
    pub title: String,
    pub expires_on: String,
    pub snoozed_until: Option<String>,
}

impl LockerExpiryAlert {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            item_id: id(row, "item_id")?,
            field_id: id(row, "field_id")?,
            offset_min: row.get("offset_min")?,
            title: row.get("title")?,
            expires_on: row.get("expires_on")?,
            snoozed_until: opt_instant(row, "snoozed_until")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerFieldReminder {
    pub id: String,
    pub field_id: String,
}

impl LockerFieldReminder {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            field_id: id(row, "field_id")?,
        })
    }
}

pub const ITEMS: Read<LockerItemSummary> = read(
    ReadDecl {
        name: "locker.items",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, l.type AS item_type, l.compromised, l.reprompt, l.last_used_at, \
                     e.starred_at, e.updated_at AS at, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.field_key = 'username' LIMIT 1) AS username, \
                     EXISTS (SELECT 1 FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.kind = 'otp') AS has_code, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND l.type = 'card' AND f.field_key = 'expiry' LIMIT 1) AS card_expiry \
              FROM entity e JOIN locker_item l ON l.id = e.id \
              WHERE e.kind = 'locker_item' AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["locker_item"],
        across: &["entity", "locker_item_field"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    LockerItemSummary::of,
);

/// The rows of a few items, for the search inside Locker while it is open.
pub const CARDS: Read<LockerItemSummary> = read(
    ReadDecl {
        name: "locker.cards",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id, e.title, l.type AS item_type, l.compromised, l.reprompt, l.last_used_at, \
                     e.starred_at, e.updated_at AS at, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.field_key = 'username' LIMIT 1) AS username, \
                     EXISTS (SELECT 1 FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.kind = 'otp') AS has_code, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND l.type = 'card' AND f.field_key = 'expiry' LIMIT 1) AS card_expiry \
              FROM entity e CROSS JOIN locker_item l ON l.id = e.id \
              WHERE e.id IN (:h1, :h2, :h3, :h4, :h5, :h6, :h7, :h8, :h9, :h10) \
                AND e.deleted_at IS NULL LIMIT 11",
        params: super::cards::IDS,
        reads: &["locker_item"],
        across: &["entity", "locker_item_field"],
        bound: super::cards::BATCH,
        cursor: &[],
    },
    LockerItemSummary::of,
);

pub const ITEMS_BY_TYPE: Read<LockerItemSummary> = read(
    ReadDecl {
        name: "locker.items_by_type",
        shape: Shape::PagedList,
        sql: "SELECT l.id, e.title, l.type AS item_type, l.compromised, l.reprompt, l.last_used_at, \
                     e.starred_at, e.updated_at AS at, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.field_key = 'username' LIMIT 1) AS username, \
                     EXISTS (SELECT 1 FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.kind = 'otp') AS has_code, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND l.type = 'card' AND f.field_key = 'expiry' LIMIT 1) AS card_expiry \
              FROM locker_item l INDEXED BY locker_item_by_type \
              JOIN entity e ON e.id = l.id \
              WHERE l.type = :item_type AND e.deleted_at IS NULL AND l.id < :a \
              ORDER BY l.id DESC LIMIT :n",
        params: &[param("item_type", ParamTy::Text)],
        reads: &["locker_item"],
        across: &["entity", "locker_item_field"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_id("id", "a")],
    },
    LockerItemSummary::of,
);

pub const STARRED: Read<LockerItemSummary> = read(
    ReadDecl {
        name: "locker.starred",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, l.type AS item_type, l.compromised, l.reprompt, l.last_used_at, \
                     e.starred_at, e.starred_at AS at, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.field_key = 'username' LIMIT 1) AS username, \
                     EXISTS (SELECT 1 FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.kind = 'otp') AS has_code, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND l.type = 'card' AND f.field_key = 'expiry' LIMIT 1) AS card_expiry \
              FROM entity e JOIN locker_item l ON l.id = e.id \
              WHERE e.kind = 'locker_item' AND e.starred_at IS NOT NULL \
                AND e.deleted_at IS NULL AND (e.starred_at, e.id) < (:a, :b) \
              ORDER BY e.starred_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["locker_item"],
        across: &["entity", "locker_item_field"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    LockerItemSummary::of,
);

pub const ITEM_BY_ID: Read<LockerItemDetail> = read(
    ReadDecl {
        name: "locker.item_by_id",
        shape: Shape::ByKey,
        sql: "SELECT locker_item.id, entity.title, locker_item.type AS item_type, \
                     locker_item.compromised, locker_item.reprompt, locker_item.last_used_at, entity.starred_at, \
                     entity.arrived_via, entity.arrived_label, entity.created_at, entity.updated_at \
              FROM locker_item JOIN entity ON entity.id = locker_item.id \
              WHERE locker_item.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["locker_item"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    LockerItemDetail::of,
);

// Plaintext metadata only: the authorizer denies value_sealed and value_blob to every module.
pub const FIELDS_OF_ITEM: Read<LockerFieldMeta> = read(
    ReadDecl {
        name: "locker.fields_of_item",
        shape: Shape::BoundedChild,
        sql: "SELECT f.id, f.item_id, f.field_key, f.kind, f.section, f.label, f.value_text, f.match_mode, f.value_set_at, f.position \
              FROM locker_item_field f JOIN entity e ON e.id = f.item_id \
              WHERE f.item_id = :item_id AND e.deleted_at IS NULL \
              ORDER BY f.position ASC, f.id ASC LIMIT 201",
        params: &[param("item_id", ParamTy::Id)],
        reads: &["locker_item_field"],
        across: &["entity"],
        bound: 200,
        cursor: &[],
    },
    LockerFieldMeta::of,
);

/// A trashed item's fields: what each is called, and its value only when it is not sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedField {
    pub kind: String,
    pub label: String,
    pub value: Option<String>,
}

pub const TRASHED_FIELDS: Read<TrashedField> = read(
    ReadDecl {
        name: "locker.trashed_fields",
        shape: Shape::BoundedChild,
        sql: "SELECT f.kind, f.label, f.value_text \
              FROM locker_item_field f JOIN entity e ON e.id = f.item_id \
              WHERE f.item_id = :item_id AND +e.deleted_at IS NOT NULL \
              ORDER BY f.position ASC, f.id ASC LIMIT 201",
        params: &[param("item_id", ParamTy::Id)],
        reads: &["locker_item_field"],
        across: &["entity"],
        bound: 200,
        cursor: &[],
    },
    |row| {
        Ok(TrashedField {
            kind: row.get("kind")?,
            label: row.get("label")?,
            value: row.get("value_text")?,
        })
    },
);

// Plaintext metadata only: the authorizer denies private_key to every module.
pub const PASSKEYS_OF_ITEM: Read<LockerPasskeyMeta> = read(
    ReadDecl {
        name: "locker.passkeys_of_item",
        shape: Shape::BoundedChild,
        sql: "SELECT p.id, p.item_id, p.rp_id, p.rp_name, p.user_handle, p.user_name, \
                     p.display_name, p.sign_count, p.created_at \
              FROM locker_item_passkey p JOIN entity e ON e.id = p.item_id \
              WHERE p.item_id = :item_id AND e.deleted_at IS NULL \
              ORDER BY p.id ASC LIMIT 51",
        params: &[param("item_id", ParamTy::Id)],
        reads: &["locker_item_passkey"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    LockerPasskeyMeta::of,
);

pub const EXPIRY_ALERTS: Read<LockerExpiryAlert> = read(
    ReadDecl {
        name: "locker.expiry_alerts",
        shape: Shape::BoundedChild,
        sql: "SELECT r.id, r.entity_id AS item_id, r.field_id, r.offset_min, e.title AS title, \
                     f.value_text AS expires_on, r.snoozed_until AS snoozed_until \
              FROM reminder r INDEXED BY reminder_by_kind \
              JOIN entity e ON e.id = r.entity_id \
              JOIN locker_item_field f ON f.id = r.field_id \
              WHERE r.entity_kind = 'locker_item' AND e.deleted_at IS NULL \
                AND f.value_text IS NOT NULL \
                AND (r.offset_min > 0 OR f.value_text <= :today) \
              ORDER BY r.entity_id ASC LIMIT 101",
        params: &[param("today", ParamTy::Day)],
        reads: &["locker_item_field"],
        across: &["reminder", "entity"],
        bound: 100,
        cursor: &[],
    },
    LockerExpiryAlert::of,
);

pub const FIELD_REMINDERS: Read<LockerFieldReminder> = read(
    ReadDecl {
        name: "locker.field_reminders",
        shape: Shape::BoundedChild,
        sql: "SELECT r.id, r.field_id \
              FROM reminder r INDEXED BY reminder_key \
              WHERE r.entity_id = :item_id AND ifnull(r.date_id, x'') = x'' \
                AND r.field_id IS NOT NULL \
              ORDER BY ifnull(r.field_id, x'') ASC, r.offset_min ASC LIMIT 201",
        params: &[param("item_id", ParamTy::Id)],
        reads: &["reminder"],
        across: &[],
        bound: 200,
        cursor: &[],
    },
    LockerFieldReminder::of,
);

pub const TRASH: Read<Trashed> = trash!("locker.trash", "'locker_item'");

/// Locker home's "Recently used": the three items used last.
pub const RECENTLY_USED: Read<LockerItemSummary> = read(
    ReadDecl {
        name: "locker.recently_used",
        shape: Shape::PagedList,
        sql: "SELECT l.id, e.title, l.type AS item_type, l.compromised, l.reprompt, l.last_used_at, \
                     e.starred_at, l.last_used_at AS at, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.field_key = 'username' LIMIT 1) AS username, \
                     EXISTS (SELECT 1 FROM locker_item_field f \
                       WHERE f.item_id = l.id AND f.kind = 'otp') AS has_code, \
                     (SELECT f.value_text FROM locker_item_field f \
                       WHERE f.item_id = l.id AND l.type = 'card' AND f.field_key = 'expiry' LIMIT 1) AS card_expiry \
              FROM locker_item l INDEXED BY locker_item_by_used CROSS JOIN entity e ON e.id = l.id \
              WHERE l.last_used_at IS NOT NULL AND e.deleted_at IS NULL \
                AND (l.last_used_at, l.id) < (:a, :b) \
              ORDER BY l.last_used_at DESC, l.id DESC LIMIT :n",
        params: &[],
        reads: &["locker_item"],
        across: &["entity", "locker_item_field"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    LockerItemSummary::of,
);

/// Locker home's tiles: live items, those keeping a one-time code, cards, Wi-Fi networks, and the
/// items in trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LockerCounts {
    pub all: i64,
    pub codes: i64,
    pub cards: i64,
    pub wifi: i64,
    pub trash: i64,
}

pub const COUNTS: Read<LockerCounts> = read(
    ReadDecl {
        name: "locker.counts",
        shape: Shape::Aggregate,
        sql: "SELECT \
                (SELECT count(*) FROM entity e INDEXED BY entity_by_updated \
                  WHERE e.kind = 'locker_item' AND e.deleted_at IS NULL) AS all_live, \
                (SELECT count(DISTINCT f.item_id) FROM locker_item_field f INDEXED BY field_code_items \
                  CROSS JOIN entity e ON e.id = f.item_id \
                  WHERE f.kind = 'otp' AND e.kind = 'locker_item' AND e.deleted_at IS NULL) AS codes, \
                (SELECT count(*) FROM locker_item l INDEXED BY locker_item_by_type \
                  CROSS JOIN entity e ON e.id = l.id \
                  WHERE l.type = 'card' AND e.deleted_at IS NULL) AS cards, \
                (SELECT count(*) FROM locker_item l INDEXED BY locker_item_by_type \
                  CROSS JOIN entity e ON e.id = l.id \
                  WHERE l.type = 'wifi' AND e.deleted_at IS NULL) AS wifi, \
                (SELECT count(*) FROM entity e INDEXED BY entity_by_updated \
                  WHERE e.kind = 'locker_item' AND e.deleted_at IS NOT NULL \
                    AND e.trashed_by IS NULL) AS trash",
        params: &[],
        reads: &["locker_item"],
        across: &["entity", "locker_item_field"],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(LockerCounts {
            all: row.get("all_live")?,
            codes: row.get("codes")?,
            cards: row.get("cards")?,
            wifi: row.get("wifi")?,
            trash: row.get("trash")?,
        })
    },
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerTag {
    pub id: String,
    pub title: String,
}

pub const ITEM_TAGS: Read<LockerTag> = read(
    ReadDecl {
        name: "locker.item_tags",
        shape: Shape::BoundedChild,
        sql: "SELECT c.id, e.title \
              FROM edge x JOIN grouping c ON c.id = x.to_id JOIN entity e ON e.id = c.id \
              WHERE x.from_id = :id AND x.rel = 'tagged' AND c.kind = 'tag' AND e.deleted_at IS NULL \
              ORDER BY x.to_id ASC LIMIT 51",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "grouping", "entity"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    |row| {
        Ok(LockerTag {
            id: id(row, "id")?,
            title: row.get("title")?,
        })
    },
);

pub const READS: &[ReadDecl] = &[
    ITEMS.decl,
    CARDS.decl,
    ITEMS_BY_TYPE.decl,
    STARRED.decl,
    ITEM_BY_ID.decl,
    FIELDS_OF_ITEM.decl,
    TRASHED_FIELDS.decl,
    PASSKEYS_OF_ITEM.decl,
    EXPIRY_ALERTS.decl,
    FIELD_REMINDERS.decl,
    TRASH.decl,
    COUNTS.decl,
    RECENTLY_USED.decl,
    ITEM_TAGS.decl,
];

pub const KINDS: &[KindDecl] = &[KindDecl::new(
    "locker_item",
    "locker",
    "item",
    "items",
    Trash::Listed("locker.trash"),
)
.footers(&[Footer::Linked, Footer::MentionedIn, Footer::Origin])
.exports(Export::File {
    header: "centraid.locker.v2",
    format: exported,
})
.shares(Share::Never(
    "a Locker item is never handed to the share sheet",
))];
