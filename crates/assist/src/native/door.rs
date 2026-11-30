//! THE DOOR: the one way the runtime reaches a live vault (#1088, R-1088-10).
//!
//! The runtime holds no `Vault`, no connection and no file path. It reads the world
//! through [`Door::table`] (every row of one table, in the kit's paged shape) and
//! [`Door::search`]; it writes through [`Door::act`], one manifest action at a time; and it
//! asks the door for the three things only a vault can say: the next id ([`Door::mint_id`]),
//! and the clock ([`Door::now_ms`], [`Door::advance`]).
//!
//! # What an implementation must do
//!
//! * **The harness** (`centraid_nativetools::vaultio::Handle`) opens a vault file as the owner
//!   principal `nativetools`, over a settable clock and a seeded id sequence, runs the command an
//!   action names with `Vault::execute` and seals a typed Locker secret under the fixed harness
//!   key inside `act`. It fires no change feed, because nothing there listens.
//! * **The core** (`crates/core`, the phone) must write through `crate::act::act`, THE ONE WRITE
//!   a screen takes too, with an `invoke_key`: the manifest's input schema, the frozen-vault
//!   check, the change feed and the durable key all happen there, so a write the runtime makes
//!   is the write a screen makes. It must read through `VaultDoor` (`app_query.rs`), the query
//!   path a screen uses, so the runtime sees what the person sees. It must not hand the runtime
//!   a connection. It answers [`Door::locked_for`] when a write needs a Locker that is shut.
//!
//! # A SEALED VALUE IS A CHANNEL THE DOOR KEEPS CLOSED (#1135)
//!
//! The runtime never reads a sealed column and never receives a sealed value from a door: a Locker
//! row reaches it as a presence bit. A secret the member typed in chat reaches the door as typed,
//! inside the input of `locker.add_item` / `locker.edit_item`, and the door seals it before the
//! vault sees it, under the same rule on both sides of the door.
//!
//! # What the core owes park and confirm (R-1088-2, R-1088-6)
//!
//! On the phone a session runs `Writes::Park` (`crate::native::park`): the runtime plans a turn's
//! writes against a patched copy of the world and ends the turn with a pending write. During
//! planning it calls [`Door::advance`], [`Door::mint_id`], [`Door::now_ms`] and the reads, and
//! never [`Door::run`]: **nothing a card shows has touched the vault.** The writes happen only in
//! `Session::confirm`, and the core's door must make them like this:
//!
//! * [`Door::act_atomic`] applies the complete pending turn in one transaction. Each step uses
//!   `invoke_key` = `<PendingWrite::id>:<step index>`, so a retry finds its durable keys and cannot
//!   write twice. The keys and all command rows commit together; if a step refuses, every prior
//!   step and key rolls back. A door that cannot guarantee that boundary must refuse the turn.
//! * The change feed fires once, after the outer transaction commits, with the union of source
//!   tables changed by the turn. A rolled-back turn emits no change event.
//! * A step the vault refuses comes back as a [`Ran`] with `ok` false (the check id in `predicate`,
//!   the owner-facing sentence in `reason`), never an `Err`; `confirm` reports the refusing step
//!   and no writes landed.
//! * The reads (`table`) see the vault as it is NOW, through the query path a
//!   screen uses: `confirm` reads the rows its steps address again before it runs anything, and a
//!   row that changed since the turn planned is a typed `Confirmed::Stale`, nothing written. A door
//!   that served a cached world would make a stale card look fresh.
//! * [`Door::advance`] may do nothing on the phone (its clock is the device's), and [`Door::mint_id`]
//!   must be unguessable-enough to be a row id: a parked create shows the id the confirm writes.
//!
//! A refusal by the vault is a value ([`Ran::ok`] false), never an `Err`: an `Err` is a door that
//! could not answer at all.

use std::collections::BTreeMap;

use centraid_search::Target;
use serde_json::Value;

/// One column value read from SQLite through [`Door`].
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Cell {
    #[must_use]
    pub fn to_cursor_text(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Integer(value) => value.to_string(),
            Self::Real(value) => value.to_string(),
            Self::Text(value) => value.clone(),
            Self::Blob(bytes) => format!("[blob {} bytes]", bytes.len()),
        }
    }
}

/// One row read through [`Door`].
pub type Row = BTreeMap<String, Cell>;

/// Convert a vault [`RowImage`](centraid_vault::RowImage) into a door [`Row`].
#[must_use]
pub fn row_from_image(image: centraid_vault::RowImage) -> Row {
    image
        .into_iter()
        .map(|(column, value)| {
            let cell = match value {
                centraid_vault::Value::Null => Cell::Null,
                centraid_vault::Value::Integer(number) => Cell::Integer(number),
                centraid_vault::Value::Real(number) => Cell::Real(number),
                centraid_vault::Value::Text(text) => Cell::Text(text),
                centraid_vault::Value::Blob(bytes) => Cell::Blob(bytes),
            };
            (column, cell)
        })
        .collect()
}

/// A bounded registered detail used only to plan a guarded document body edit.
/// Body bytes stay out of `World` and model-visible observations. They are returned only to the
/// planner so it can build a private inverse.
#[derive(Debug, Clone)]
pub struct DocumentDetail {
    pub id: String,
    pub title: String,
    pub blob: String,
    pub media_type: String,
    pub size: i64,
    pub body_text: Option<String>,
    pub revision: i64,
}

/// What running one command produced, reduced to what the runtime reads.
///
/// A refusal is a value: `reason` is the vault's owner-facing sentence and
/// `predicate` the id of the check that failed (`folder_is_empty`,
/// `list_not_empty`, `no_busy_conflict`, ...), or `schema` for an input the
/// command's schema rejects and `authority` for a caller it does not allow.
/// The runtime classifies a refusal by that id, never by the sentence
/// (`act.rs`, `Session::refusal`).
#[derive(Debug, Clone)]
pub struct Ran {
    pub ok: bool,
    pub output: Value,
    pub reason: Option<String>,
    pub predicate: Option<String>,
    /// What takes the write back, when the act has an inverse (`ActResponse.inverse`): the card's
    /// Undo runs it through the one door every screen's Undo uses.
    pub inverse: Option<Inverse>,
}

/// One command yielded by a pure atomic confirmation plan. `key` is the same durable per-step
/// idempotency key used by an ordinary confirmed write.
#[derive(Debug, Clone)]
pub struct AtomicStep {
    pub key: String,
    pub call: Call,
    pub input: Value,
}

/// A pure step producer. Core calls `next` only while it owns the vault's atomic write boundary;
/// implementations may inspect prior results but must not call back into the Door.
pub trait AtomicPlan {
    fn next(&mut self, completed: &[Ran]) -> Option<AtomicStep>;
}

/// Why an atomic confirmation did not commit. Any failed step rolls back the whole plan, so this
/// carries no landed inverses.
#[derive(Debug, Clone)]
pub struct AtomicFailure {
    pub step: usize,
    pub ran: Option<Box<Ran>>,
    pub reason: String,
    pub locked: bool,
}

/// Results from a committed atomic turn, including the single transaction's source tables and
/// revision receipts. These receipts are captured before the transaction commits.
#[derive(Debug, Clone, Default)]
pub struct AtomicDone {
    pub runs: Vec<Ran>,
    pub tables: Vec<String>,
    pub settled_entities: Vec<centraid_vault::SettledEntity>,
}

/// What takes an executed write back: the app whose action it is, and the core's own encoded
/// `ActInverse`, carried opaque (this crate does not speak the wire; the core wrote it and the
/// screen's one Undo door reads it back). An empty one is a write the core cannot take back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inverse {
    pub app: String,
    pub wire: Vec<u8>,
}

/// WHAT A WRITE IS: the manifest action chat runs, with the command it invokes. `action` is empty
/// for the rows of `contracts/assist/verbs.json` no app declares an action for yet (`unbacked`) and
/// for the few writes the runtime makes that no action names (a list's area); those run as their
/// bare command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub app: &'static str,
    pub action: &'static str,
    pub command: &'static str,
}

impl Call {
    /// A write no manifest action names, run as its bare vault command.
    #[must_use]
    pub const fn bare(command: &'static str) -> Self {
        Self {
            app: "",
            action: "",
            command,
        }
    }
}

/// What [`Door::window`] reads: the newest (or oldest) `limit` rows of `table` under `predicate`,
/// in order of `sort` then `pk`.
#[derive(Debug, Clone, Copy)]
pub struct WindowQuery<'a> {
    pub table: &'a str,
    pub columns: &'a str,
    pub sort: &'a str,
    pub pk: &'a str,
    pub predicate: &'a str,
    pub binds: &'a [String],
    pub limit: usize,
    pub newest_first: bool,
}

/// The rows [`Door::window`] reached, and whether the table held more.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub rows: Vec<Row>,
    /// Rows older than these were left unread.
    pub more: bool,
}

/// A live vault, as the runtime sees it. See the module docs for what each implementation
/// owes. `Send` because a chat's session, which owns its door, is held by the core across the
/// calls of a turn and moves between the threads a shell calls on.
pub trait Door: Send {
    /// Every row of one table, through the kit's paged read (`PageQuery` over `table`, ordered by
    /// `sort` then `pk`). `columns` is the comma-separated list to read; a table or a column the
    /// runtime never names is never read.
    fn table(&self, table: &str, columns: &str, sort: &str, pk: &str) -> Result<Vec<Row>, String>;

    /// The rows of one table that satisfy `predicate`, through the same paged read as
    /// [`table`](Self::table). `predicate` is a `?`-placeholder fragment of the kit's statement
    /// grammar and `binds` are its text values, in order. Money's transactions are read this way,
    /// a window of recent months and a chunk of ids at a time, so the runtime never walks a
    /// ledger (#1099, R-1099-8). A door that cannot answer says so.
    fn table_where(
        &self,
        table: &str,
        columns: &str,
        sort: &str,
        pk: &str,
        predicate: &str,
        binds: &[String],
    ) -> Result<Vec<Row>, String> {
        let _ = (table, columns, sort, pk, predicate, binds);
        Err("this door reads no filtered table".to_owned())
    }

    /// The newest rows of one table under `predicate` (the oldest when `newest_first` is false), at
    /// most `limit`, in order of `sort` (then `pk`), and whether more were left behind (#1188, C3). The read is a keyset walk
    /// that stops after `limit + 1` rows: the cost is the limit, whatever the table holds. The
    /// default reads the whole filtered table and keeps the newest, which only a harness over a
    /// small vault should rely on; the phone's door overrides it.
    fn window(&self, query: &WindowQuery<'_>) -> Result<Window, String> {
        let mut rows = self.table_where(
            query.table,
            query.columns,
            query.sort,
            query.pk,
            query.predicate,
            query.binds,
        )?;
        rows.sort_by(|a, b| {
            let key = |row: &Row| (text(row, query.sort), text(row, query.pk));
            if query.newest_first {
                key(b).cmp(&key(a))
            } else {
                key(a).cmp(&key(b))
            }
        });
        let more = rows.len() > query.limit;
        rows.truncate(query.limit);
        Ok(Window { rows, more })
    }

    /// How many entities of one kind the store holds (see `Vault::count_kind`), counted by the
    /// store and never by walking its pages (#1188, C3). A door with no store to ask says so.
    fn count_kind(&self, query: &centraid_vault::page::KindCount<'_>) -> Result<u64, String> {
        let _ = query;
        Err("this door counts nothing".to_owned())
    }

    /// A full-text search over one searchable entity: the targets it found, best first. A text
    /// with no searchable word finds nothing and is not an error.
    fn search(&self, entity: &str, text: &str, limit: usize) -> Result<Vec<Target>, String>;

    /// Read one bounded, registered document detail and its revision head for a guarded body edit.
    /// Doors without this typed read fail closed; callers must not fall back to model-visible rows.
    fn document_detail(&self, id: &str) -> Result<Option<DocumentDetail>, String> {
        let _ = id;
        Err("this door cannot read a document detail".to_owned())
    }

    /// Run one action as the owner at the clock's current instant. A refusal is a value.
    fn act(&self, call: &Call, input: Value) -> Result<Ran, String>;

    /// Move the clock on, so the next write gets an instant of its own and a session's writes
    /// land in the order they were made.
    fn advance(&self);

    /// The clock's current instant, in epoch milliseconds.
    fn now_ms(&self) -> i64;

    /// The next id the vault mints, for a row the runtime names before the command that makes it.
    fn mint_id(&self) -> String;

    /// Whether `command` with `input` seals a typed secret and the Locker is shut: the confirm
    /// then answers [`Confirmed::Locked`](crate::native::park::Confirmed) before it runs a step,
    /// and the card stays waiting for the member to unlock and tap again. A door that holds no
    /// Locker session (the harness, which seals under a fixed key) is never locked.
    fn locked_for(&self, command: &str, input: &Value) -> bool {
        let _ = (command, input);
        false
    }

    /// Run one independent keyed action. Parked confirmations use [`act_atomic`](Self::act_atomic)
    /// so the complete turn shares one transaction; this method serves non-Park execution paths.
    fn act_keyed(&self, key: &str, call: &Call, input: Value) -> Result<Ran, String> {
        let _ = key;
        self.act(call, input)
    }

    /// Run a confirmed turn as one transaction. Doors that cannot guarantee rollback must refuse
    /// the operation rather than falling back to a sequence of independent commits.
    fn act_atomic(&self, _plan: &mut dyn AtomicPlan) -> Result<AtomicDone, AtomicFailure> {
        Err(AtomicFailure {
            step: 0,
            ran: None,
            reason: "this door cannot apply an atomic turn".to_owned(),
            locked: false,
        })
    }

    /// Run one action a second after the last: [`advance`](Self::advance), then
    /// [`act`](Self::act).
    fn step(&self, call: &Call, input: Value) -> Result<Ran, String> {
        self.advance();
        self.act(call, input)
    }

    /// Run an action that must succeed.
    fn must(&self, call: &Call, input: Value) -> Result<Value, String> {
        let ran = self.act(call, input.clone())?;
        if ran.ok {
            Ok(ran.output)
        } else {
            Err(format!(
                "{} refused {input}: {}",
                call.command,
                ran.reason.unwrap_or_default()
            ))
        }
    }
}

/// The text of a cell, or `None` for NULL / absent / non-text.
#[must_use]
pub fn text(row: &Row, column: &str) -> Option<String> {
    match row.get(column) {
        Some(Cell::Text(value)) => Some(value.clone()),
        Some(Cell::Integer(value)) => Some(value.to_string()),
        _ => None,
    }
}

/// The integer of a cell.
#[must_use]
pub fn int(row: &Row, column: &str) -> Option<i64> {
    match row.get(column) {
        Some(Cell::Integer(value)) => Some(*value),
        Some(Cell::Real(value)) => Some(*value as i64),
        Some(Cell::Text(value)) => value.parse().ok(),
        _ => None,
    }
}
