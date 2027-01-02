//! What an entity's state is: the classification of every table, and the SQL derived from it.
//!
//! [`TABLES`] is the one place that says which tables make up an entity's state; [`OMITTED`] the
//! one place that says which columns of those tables are not kept, each with its reason;
//! [`BLOB_SLOTS`] the one place that says which columns name bytes. Every other column is kept
//! automatically, read from the file's own `table_xinfo`. A test fails when a table the baseline
//! makes, a kind the model names, or a column that references `blob(hash)` is not classified here.
//!
//! THE SNAPSHOT GRAMMAR (B1, version [`SHAPE_VERSION`]): a host's state is its entity's `title` and
//! home (`parent_id`), its kind row, and the rows it OWNS (a person's contact points, an event's
//! guests and reminders, a note's assets, a Locker item's fields). Edges, links, `budget`, `rule`,
//! `occurrence` and `transfer` belong to a relationship or a series, not to one record, and are
//! outside: setting a budget writes no copy of the category's other budgets or rules.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use rusqlite::Connection;

use crate::error::Result;

/// The grammar version a `revision` is written in (`revision.shape`). A reader refuses a version
/// written by a newer grammar rather than read it as this one.
pub const SHAPE_VERSION: i64 = 1;

/// What a table is to the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The entity row: its `title` and its home (`parent_id`) are a member's state.
    Entity,
    /// A kind's own row, keyed by the entity's id (`grouping` and `activity` host several kinds).
    Host,
    /// Rows that belong to one entity, a part of its state: `via` is the column that holds the
    /// entity's id, `hosts` the kind rows they hang from. A row goes by the primary key's other
    /// columns.
    Child {
        hosts: &'static [&'static str],
        via: &'static str,
    },
    /// Not an entity's state, with the reason.
    Outside(&'static str),
}

/// A lookup table: seeded and written only by a migration rung.
const LOOKUP: Role = Role::Outside("a lookup: written only by a migration rung");

/// Every table of the vault, classified. A table not named here fails
/// `every_table_is_classified`.
pub const TABLES: &[(&str, Role)] = &{
    use crate::lookups::LOOKUP_TABLES;
    let mut tables = [("", LOOKUP); NON_LOOKUPS.len() + LOOKUP_TABLES.len()];
    let (members, lookups) = tables.split_at_mut(NON_LOOKUPS.len());
    members.copy_from_slice(NON_LOOKUPS);
    let mut i = 0;
    while i < lookups.len() {
        lookups[i].0 = LOOKUP_TABLES[i];
        i += 1;
    }
    tables
};

const NON_LOOKUPS: &[(&str, Role)] = &[
    ("entity", Role::Entity),
    // The kind rows.
    ("person", Role::Host),
    ("place", Role::Host),
    ("event", Role::Host),
    ("task", Role::Host),
    ("activity", Role::Host),
    ("reading", Role::Host),
    ("note", Role::Host),
    ("document", Role::Host),
    ("photo", Role::Host),
    ("account", Role::Host),
    ("goal", Role::Host),
    ("txn", Role::Host),
    ("thread", Role::Host),
    ("locker_item", Role::Host),
    ("grouping", Role::Host),
    ("medicine", Role::Host),
    ("cycle_day", Role::Host),
    ("food_entry", Role::Host),
    ("task_filter", Role::Host),
    ("widget", Role::Host),
    // The rows a kind row owns. Order matters to a restore: a row is written after the rows it
    // points at (a reminder after the date or field it names).
    (
        "goal_entry",
        Role::Child {
            hosts: &["goal"],
            via: "goal_id",
        },
    ),
    (
        "workout_exercise",
        Role::Child {
            hosts: &["activity"],
            via: "workout_id",
        },
    ),
    (
        "medicine_plan",
        Role::Child {
            hosts: &["medicine"],
            via: "medicine_id",
        },
    ),
    (
        "medicine_dose",
        Role::Child {
            hosts: &["medicine"],
            via: "medicine_id",
        },
    ),
    (
        "contact_point",
        Role::Child {
            hosts: &["person"],
            via: "person_id",
        },
    ),
    (
        "person_date",
        Role::Child {
            hosts: &["person"],
            via: "person_id",
        },
    ),
    (
        "person_org",
        Role::Child {
            hosts: &["person"],
            via: "person_id",
        },
    ),
    (
        "event_guest",
        Role::Child {
            hosts: &["event"],
            via: "event_id",
        },
    ),
    (
        "event_attachment",
        Role::Child {
            hosts: &["event"],
            via: "event_id",
        },
    ),
    (
        "txn_split",
        Role::Child {
            hosts: &["txn"],
            via: "txn_id",
        },
    ),
    (
        "note_asset",
        Role::Child {
            hosts: &["note"],
            via: "note_id",
        },
    ),
    (
        "task_filter_pick",
        Role::Child {
            hosts: &["task_filter"],
            via: "filter_id",
        },
    ),
    (
        "task_section",
        Role::Child {
            hosts: &["grouping"],
            via: "list_id",
        },
    ),
    (
        "locker_item_field",
        Role::Child {
            hosts: &["locker_item"],
            via: "item_id",
        },
    ),
    (
        "locker_item_passkey",
        Role::Child {
            hosts: &["locker_item"],
            via: "item_id",
        },
    ),
    (
        "reminder",
        Role::Child {
            hosts: &[
                "event",
                "task",
                "document",
                "person",
                "locker_item",
                "medicine",
            ],
            via: "entity_id",
        },
    ),
    // Not an entity's state.
    (
        "birthday_alert",
        Role::Outside("the member's choice for every birthday, taken back by setting it again"),
    ),
    (
        "birthday_alert_off",
        Role::Outside("whom that choice leaves out, taken back with it"),
    ),
    (
        "birthday_snooze",
        Role::Outside("a snooze moves one alert for a while and is not an edit of the person"),
    ),
    (
        "event_alert",
        Role::Outside("the member's choice for new events, taken back by setting it again"),
    ),
    (
        "calendar_alert",
        Role::Outside(
            "the member's choice for a calendar's new events, not the calendar's own state",
        ),
    ),
    (
        "creation_place",
        Role::Outside(
            "private capture metadata: a removed location must not return with a revision",
        ),
    ),
    (
        "vault",
        Role::Outside("the vault's own row and write counter"),
    ),
    (
        "pdf_signature",
        Role::Outside("one sealed drawing per vault with a guarded inverse of its own"),
    ),
    (
        "edge",
        Role::Outside(
            "B1: a relation between two records is neither one's snapshot; it has its own verbs and Undo",
        ),
    ),
    (
        "mention",
        Role::Outside("rebuilt from the note's words on every save"),
    ),
    (
        "mention_match",
        Role::Outside(
            "the member's picks for a `[[title]]`, kept so an Undo or a restore compiles back to them",
        ),
    ),
    (
        "transfer",
        Role::Outside("B1: a transfer pairs two lines and belongs to neither"),
    ),
    (
        "txn_match_dismissal",
        Role::Outside("B1: a dismissed match names two lines and belongs to neither"),
    ),
    (
        "money_repeat",
        Role::Outside("An account's repeats have their own edits"),
    ),
    (
        "money_repeat_term",
        Role::Outside("A change applies to future payments"),
    ),
    (
        "money_repeat_day",
        Role::Outside("A single decision survives deleting its transaction"),
    ),
    (
        "budget",
        Role::Outside("B1: a budget is not part of its category's snapshot"),
    ),
    (
        "rule",
        Role::Outside("B1: a rule is not part of its category's snapshot"),
    ),
    (
        "occurrence",
        Role::Child {
            hosts: &["event"],
            via: "series_id",
        },
    ),
    (
        "blob",
        Role::Outside(
            "bytes, by hash; a version names one through `revision_blob` and copies none",
        ),
    ),
    (
        "derivative",
        Role::Outside("derived from a blob, rebuilt on demand"),
    ),
    (
        "origin",
        Role::Outside("what a phone store is, not a record"),
    ),
    (
        "source",
        Role::Outside("what the phone last said; `follow::differences` reads it"),
    ),
    (
        "source_fingerprint",
        Role::Outside("vault-keyed tombstone suppression fingerprints for purged sources"),
    ),
    ("revision", Role::Outside("the history itself")),
    (
        "revision_blob",
        Role::Outside("the history's own blob claims"),
    ),
    ("action_key", Role::Outside("the keys of acts already run")),
    ("search_owed", Role::Outside("the index file's queue")),
    (
        "measurement",
        Role::Outside("a day's total, not an edit; a correction overwrites it"),
    ),
    (
        "loan_payment",
        Role::Outside("the loan month paid by three transaction lines, undone together"),
    ),
    (
        "checkpoint",
        Role::Outside("a balance the bank stated; never edited"),
    ),
    (
        "message",
        Role::Outside("a chat's transcript is appended, never edited"),
    ),
    (
        "message_part",
        Role::Outside("a chat's transcript is appended, never edited"),
    ),
    ("locker_key", Role::Outside("custody's own bookkeeping")),
];

/// The columns of the tables above that are not kept, with the reason. Everything else is.
///
/// A host's `id` and a child's `via` column are the entity's id and are never state; they are
/// not listed.
pub const OMITTED: &[(&str, &str, &str)] = &[
    ("entity", "n", "row order"),
    ("entity", "id", "identity"),
    ("entity", "kind", "identity"),
    ("entity", "parent_kind", "identity: the home's kind"),
    ("entity", "created_at", "stamp, never edited"),
    ("entity", "updated_at", "stamp; every commit moves it"),
    (
        "entity",
        "edit_version",
        "monotonic concurrency version; every mutation moves it",
    ),
    (
        "entity",
        "deleted_at",
        "trash is not state: a trashed record is the same record",
    ),
    ("entity", "purge_at", "trash is not state"),
    ("entity", "trashed_by", "trash is not state"),
    (
        "entity",
        "starred_at",
        "A14: a star is not an edit; it stamps no revision",
    ),
    (
        "entity",
        "archived_at",
        "A14: an archive is not an edit; it stamps no revision",
    ),
    ("entity", "arrived_via", "provenance, never edited"),
    ("entity", "arrived_label", "provenance, never edited"),
    ("activity", "kind", "identity: the entity's kind"),
    ("grouping", "kind", "identity: the entity's kind"),
    // The file a photograph is does not change; an edit makes another photograph. Its motion clip
    // is named like any blob ([`BLOB_SLOTS`]).
    // An album's cover references an album member; it is not the album's own content.
    (
        "grouping",
        "cover_photo_id",
        "a view of an album member, not the album's content",
    ),
    (
        "person",
        "last_touch_at",
        "derived from touch rows for O(1) roster reads",
    ),
    (
        "note",
        "sort_title",
        "derived from title/body for single-index title sort",
    ),
    (
        "note",
        "import_key",
        "import provenance: normalized source path is not a note edit",
    ),
    (
        "reminder",
        "snoozed_until",
        "a snooze moves one alert for a while and is not an edit of the item",
    ),
    (
        "reminder",
        "snoozed_day",
        "the dose a snooze moves; not an edit of the medicine",
    ),
    (
        "task",
        "place_snoozed_until",
        "a snooze moves one alert for a while and is not an edit of the item",
    ),
    ("photo", "blob", "immutable: the file"),
    ("photo", "media_type", "immutable: the file"),
    ("photo", "form", "immutable: the file"),
    (
        "photo",
        "effective_at",
        "derived as coalesce(taken_at, created_at) for timeline sort",
    ),
    ("photo", "width", "immutable: the file"),
    ("photo", "height", "immutable: the file"),
    ("photo", "duration_s", "immutable: the file"),
    ("photo", "motion_duration_s", "immutable: the file"),
    ("photo", "exif", "immutable: the file"),
    ("photo", "burst", "immutable: the camera's"),
    ("photo", "companion_blob", "immutable: the file"),
    ("photo", "companion_media_type", "immutable: the file"),
    ("photo", "edited_from", "immutable: how it was made"),
    (
        "document",
        "original_name",
        "import provenance: raw source filename is not a document edit",
    ),
    (
        "document",
        "file_created_at",
        "file provenance: OS file creation timestamp is not a document edit",
    ),
    // A line's origin is not an edit: the one change it ever makes (a hand line confirmed as a
    // statement line) is the command's, and a restore must not undo it (the table refuses it).
    ("txn", "entered", "a line's origin is not an edit"),
    // Locker: the sealed cells are kept as the ciphertext they are, never a plaintext. What is only
    // a use of the item is not an edit.
    ("locker_item", "last_used_at", "a use is not an edit"),
    (
        "locker_item_passkey",
        "last_used_at",
        "a use is not an edit",
    ),
    (
        "locker_item_field",
        "item_type",
        "identity: mirrors locker_item.type for built-in field FK enforcement",
    ),
    (
        "locker_item_field",
        "updated_at",
        "a stamp, set by the command from the vault's clock; every save moves it",
    ),
    (
        "locker_item_passkey",
        "updated_at",
        "a stamp, set by the command from the vault's clock; every save moves it",
    ),
    (
        "task_section",
        "updated_at",
        "a stamp, set by the command from the vault's clock; every save moves it",
    ),
];

/// Where a column's bytes are named by a version (B3): not inside the state, which holds no hash,
/// but as a `revision_blob` row. One row here is all an app lane writes to keep a new blob
/// column's earlier values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobSlot {
    /// The kind row or child table that holds the column.
    pub table: &'static str,
    /// The column that references `blob(hash)`.
    pub column: &'static str,
    /// The `revision_blob.slot` it is kept under.
    pub slot: SlotName,
    /// A column of the same row kept beside the bytes as `revision_blob.media_type`, so the state
    /// holds neither.
    pub media_type: Option<&'static str>,
}

/// How a [`BlobSlot`] is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotName {
    /// One slot for the entity's one row (`avatar`).
    One(&'static str),
    /// One slot per row of a child table: `<prefix>:<the row's id column>` (`asset:<id>`).
    PerRow(&'static str),
}

/// Every column that names bytes and is part of a state. A column that references `blob(hash)` and
/// is neither here nor in [`OMITTED`] fails `every_blob_column_is_a_slot_or_omitted`.
pub const BLOB_SLOTS: &[BlobSlot] = &[
    BlobSlot {
        table: "document",
        column: "blob",
        slot: SlotName::One("blob"),
        media_type: Some("media_type"),
    },
    BlobSlot {
        table: "person",
        column: "avatar",
        slot: SlotName::One("avatar"),
        media_type: None,
    },
    BlobSlot {
        table: "photo",
        column: "motion_blob",
        slot: SlotName::One("motion"),
        media_type: None,
    },
    BlobSlot {
        table: "note_asset",
        column: "blob",
        slot: SlotName::PerRow("asset"),
        media_type: Some("media_type"),
    },
    BlobSlot {
        table: "locker_item_field",
        column: "value_blob",
        slot: SlotName::PerRow("field"),
        media_type: None,
    },
];

/// The slot of `table`'s blob column, if it is one.
#[must_use]
pub fn blob_slot(table: &str, column: &str) -> Option<&'static BlobSlot> {
    BLOB_SLOTS
        .iter()
        .find(|slot| slot.table == table && slot.column == column)
}

/// The columns whose change is NOT a change to the entity a member sees: an update that moves only
/// these neither stamps `updated_at` nor re-indexes. This is the commit triggers' own notion, apart
/// from [`OMITTED`] (what the history does not keep): an immutable or bank-stated column the
/// history leaves out is still a change to the entity when a command moves it (a purge detaching a
/// derived photo's `edited_from`, `txn.account_id` feeding the account's text).
pub const NEVER_TOUCHES: &[(&str, &str, &str)] = &[
    ("locker_item", "last_used_at", "a use is not an edit"),
    (
        "locker_item_passkey",
        "last_used_at",
        "a use is not an edit",
    ),
    (
        "event_guest",
        "starts",
        "a copy of `event.starts`, kept by triggers for a person's timeline",
    ),
];

fn never_touches(table: &str, column: &str) -> bool {
    NEVER_TOUCHES
        .iter()
        .any(|(name, never, _)| *name == table && *never == column)
}

/// Whether `table.column` holds ciphertext under the Locker key (`lk1:`): kept in a state exactly
/// as sealed, and shown nowhere but masked ([`crate::history::MASK`]). One list with the custody
/// module's, so a sealed column added there is masked here without a second edit.
#[must_use]
pub fn is_sealed(table: &str, column: &str) -> bool {
    crate::custody::locker_key::LOCKER_ENCRYPTED_COLUMNS
        .iter()
        .any(|(name, _, columns)| *name == table && columns.contains(&column))
}

/// The values kept in a cell of their own on `revision`, not inline in `state`: a note's words,
/// the one value large enough to deserve a cell (`fill_body` reads it).
pub const CONTENT: &[(&str, &str)] = &[("note", "body")];

/// One table of the state, as the file has it.
#[derive(Debug, Clone)]
pub struct Part {
    /// The table.
    pub name: &'static str,
    pub role: Role,
    /// The columns kept, in table order.
    pub columns: Vec<String>,
    /// The columns whose change moves the entity (`updated_at`, search): every live column but
    /// a host's id and the [`NEVER_TOUCHES`] ones, kept by the history or not.
    pub touch_columns: Vec<String>,
    /// The columns that name one row among the entity's rows of this table (empty for a kind row
    /// and for a child that is one row per entity).
    pub key: Vec<String>,
    /// For a column that references another table's row: the table and its column.
    pub references: BTreeMap<String, (String, String)>,
    /// Prebuilt `SELECT` of kept columns for one entity (ordered by `key` for multi-row children).
    pub(crate) select_sql: String,
    /// Prebuilt `SELECT <via> FROM <table> WHERE rowid = ?1`.
    pub(crate) via_by_rowid_sql: String,
    /// Prebuilt `SELECT <via>, <touch_columns...> FROM <table> WHERE rowid = ?1`.
    pub(crate) touch_by_rowid_sql: String,
}

impl Part {
    /// Whether the entity has at most one row here (a kind row, a one-to-one child).
    #[must_use]
    pub fn is_one(&self) -> bool {
        self.key.is_empty()
    }

    /// The column holding the entity's id.
    #[must_use]
    pub const fn via(&self) -> &'static str {
        match self.role {
            Role::Child { via, .. } => via,
            _ => "id",
        }
    }
}

/// Returns the static table name if `table` is tracked by the commit history / auto-touch engine
/// (`entity`, any [`Role::Host`] or [`Role::Child`] table, `edge`, `occurrence`, or `source`).
/// Used inside `update_hook` so no allocation happens on untracked tables.
#[must_use]
pub(crate) fn tracked_table(table: &str) -> Option<&'static str> {
    if matches!(table, "occurrence" | "source") {
        return TABLES
            .iter()
            .find(|(name, _)| *name == table)
            .map(|(name, _)| *name);
    }
    TABLES.iter().find_map(|(name, role)| {
        (*name == table && !matches!(role, Role::Outside(_))).then_some(*name)
    })
}

/// The classification applied to this file's columns.
#[derive(Debug, Clone)]
pub struct Shape {
    pub parts: Vec<Part>,
}

static SHAPE: OnceLock<Shape> = OnceLock::new();

/// The shape of the vault's tables, read from the file once per process: every file this build
/// opens has the same tables (the schema digest says so).
///
/// # Errors
/// A database error.
pub fn shape(connection: &Connection) -> Result<&'static Shape> {
    if let Some(shape) = SHAPE.get() {
        return Ok(shape);
    }
    let read = Shape::read(connection)?;
    Ok(SHAPE.get_or_init(|| read))
}

fn omitted(table: &str, column: &str) -> bool {
    OMITTED
        .iter()
        .any(|(name, omitted, _)| *name == table && *omitted == column)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Shape {
    /// Read the classified tables' columns from the file. A classified table the file does not
    /// have (an earlier rung) is left out.
    ///
    /// # Errors
    /// A database error.
    pub fn read(connection: &Connection) -> Result<Self> {
        let mut parts = Vec::new();
        for (name, role) in TABLES {
            if matches!(role, Role::Outside(_) | Role::Entity) {
                continue;
            }
            let via = match role {
                Role::Child { via, .. } => *via,
                _ => "id",
            };
            let mut statement =
                connection.prepare(&format!("PRAGMA table_xinfo({})", quoted(name)))?;
            let rows: Vec<(String, i64, i64)> = statement
                .query_map([], |row| Ok((row.get(1)?, row.get(5)?, row.get(6)?)))?
                .collect::<rusqlite::Result<_>>()?;
            if rows.is_empty() {
                continue;
            }
            // Generated columns (`kind`, `notebook_kind`, ...) are derived from kept ones.
            let live: Vec<&(String, i64, i64)> = rows.iter().filter(|row| row.2 == 0).collect();
            let columns: Vec<String> = live
                .iter()
                .map(|row| row.0.clone())
                .filter(|column| column != via && !omitted(name, column))
                .collect();
            let touch_columns: Vec<String> = live
                .iter()
                .map(|row| row.0.clone())
                .filter(|column| {
                    (column != via || matches!(role, Role::Child { .. }))
                        && !never_touches(name, column)
                })
                .collect();
            let mut keyed: Vec<&&(String, i64, i64)> = live
                .iter()
                .filter(|row| row.1 > 0 && row.0 != via)
                .collect();
            keyed.sort_by_key(|row| row.1);
            let key: Vec<String> = keyed.into_iter().map(|row| row.0.clone()).collect();
            let mut references = BTreeMap::new();
            let mut fks =
                connection.prepare(&format!("PRAGMA foreign_key_list({})", quoted(name)))?;
            for row in fks.query_map([], |row| {
                Ok((
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(4)?,
                ))
            })? {
                let (from, table, to) = row?;
                references.insert(from, (table, to));
            }
            let qtable = quoted(name);
            let qvia = quoted(via);
            let select_cols = if columns.is_empty() {
                "1".to_owned()
            } else {
                columns
                    .iter()
                    .map(|c| quoted(c))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let select_sql = if key.is_empty() {
                format!("SELECT {select_cols} FROM {qtable} WHERE {qvia} = ?1")
            } else {
                let order = key.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(", ");
                format!("SELECT {select_cols} FROM {qtable} WHERE {qvia} = ?1 ORDER BY {order}")
            };
            let via_by_rowid_sql = format!("SELECT {qvia} FROM {qtable} WHERE rowid = ?1");
            let touch_by_rowid_sql = if touch_columns.is_empty() {
                via_by_rowid_sql.clone()
            } else {
                let tcols = touch_columns
                    .iter()
                    .map(|c| quoted(c))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("SELECT {qvia}, {tcols} FROM {qtable} WHERE rowid = ?1")
            };
            parts.push(Part {
                name,
                role: *role,
                columns,
                touch_columns,
                key,
                references,
                select_sql,
                via_by_rowid_sql,
                touch_by_rowid_sql,
            });
        }
        Ok(Self { parts })
    }

    /// The part for a table.
    #[must_use]
    pub fn part(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.name == name)
    }

    /// The children that hang from a kind row.
    pub fn children_of<'a>(&'a self, host: &'a str) -> impl Iterator<Item = &'a Part> {
        self.parts.iter().filter(
            move |part| matches!(part.role, Role::Child { hosts, .. } if hosts.contains(&host)),
        )
    }

    /// The kind rows.
    pub fn hosts(&self) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter(|part| part.role == Role::Host)
    }

    /// The tables of the file that are not classified, for the classification test.
    ///
    /// # Errors
    /// A database error.
    pub fn unclassified(connection: &Connection) -> Result<BTreeSet<String>> {
        let mut statement = connection.prepare(
            "SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table'
                AND name NOT LIKE 'sqlite_%'",
        )?;
        let names: Vec<String> = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names
            .into_iter()
            .filter(|name| {
                !TABLES.iter().any(|(table, _)| table == name) && !crate::log::guard::is_index(name)
            })
            .collect())
    }
}
