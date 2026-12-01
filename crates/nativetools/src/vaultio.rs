//! The harness's side of the runtime's door (`centraid_assist::native::Door`): opening a vault
//! FILE for the tool runtime with an injectable clock, deterministic ids, the content store beside
//! the file, and the one door every write goes through (`Vault::execute` with the system
//! registry, as the owner principal `nativetools`, with no change feed).
//!
//! Nothing here holds SQL: reads go through the app kit's `PageQuery` over
//! its test door (the owner's view, which is what an eval harness is), and
//! writes go through the vault's typed commands.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use centraid_assist::native::door::{Row, row_from_image};
use centraid_assist::native::{Flags, Session};
use centraid_vault::{Clock, Command, CommandStatus, Principal, Registry, SeededIds, Vault};

pub use centraid_assist::native::door::{
    AtomicDone, AtomicFailure, AtomicPlan, AtomicStep, Call, DocumentDetail, Door, Inverse, Ran,
    int, text,
};

/// The device every command is invoked from.
pub const DEVICE: &str = "nativetools";

const HARNESS_LOCKER_KEY: [u8; 32] = *b"centraid-nativetools-harness-key";
const MAX_ATOMIC_STEPS: usize = 512;

/// Commands run through [`Handle::run`] on a watched vault file, by `(command, outcome)` where the
/// outcome is `executed`, `refused` or `failed`.
pub type RunCounts = BTreeMap<(String, String), usize>;

type Watched = BTreeMap<PathBuf, RunCounts>;

fn watched() -> &'static Mutex<Watched> {
    static WATCHED: OnceLock<Mutex<Watched>> = OnceLock::new();
    WATCHED.get_or_init(Mutex::default)
}

/// Start counting the commands run on the vault file at `path`, for a test that asks which
/// commands a session ran (the vault keeps no record of them). Idempotent; counts from the first
/// call. Only a watched file is counted, so the harness at large keeps nothing.
pub fn watch(path: &Path) {
    if let Ok(mut held) = watched().lock() {
        held.entry(path.to_path_buf()).or_default();
    }
}

/// The commands run on the watched vault file at `path` since [`watch`]; empty for a file nobody
/// watches.
#[must_use]
pub fn commands_run(path: &Path) -> RunCounts {
    watched()
        .lock()
        .ok()
        .and_then(|held| held.get(path).cloned())
        .unwrap_or_default()
}

fn count_run(path: &Path, command: &str, outcome: &str) {
    if let Ok(mut held) = watched().lock()
        && let Some(counts) = held.get_mut(path)
    {
        *counts
            .entry((command.to_owned(), outcome.to_owned()))
            .or_insert(0) += 1;
    }
}

/// A clock a caller can set, shared with the vault it was handed to.
#[derive(Clone, Default)]
pub struct SetClock(Arc<AtomicI64>);

impl SetClock {
    #[must_use]
    pub fn at(millis: i64) -> Self {
        Self(Arc::new(AtomicI64::new(millis)))
    }
    pub fn set(&self, millis: i64) {
        self.0.store(millis, Ordering::SeqCst);
    }
    #[must_use]
    pub fn get(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
    pub fn tick(&self) {
        self.0.fetch_add(1000, Ordering::SeqCst);
    }
}

impl Clock for SetClock {
    fn now_ms(&self) -> i64 {
        self.get()
    }
}

/// Epoch milliseconds of a civil (floating, read as UTC) date-time.
#[must_use]
pub fn millis_of(datetime: jiff::civil::DateTime) -> i64 {
    datetime
        .to_zoned(jiff::tz::TimeZone::UTC)
        .map(|zoned| zoned.timestamp().as_millisecond())
        .unwrap_or_default()
}

/// Where the content store of a vault file lives.
#[must_use]
pub fn blobs_dir(vault: &Path) -> PathBuf {
    sibling(vault, "blobs")
}

/// Copy a CLOSED vault and everything beside it: the file, its WAL pair
/// (`.claude/skills/stack/sqlite/centraid.md`) and its content store.
pub fn copy_vault(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(format!("{} already exists", to.display()));
    }
    let io = |error: std::io::Error| error.to_string();
    std::fs::copy(from, to).map_err(io)?;
    for suffix in ["-wal", "-shm"] {
        let mut source = from.as_os_str().to_os_string();
        source.push(suffix);
        let mut target = to.as_os_str().to_os_string();
        target.push(suffix);
        if Path::new(&source).exists() {
            std::fs::copy(&source, &target).map_err(io)?;
        }
    }
    copy_tree(&blobs_dir(from), &blobs_dir(to)).map_err(io)?;
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    let mut entries: Vec<_> = std::fs::read_dir(from)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn sibling(vault: &Path, suffix: &str) -> PathBuf {
    let mut name = vault.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{suffix}"));
    vault.with_file_name(name)
}

/// An open vault plus everything a command needs.
pub struct Handle {
    pub vault: Vault,
    pub registry: Registry,
    pub clock: SetClock,
    pub path: PathBuf,
    locker_key: [u8; 32],
}

impl Handle {
    /// Found a fresh vault at `path`.
    pub fn create(path: &Path, clock: SetClock, seed: &str, me: &str) -> Result<Self, String> {
        Self::create_in(path, clock, seed, me, "USD")
    }

    /// A new vault whose base (default) currency is `currency`.
    pub fn create_in(
        path: &Path,
        clock: SetClock,
        seed: &str,
        me: &str,
        currency: &str,
    ) -> Result<Self, String> {
        let ids = SeededIds::new(seed.to_owned());
        let vault = Vault::create_with(path, Box::new(clock.clone()), Box::new(ids))
            .map_err(|error| error.to_string())?;
        let vault = with_store(vault, path)?;
        vault
            .found_in("Nativetools", me, currency)
            .map_err(|error| error.to_string())?;
        let registry = Registry::with_system_commands().map_err(|error| error.to_string())?;
        Ok(Self {
            vault,
            registry,
            clock,
            path: path.to_path_buf(),
            locker_key: HARNESS_LOCKER_KEY,
        })
    }

    /// Open an existing vault. `seed` names the id sequence; callers derive it
    /// from the vault's contents so two sessions never mint the same id.
    pub fn open(path: &Path, clock: SetClock, seed: &str) -> Result<Self, String> {
        let ids = SeededIds::new(seed.to_owned());
        let vault = Vault::open_with(path, Box::new(clock.clone()), Box::new(ids))
            .map_err(|error| error.to_string())?;
        let vault = with_store(vault, path)?;
        let registry = Registry::with_system_commands().map_err(|error| error.to_string())?;
        Ok(Self {
            vault,
            registry,
            clock,
            path: path.to_path_buf(),
            locker_key: HARNESS_LOCKER_KEY,
        })
    }

    /// Keep some bytes in the content store beside the vault: `(hash, size)`, the pair a command
    /// that names bytes claims them by.
    pub fn keep(&self, bytes: &[u8]) -> Result<(String, i64), String> {
        let store = self
            .vault
            .blobs()
            .ok_or("this vault has no content store")?;
        let hash = store.put(bytes).map_err(|error| error.to_string())?;
        Ok((hash, i64::try_from(bytes.len()).unwrap_or(i64::MAX)))
    }

    /// The entity a followed line made, by the id its source gave the line.
    pub fn followed(&self, external_id: &str) -> Result<String, String> {
        self.table_where(
            "source",
            "external_id, entity_id",
            "external_id",
            "external_id",
            "external_id = ?",
            &[external_id.to_owned()],
        )?
        .first()
        .and_then(|row| text(row, "entity_id"))
        .ok_or_else(|| format!("no line was followed as {external_id}"))
    }

    /// Run one command a second after the last: a session's writes each get
    /// their own instant, so their order is the order they were made.
    pub fn step(&self, name: &str, input: serde_json::Value) -> Result<Ran, String> {
        self.clock.tick();
        self.run(name, input)
    }

    /// Run one typed command as the owner at the clock's current instant. A
    /// refusal is a value, not an error.
    pub fn run(&self, name: &str, input: serde_json::Value) -> Result<Ran, String> {
        let input = self.sealed(name, input)?;
        let outcome = self
            .vault
            .execute(
                &self.registry,
                &Principal::owner(DEVICE),
                &Command::new(name, input),
            )
            .inspect_err(|_| count_run(&self.path, name, "failed"))
            .map_err(|error| format!("{name}: {error}"))?;
        count_run(
            &self.path,
            name,
            if outcome.status == CommandStatus::Executed {
                "executed"
            } else {
                "refused"
            },
        );
        Ok(Ran {
            ok: outcome.status == CommandStatus::Executed,
            output: outcome.output,
            reason: outcome.reason,
            predicate: outcome.predicate,
            inverse: None,
        })
    }

    /// Run a command that must succeed.
    pub fn must(&self, name: &str, input: serde_json::Value) -> Result<serde_json::Value, String> {
        let ran = self.run(name, input.clone())?;
        if ran.ok {
            Ok(ran.output)
        } else {
            Err(format!(
                "{name} refused {input}: {}",
                ran.reason.unwrap_or_default()
            ))
        }
    }

    /// Every row of one table, through the vault's read-only table reader.
    pub fn table(
        &self,
        table: &str,
        columns: &str,
        sort: &str,
        pk: &str,
    ) -> Result<Vec<Row>, String> {
        let (rows, more) = self
            .vault
            .read_table_window(&centraid_vault::page::TableWindowQuery {
                table,
                columns,
                sort,
                pk,
                predicate: None,
                binds: &[],
                limit: 100_000,
                descending: false,
            })
            .map_err(|error| format!("reading {table}: {error}"))?;
        if more {
            return Err(format!("reading {table}: exceeded 100000 rows"));
        }
        Ok(rows.into_iter().map(row_from_image).collect())
    }

    /// The rows of one table that satisfy `predicate` (`?` placeholders, text `binds`).
    pub fn table_where(
        &self,
        table: &str,
        columns: &str,
        sort: &str,
        pk: &str,
        predicate: &str,
        binds: &[String],
    ) -> Result<Vec<Row>, String> {
        let values: Vec<centraid_vault::Value> = binds
            .iter()
            .cloned()
            .map(centraid_vault::Value::Text)
            .collect();
        let (rows, more) = self
            .vault
            .read_table_window(&centraid_vault::page::TableWindowQuery {
                table,
                columns,
                sort,
                pk,
                predicate: (!predicate.is_empty()).then_some(predicate),
                binds: &values,
                limit: 100_000,
                descending: false,
            })
            .map_err(|error| format!("reading {table}: {error}"))?;
        if more {
            return Err(format!("reading {table}: exceeded 100000 rows"));
        }
        Ok(rows.into_iter().map(row_from_image).collect())
    }

    /// Run a search through the vault's FTS door.
    pub fn search(
        &self,
        entity: &str,
        text: &str,
        limit: usize,
    ) -> Result<Vec<centraid_search::Target>, String> {
        self.vault
            .read(|connection| {
                use centraid_search::Search as _;
                let answer =
                    centraid_search::sqlite::SqliteDoor::open(connection, self.vault.words())
                        .and_then(|door| {
                            door.query(
                                &centraid_search::Principal::Owner,
                                &centraid_search::SearchRequest::new(entity, text, limit),
                            )
                        });
                Ok(answer)
            })
            .map_err(|error| error.to_string())?
            .map(|answer| answer.targets().map(<[_]>::to_vec).unwrap_or_default())
            .or_else(|error| match error {
                centraid_search::SearchError::NoSearchableWords { .. } => Ok(Vec::new()),
                other => Err(other.to_string()),
            })
    }
}

impl Handle {
    pub fn locker_key(&self) -> Result<(String, Vec<u8>), String> {
        let key_id = self
            .vault
            .locker_generation()
            .map_err(|error| error.to_string())?;
        Ok((key_id, self.locker_key.to_vec()))
    }

    /// Seal every secret written from here on under `key` instead of the harness key.
    pub const fn seal_under(&mut self, key: [u8; 32]) {
        self.locker_key = key;
    }

    fn sealed(&self, name: &str, input: serde_json::Value) -> Result<serde_json::Value, String> {
        self.sealed_with_key(name, input, None)
    }

    fn sealed_with_key(
        &self,
        name: &str,
        mut input: serde_json::Value,
        prepared_key: Option<(String, Vec<u8>)>,
    ) -> Result<serde_json::Value, String> {
        use centraid_vault::commands::locker::schema::{
            SEALED_PLACEHOLDER, built_in, field_id_of, is_sealed_kind,
        };
        use centraid_vault::custody::locker_key::{encrypt_under_locker_key, is_locker_ciphertext};
        if !matches!(name, "locker.add_item" | "locker.edit_item") {
            return Ok(input);
        }
        let item_id = input["item_id"].as_str().unwrap_or_default().to_owned();
        let item_type = input["type"].as_str().unwrap_or("login").to_owned();
        let Some(fields) = input
            .get_mut("fields")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return Ok(input);
        };
        let mut key_pair = prepared_key;
        for field in fields.iter_mut() {
            let Some(obj) = field.as_object_mut() else {
                continue;
            };
            let field_key = obj
                .get("field_key")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let kind = obj
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    field_key
                        .as_deref()
                        .and_then(|k| built_in(&item_type, k))
                        .map(|b| b.kind.to_owned())
                });
            let Some(kind) = kind else {
                continue;
            };
            if !is_sealed_kind(&kind) {
                continue;
            }
            let Some(plain) = obj
                .get("value")
                .and_then(serde_json::Value::as_str)
                .filter(|v| !v.is_empty() && *v != SEALED_PLACEHOLDER && !is_locker_ciphertext(v))
                .map(str::to_owned)
            else {
                continue;
            };
            if key_pair.is_none() {
                key_pair = Some(self.locker_key()?);
            }
            let (key_id, key) = key_pair.as_ref().expect("just set");
            let field_id = obj
                .get("field_id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| field_key.as_deref().map(|k| field_id_of(&item_id, k)))
                .unwrap_or_else(|| self.mint_id());
            let sealed = encrypt_under_locker_key(key, key_id, &field_id, &plain)
                .map_err(|error| error.to_string())?;
            obj.insert("value".to_owned(), serde_json::Value::String(sealed));
            obj.insert(
                "key_id".to_owned(),
                serde_json::Value::String(key_id.clone()),
            );
        }
        Ok(input)
    }

    /// Move the write-ahead log into the vault file and truncate it, so a
    /// seeded vault's file is the whole vault before it is copied
    /// (`.claude/skills/stack/sqlite/centraid.md`).
    pub fn checkpoint(&self) -> Result<(), String> {
        self.vault
            .read(|connection| Ok(connection.pragma_update(None, "wal_checkpoint", "TRUNCATE")?))
            .map_err(|error| error.to_string())
    }
}

/// The app's own content store (`centraid_blobs`), so a seeded store is laid out as the phone
/// reads it and `demo-vault.sh` can move it into place as `vault.bytes`.
fn with_store(vault: Vault, path: &Path) -> Result<Vault, String> {
    let store =
        centraid_blobs::ByteStore::open(blobs_dir(path)).map_err(|error| error.to_string())?;
    Ok(vault.with_blobs(Box::new(centraid_blobs::ContentBytes::new(store))))
}

impl Door for Handle {
    fn table(&self, table: &str, columns: &str, sort: &str, pk: &str) -> Result<Vec<Row>, String> {
        Self::table(self, table, columns, sort, pk)
    }

    fn table_where(
        &self,
        table: &str,
        columns: &str,
        sort: &str,
        pk: &str,
        predicate: &str,
        binds: &[String],
    ) -> Result<Vec<Row>, String> {
        Self::table_where(self, table, columns, sort, pk, predicate, binds)
    }

    fn document_detail(&self, id: &str) -> Result<Option<DocumentDetail>, String> {
        self.vault
            .read(|connection| {
                let read = || -> Result<Option<DocumentDetail>, String> {
                    let docs = centraid_domain::read::door::run_on(
                        connection,
                        &centraid_domain::apps::docs::BY_ID,
                        &centraid_domain::read::Args::new().text("id", id),
                    )
                    .map_err(|error| error.to_string())?;
                    let Some(doc) = docs.rows.into_iter().next() else {
                        return Ok(None);
                    };
                    let head = centraid_domain::read::door::run_on(
                        connection,
                        &centraid_domain::apps::entity::REVISION_HEAD,
                        &centraid_domain::read::Args::new().text("id", id),
                    )
                    .map_err(|error| error.to_string())?
                    .rows
                    .into_iter()
                    .next()
                    .ok_or_else(|| "document revision head is unavailable".to_owned())?;
                    Ok(Some(DocumentDetail {
                        id: doc.id,
                        title: doc.title,
                        blob: doc.blob,
                        media_type: doc.media_type,
                        size: doc.size,
                        body_text: doc.body_text,
                        revision: head.seq,
                    }))
                };
                Ok(read())
            })
            .map_err(|error| error.to_string())?
    }

    fn search(
        &self,
        entity: &str,
        text: &str,
        limit: usize,
    ) -> Result<Vec<centraid_search::Target>, String> {
        Self::search(self, entity, text, limit)
    }

    /// The harness runs the command the action names: it has no phone's frozen-vault check or
    /// durable key to carry, and the vault's own command schema validates the input.
    fn act(&self, call: &Call, input: serde_json::Value) -> Result<Ran, String> {
        Self::run(self, call.command, input)
    }

    fn act_atomic(&self, plan: &mut dyn AtomicPlan) -> Result<AtomicDone, AtomicFailure> {
        // Resolve the harness' Locker generation before taking the command transaction. Naming
        // its generation may create the one metadata row and is forbidden reentrantly; sealing
        // itself can then remain a pure operation while each keyed command executes atomically.
        let prepared_locker_key = self.locker_key().map_err(|reason| AtomicFailure {
            step: 0,
            ran: None,
            reason,
            locked: false,
        })?;
        let mut failure = None;
        let committed = self.vault.commit(|outer| {
            outer.instant(|| self.vault.clock().now_text());
            let mut completed = Vec::new();
            let mut counted = Vec::new();
            let mut index = 0usize;
            loop {
                let Some(AtomicStep { key, call, input }) = plan.next(&completed) else {
                    break;
                };
                if index >= MAX_ATOMIC_STEPS {
                    failure = Some(AtomicFailure {
                        step: index,
                        ran: None,
                        reason: "the confirmed turn exceeds its bounded step limit".to_owned(),
                        locked: false,
                    });
                    return Err(centraid_vault::VaultError::Invariant {
                        context: "atomic confirmation exceeded its step limit".to_owned(),
                    });
                }
                if !input.is_object() {
                    failure = Some(AtomicFailure {
                        step: index,
                        ran: None,
                        reason: format!("{}: the input is not an object", call.command),
                        locked: false,
                    });
                    return Err(centraid_vault::VaultError::Invariant {
                        context: "atomic command input is not an object".to_owned(),
                    });
                }
                // Action-key identity must describe the semantic request. Locker sealing is
                // randomized, so hashing the encrypted envelope would make an identical retry
                // look like a different command.
                let asked = command_asked_digest(call.command, &input);
                let input = self
                    .sealed_with_key(call.command, input, Some(prepared_locker_key.clone()))
                    .map_err(|reason| {
                        failure = Some(AtomicFailure {
                            step: index,
                            ran: None,
                            reason: reason.clone(),
                            locked: false,
                        });
                        centraid_vault::VaultError::Invariant { context: reason }
                    })?;
                let mut command = Command::new(call.command, input);
                command.actor = centraid_vault::history::Actor::Assistant;
                let mark = centraid_vault::action_key::KeyMark {
                    key: &key,
                    asked: &asked,
                };
                let outcome = match self.vault.execute_keyed(
                    &self.registry,
                    &Principal::owner(DEVICE),
                    &command,
                    Some(&mark),
                ) {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        let reason = format!("{}: {error}", call.command);
                        failure = Some(AtomicFailure {
                            step: index,
                            ran: None,
                            reason: reason.clone(),
                            locked: false,
                        });
                        return Err(centraid_vault::VaultError::Invariant { context: reason });
                    }
                };
                if outcome.status != CommandStatus::Executed {
                    let ran = Ran {
                        ok: false,
                        output: serde_json::Value::Null,
                        reason: outcome.reason.clone(),
                        predicate: outcome.predicate.clone(),
                        inverse: None,
                    };
                    failure = Some(AtomicFailure {
                        step: index,
                        reason: ran
                            .reason
                            .clone()
                            .unwrap_or_else(|| "the command did not execute".to_owned()),
                        ran: Some(Box::new(ran)),
                        locked: false,
                    });
                    return Err(centraid_vault::VaultError::Invariant {
                        context: "an atomic command was refused or replayed".to_owned(),
                    });
                }
                counted.push((call.command.to_owned(), !outcome.replayed));
                completed.push(Ran {
                    ok: true,
                    output: outcome.output,
                    reason: None,
                    predicate: None,
                    inverse: None,
                });
                index += 1;
            }
            if completed.is_empty() {
                failure = Some(AtomicFailure {
                    step: 0,
                    ran: None,
                    reason: "the confirmed turn has no writes".to_owned(),
                    locked: false,
                });
                return Err(centraid_vault::VaultError::Invariant {
                    context: "atomic confirmation has no writes".to_owned(),
                });
            }
            // Nested command handlers may set their own producer and actor. The outer history
            // record represents this one confirmed Assistant turn, matching CoreDoor.
            outer.set_producer("assist.confirm");
            outer.set_actor(centraid_vault::history::Actor::Assistant);
            Ok((completed, counted))
        });
        match committed {
            Ok(result) => {
                let (runs, counted) = result.value;
                for (command, did_run) in counted {
                    if did_run {
                        count_run(&self.path, &command, "executed");
                    }
                }
                Ok(AtomicDone {
                    runs,
                    tables: result.tables,
                    settled_entities: result.settled_entities,
                })
            }
            Err(error) => Err(failure.unwrap_or(AtomicFailure {
                step: 0,
                ran: None,
                reason: error.to_string(),
                locked: false,
            })),
        }
    }

    fn advance(&self) {
        self.clock.tick();
    }

    fn now_ms(&self) -> i64 {
        self.clock.get()
    }

    fn mint_id(&self) -> String {
        centraid_vault::Ids::next(self.vault.ids())
    }
}

fn command_asked_digest(command: &str, input: &serde_json::Value) -> String {
    fn canonical(value: &serde_json::Value) -> String {
        match value {
            serde_json::Value::Object(object) => {
                let sorted: BTreeMap<_, _> = object.iter().collect();
                let fields = sorted
                    .into_iter()
                    .map(|(name, value)| format!("{name:?}:{}", canonical(value)))
                    .collect::<Vec<_>>();
                format!("{{{}}}", fields.join(","))
            }
            serde_json::Value::Array(items) => format!(
                "[{}]",
                items.iter().map(canonical).collect::<Vec<_>>().join(",")
            ),
            other => other.to_string(),
        }
    }
    blake3::hash(format!("{command}\u{1f}{}", canonical(input)).as_bytes())
        .to_hex()
        .to_string()
}

/// Open a session over the vault FILE at `path`: the clock starts at `now`, and the id sequence
/// is named from the count of the vault's entities, so two sessions over one file never mint the same id and
/// the same file and clock always mint the same ones.
pub fn open_session(
    path: &Path,
    now: jiff::civil::DateTime,
    me: &str,
    flags: Flags,
) -> Result<Session, String> {
    open_session_in(path, now, "Etc/UTC", me, flags)
}

/// [`open_session`] for a person whose days are in the IANA zone `tz` (`now` is their civil
/// today there): the events around it are read in that zone, a repeating series as its
/// occurrences (R-1088-8). The harness passes `Etc/UTC`.
pub fn open_session_in(
    path: &Path,
    now: jiff::civil::DateTime,
    tz: &str,
    me: &str,
    flags: Flags,
) -> Result<Session, String> {
    let clock = SetClock::at(millis_of(now));
    // A probe handle counts the vault's entities, which names this session's id sequence.
    let probe = Handle::open(path, clock.clone(), "nativetools:probe")?;
    let count = probe.table("entity", "id", "id", "id")?.len();
    drop(probe);
    let handle = Handle::open(path, clock, &format!("nativetools:session:{count}:{now}"))?;
    Session::with_door_in(Box::new(handle), now, tz, me, flags)
}
