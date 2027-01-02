//! The commit pair, as a guard whose ordering cannot be forgotten (D-1020-D1-5).
//!
//! Three steps, and that is now the whole of it
//! ([#1029](https://github.com/srikanth235/centraid/issues/1029) §1):
//!
//! 1. `BEGIN IMMEDIATE` — a write lock up front, so two writers do not
//!    discover each other halfway through.
//! 2. Run the body, which writes through the connection the guard hands it.
//! 3. `COMMIT`.
//!
//! ## What the middle used to be, and why it is gone
//!
//! Between 1 and 3 the guard opened one **session** per replicated table, ran
//! the body, decoded each session's changeset still inside the transaction,
//! allocated `commit_seq = commit_seq + 1`, wrote a full row image per change
//! into `replica_log`, and rang a doorbell. Every one of those steps existed to
//! serve a SEAT: a second host applying this vault's log page by page. There is
//! no second host (#1029 §6), so the log had exactly one writer and no reader,
//! and a full second copy of every row was being written to a table nothing
//! read. `commit_seq` went with it — it was the position a seat's cursor
//! chased.
//!
//! What the sessions also produced, and what the product genuinely needs, is
//! **which tables a commit touched**, so a screen knows to re-read.
//! [`ChangeCensus`] answers that from a rusqlite `update_hook` instead: the
//! hook fires per changed row, inside the transaction, and costs a table name
//! rather than a row image. A rollback reports nothing, because the census is
//! only read on the success path.
//!
//! ## The write counter
//!
//! A commit that changed at least one row a screen reads also bumps `vault.writes` and
//! `vault.written_at`, once, before `COMMIT` and in the same transaction
//! ([#1146](https://github.com/srikanth235/centraid/issues/1146)). It is here, not in the gate, so
//! every write path counts: a command, an import, a follow, the enricher. A takeover compares the
//! counter to tell which of two copies of the vault is ahead. The bump is muted in the census: it
//! is not a change a screen re-reads, and a commit that changed nothing else is not made a change
//! by it. How far this phone read a followed store, and when, is muted the same way
//! ([`CommitTx::unnoted`]): it is no edit of the member's, so a launch that finds nothing new leaves
//! the backup up to date.
//!
//! The hook counts nothing else. A backup counts rows on its own scratch copy
//! of the file, off the request path
//! ([#1080](https://github.com/srikanth235/centraid/issues/1080)), so the
//! commit pair carries no row census.
//!
//! **Nesting is a deliberate no-op.** An inner `commit` runs its body inside
//! the outer pair: one pair is one transaction, and a nested one that opened
//! its own would be a `BEGIN` inside a `BEGIN`.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use rusqlite::hooks::Action;

use crate::error::{Result, VaultError};
use crate::file::Vault;
use crate::model::Kind;

/// The writable connection a commit body is handed.
///
/// The ONLY one in this crate's public surface. It is deliberately not
/// `Deref<Target = Connection>`: a caller that wants the connection asks for it
/// by name, which is what makes the receipt's grep meaningful.
pub struct CommitTx<'conn> {
    connection: &'conn Connection,
    producer: RefCell<String>,
    pending: &'conn RefCell<Pending>,
    census: Option<&'conn Census>,
}

/// What a commit owes the search index: the entities it changed.
///
/// Held by the [`Vault`] rather than by one [`CommitTx`], so a commit nested
/// inside another still lands its ids on the outermost one's list.
#[derive(Debug, Default)]
pub struct Pending {
    /// Every id to re-index at commit.
    reindex: BTreeSet<String>,
    /// The ids already stamped in this commit, so a second touch does not stamp
    /// `updated_at` a second time: a commit is one change.
    stamped: BTreeSet<String>,
    /// The first instant a handler stamped with (`touch`, `insert_entity`): the commit's drain
    /// stamps the entities the triggers found with the same one, so a commit is one instant.
    instant: Option<String>,
    /// The timestamp supplied to command handlers. It is separate from `instant` because fixture
    /// and maintenance commits may deliberately stamp rows with a historical value.
    command_instant: Option<String>,
    /// Blob files whose database claims were collected by a command. The files are removed only
    /// after the outermost transaction commits and a final reference check succeeds.
    released_blobs: BTreeSet<String>,
    /// The command (or other producer) the commit is for: the `cause` of the history it keeps.
    producer: String,
    /// Whether the commit is a quiet save (an editor's autosave): see [`CommitTx::set_quiet`].
    quiet: bool,
    /// Who made the commit: see [`CommitTx::set_actor`].
    actor: crate::history::Actor,
    /// Entities whose newest version was unwound by an undo, so settling skips them.
    unwound: BTreeSet<String>,
    /// The `@` picks this commit's commands carried: compiled into pinned mention rows at the door.
    pins: Vec<crate::commands::mention::StagedPin>,
}

impl Pending {
    /// What the history is told when the commit settles.
    fn settling(&self) -> crate::history::Settling {
        crate::history::Settling {
            cause: if self.producer.is_empty() {
                "unnamed".to_owned()
            } else {
                self.producer.clone()
            },
            actor: self.actor.clone(),
            quiet: self.quiet,
        }
    }
}

impl<'conn> CommitTx<'conn> {
    /// The connection this commit writes through.
    #[must_use]
    pub const fn connection(&self) -> &'conn Connection {
        self.connection
    }

    /// Reads the entities affected since the previous observation inside this transaction.
    /// The observer sees the committed pre-image and the current uncommitted writer.
    ///
    /// # Errors
    /// Propagates vault and observer errors. Only the outer transaction owns the change census.
    pub fn observe_changes(
        &self,
        vault: &Vault,
        cursor: &mut usize,
        mut observe: impl FnMut(&str, &Connection, &Connection) -> Result<()>,
    ) -> Result<()> {
        let census = self.census.ok_or_else(|| VaultError::Invariant {
            context: "change observations require the outer transaction".into(),
        })?;
        let rows = {
            let census = census.lock().map_err(|_| VaultError::Invariant {
                context: "the commit census was poisoned".into(),
            })?;
            let rows = census
                .touched_rows
                .get(*cursor..)
                .unwrap_or_default()
                .to_vec();
            *cursor = census.touched_rows.len();
            rows
        };
        let snapshot = vault.snapshot_connection()?;
        let touched = crate::history::resolve_touched(self.connection, &snapshot, &rows)?;
        for id in touched.history.union(&touched.stamp) {
            observe(id, &snapshot, self.connection)?;
        }
        Ok(())
    }

    /// The one timestamp shared by every nested command in this commit.
    ///
    /// The first caller supplies the clock value; later nested callers receive that same value.
    pub fn instant(&self, proposed: impl FnOnce() -> String) -> String {
        let mut pending = self.pending.borrow_mut();
        pending.command_instant.get_or_insert_with(proposed).clone()
    }

    /// Defer deleting a collected blob's device file until the outer transaction is durable.
    ///
    /// Invalid hashes are ignored so this cleanup path cannot be used to address arbitrary store
    /// paths. The outer commit performs a final database reference check before removal.
    pub fn defer_blob_release(&self, hash: &str) {
        if crate::blob::is_hash(hash) {
            self.pending
                .borrow_mut()
                .released_blobs
                .insert(hash.to_owned());
        }
    }

    /// Name the producer of this commit — a command name, an import, the
    /// enricher. Kept for the diagnostic line a commit writes; nothing
    /// persists it since the log rows went.
    pub fn set_producer(&self, producer: impl Into<String>) {
        let producer = producer.into();
        self.pending.borrow_mut().producer.clone_from(&producer);
        *self.producer.borrow_mut() = producer;
    }

    /// Run `write` without counting it as a change: for what the phone notes about its own work.
    pub(crate) fn unnoted<T>(&self, write: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        if let Some(census) = self.census {
            set_muted(census, true);
        }
        let written = write(self.connection);
        if let Some(census) = self.census {
            set_muted(census, false);
        }
        written
    }

    /// Mark this commit as a QUIET save: an editor's autosave, a write the screen makes with no
    /// status line and no Undo. The caller says so; the vault never infers it from the command's
    /// name. A quiet save may fold into the session of the version the same command's last quiet
    /// save wrote ([`crate::history::settle`]) instead of writing another.
    pub fn set_quiet(&self, quiet: bool) {
        self.pending.borrow_mut().quiet = quiet;
    }

    /// Say WHO made this commit (B4): the door a command came through, a follow pass for the
    /// origin it follows. It is written to every revision the commit keeps and is never inferred
    /// from the producer's name; a commit that says nothing is the member's.
    pub fn set_actor(&self, actor: crate::history::Actor) {
        self.pending.borrow_mut().actor = actor;
    }

    /// What the history will be told when this commit settles: the cause it is kept under, who
    /// made it, and whether it is a quiet save. A handler that answers the revision its save
    /// leaves asks the history with the same facts ([`crate::history::head_after`]).
    pub(crate) fn settling_as(&self) -> crate::history::Settling {
        self.pending.borrow().settling()
    }

    pub(crate) fn mark_unwound(&self, id: &str) {
        self.pending.borrow_mut().unwound.insert(id.to_owned());
    }

    /// Stamp an entity as changed: `updated_at`, and a place on the
    /// list the search index is rebuilt from at commit. Once per commit per
    /// entity; a second call only keeps it on the list.
    ///
    /// # Errors
    /// [`VaultError::Invariant`] when there is no such entity.
    pub fn touch(&self, id: &str, now: &str) -> Result<()> {
        let now_ms = crate::clock::parse_iso_ms(now).ok_or_else(|| VaultError::InvalidInput {
            name: "updated_at".to_owned(),
            detail: "not an ISO-8601 UTC instant".to_owned(),
        })?;
        self.pending
            .borrow_mut()
            .instant
            .get_or_insert_with(|| now.to_owned());
        let first = self.pending.borrow_mut().stamped.insert(id.to_owned());
        if first {
            let id_bytes = crate::id::parse_id_bytes(id)?;
            let changed = self.connection.execute(
                "UPDATE entity SET updated_at = ?2 WHERE id = ?1",
                rusqlite::params![id_bytes, now_ms],
            )?;
            if changed != 1 {
                self.pending.borrow_mut().stamped.remove(id);
                return Err(VaultError::Invariant {
                    context: format!("`{id}` is not an entity; there is nothing to touch"),
                });
            }
        }
        self.mark_for_index(id);
        Ok(())
    }

    /// An entity this commit inserted: it is already stamped, so it is only
    /// owed an index row.
    pub fn born(&self, id: &str) {
        self.pending.borrow_mut().stamped.insert(id.to_owned());
        self.mark_for_index(id);
    }

    /// Insert an entity row: the first half of every kind's create, the half
    /// that is the same for all of them. The caller inserts the kind row next.
    ///
    /// # Errors
    /// Whatever SQLite refused: a duplicate id, a kind the CHECK does not know.
    pub fn insert_entity(&self, id: &str, kind: Kind, title: &str, now: &str) -> Result<()> {
        self.insert_entity_in(id, kind, title, None, now)
    }

    /// [`Self::insert_entity`] born in a home: `parent` is the id of the row that holds it (its
    /// kind is read from that row, so a home that does not exist leaves the pair the database
    /// refuses).
    ///
    /// # Errors
    /// Whatever SQLite refused: a duplicate id, a home of a kind the shape does not allow.
    pub fn insert_entity_in(
        &self,
        id: &str,
        kind: Kind,
        title: &str,
        parent: Option<&str>,
        now: &str,
    ) -> Result<()> {
        self.insert_entity_in_inner(id, kind, title, parent, now, true)
    }

    pub(crate) fn insert_entity_in_inner(
        &self,
        id: &str,
        kind: Kind,
        title: &str,
        parent: Option<&str>,
        now: &str,
        stamp_first_item: bool,
    ) -> Result<()> {
        let now_ms = crate::clock::parse_iso_ms(now).ok_or_else(|| VaultError::InvalidInput {
            name: "created_at".to_owned(),
            detail: "not an ISO-8601 UTC instant".to_owned(),
        })?;
        self.pending
            .borrow_mut()
            .instant
            .get_or_insert_with(|| now.to_owned());
        let id_bytes = crate::id::parse_id_bytes(id)?;
        let parent_bytes = crate::id::parse_opt_id_bytes(parent)?;
        self.connection.execute(
            "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?5, (SELECT kind FROM entity WHERE id = ?5), ?4, ?4)",
            rusqlite::params![id_bytes, kind.as_str(), title, now_ms, parent_bytes],
        )?;
        if stamp_first_item && Kind::MEMBER_ITEMS.contains(&kind) {
            self.connection.execute(
                "UPDATE vault SET first_member_item_at = ?1
                 WHERE id = 1 AND first_member_item_at IS NULL AND self_id <> ?2",
                rusqlite::params![now_ms, id_bytes],
            )?;
        }
        self.born(id);
        Ok(())
    }

    /// Re-index an entity whose own row did not change but whose search text
    /// did (the person a note stopped being `about`).
    pub fn mark_for_index(&self, id: &str) {
        self.pending.borrow_mut().reindex.insert(id.to_owned());
    }

    /// An `@` pick the commit's words carry: the mention it compiles to is pinned to the item.
    pub(crate) fn stage_pin(&self, pin: crate::commands::mention::StagedPin) {
        self.pending.borrow_mut().pins.push(pin);
    }
}

/// WHICH TABLES A COMMIT TOUCHED, AND HOW MANY ROWS IT MOVED (#1029 §1).
///
/// Collected by a rusqlite `update_hook` for the length of one commit. The
/// hook fires once per inserted, updated or deleted row, inside the
/// transaction, and is handed the table name — so this is a set of names and a
/// count, never a row image.
///
/// **It is behind an `Arc<Mutex<…>>` because the hook is not.** `update_hook`
/// takes a `'static` closure and the guard is a stack frame; the `Arc` is what
/// lets the closure and the guard hold the same set, and the `Mutex` is what
/// makes the closure `Send`. There is no contention: one writer, one commit.
#[derive(Debug, Default)]
pub struct ChangeCensus {
    /// The tables this commit changed, in name order.
    pub tables: Vec<String>,
    /// How many rows the hook saw. One per changed row, so a statement that
    /// updated forty rows counts forty.
    pub rows: usize,
}

/// What a commit did.
#[derive(Debug, Clone)]
pub struct CommitResult<T> {
    pub value: T,
    /// Entity states this transaction actually changed, with their settled revision heads.
    /// This is captured after history settles and before COMMIT, so callers never have to infer
    /// their own revision from reads that can race a later writer.
    pub settled_entities: Vec<SettledEntity>,
    /// Rows the `update_hook` saw. Zero is an honest answer: a body that wrote
    /// nothing moved nothing.
    pub rows: usize,
    /// The tables that changed, in name order. **This is what a change event
    /// is made of** — the shell re-reads the screens that read these tables.
    pub tables: Vec<String>,
}

/// An entity whose canonical history state changed in the enclosing commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledEntity {
    /// The entity whose state changed.
    pub id: String,
    /// Whether this commit created the entity (new rows have revision head zero).
    pub created: bool,
    /// Revision head after history settled in this transaction.
    pub revision_head: i64,
    /// Monotonic concurrency version (`entity.edit_version`) after this commit.
    pub edit_version: i64,
}

struct PreparedCommit<T> {
    value: T,
    settled_entities: Vec<SettledEntity>,
    released_blobs: Vec<String>,
    backup_delta: crate::backup::state::CommitBackupDelta,
    /// Whether it changes what Locker can fill.
    fills: bool,
}

/// What the hook fills and the guard reads: the tables and the row count.
///
/// The signed per-table delta that moved a running row census stood here
/// too; the census is counted on the backup snapshot's scratch copy now, off
/// the request path, and the counter went
/// ([#1080](https://github.com/srikanth235/centraid/issues/1080)).
#[derive(Debug, Default)]
struct Tally {
    tables: BTreeSet<String>,
    rows: usize,
    /// While the write counter or the phone's own notes are written: neither is a change to report.
    muted: bool,
    /// Row-level mutations on history / auto-touch tracked tables during this commit.
    touched_rows: Vec<(Action, &'static str, i64)>,
}

/// The tally the hook fills and the guard reads.
type Census = Arc<Mutex<Tally>>;

impl Vault {
    /// Run a write inside the commit pair.
    ///
    /// See the module docs for the order. A nested call runs the body inside
    /// the enclosing pair and reports an empty census — the outer call is the
    /// one that opened the transaction and the one the hook is counting for.
    pub fn commit<T>(
        &self,
        body: impl FnOnce(&CommitTx<'_>) -> Result<T>,
    ) -> Result<CommitResult<T>> {
        if self.depth.get() > 0 {
            let connection = self.connection();
            let tx = CommitTx {
                connection: &connection,
                producer: RefCell::new(String::new()),
                pending: &self.pending,
                census: None,
            };
            let value = body(&tx)?;
            return Ok(CommitResult {
                value,
                settled_entities: Vec::new(),
                rows: 0,
                tables: Vec::new(),
            });
        }

        self.connection()
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| VaultError::from_sqlite("opening a commit", error))?;
        self.depth.set(1);

        // THE HOOK IS INSTALLED INSIDE THE TRANSACTION and removed before the
        // guard returns, so a read between commits carries no hook at all and
        // one commit's census can never absorb another's. The `HookGuard` is what
        // makes "before the guard returns" hold on every path, including a failing
        // COMMIT and a panicking body.
        let census: Census = Arc::new(Mutex::new(Tally::default()));
        let hook = match HookGuard::install(self, &census) {
            Ok(hook) => hook,
            Err(error) => {
                self.depth.set(0);
                let _ = self.connection().execute_batch("ROLLBACK");
                return Err(error);
            }
        };

        *self.pending.borrow_mut() = Pending::default();
        let outcome = (|| -> Result<PreparedCommit<T>> {
            let connection = self.connection();
            let tx = CommitTx {
                connection: &connection,
                producer: RefCell::new("unnamed".to_owned()),
                pending: &self.pending,
                census: Some(&census),
            };
            let value = body(&tx)?;
            let (now, stamp_now) = {
                let mut pending = self.pending.borrow_mut();
                let now = pending
                    .command_instant
                    .get_or_insert_with(|| self.clock().now_text())
                    .clone();
                let stamp_now = pending.instant.clone().unwrap_or_else(|| now.clone());
                (now, stamp_now)
            };
            // Auto-derive touched entities from the commit's `update_hook` events resolved against
            // the uncommitted writer connection and the read-only WAL pre-commit snapshot: every
            // direct mutation to an entity, host row, child row, edge, occurrence, or source
            // stamps `updated_at` (when appropriate), joins `owed` for search + alerts, and
            // settles history automatically.
            let touched_rows = census
                .lock()
                .map_err(|_| VaultError::Invariant {
                    context: "the commit census was poisoned".to_owned(),
                })
                .map(|mut held| std::mem::take(&mut held.touched_rows))?;
            let auto = if touched_rows.is_empty() {
                crate::history::CommitTouched::default()
            } else {
                let snapshot = self.snapshot_connection()?;
                crate::history::resolve_touched(&connection, &snapshot, &touched_rows)?
            };
            {
                let stamp_now_ms =
                    crate::clock::parse_iso_ms(&stamp_now).unwrap_or_else(|| self.clock().now_ms());
                let mut pending = self.pending.borrow_mut();
                let mut stamp_stmt =
                    connection.prepare_cached("UPDATE entity SET updated_at = ?2 WHERE id = ?1")?;
                for id in auto.stamp {
                    if pending.stamped.insert(id.clone()) {
                        let id_bytes = crate::id::parse_id_bytes(&id)?;
                        stamp_stmt.execute(rusqlite::params![id_bytes, stamp_now_ms])?;
                    }
                }
            }
            // The index file owes what this commit changed: the queue (`search_owed`) is part of
            // the commit, in `vault.db`; the index file itself is written right after it
            // (`index::after_commit`), because no transaction spans the two files.
            let mut owed = std::mem::take(&mut self.pending.borrow_mut().reindex);
            owed.extend(auto.reindex);
            let pins = std::mem::take(&mut self.pending.borrow_mut().pins);
            if !owed.is_empty() || !pins.is_empty() {
                let snapshot = self.snapshot_connection()?;
                crate::commands::mention::derive(&connection, &snapshot, &owed, &pins)?;
            }
            crate::index::remember_occurrences(&connection, &auto.occurrences)?;
            crate::index::queue_edge_changes(&connection)?;
            crate::index::reindex(&connection, &owed)?;
            for id in auto.search_metadata.difference(&owed) {
                crate::index::queue_id(&connection, id)?;
            }
            // A line's parts add up to its amount (E3): the one place that rule is held, for every
            // line this commit touched, whatever wrote it.
            crate::commands::txn::check_split_sums(&connection, &owed)?;
            let mut check_ids = owed.clone();
            check_ids.extend(auto.history.iter().cloned());
            check_entity_hosts(&connection, &check_ids)?;
            // Monotonic `edit_version`: bump once per commit for every pre-existing entity whose
            // row, host row, or owned child row changed (including folded quiet autosaves and undo).
            let version_candidates: BTreeSet<String> = {
                let pending = self.pending.borrow();
                auto.history
                    .iter()
                    .chain(pending.unwound.iter())
                    .cloned()
                    .collect()
            };
            if !version_candidates.is_empty() {
                let snapshot = self.snapshot_connection()?;
                let mut existed_stmt =
                    snapshot.prepare_cached("SELECT edit_version FROM entity WHERE id = ?1")?;
                let mut bump_stmt = connection.prepare_cached(
                    "UPDATE entity SET edit_version = edit_version + 1 WHERE id = ?1 AND edit_version = ?2",
                )?;
                for id in &version_candidates {
                    let id_bytes = crate::id::parse_id_bytes(id)?;
                    use rusqlite::OptionalExtension as _;
                    if let Some(version) = existed_stmt
                        .query_row([id_bytes], |r| r.get::<_, i64>(0))
                        .optional()?
                    {
                        if crate::history::state_unchanged(&connection, &snapshot, id)? {
                            continue;
                        }
                        bump_stmt.execute(rusqlite::params![id_bytes, version])?;
                    }
                }
            }
            // The alerts are written with the search rows, after the commit: the entity a reminder,
            // a date, a field or an override changed is in `owed` already.
            // The history is part of the commit too: the states it replaced are kept with the
            // change that replaced them, or neither lands.
            let settling = self.pending.borrow().settling();
            let history_ids: BTreeSet<String> = {
                let pending = self.pending.borrow();
                auto.history
                    .into_iter()
                    .filter(|id| !pending.unwound.contains(id))
                    .collect()
            };
            let settled_entities = if history_ids.is_empty() {
                Vec::new()
            } else {
                let snapshot = self.snapshot_connection()?;
                crate::history::settle(&connection, &snapshot, &history_ids, &now, &settling)?
            };
            let now_ms = crate::clock::parse_iso_ms(&now).unwrap_or_else(|| self.clock().now_ms());
            bump_writes(&connection, &census, now_ms)?;
            let released_blobs = self
                .pending
                .borrow()
                .released_blobs
                .iter()
                .cloned()
                .collect();
            let backup_delta = crate::backup::state::capture_commit_delta(&connection)?;
            let fills = match &self.fill_watch {
                Some(watch) if watch.watches() => {
                    changes_what_fills(&connection, &census, &touched_rows)?
                }
                _ => false,
            };
            Ok(PreparedCommit {
                value,
                settled_entities,
                released_blobs,
                backup_delta,
                fills,
            })
        })();

        self.depth.set(0);
        *self.pending.borrow_mut() = Pending::default();

        match outcome {
            Ok(PreparedCommit {
                value,
                settled_entities,
                released_blobs,
                backup_delta,
                fills,
            }) => {
                let watch = self.fill_watch.as_ref().filter(|_| fills);
                if let Err(error) = watch
                    .map_or(Ok(()), |watch| watch.changing())
                    .and_then(|()| crate::stage::reached(crate::stage::Stage::BeforeCommit))
                {
                    let _ = self.connection().execute_batch("ROLLBACK");
                    let _ = hook.take(&census);
                    if let Some(watch) = watch {
                        watch.settled(&self.connection());
                    }
                    return Err(error);
                }
                if let Err(error) = self.connection().execute_batch("COMMIT") {
                    // A COMMIT CAN FAIL AND LEAVE THE TRANSACTION OPEN: a deferred foreign key
                    // (the Locker's `key_id`) is checked at COMMIT, and SQLite then keeps the
                    // transaction for the caller to fix or roll back. Nothing here can fix it, so it
                    // is rolled back; left open, the next commit would fail on "cannot start a
                    // transaction within a transaction" and the vault would write nothing again.
                    let _ = self.connection().execute_batch("ROLLBACK");
                    let _ = hook.take(&census);
                    if let Some(watch) = watch {
                        watch.settled(&self.connection());
                    }
                    return Err(VaultError::from_sqlite("committing", error));
                }
                // The SQL claim was collected inside the transaction, but removing its file is
                // irreversible. Recheck all keeping references only after the outer COMMIT, then
                // remove files while this commit path still owns the vault connection.
                if let (Some(store), Ok(unclaimed)) = (
                    self.blobs(),
                    crate::blob::unclaimed_hashes(&self.connection(), &released_blobs),
                ) {
                    for hash in unclaimed {
                        let _ = store.remove(&hash);
                    }
                }
                // The commit is durable; a fault test may stop the process here.
                let _ = crate::stage::reached(crate::stage::Stage::Committed);
                // READ AFTER THE COMMIT, and cleared only then. A census read
                // before it would be a screen redrawn from a transaction that
                // could still roll back.
                let tally = hook.take(&census)?;
                if let Some(watch) = watch {
                    watch.settled(&self.connection());
                }
                // The index file is written from what the commit queued. The hook is off, so
                // none of it is a screen's change, and it never fails a commit that is durable.
                if let Ok(state) = self.ledgers.take()
                    && let Err(error) =
                        state.apply_backup_delta_with_store(&backup_delta, self.blobs())
                {
                    tracing::warn!(%error,"backup ledger will reconcile");
                }
                let searched =
                    crate::index::after_commit(&self.connection(), self.clock().now_ms());
                let rows = tally.rows;
                let tables: BTreeSet<String> = tally.tables.into_iter().chain(searched).collect();
                tracing::debug!(rows, tables = tables.len(), "commit");
                Ok(CommitResult {
                    value,
                    settled_entities,
                    rows,
                    tables: tables.into_iter().collect(),
                })
            }
            Err(error) => {
                let rollback = if self.connection().is_autocommit() {
                    Ok(())
                } else {
                    self.connection().execute_batch("ROLLBACK")
                };
                // A ROLLBACK REPORTS NOTHING. The hook fired for every row the
                // body wrote and none of those rows exists any more, so the
                // census is dropped rather than returned.
                let _ = hook.take(&census);
                rollback.map_err(|rollback| VaultError::Invariant {
                    context: format!("rolling back after {error}: {rollback}"),
                })?;
                Err(error)
            }
        }
    }

    /// Is a commit open on this vault?
    #[must_use]
    pub fn in_commit(&self) -> bool {
        self.depth.get() > 0
    }
}

/// FTS5's own shadow tables, by suffix.
///
/// `search` is backed by `search_content`, `_data`, `_docsize`, `_idx` and
/// `_config`. They are SQLite's bookkeeping for the index, and the index itself
/// is not rows a screen reads: it follows the entities the census already names.
const FTS_SHADOW_SUFFIXES: [&str; 5] = ["_content", "_data", "_docsize", "_idx", "_config"];

/// Whether a table is the search index, one of FTS5's shadows of it, or the
/// list of its words: derived rows the writer keeps and a rebuild rewrites,
/// not rows a member made.
pub(crate) fn is_index(table: &str) -> bool {
    table == "search"
        || matches!(
            table,
            "search_entry"
                | "search_part"
                | "search_word"
                | "search_lexicon"
                | "search_lexicon_kind"
                | "search_gram"
                | "search_history_word"
                | "search_history_body"
                | "search_history_state"
        )
        || table == "search_past"
        || table == "search_past_doc"
        || table == "search_owed"
        || table == "alert"
        || table == "geo"
        || table == "index_state"
        || crate::index::is_scratch(table)
        || matches!(table, "geo_node" | "geo_rowid" | "geo_parent")
        || is_fts_shadow(table)
}

/// Whether a table is one of FTS5's shadows of the `search` index.
pub(crate) fn is_fts_shadow(table: &str) -> bool {
    table.starts_with("search_")
        && FTS_SHADOW_SUFFIXES
            .iter()
            .any(|suffix| table.ends_with(suffix))
}

/// Whether a table name is a change a screen could care about.
///
/// Not SQLite's own, not the search index, and not the action keys, which an
/// executed act writes and no screen reads.
pub(crate) fn is_reportable(table: &str) -> bool {
    !table.starts_with("sqlite_")
        && table != "action_key"
        && table != WITHOUT_ROWID_TOUCHED
        && !is_index(table)
}

/// The scratch table the `WITHOUT ROWID` triggers write to, one row per changed row.
const WITHOUT_ROWID_TOUCHED: &str = "centraid_without_rowid_touched";

/// SQLite's `update_hook` NEVER FIRES FOR A `WITHOUT ROWID` TABLE (it reports a rowid, and these
/// have none), so a commit that wrote only one — Health's `measurement`, Docs' `revision`,
/// Money's `budget` — reported an empty census and no screen redrew (#1135).
///
/// For each such table, a TEMP trigger per verb records its name in a temp scratch table; the guard
/// reads that table with the hook's tally. Temp objects live on this connection only, are
/// transactional (a rollback takes the rows with it) and never touch the vault file.
///
/// Called once per connection from [`Vault`]'s one wrapper, after the ladder has made the tables.
pub(crate) fn install_without_rowid_census(connection: &Connection) -> Result<()> {
    connection.execute_batch(&format!(
        "CREATE TEMP TABLE IF NOT EXISTS {WITHOUT_ROWID_TOUCHED} (name TEXT NOT NULL)"
    ))?;
    let mut statement = connection.prepare(
        "SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table' AND wr = 1",
    )?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(statement);
    for name in names.into_iter().filter(|name| is_reportable(name)) {
        for (verb, event) in [
            ("insert", "INSERT"),
            ("update", "UPDATE"),
            ("delete", "DELETE"),
        ] {
            connection.execute_batch(&format!(
                "CREATE TEMP TRIGGER IF NOT EXISTS centraid_touched_{verb}_{name}
                 AFTER {event} ON main.\"{name}\"
                 BEGIN INSERT INTO temp.{WITHOUT_ROWID_TOUCHED} (name) VALUES ('{name}'); END"
            ))?;
        }
    }
    crate::backup::state::install_commit_capture(connection)?;
    Ok(())
}

/// The census hook, installed on the vault's connection for the length of one commit.
///
/// rusqlite 0.41 takes `update_hook` on `&mut Connection`, and the vault's connection is behind
/// a `RefCell` ([`crate::file::Held`]) so the exclusive borrow is taken here and only here:
/// once to install, once to remove, with no shared borrow alive in between at either moment.
/// The guard removes the hook when it is dropped, so no exit from a commit (a failing COMMIT,
/// a panicking body) can leave one installed to write into a finished commit's census.
struct HookGuard<'v> {
    vault: &'v Vault,
    installed: bool,
}

impl<'v> HookGuard<'v> {
    fn install(vault: &'v Vault, census: &Census) -> Result<Self> {
        let shared = Arc::clone(census);
        vault.with_exclusive_connection(|connection| {
            connection.update_hook(Some(
                move |action: Action, database: &str, table: &str, row_id: i64| {
                    if database != "main" || !is_reportable(table) {
                        return;
                    }
                    if let Ok(mut held) = shared.lock() {
                        if held.muted {
                            return;
                        }
                        held.rows += 1;
                        if !held.tables.contains(table) {
                            held.tables.insert(table.to_owned());
                        }
                        if let Some(tracked) = crate::history::tracked_table(table) {
                            held.touched_rows.push((action, tracked, row_id));
                        }
                    }
                },
            ))
        })?;
        Ok(Self {
            vault,
            installed: true,
        })
    }

    /// Take the census and remove the hook.
    ///
    /// The hook is removed FIRST: the closure owns a clone of the `Arc`, and
    /// leaving it installed would leave one commit's set alive to be written to by
    /// the next statement on this connection.
    fn take(mut self, census: &Census) -> Result<Tally> {
        self.remove()?;
        Ok(take_census(&self.vault.connection(), census))
    }

    fn remove(&mut self) -> Result<()> {
        if self.installed {
            self.installed = false;
            self.vault.with_exclusive_connection(|connection| {
                connection.update_hook(None::<fn(Action, &str, &str, i64)>)
            })?;
        }
        Ok(())
    }
}

impl Drop for HookGuard<'_> {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

const FILLED_FROM: [&str; 3] = ["locker_item", "locker_item_field", "locker_item_passkey"];

/// Whether the open commit changed a table Locker fills from, or the name, version or trash of one of
/// its items. `before` are the rows the body wrote; the census holds what settling them added.
fn changes_what_fills(
    connection: &Connection,
    census: &Census,
    before: &[(Action, &'static str, i64)],
) -> Result<bool> {
    let entities = {
        let held = census.lock().map_err(|_| VaultError::Invariant {
            context: "the commit census was poisoned".to_owned(),
        })?;
        if FILLED_FROM.iter().any(|table| held.tables.contains(*table)) {
            return Ok(true);
        }
        let rows: BTreeSet<i64> = before
            .iter()
            .chain(&held.touched_rows)
            .filter(|(_, table, _)| *table == "entity")
            .map(|(_, _, row)| *row)
            .collect();
        serde_json::json!(rows).to_string()
    };
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM json_each(?1) one JOIN entity e ON e.n = one.value
              WHERE e.kind = 'locker_item')",
        )?
        .query_row([entities], |row| row.get(0))?)
}

/// Count this commit as a write when it changed something a screen reads: `vault.writes` one
/// higher and `vault.written_at` the commit's time, inside the transaction that is about to
/// commit. Called with the body's writes made and nothing after it.
///
/// The census is muted while the vault row is written, so the bump is not among the tables the
/// commit reports and a commit with no other change is not made one. A vault with no row yet
/// (a commit before founding) has nothing to count on, and the update matches none.
fn bump_writes(connection: &Connection, census: &Census, now_ms: i64) -> Result<()> {
    let changed = {
        let held = census.lock().map_err(|_| VaultError::Invariant {
            context: "the commit census was poisoned".to_owned(),
        })?;
        held.rows > 0
    } || connection
        .query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM temp.{WITHOUT_ROWID_TOUCHED})"),
            [],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false);
    if !changed {
        return Ok(());
    }
    set_muted(census, true);
    let bumped = connection.execute(
        "UPDATE vault SET writes = writes + 1, written_at = ?1",
        [now_ms],
    );
    set_muted(census, false);
    bumped?;
    Ok(())
}

fn set_muted(census: &Census, muted: bool) {
    if let Ok(mut held) = census.lock() {
        held.muted = muted;
    }
}

/// Take the census the hook gathered (the hook is already removed: [`HookGuard::take`]).
fn take_census(connection: &Connection, census: &Census) -> Tally {
    let mut tally = match census.lock() {
        Ok(mut held) => std::mem::take(&mut *held),
        Err(_) => Tally::default(),
    };
    // The `WITHOUT ROWID` tables the hook cannot see. After a ROLLBACK the scratch rows are
    // already gone; the delete also clears the commit that just landed.
    if let Ok(mut statement) =
        connection.prepare_cached(&format!("SELECT name FROM temp.{WITHOUT_ROWID_TOUCHED}"))
        && let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0))
    {
        for name in rows.flatten() {
            tally.rows += 1;
            tally.tables.insert(name);
        }
    }
    let _ = connection.execute_batch(&format!("DELETE FROM temp.{WITHOUT_ROWID_TOUCHED}"));
    tally
}

/// Verify that every surviving entity in `ids` has a matching typed row in its [`Kind::host`] table.
pub(crate) fn check_entity_hosts(connection: &Connection, ids: &BTreeSet<String>) -> Result<()> {
    let mut kind_stmt = connection.prepare_cached("SELECT kind FROM entity WHERE id = ?1")?;
    for id in ids {
        let id_bytes = crate::id::parse_id_bytes(id)?;
        let kind_str: Option<String> = kind_stmt.query_row([id_bytes], |row| row.get(0)).ok();
        let Some(kind_str) = kind_str else {
            continue;
        };
        let Some(kind) = Kind::parse(&kind_str) else {
            return Err(VaultError::Invariant {
                context: format!("entity {id} has unknown kind `{kind_str}`"),
            });
        };
        let host = kind.host();
        let exists: bool = connection.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{host}\" WHERE id = ?1)"),
            [id_bytes],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(VaultError::Invariant {
                context: format!(
                    "entity {id} of kind `{kind_str}` has no matching row in host table `{host}`"
                ),
            });
        }
    }
    Ok(())
}

/// Full-vault bidirectional semantic check (run after restore): every row in `entity` has a
/// matching typed host row in its `Kind::host()` table and satisfies `entity_kind` rules.
///
/// # Errors
/// [`VaultError::Invariant`] if any entity lacks its typed host row or violates `entity_kind`.
pub fn verify_all_entity_hosts(connection: &Connection) -> Result<()> {
    let bad_rules: i64 = connection.query_row(
        "SELECT COUNT(*) FROM entity e JOIN entity_kind k ON k.code = e.kind
          WHERE (e.parent_id IS NULL AND k.may_be_top = 0)
             OR (length(trim(e.title)) > 0 AND k.may_be_named = 0)
             OR (length(trim(e.title)) = 0 AND k.may_be_unnamed = 0)",
        [],
        |row| row.get(0),
    )?;
    if bad_rules > 0 {
        return Err(VaultError::Invariant {
            context: format!("{bad_rules} entity row(s) violate entity_kind naming/home rules"),
        });
    }
    for kind in Kind::ALL {
        let host = kind.host();
        let missing: i64 = connection.query_row(
            &format!(
                "SELECT COUNT(*) FROM entity e
                  WHERE e.kind = ?1
                    AND NOT EXISTS (SELECT 1 FROM \"{host}\" h WHERE h.id = e.id)"
            ),
            [kind.as_str()],
            |row| row.get(0),
        )?;
        if missing > 0 {
            return Err(VaultError::Invariant {
                context: format!(
                    "{missing} `{}` entity row(s) are missing their `{host}` detail row",
                    kind.as_str()
                ),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_reportable;

    /// A shadow table is the index, not the rows. The base table's own entry
    /// is what a screen reads, and it is already in the census.
    #[test]
    fn the_index_the_action_keys_and_sqlites_own_are_not_reported() {
        assert!(is_reportable("note"));
        assert!(is_reportable("locker_item"));
        for hidden in [
            "search",
            "search_content",
            "search_data",
            "search_docsize",
            "search_idx",
            "search_config",
            "search_entry",
            "search_part",
            "search_word",
            "search_lexicon",
            "search_lexicon_kind",
            "search_gram",
            "search_history_word",
            "search_history_body",
            "search_history_state",
            "search_past_doc",
            "search_owed",
            "alert",
            "geo",
            "geo_node",
            "geo_rowid",
            "geo_parent",
            "index_state",
            "search_past",
            "search_past_data",
            "search_past_docsize",
            "search_past_idx",
            "search_past_config",
            "action_key",
            "sqlite_sequence",
        ] {
            assert!(!is_reportable(hidden), "{hidden}");
        }
        // A table that merely ENDS in a shadow suffix without the `search_`
        // prefix is an ordinary table and is reported.
        assert!(is_reportable("photo_data"));
    }
}
