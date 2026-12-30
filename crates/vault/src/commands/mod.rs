//! The typed command catalogue: definitions, the registry, the gate order.
//!
//! ## What a command is
//!
//! A [`CommandDefinition`] is a name, an owner schema, a JSON schema for its
//! input, an idempotency class, a risk label, its pre- and postconditions, and
//! a handler. **Risk is salience only, not an approval trigger**: a `high` risk
//! does not park a command, and `confirm` is what does — plus the rule that a
//! NON-OWNER invocation parks regardless of risk.
//!
//! The catalogue is two layers ([#1135](https://github.com/srikanth235/centraid/issues/1135)):
//! the **shared verbs** in this module's children — `entity.*`, `tag.*`,
//! `flag.*`, `edge.*`, `container.*`, `blob.*`, `derivative.*`, `person.merge`,
//! `follow.<system>` — each serving every kind that allows it and refusing the
//! rest with a sentence; and the **per-kind verbs** each app registers for its
//! own kinds (`note.create`, `task.complete`, …). A per-kind verb that
//! duplicates a shared verb is not written.
//!
//! ## The gate order, and each gate's reason
//!
//! 1. **Input-schema validation**, with every error run through the sealed
//!    scrub before it reaches a response. A validation message quotes the value
//!    that failed, which for a sealed field is the secret.
//! 2. **Authority**: the principal's declared reach, and whether it may act.
//! 3. **The LIVE definition is what runs.** A predicate is a function; the
//!    registry is Rust, not a table, and nothing is installed into the file.
//! 4. **Preconditions**: the first failure refuses with the author's SENTENCE.
//! 5. **The handler, inside the commit guard** — its writes, the entities it
//!    touched and their search rows land together or not at all.
//! 6. **Postconditions**: a failed one rolls the whole commit back.
//! 7. **The action key**, when the caller sent one, in the same transaction
//!    ([`crate::action_key`]). A refusal and a failure write nothing anywhere:
//!    the sentence goes back to the caller and no row remembers the attempt.
//!
//! ## There is no replay ledger
//!
//! `execute` takes a name and an input, and nothing else: no intent id, no
//! device, no payload hash. The caller is the shell on the device the file is
//! on, so a command that arrives twice **was made twice**: the second delivery
//! runs the handler again (#1029 §1, R-1088-12). The one exception is an `act`
//! that carries a key ([`Vault::execute_keyed`]): the commit records the key,
//! and a delivery repeated after a restart is answered `replayed` and runs
//! nothing (#1146). A write a shell may re-offer without a key is idempotent by
//! its own content, or by an id the phone minted before the first attempt.

macro_rules! status_schema {
    ($before:expr, $values:expr, $after:expr) => {{
        static SCHEMA: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            let values = serde_json::json!($values);
            format!("{}{values}{}", $before, $after)
        });
        SCHEMA.as_str()
    }};
}

pub mod alert;
pub mod arrival;
pub mod birthday;
pub mod blob;
pub mod concept;
pub mod contact_point;
pub mod container;
pub mod csv;
pub mod cycle;
pub mod document;
pub mod document_portable;
pub mod edge;
pub mod entity;
pub mod event;
pub mod event_portable;
pub mod flag;
pub mod follow;
pub mod food;
pub mod goal;
pub mod gym;
pub mod health_log;
pub mod health_portable;
pub mod history;
pub mod ical;
pub mod inline_tag;
pub mod loan;
pub mod locker;
pub mod locker_portable;
pub mod measurement;
pub mod medicine;
pub mod mention;
pub mod money;
pub mod money_repeat;
pub mod note;
pub mod note_portable;
pub mod origin_cursor;
pub mod pdf;
pub mod person;
pub mod person_date;
pub mod person_portable;
pub mod photo;
pub mod photo_portable;
pub mod place;
pub mod reading;
pub mod reminder;
pub mod rule;
pub mod sealed;
pub mod tag;
pub mod task;
pub mod task_filter;
pub mod task_portable;
pub mod task_section;
pub mod thread;
pub mod touch;
pub mod txn;
pub mod txn_import;
pub mod txn_portable;
pub mod vault;
pub mod vault_export;
pub mod water;
pub mod widget;
pub mod workout;

use std::collections::BTreeMap;

use jsonschema::error::ValidationErrorKind;
use rusqlite::Connection;

use crate::action_key;
use crate::clock::Ids;
use crate::error::{COULD_NOT_SAVE, Result, TOO_LONG, VaultError, member_sentence};
use crate::file::Vault;
use crate::log::CommitTx;
use crate::model::Kind;

/// The owner's device acting on the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    device_id: String,
    signature_key: Option<crate::pdf::SignatureKey>,
}

impl Principal {
    #[must_use]
    pub fn with_signature_key(mut self, key: crate::pdf::SignatureKey) -> Self {
        self.signature_key = Some(key);
        self
    }

    #[must_use]
    pub fn owner(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            signature_key: None,
        }
    }
}

/// How safe a command is to run again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idempotency {
    /// Running it twice lands the same state.
    Idempotent,
    /// It must not be run twice for one intent. **Nothing answers a second run
    /// from a ledger** (#1029 §1, R-1088-12): a caller that may re-offer it keys
    /// it by its own content or by an id it minted first.
    Once,
    /// It may be retried freely because it writes nothing a second run would
    /// duplicate — a recompute, a probe.
    RetrySafe,
}

impl Idempotency {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idempotent => "idempotent",
            Self::Once => "once",
            Self::RetrySafe => "retry-safe",
        }
    }
}

/// How loudly a command is presented. **Salience only.**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Low,
    Medium,
    High,
}

impl Risk {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// What a handler is handed.
pub struct CommandCtx<'tx, 'conn> {
    tx: &'tx CommitTx<'conn>,
    /// Run a constituent verb through the same gates, inside this commit. A refusal
    /// rolls back the enclosing command, including any earlier constituents.
    apply: &'tx dyn Fn(&'static str, serde_json::Value) -> Result<serde_json::Value>,
    /// The command being run, so a handler's own error can name itself.
    pub command: &'static str,
    pub input: serde_json::Value,
    pub principal: Principal,
    pub now: String,
    pub now_ms: i64,
    ids: &'tx dyn Ids,
    /// The vault's local content store, when it has one. See [`CommandCtx::blobs`].
    blobs: Option<&'tx (dyn crate::bytes::BlobStore + Send + Sync)>,
    vault_path: &'tx std::path::Path,
    teaching_starter: bool,
}

impl<'conn> CommandCtx<'_, 'conn> {
    /// Whether this note was created by Core's trusted founding path.
    pub(crate) const fn is_teaching_starter(&self) -> bool {
        self.teaching_starter
    }

    /// Path to the vault file on disk (used for device-local sidecar state such as Locker unlock attempts).
    pub(crate) const fn vault_path(&self) -> &std::path::Path {
        self.vault_path
    }

    /// Stamp `vault.first_member_item_at` once on the first non-starter member write.
    pub(crate) fn stamp_first_member_item(&self) -> Result<()> {
        self.connection().execute(
            "UPDATE vault SET first_member_item_at = ?1 WHERE id = 1 AND first_member_item_at IS NULL",
            [self.now_ms],
        )?;
        Ok(())
    }

    /// The cause and quietness this commit's history will settle under.
    pub(crate) fn settling_as(&self) -> crate::history::Settling {
        self.tx.settling_as()
    }

    /// Say this commit is not a quiet save, whatever the caller marked it: a version put back
    /// (a restore, an undo) is a version of its own and never folds into a session.
    pub(crate) fn end_quiet(&self) {
        self.tx.set_quiet(false);
    }

    /// The connection this command writes through — the guard's, so the
    /// commit carries every write.
    #[must_use]
    pub const fn connection(&self) -> &'conn Connection {
        self.tx.connection()
    }

    /// THE BLOB DOOR: where bytes that are not text go.
    ///
    /// `None` means this vault was opened without a content store, and a
    /// handler that needs one must REFUSE rather than write a row pointing at
    /// bytes nothing kept.
    #[must_use]
    pub const fn blobs(&self) -> Option<&(dyn crate::bytes::BlobStore + Send + Sync)> {
        self.blobs
    }

    /// A fresh id.
    pub fn next_id(&self) -> String {
        self.ids.next()
    }

    /// Stamp an entity as changed: `updated_at`, and a place on the
    /// list the search index is rebuilt from at commit.
    ///
    /// **Every command that changes an entity's row, its kind row or its child
    /// rows calls this.** Adding or removing an `about` or `links` edge touches
    /// the note at the edge's start.
    pub fn touch(&self, id: &str) -> Result<()> {
        self.tx.touch(id, &self.now)
    }

    /// Re-index an entity whose own row did not change but whose search text
    /// did.
    pub fn mark_for_index(&self, id: &str) {
        self.tx.mark_for_index(id);
    }

    /// Mint an id and insert the entity row: the first half of every kind's
    /// create. The command inserts the kind row next. Returns the new id.
    pub fn insert_entity(&self, kind: Kind, title: &str) -> Result<String> {
        let id = self.next_id();
        self.insert_entity_as(&id, kind, title)?;
        Ok(id)
    }

    /// [`Self::insert_entity`] for an id the caller minted first (a row a
    /// shell may re-offer, keyed by an id the phone minted).
    ///
    /// # Errors
    /// [`VaultError::InvalidInput`] when `id` is not a canonical UUIDv7: the one id a member's
    /// row has (a seeded slug is founding's alone, #1214 A17); then whatever SQLite refused.
    pub fn insert_entity_as(&self, id: &str, kind: Kind, title: &str) -> Result<()> {
        self.insert_entity_in(id, kind, title, None)
    }

    /// [`Self::insert_entity_as`] born in a home: `parent` holds it.
    pub fn insert_entity_in(
        &self,
        id: &str,
        kind: Kind,
        title: &str,
        parent: Option<&str>,
    ) -> Result<()> {
        if !crate::model::is_minted_id(id) {
            return Err(VaultError::InvalidInput {
                name: "id".to_owned(),
                detail: "an id is a lowercase UUIDv7".to_owned(),
            });
        }
        let spec = kind.spec();
        if parent.is_none() && !spec.may_be_top {
            return Err(VaultError::InvalidInput {
                name: "parent_id".to_owned(),
                detail: format!("a {} must sit in a home", kind.noun()),
            });
        }
        if !title.is_empty() && !spec.may_be_named {
            return Err(VaultError::InvalidInput {
                name: "title".to_owned(),
                detail: format!("a {} cannot carry a title", kind.noun()),
            });
        }
        if title.trim().is_empty() && !spec.may_be_unnamed {
            return Err(VaultError::InvalidInput {
                name: "title".to_owned(),
                detail: format!("a {} needs a title", kind.noun()),
            });
        }
        self.tx.insert_entity_in_inner(
            id,
            kind,
            title,
            parent,
            &self.now,
            !self.teaching_starter,
        )?;
        // A new item may be the title a note's `[[link]]` has been waiting for.
        mention::resolve_waiting(self, id)
    }

    /// [`Self::insert_entity`] born in a home.
    pub fn insert_entity_under(
        &self,
        kind: Kind,
        title: &str,
        parent: Option<&str>,
    ) -> Result<String> {
        let id = self.next_id();
        self.insert_entity_in(&id, kind, title, parent)?;
        Ok(id)
    }

    /// A required string input.
    pub fn required_str(&self, key: &str) -> Result<&str> {
        self.input
            .get(key)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| VaultError::InvalidInput {
                name: key.to_owned(),
                detail: "a required string is missing".to_owned(),
            })
    }

    /// An optional string input.
    #[must_use]
    pub fn optional_str(&self, key: &str) -> Option<&str> {
        self.input.get(key).and_then(serde_json::Value::as_str)
    }

    /// The rows a shared verb is asked to act on: `id`, then each of `ids`, once each. A verb
    /// that takes either acts on all of them in the one commit it runs in.
    #[must_use]
    pub fn target_ids(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        let listed = self
            .input
            .get("ids")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str);
        for id in self.optional_str("id").into_iter().chain(listed) {
            if !found.iter().any(|seen| seen == id) {
                found.push(id.to_owned());
            }
        }
        found
    }

    /// This command's context as it is for one of its target rows alone: the same input with
    /// `id` set to `id` and `ids` gone, so the checks and writes a verb has for one row serve each
    /// row of many.
    #[must_use]
    pub fn for_target(&self, id: &str) -> CommandCtx<'_, 'conn> {
        let mut input = self.input.clone();
        if let Some(map) = input.as_object_mut() {
            map.remove("ids");
            map.insert("id".to_owned(), serde_json::Value::String(id.to_owned()));
        }
        CommandCtx {
            tx: self.tx,
            apply: self.apply,
            command: self.command,
            input,
            principal: self.principal.clone(),
            now: self.now.clone(),
            now_ms: self.now_ms,
            ids: self.ids,
            blobs: self.blobs,
            vault_path: self.vault_path,
            teaching_starter: self.teaching_starter,
        }
    }

    /// Run a one-row check against every target row; the first sentence is the refusal.
    ///
    /// # Errors
    /// What the check returns.
    pub fn check_each(
        &self,
        check: fn(&CommandCtx<'_, '_>) -> Result<Option<String>>,
    ) -> Result<Option<String>> {
        for id in self.target_ids() {
            if let Some(sentence) = check(&self.for_target(&id))? {
                return Ok(Some(sentence));
            }
        }
        Ok(None)
    }

    /// Deserialize the command's JSON input into a typed input struct.
    ///
    /// # Errors
    /// [`VaultError::InvalidInput`] if `self.input` does not match `T`.
    pub fn parse_input<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.input.clone()).map_err(|error| {
            let detail = error.to_string();
            // serde names the key in "missing field `x`" and "unknown field `x`"; report it.
            let name = detail
                .split_once("field `")
                .and_then(|(_, rest)| rest.split_once('`'))
                .map_or_else(|| self.command.to_owned(), |(key, _)| key.to_owned());
            VaultError::InvalidInput { name, detail }
        })
    }
}

/// Deserialize an optional nullable patch field into `Option<Option<T>>`:
/// absent key → `None` (via `#[serde(default)]`), explicit `null` → `Some(None)`,
/// explicit value → `Some(Some(v))`.
pub(crate) fn deserialize_patch<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    serde::Deserialize::deserialize(deserializer).map(Some)
}

/// A handler's body.
pub type CommandHandler = fn(&CommandCtx<'_, '_>) -> Result<serde_json::Value>;

/// One condition, and the SENTENCE it says when it does not hold.
///
/// A condition returns `None` when it holds and an owner-facing sentence when
/// it does not — never a boolean. The sentence is the thing a member reads, and
/// a boolean forces the caller to invent one.
#[derive(Clone, Copy)]
pub struct CommandCondition {
    /// The raw predicate, for the audit trail. The owner never sees it.
    pub predicate: &'static str,
    pub check: fn(&CommandCtx<'_, '_>) -> Result<Option<String>>,
}

/// A registered command.
pub struct CommandDefinition {
    pub name: &'static str,
    pub owner_schema: &'static str,
    /// A JSON Schema, as text, compiled once at registration.
    pub input_schema: &'static str,
    pub idempotency: Idempotency,
    pub risk: Risk,
    /// A non-owner invocation parks regardless of risk; this is the owner-facing
    /// confirmation on top of that.
    pub confirm: bool,
    pub preconditions: &'static [CommandCondition],
    pub postconditions: &'static [CommandCondition],
    pub handler: CommandHandler,
    /// Input keys whose values are secrets: scrubbed out of a message before it leaves.
    pub sealed_input: &'static [&'static str],
}

impl CommandDefinition {
    /// A low-risk, unconfirmed command with no postconditions and no sealed
    /// input: what almost every shared verb is.
    #[must_use]
    pub const fn plain(
        name: &'static str,
        owner_schema: &'static str,
        input_schema: &'static str,
        idempotency: Idempotency,
        preconditions: &'static [CommandCondition],
        handler: CommandHandler,
    ) -> Self {
        Self {
            name,
            owner_schema,
            input_schema,
            idempotency,
            risk: Risk::Low,
            confirm: false,
            preconditions,
            postconditions: &[],
            handler,
            sealed_input: &[],
        }
    }
}

/// A command plus its compiled validator.
pub struct Registered {
    pub definition: CommandDefinition,
    validator: jsonschema::Validator,
    schema: serde_json::Value,
}

impl Registered {
    #[must_use]
    pub const fn schema(&self) -> &serde_json::Value {
        &self.schema
    }
}

/// The catalogue.
#[derive(Default)]
pub struct Registry {
    commands: BTreeMap<String, Registered>,
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The registry the phone serves: every command this build carries.
    pub fn with_system_commands() -> Result<Self> {
        let mut registry = Self::new();
        let modules: &[fn() -> Vec<CommandDefinition>] = &[
            alert::definitions,
            blob::definitions,
            concept::definitions,
            contact_point::definitions,
            container::definitions,
            document::definitions,
            pdf::definitions,
            document_portable::definitions,
            edge::definitions,
            entity::definitions,
            event::definitions,
            event_portable::definitions,
            flag::definitions,
            follow::definitions,
            gym::definitions,
            health_log::definitions,
            health_portable::definitions,
            history::definitions,
            medicine::definitions,
            cycle::definitions,
            water::definitions,
            food::definitions,
            measurement::definitions,
            locker::definitions,
            goal::definitions,
            loan::definitions,
            money::definitions,
            money_repeat::definitions,
            note::definitions,
            mention::definitions,
            person::definitions,
            birthday::definitions,
            reading::definitions,
            person_date::definitions,
            photo::definitions,
            photo_portable::definitions,
            place::definitions,
            reminder::definitions,
            rule::definitions,
            tag::definitions,
            thread::definitions,
            task::definitions,
            task_filter::definitions,
            widget::definitions,
            task_portable::definitions,
            task_section::definitions,
            touch::definitions,
            txn::definitions,
            txn_portable::definitions,
            txn_import::definitions,
            vault::definitions,
            vault_export::definitions,
            workout::definitions,
        ];
        for definitions in modules.iter().copied() {
            for definition in definitions() {
                registry.register(definition)?;
            }
        }
        Ok(registry)
    }

    /// Register one command, compiling its schema.
    ///
    /// A duplicate name is refused rather than overwritten: two definitions
    /// under one name means whichever registered last runs, which is the kind
    /// of ordering dependency nobody finds.
    pub fn register(&mut self, definition: CommandDefinition) -> Result<()> {
        if self.commands.contains_key(definition.name) {
            return Err(VaultError::Invariant {
                context: format!("`{}` is registered twice", definition.name),
            });
        }
        if !definition
            .name
            .starts_with(&format!("{}.", definition.owner_schema))
        {
            return Err(VaultError::Invariant {
                context: format!(
                    "`{}` is owned by `{}` and must be named `{}.…`",
                    definition.name, definition.owner_schema, definition.owner_schema
                ),
            });
        }
        let schema: serde_json::Value =
            serde_json::from_str(definition.input_schema).map_err(|source| VaultError::Json {
                context: format!("`{}`'s input schema is not JSON", definition.name),
                source,
            })?;
        let validator =
            jsonschema::validator_for(&schema).map_err(|error| VaultError::Invariant {
                context: format!("`{}`'s input schema is not valid: {error}", definition.name),
            })?;
        self.commands.insert(
            definition.name.to_owned(),
            Registered {
                definition,
                validator,
                schema,
            },
        );
        Ok(())
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Registered> {
        self.commands.get(name)
    }

    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.commands.keys().map(String::as_str).collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// What a caller asks for.
#[derive(Debug, Clone)]
pub struct Command {
    pub name: String,
    pub input: serde_json::Value,
    /// A QUIET save: an editor's autosave, which the caller says it is (never inferred from the
    /// name). Its history may fold into the session of the last one; see [`crate::history`].
    pub quiet: bool,
    /// WHO ACTED (B4): the member by hand unless the door the command came through says otherwise
    /// (the chat's door, a follow pass for its origin). It is said by the door, never inferred
    /// from the command's name or input, and it is written to the revisions the commit keeps
    /// ([`crate::history::Actor`]).
    pub actor: crate::history::Actor,
    /// Trusted Core-only founding metadata. Never read from command JSON.
    teaching_starter: bool,
}

/// Commands whose caller supplies the identity of a newly-created entity. Validate these before
/// their handler can reach `insert_entity_as`, so malformed identities are ordinary refusals.
const CALLER_MINTED_ID_COMMANDS: &[&str] = &[
    "account.add",
    "category.add",
    "container.create",
    "cycle_day.add",
    "document.add",
    "document.create_text",
    "document.create_pdf",
    "event.propose",
    "goal.add",
    "vault.widget_create",
    "food_entry.add",
    "workout.add",
    "medicine.add",
    "note.create",
    "person.add",
    "photo.add",
    "place.add",
    "reading.add",
    "rule.add",
    "task.add",
    "touch.log",
    "txn.add",
    "txn.add_repeat",
    "txn.transfer",
    "reading.log",
    "workout.log",
];

fn caller_minted_id_refusal(command: &str, input: &serde_json::Value) -> Option<String> {
    let field = if command == "locker.add_item" {
        Some("item_id")
    } else if (command == "person.save"
        && input.get("create") == Some(&serde_json::Value::Bool(true)))
        || CALLER_MINTED_ID_COMMANDS.contains(&command)
    {
        Some("id")
    } else {
        None
    }?;
    let id = input.get(field)?.as_str()?;
    (!crate::model::is_minted_id(id))
        .then(|| format!("`{field}` must be a lowercase UUIDv7 minted by this phone."))
}

impl Command {
    #[must_use]
    pub fn new(name: impl Into<String>, input: serde_json::Value) -> Self {
        Self {
            name: name.into(),
            input,
            quiet: false,
            actor: crate::history::Actor::Member,
            teaching_starter: false,
        }
    }

    /// Core's founding path: create one note marked as a teaching starter.
    /// The marker is out-of-band metadata and cannot be supplied in command input.
    #[must_use]
    pub fn teaching_starter_note(input: serde_json::Value) -> Self {
        Self {
            name: "note.create".to_owned(),
            input,
            quiet: false,
            actor: crate::history::Actor::Member,
            teaching_starter: true,
        }
    }

    /// This command as made by the assistant (the chat's door: `by("assist")`), not by the
    /// member's own hand.
    #[must_use]
    pub fn by(mut self, door: &'static str) -> Self {
        debug_assert_eq!(
            door, "assist",
            "the chat's door is the only one that says `by`"
        );
        self.actor = crate::history::Actor::Assistant;
        self
    }

    /// This command as made by `actor`.
    #[must_use]
    pub fn as_actor(mut self, actor: crate::history::Actor) -> Self {
        self.actor = actor;
        self
    }

    /// This command as a quiet save (an editor's autosave).
    #[must_use]
    pub const fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandStatus {
    Executed,
    /// The gate refused it, with a sentence in [`CommandOutcome::reason`].
    Failed,
}

/// What running a command produced.
#[derive(Debug, Clone)]
pub struct CommandOutcome {
    pub status: CommandStatus,
    /// The tables this command changed, from the commit guard's
    /// `update_hook`. What a change event is made of (#1029 §1).
    pub tables: Vec<String>,
    pub output: serde_json::Value,
    /// Entity states this command actually changed, with revision heads settled before its
    /// transaction committed. Internal callers use this for race-safe inverse construction;
    /// it contains no row images or secret field values.
    pub settled_entities: Vec<crate::SettledEntity>,
    /// The owner-facing sentence, on a refusal.
    pub reason: Option<String>,
    /// What refused, as the gate or its author wrote it: for logs and tests, never a screen.
    pub detail: Option<String>,
    /// The raw predicate that refused.
    pub predicate: Option<String>,
    /// Whether this is the answer to a run an earlier delivery of the same
    /// `act` key already made: nothing was run, and `output` and `tables` are
    /// empty because the action key keeps a digest and not an answer.
    pub replayed: bool,
}

impl Vault {
    /// Run a command through the gate order.
    pub fn execute(
        &self,
        registry: &Registry,
        principal: &Principal,
        command: &Command,
    ) -> Result<CommandOutcome> {
        self.execute_keyed(registry, principal, command, None)
    }

    /// The run an `act` key already names, if the vault holds one: what a
    /// caller asks before it runs anything, so a delivery repeated after a
    /// restart is answered and not run again (#1146).
    ///
    /// # Errors
    /// The read's own.
    pub fn recall_key(&self, key: &str) -> Result<Option<action_key::Recalled>> {
        self.read(|connection| action_key::recall(connection, key))
    }

    /// [`execute`](Self::execute), recording `keyed` with the commit when it
    /// executes. A key the vault already holds is answered inside the commit
    /// (`replayed`) and nothing runs, so two deliveries racing for the write
    /// lock still run once.
    pub fn execute_keyed(
        &self,
        registry: &Registry,
        principal: &Principal,
        command: &Command,
        keyed: Option<&action_key::KeyMark<'_>>,
    ) -> Result<CommandOutcome> {
        self.execute_keyed_if(registry, principal, command, keyed, |_, asked| {
            Some(asked.to_owned())
        })
    }

    pub fn execute_keyed_if(
        &self,
        registry: &Registry,
        principal: &Principal,
        command: &Command,
        keyed: Option<&action_key::KeyMark<'_>>,
        receipt: fn(&serde_json::Value, &str) -> Option<String>,
    ) -> Result<CommandOutcome> {
        // Gate 3, first in the code because it is what the rest is about: the
        // LIVE definition.
        let entry = registry
            .get(&command.name)
            .ok_or_else(|| VaultError::UnknownCommand {
                name: command.name.clone(),
            })?;
        let definition = &entry.definition;

        // Gate 1. Validation, with the scrub on every message.
        let mut too_long = false;
        let invalid: Vec<String> = entry
            .validator
            .iter_errors(&command.input)
            .map(|error| {
                too_long |= matches!(error.kind, ValidationErrorKind::MaxLength { .. });
                sealed::scrub_sealed(
                    &format!("{}: {error}", error.instance_path),
                    definition.sealed_input,
                    &command.input,
                )
            })
            .collect();

        let ran = self.commit(|tx| {
            tx.set_producer(&command.name);
            tx.set_actor(command.actor.clone());
            tx.set_quiet(command.quiet);
            let connection = tx.connection();
            if let Some(mark) = keyed
                && action_key::recall(connection, mark.key)?.is_some()
            {
                return Ok(Ran {
                    refusal: None,
                    output: serde_json::Value::Null,
                    replayed: true,
                });
            }
            // Every handler nested in one outer commit receives the same instant. Ordinary
            // one-command commits pin their instant here as well.
            let at = tx.instant(|| self.clock().now_text());
            let refused = |member: &str, detail: String, predicate: &str| -> Result<Ran> {
                Ok(Ran {
                    refusal: Some(Refusal {
                        reason: member.to_owned(),
                        detail,
                        predicate: predicate.to_owned(),
                    }),
                    output: serde_json::Value::Null,
                    replayed: false,
                })
            };

            if let Some(sentence) = caller_minted_id_refusal(&command.name, &command.input) {
                return refused(COULD_NOT_SAVE, sentence, "caller_minted_id");
            }
            if !invalid.is_empty() {
                let member = if too_long { TOO_LONG } else { COULD_NOT_SAVE };
                return refused(member, invalid.join("; "), "schema");
            }

            let now_ms = crate::clock::parse_iso_ms(&at).unwrap_or_else(|| self.clock().now_ms());
            let apply = |name: &'static str, input| {
                let mut part = Command::new(name, input).as_actor(command.actor.clone());
                part.quiet = command.quiet;
                let outcome = self.execute(registry, principal, &part)?;
                tx.set_producer(&command.name);
                if let Some(sentence) = outcome.reason {
                    return Err(VaultError::Refused { sentence });
                }
                Ok(outcome.output)
            };
            let ctx = CommandCtx {
                tx,
                apply: &apply,
                command: definition.name,
                input: command.input.clone(),
                principal: principal.clone(),
                now: at.clone(),
                now_ms,
                ids: self.ids(),
                blobs: self.blobs(),
                vault_path: self.path(),
                teaching_starter: command.teaching_starter,
            };

            // Gate 4. The first failure refuses, with the author's sentence
            // and the raw predicate.
            for condition in definition.preconditions {
                if let Some(sentence) = (condition.check)(&ctx)? {
                    let member = member_sentence(&sentence).unwrap_or(COULD_NOT_SAVE);
                    return refused(member, sentence.clone(), condition.predicate);
                }
            }

            // Gate 5. Inside the guard, so the writes are one commit.
            let output = (definition.handler)(&ctx)?;

            // Binary files live outside SQLite. Defer unlinking to the outermost successful
            // commit so a later command refusal can roll back rows without losing bytes, and
            // the commit guard can recheck that no later command claimed the same hash.
            if let Some(released) = output.get("released").and_then(serde_json::Value::as_array) {
                for hash in released.iter().filter_map(serde_json::Value::as_str) {
                    tx.defer_blob_release(hash);
                }
            }

            // Gate 6. A FAILED POSTCONDITION ROLLS THE WHOLE COMMIT BACK. The
            // handler's writes are not "mostly right"; either the command's own
            // statement about what it did holds, or the command did not happen.
            for condition in definition.postconditions {
                if let Some(sentence) = (condition.check)(&ctx)? {
                    return Err(VaultError::Invariant {
                        context: format!(
                            "`{}` broke its own postcondition `{}`: {sentence}",
                            definition.name, condition.predicate
                        ),
                    });
                }
            }

            // Gate 7.
            if let Some(mark) = keyed
                && let Some(asked) = receipt(&output, mark.asked)
            {
                action_key::remember(
                    connection,
                    &action_key::KeyMark {
                        asked: &asked,
                        ..*mark
                    },
                    self.clock(),
                )?;
            }
            Ok(Ran {
                refusal: None,
                output,
                replayed: false,
            })
        });

        let result = ran?;

        let Ran {
            refusal,
            output,
            replayed,
        } = result.value;
        let (status, reason, detail, predicate) = match refusal {
            Some(refusal) => (
                CommandStatus::Failed,
                Some(refusal.reason),
                Some(refusal.detail),
                Some(refusal.predicate),
            ),
            None => (CommandStatus::Executed, None, None, None),
        };
        Ok(CommandOutcome {
            status,
            tables: result.tables,
            output,
            settled_entities: if status == CommandStatus::Executed && !replayed {
                result.settled_entities
            } else {
                Vec::new()
            },
            reason,
            detail,
            predicate,
            replayed,
        })
    }
}

struct Refusal {
    reason: String,
    detail: String,
    predicate: String,
}

/// What the gate's transaction produced.
struct Ran {
    replayed: bool,
    refusal: Option<Refusal>,
    output: serde_json::Value,
}
