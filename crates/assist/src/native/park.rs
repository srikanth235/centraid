//! PARK: a write that is planned, and shown to the model, but not made until the member taps
//! (#1088, R-1088-2, R-1088-6, R-1088-10).
//!
//! On the phone every write waits for the member's tap. The runtime still plans it as it always
//! has and shows the model what it was trained to see after a write: the change lines of the
//! row, the `created:` echo, the diff. It does that against a PATCHED COPY OF THE WORLD instead
//! of the vault: `apply` takes the command a step would have run and does to the in-memory
//! [`World`] what the vault's command does to its tables, as far as the model's rows can tell.
//! Every later call of the turn then reads the patched world, so a `more=true` chain that names a
//! row the first write created works, and the observation text is the one a run would have shown.
//!
//! # The pending write
//!
//! The steps themselves are kept, in order, as [`ParkedStep`]s. The step that ends the turn carries
//! them as `effect.pending` ([`PendingWrite`]): one per session, in memory, dismissed by a new
//! message and inert in a reopened thread. [`Session::confirm`] checks that the rows the steps
//! address still read as they did, submits the steps through [`crate::native::door::Door::act_atomic`]
//! as one transaction, and reads the vault after commit; [`Session::dismiss`] puts the session back
//! as the turn found it. `Door` documents what the core owes both.
//!
//! # What a patch owes the vault
//!
//! * The refusals the runtime acts on (`Session::refusal`): the id of
//!   the check that fails and its sentence are the vault's own, and a refusal changes nothing.
//! * For each implemented patch, the shape of every row it touches, field for field, as
//!   `World::load` would read it back. Focused tests in `tests/park.rs` and
//!   `nativetools/tests/park_shadow.rs` compare selected commands against a real vault; they do not
//!   claim coverage of every reachable `(verb, kind)`.
//! * Ids: a row the runtime names before its command (`Door::mint_id`) keeps that id, a person
//!   included (the vault honours a seat-minted party id); an id the vault makes inside a command
//!   (an album's revision) is minted here for the card and replaced by the real one when
//!   its step runs, in the later steps and in the undo memory.
//!
//! # What a patch cannot know
//!
//! The task patch computes successors for supported recurrence inputs from the rule, due, anchor,
//! and zone already held in `World`; unsupported inputs remain explicit errors. A trigger's
//! `updated` stamp comes from the host clock and is not compared. A command this file does not name
//! is an error, never a guess.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::native::door::{AtomicPlan, AtomicStep, Call, Inverse, Ran};
use crate::native::meta::{FieldType, Kind, Verb, Via};
use crate::native::world::{Edge, Key, Row, Val, World};

/// What a session does with a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Writes {
    /// The vault runs every step (the harness, and every run the model was trained on).
    #[default]
    Run,
    /// No step reaches the vault: it is applied to a patched copy of the world and parked.
    Park,
    /// The vault runs every step AND the patched world follows it; after each write the two are
    /// compared and a difference is kept (`Session::take_drift`). The check that holds `apply` to
    /// the vault; the harness binary takes it as `--writes shadow`.
    Shadow,
}

impl Writes {
    /// The flag spelling (`--writes run|park|shadow`).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "run" => Some(Self::Run),
            "park" => Some(Self::Park),
            "shadow" => Some(Self::Shadow),
            _ => None,
        }
    }
}

/// One step the turn would have run, and what the patch said it produced.
#[derive(Debug, Clone, PartialEq)]
pub struct ParkedStep {
    /// The write call of the turn that made the step (an index into its calls, in order).
    pub call: usize,
    /// What the step runs: the manifest action, with its command.
    pub act: Call,
    pub input: Value,
    /// The patched world's answer: an id the vault mints inside a command (a `revision_id`, the
    /// successor of a repeating task) is a placeholder the real run replaces. A created row's id is
    /// not one: the call names it before the command runs (`Writes::Park` pre-mints it) and the
    /// vault honours it.
    pub output: Value,
}

/// The state a parking session keeps.
#[derive(Debug, Default)]
pub(crate) struct ParkState {
    /// The vault as the parked steps would leave it. `None` in [`Writes::Run`].
    pub world: Option<World>,
    /// Every step applied since the last settle, in order.
    pub steps: Vec<ParkedStep>,
    /// [`Writes::Shadow`]: where the patched world and the vault part.
    pub drift: Vec<String>,
    /// Albums deleted by a parked step, by the revision id the delete answered: what
    /// `media.restore_album` puts back.
    pub bin: BTreeMap<String, (Row, Vec<Edge>)>,
    /// The world the turn planned its writes against: the vault's, as read when the turn began.
    pub before: Option<World>,
    /// The call the running step parked, until `park_capture` has its final text.
    pub call: Option<ParkedCall>,
    /// Every call of the turn that parked something.
    pub calls: Vec<ParkedCall>,
    /// What the session remembered before the turn: what a dismissal puts back.
    pub memory: Option<Memory>,
    /// The one pending write of the session (R-1088-10).
    pub pending: Option<PendingWrite>,
    /// The last confirm, kept so one sent twice answers the same and writes once.
    pub confirmed: Option<(String, Confirmed)>,
}

/// One call that parked a write: the verb, the lines it showed for the rows it changed and the
/// text it ended in. A confirm regenerates the lines from the vault's own before and after.
#[derive(Debug, Clone)]
pub(crate) struct ParkedCall {
    pub verb: Verb,
    /// `(row, its #n, the change line shown)`.
    pub lines: Vec<(Key, usize, String)>,
    /// The same rows as facts, for the card (`native_turn` says them in words).
    pub changes: Vec<RowChange>,
    /// Rows the call changes beyond the ones listed.
    pub more: usize,
    pub text: String,
}

/// A field a parked write moves, spelled for display: `due`, `"Call plumber"`, `tomorrow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub field: String,
    /// `None` when the row had no value before (or does not exist yet).
    pub from: Option<String>,
    /// `None` when the value goes away.
    pub to: Option<String>,
}

/// A link a parked write makes or breaks: the row is now in, or no longer in, this container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkChange {
    pub added: bool,
    pub kind: &'static str,
    pub title: String,
}

/// ONE ROW A PARKED CALL CHANGES, as facts: the kind and title of the row, what moves on it and
/// the links it gains or loses. The card says it in words (`native_turn`); the model's change
/// line is the same change spelled for the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowChange {
    /// The verb's name: `complete`, `delete`, `add_to`…
    pub verb: &'static str,
    pub kind: &'static str,
    pub title: String,
    /// The row did not exist before the call; `fields` are its starting values.
    pub created: bool,
    pub fields: Vec<FieldChange>,
    pub links: Vec<LinkChange>,
    /// The name the kind's one date goes by in `fields` (`due`, `starts`...): the card reads
    /// its "when" from that field.
    pub date_label: &'static str,
}

/// Whether a verb deletes, removes or cancels: the writes a card asks twice for.
#[must_use]
pub fn destructive_verb(verb: &str) -> bool {
    matches!(verb, "delete" | "remove_from" | "cancel")
}

/// What the session remembers of a conversation that a write changes, as it was when the turn
/// began: a dismissed turn leaves none of it behind.
#[derive(Debug, Clone)]
pub(crate) struct Memory {
    writes: usize,
    undone: std::collections::BTreeSet<usize>,
    noops: std::collections::BTreeSet<usize>,
    acted: std::collections::BTreeSet<usize>,
    created: Vec<usize>,
    marks: Vec<crate::native::session::Mark>,
}

/// THE PENDING WRITE: every write of one turn, planned against a patched world and waiting for the
/// member's tap (R-1088-2, R-1088-6). One per session, in memory (R-1088-10): a new message
/// dismisses it, and a reopened thread starts a fresh session that never had it.
#[derive(Debug, Clone)]
pub struct PendingWrite {
    pub id: String,
    pub turn: usize,
    /// The verbs of the turn's write calls, in order.
    pub verbs: Vec<&'static str>,
    /// The commands a confirm runs, in order.
    pub steps: Vec<ParkedStep>,
    /// What the card says will change: the change lines the calls showed the model.
    pub preview: Vec<String>,
    /// The same rows as facts, in order: what the member's card is made of.
    pub changes: Vec<RowChange>,
    /// Rows the calls change beyond the ones listed (a bulk write lists its first twelve).
    pub more: usize,
    /// What `undo` would run to take it back, and what it cannot take back.
    pub inverses: Vec<(String, Value)>,
    pub not_undoable: Vec<String>,
    /// How each row the steps address read when they were planned: a confirm that finds any of them
    /// read differently is stale.
    base: BTreeMap<Key, String>,
    before: World,
    calls: Vec<ParkedCall>,
}

impl PendingWrite {
    /// Whether the card should ask twice: a delete or a removal, a cancel, a money write, or
    /// anything the vault cannot take back.
    #[must_use]
    pub fn destructive(&self) -> bool {
        !self.not_undoable.is_empty() || self.verbs.iter().any(|verb| destructive_verb(verb))
    }

    /// The secrets the member typed into this write's steps (#1135), which the runtime holds only
    /// here: the log, the stored question and the card carry the placeholder.
    #[must_use]
    pub fn typed_secrets(&self) -> Vec<String> {
        self.steps
            .iter()
            .flat_map(|step| crate::native::member::typed_secrets(&step.input))
            .collect()
    }

    /// The pending write as the core hands it to the shell.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "turn": self.turn,
            "verbs": self.verbs,
            "preview": self.preview,
            "steps": self.steps.iter().map(|step| json!({"command": step.act.command, "input": crate::native::member::masked(&step.input)})).collect::<Vec<_>>(),
            "destructive": self.destructive(),
            "not_undoable": self.not_undoable,
        })
    }
}

/// Adapter from the already parked command sequence to Core's atomic transaction boundary.
/// Placeholder identifiers are substituted only from successful earlier command receipts.
struct PendingAtomicPlan<'a> {
    pending: &'a PendingWrite,
    order: Vec<usize>,
    aliases: BTreeMap<String, String>,
    next: usize,
    mapped: usize,
}

impl<'a> PendingAtomicPlan<'a> {
    fn new(pending: &'a PendingWrite) -> Self {
        let rounds = pending.calls.len()
            + usize::from(
                pending
                    .steps
                    .iter()
                    .any(|step| step.call >= pending.calls.len()),
            );
        let order = (0..rounds)
            .flat_map(|round| {
                pending
                    .steps
                    .iter()
                    .enumerate()
                    .filter(move |(_, step)| step.call.min(pending.calls.len()) == round)
                    .map(|(index, _)| index)
            })
            .collect();
        Self {
            pending,
            order,
            aliases: BTreeMap::new(),
            next: 0,
            mapped: 0,
        }
    }

    fn step_index(&self, execution_index: usize) -> Option<usize> {
        self.order.get(execution_index).copied()
    }
}

impl AtomicPlan for PendingAtomicPlan<'_> {
    fn next(&mut self, completed: &[Ran]) -> Option<AtomicStep> {
        // Apply any id remapping returned by the previous successful step before constructing this
        // input. Core calls next after each command while the transaction is still open.
        while self.mapped < completed.len() {
            let step_index = self.step_index(self.mapped)?;
            let parked = &self.pending.steps[step_index];
            if let (Some(expected), Some(actual)) = (
                parked.output.as_object(),
                completed[self.mapped].output.as_object(),
            ) {
                for (field, placeholder) in expected {
                    if let (Some(placeholder), Some(actual)) = (
                        placeholder.as_str(),
                        actual.get(field).and_then(Value::as_str),
                    ) && placeholder != actual
                    {
                        self.aliases
                            .insert(placeholder.to_owned(), actual.to_owned());
                    }
                }
            }
            self.mapped += 1;
        }
        let step_index = self.step_index(self.next)?;
        let parked = &self.pending.steps[step_index];
        let mut input = parked.input.clone();
        substitute(&mut input, &self.aliases);
        let result = AtomicStep {
            key: format!("{}:{step_index}", self.pending.id),
            call: parked.act,
            input,
        };
        self.next += 1;
        Some(result)
    }
}

/// What a confirm did.
#[derive(Debug, Clone, PartialEq)]
pub enum Confirmed {
    /// Every step ran. `text` is the vault's own after-write observation of the turn (the parked
    /// text, with the change lines read back from the vault) and `diff` its effect.
    Done {
        text: String,
        diff: Value,
        steps: usize,
        /// What takes each write back, one entry per write in the order they ran; a write with no
        /// inverse is an empty entry. The card draws one line per entry.
        undo: Vec<Inverse>,
    },
    /// A row the steps address reads differently than when they were planned: nothing ran.
    Stale { rows: Vec<String> },
    /// The vault refused a confirmed turn. The atomic door rolled back every step.
    Refused {
        step: usize,
        command: String,
        predicate: String,
        reason: String,
        landed: usize,
        /// Reversals for steps that landed before this refusal, in execution order.
        undo: Vec<Inverse>,
    },
    /// A step seals a secret the member typed and the Locker is shut: nothing ran, and the card
    /// is still waiting. The member unlocks and taps again.
    Locked,
    /// No pending write by that id: dismissed, replaced, or never made.
    Unknown,
}

impl Confirmed {
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::Done {
                text, diff, steps, ..
            } => {
                json!({"status": "done", "text": text, "diff": diff, "steps": steps})
            }
            Self::Stale { rows } => json!({"status": "stale", "rows": rows}),
            Self::Refused {
                step,
                command,
                predicate,
                reason,
                landed,
                undo,
            } => json!({
                "status": "refused", "step": step, "command": command,
                "predicate": predicate, "reason": reason, "landed": landed,
                "undo": undo.iter().map(|item| json!({"app":item.app,"wire":item.wire})).collect::<Vec<_>>(),
            }),
            Self::Locked => json!({"status": "locked"}),
            Self::Unknown => json!({"status": "unknown"}),
        }
    }
}

/// What a patch needs of the session.
pub(crate) struct Cx {
    pub now: String,
}

pub(super) fn ok(output: Value) -> Ran {
    Ran {
        ok: true,
        output,
        reason: None,
        predicate: None,
        inverse: None,
    }
}

pub(super) fn refused(predicate: &str, reason: &str) -> Ran {
    Ran {
        ok: false,
        output: Value::Null,
        reason: Some(reason.to_owned()),
        predicate: Some(predicate.to_owned()),
        inverse: None,
    }
}

fn text<'v>(input: &'v Value, key: &str) -> Option<&'v str> {
    input.get(key).and_then(Value::as_str)
}

impl Cx {}

/// How long a trashed row stays restorable.
const PURGE_MS: i64 = 30 * 86_400_000;

/// The instant a row trashed now is purged, in the shape the column holds.
fn purge_at(now: &str) -> String {
    let millis = centraid_vault::clock::parse_iso_ms(now).unwrap_or_default();
    centraid_vault::clock::format_iso_ms(millis + PURGE_MS)
}

fn edge(world: &mut World, from: Key, to: Key, via: Via) {
    if world.rows.contains_key(&from) && world.rows.contains_key(&to) {
        world.edges.push(Edge { from, to, via });
        world.edges.sort();
        world.edges.dedup();
    }
}

fn unlink(world: &mut World, keep: impl Fn(&Edge) -> bool) {
    world.edges.retain(keep);
}

/// A trashed row: dated shut now, restorable for the window.
fn trash(row: &mut Row, cx: &Cx) {
    row.trashed = true;
    row.updated = cx.now.clone();
    row.extra.insert("purge_at", purge_at(&cx.now));
}

fn untrash(row: &mut Row, cx: &Cx) {
    row.trashed = false;
    row.updated = cx.now.clone();
    row.extra.remove("purge_at");
}

/// Apply one command to the patched world: what the vault's command does, as far as the model's
/// rows can tell. A refusal is a value and changes nothing; an `Err` is a command this file does
/// not know.
pub(crate) fn apply(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    cx: &Cx,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "note.create" => create_note(world, cx, input),
        "person.add_note" => add_person_note(world, cx, input),
        "document.create_text" => crate::native::park_document::create_text(world, cx, input),
        "document.edit" => crate::native::park_document::edit(world, cx, input),
        "txn.unlink_transfer" => crate::native::park_transfer::unlink(world, input),
        "txn.link_transfer" => crate::native::park_transfer::link(world, input),
        "person.add" => add_person(world, cx, input),
        "container.create" => create_container(world, cx, input),
        "account.add" => add_account(world, cx, input),
        "task.add" => add_task(world, cx, input),
        "event.propose" => propose_event(world, cx, input),
        "measurement.log" | "measurement.clear" | "workout.log" => {
            crate::native::park_health::apply(world, &cx.now, command, input)
        }
        "history.restore_many" => crate::native::park_history::apply(world, input),
        "task.edit" => edit_task(world, cx, input),
        "task.complete" => complete_task(world, cx, input),
        "task.cancel" => settle_task(world, cx, input, "cancelled"),
        "task.reopen" => settle_task(world, cx, input, "open"),
        "event.edit" => edit_event(world, cx, input),
        "event.cancel" => cancel_event(world, input),
        "event.respond" => respond_event(world, input),
        "touch.log" => crate::native::park_people_log::apply(world, bin, &cx.now, command, input),
        "person.move" => crate::native::park_person_list::apply(world, &cx.now, command, input),
        "account.set_opening"
        | "budget.set"
        | "budget.set_carry"
        | "category.add"
        | "txn.add"
        | "txn.edit"
        | "txn.split"
        | "txn.categorize"
        | "rule.add"
        | "rule.edit"
        | "rule.delete" => crate::native::park_money::apply(world, &cx.now, command, input),
        "entity.move" => crate::native::park_structural::apply(world, &cx.now, command, input),
        "photo.edit" => crate::native::park_places::apply(world, &cx.now, command, input),
        "locker.add_item" | "locker.edit_item" => {
            crate::native::park_locker::apply(world, &cx.now, command, input)
        }
        "account.edit" | "note.edit" | "person.edit" | "workout.edit" => {
            edit_mapped_fields(world, cx, command, input)
        }
        "entity.retitle" => retitle(world, cx, input),
        "entity.trash" => {
            match crate::native::park_people_log::trash_touch(world, bin, &cx.now, input)? {
                Some(ran) => Ok(ran),
                None => trash_entity(world, bin, cx, input),
            }
        }
        "entity.restore" => restore_entity(world, bin, cx, input),
        "entity.purge" => purge_entity(world, input),
        "flag.set" | "flag.clear" => flag_entity(world, input, command == "flag.set"),
        "tag.add" | "tag.remove" => tag_entity(world, input),
        "edge.add" | "edge.remove" => edge_entity(world, input, command == "edge.add"),
        "link.add" | "link.remove" => link_entity(world, input, command == "link.add"),
        other => Err(format!(
            "error: park has no patch for {other}; the write cannot be shown before it is made."
        )),
    }
}

fn new_entity_row(kind: Kind, id: &str, title: &str, now: &str) -> Row {
    Row {
        kind,
        id: id.to_owned(),
        name: title.trim().to_owned(),
        date: None,
        fields: BTreeMap::new(),
        trashed: false,
        created: now.to_owned(),
        updated: now.to_owned(),
        extra: BTreeMap::new(),
    }
}

fn create_identity<'a>(
    world: &World,
    input: &'a Value,
    kind: Kind,
) -> Result<(&'a str, &'a str), String> {
    let id = text(input, "id")
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "error: park cannot predict the id for a new {}",
                kind.name()
            )
        })?;
    let title = text(input, "title").unwrap_or_default().trim();
    if title.is_empty() {
        return Err(format!("error: a {} needs a name", kind.name()));
    }
    if world.rows.keys().any(|(_, existing)| existing == id) {
        return Ok((id, ""));
    }
    Ok((id, title))
}

fn create_note(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let (id, title) = create_identity(world, input, Kind::Note)?;
    if title.is_empty() {
        return Ok(refused("note_can_be_created", "that id is already in use"));
    }
    let mut row = new_entity_row(Kind::Note, id, title, &cx.now);
    let body = text(input, "body").unwrap_or_default();
    if !body.is_empty() {
        row.fields.insert("body", Val::Text(body.to_owned()));
    }
    row.fields.insert("pinned", Val::Bool(false));
    row.fields.insert("starred", Val::Bool(false));
    // World::load_notes projects `entity.created_at`, not `note.journal_on`. The row's timestamp
    // must therefore use the actual command clock (including seconds); the optional journal day
    // is content metadata and does not change this model-facing date.
    row.date = crate::native::world::local_stamp(&world.zone, &cx.now)
        .or_else(|| crate::native::dates::Stamp::parse(&cx.now));
    let notebook = match text(input, "notebook_id") {
        Some(parent) => {
            let key = (Kind::Notebook, parent.to_owned());
            if world.rows.get(&key).is_none_or(|row| row.trashed) {
                return Ok(refused("note_can_be_created", "that notebook is not here"));
            }
            Some(key)
        }
        None => None,
    };
    world.rows.insert(row.key(), row);
    if let Some(notebook) = notebook {
        edge(world, notebook, (Kind::Note, id.to_owned()), Via::Entry);
    }
    Ok(ok(json!({"id": id})))
}

fn add_person_note(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let person_id = text(input, "id").unwrap_or_default();
    let note_id = text(input, "note_id")
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: Park needs the pre-minted note_id for person.add_note".to_owned())?;
    let (title, body) = match (
        text(input, "text"),
        text(input, "title"),
        text(input, "body"),
    ) {
        (Some(words), None, None) => {
            let title = words
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or_default()
                .chars()
                .take(60)
                .collect::<String>();
            (title, words.to_owned())
        }
        (None, Some(title), Some(body)) => (title.trim().to_owned(), body.to_owned()),
        _ => return Err("error: person.add_note needs text or title and body".to_owned()),
    };
    if title.trim().is_empty() {
        return Ok(refused(
            "note_is_about_a_person",
            "there is nothing written",
        ));
    }
    let Some(person) = world.rows.get(&(Kind::Person, person_id.to_owned())) else {
        return Ok(refused("note_is_about_a_person", "that person is not here"));
    };
    if person.trashed {
        return Ok(refused("note_is_about_a_person", "that person is not here"));
    }
    let made = create_note(world, cx, &json!({"id":note_id,"title":title,"body":body}))?;
    if !made.ok {
        return Ok(made);
    }
    edge(
        world,
        (Kind::Note, note_id.to_owned()),
        (Kind::Person, person_id.to_owned()),
        Via::About,
    );
    Ok(ok(
        json!({"id":note_id,"note_id":note_id,"created_ids":[note_id]}),
    ))
}

fn add_person(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let (id, title) = create_identity(world, input, Kind::Person)?;
    if title.is_empty() {
        return Ok(refused("person_can_be_added", "that id is already in use"));
    }
    if text(input, "form").is_some_and(|form| form != "person") {
        return Err("error: park does not model non-person contact forms".to_owned());
    }
    if input.get("list_id").is_some_and(|value| !value.is_null()) {
        return Err("error: park cannot model People list membership on a new contact".to_owned());
    }
    let mut row = new_entity_row(Kind::Person, id, title, &cx.now);
    for field in ["role", "nickname", "met"] {
        if let Some(value) = text(input, field).filter(|value| !value.trim().is_empty()) {
            row.fields.insert(field, Val::Text(value.trim().to_owned()));
        }
    }
    if let Some(days) = input.get("cadence_days").and_then(Value::as_i64) {
        if days <= 0 || days > 36_500 {
            return Ok(refused(
                "person_can_be_added",
                "a contact cadence must be between 1 and 36,500 days",
            ));
        }
        row.fields.insert("cadence", Val::Num(days));
    }
    row.fields.insert("starred", Val::Bool(false));
    world.rows.insert(row.key(), row);
    Ok(ok(json!({"id": id})))
}

fn create_container(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let container_kind =
        text(input, "kind").ok_or_else(|| "error: container.create needs kind".to_owned())?;
    let kind = match container_kind {
        "notebook" => Kind::Notebook,
        "folder" => Kind::Folder,
        "album" => Kind::Album,
        "task_list" | "list" => Kind::List,
        other => return Err(format!("error: park does not model container kind {other}")),
    };
    let (id, title) = create_identity(world, input, kind)?;
    if title.is_empty() {
        return Ok(refused(
            "container_can_be_created",
            "that id is already in use",
        ));
    }
    if input.get("parent").is_some_and(|value| !value.is_null()) {
        return Err("error: park cannot model nested container placement".to_owned());
    }
    let mut row = kind_key_row(kind, id, title, &cx.now);
    row.extra
        .insert("container_kind", container_kind.to_owned());
    world.rows.insert(row.key(), row);
    Ok(ok(json!({"id": id})))
}

fn add_account(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let (id, title) = create_identity(world, input, Kind::Account)?;
    if title.is_empty() {
        return Ok(refused(
            "account_can_be_created",
            "that id is already in use",
        ));
    }
    if input
        .get("external_ref")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
    {
        return Err("error: park cannot project an account statement origin".to_owned());
    }
    let raw_type =
        text(input, "type").ok_or_else(|| "error: account.add needs an account type".to_owned())?;
    let account_type = Kind::Account
        .spec()
        .field("type")
        .and_then(|field| field.model_value(raw_type))
        .ok_or_else(|| "error: park cannot project this account type".to_owned())?;
    let currency = text(input, "currency")
        .unwrap_or(&world.currency)
        .trim()
        .to_ascii_uppercase();
    if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err("error: park cannot project an invalid account currency".to_owned());
    }
    let opening_minor = input
        .get("opening_minor")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let opening_on = text(input, "opening_on");
    if opening_minor != 0 && opening_on.is_none() {
        return Err("error: an opening balance needs its day".to_owned());
    }
    if let Some(day) = opening_on.as_ref()
        && crate::native::dates::Stamp::parse(day).is_none_or(|stamp| stamp.time.is_some())
    {
        return Err("error: park cannot project an invalid opening-balance day".to_owned());
    }
    let mut row = new_entity_row(Kind::Account, id, title, &cx.now);
    row.fields.insert("type", Val::Enum(account_type));
    row.fields.insert("currency", Val::Text(currency.clone()));
    row.fields
        .insert("opening", Val::Money(opening_minor, currency.clone()));
    if let Some(day) = opening_on {
        row.fields.insert("opening_on", Val::Text(day.to_owned()));
    }
    row.fields.insert(
        "on_budget",
        Val::Bool(
            input
                .get("on_budget")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        ),
    );
    world.rows.insert(row.key(), row);
    Ok(ok(json!({"id": id, "currency": currency})))
}

fn kind_key_row(kind: Kind, id: &str, title: &str, now: &str) -> Row {
    new_entity_row(kind, id, title, now)
}

fn add_task(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let (id, title) = create_identity(world, input, Kind::Task)?;
    if title.is_empty() {
        return Ok(refused("task_can_be_added", "that id is already in use"));
    }
    if input.get("reminders").is_some_and(|value| !value.is_null()) {
        return Err("error: park cannot project task reminder rows".to_owned());
    }
    for field in ["scheduled_on", "url"] {
        if input.get(field).is_some_and(|value| !value.is_null()) {
            return Err(format!("error: park cannot project task field {field}"));
        }
    }
    let anchor = text(input, "anchor").unwrap_or("scheduled");
    if !matches!(anchor, "scheduled" | "completion") {
        return Err("error: park cannot project this task recurrence anchor".to_owned());
    }
    let rule = text(input, "rule")
        .map(|rule| {
            centraid_vault::time::rrule::assert_supported(rule).map_err(|_| {
                "error: park cannot project an unsupported task recurrence".to_owned()
            })?;
            Ok::<_, String>(centraid_vault::time::rrule::canonicalize(rule))
        })
        .transpose()?;
    let supplied_zone = text(input, "zone");
    let (due, due_raw, due_timing, due_zone) = match text(input, "due") {
        Some(raw) => {
            use centraid_vault::time::{
                FireZone, parse_instant_ms,
                temporal::{self, Kind as TemporalKind},
                zone::parse_wall_iso,
            };
            match temporal::classify(raw) {
                Some(TemporalKind::LocalDate) => {
                    if supplied_zone.is_some() {
                        return Err("error: a task day cannot have a time zone".to_owned());
                    }
                    let date = crate::native::world::parse_day(raw)
                        .ok_or_else(|| "error: park cannot parse this task due day".to_owned())?;
                    (Some(date), Some(raw.to_owned()), "all-day", None)
                }
                Some(TemporalKind::FloatingDateTime) => {
                    let minute = temporal::floating_minute(raw).ok_or_else(|| {
                        "error: park cannot project a floating due with seconds".to_owned()
                    })?;
                    if let Some(name) = supplied_zone {
                        let zone = FireZone::named(name).map_err(|_| {
                            "error: park cannot resolve the task due zone".to_owned()
                        })?;
                        let wall = parse_wall_iso(&minute).ok_or_else(|| {
                            "error: park cannot parse the task wall time".to_owned()
                        })?;
                        let instant = zone.resolve_wall_time_forward(wall).instant;
                        let stamp = crate::native::world::local_stamp(name, &instant)
                            .ok_or_else(|| "error: park cannot project the zoned due".to_owned())?;
                        (Some(stamp), Some(instant), "zoned", Some(name.to_owned()))
                    } else {
                        let stamp =
                            crate::native::dates::Stamp::parse(&minute).ok_or_else(|| {
                                "error: park cannot parse the task due time".to_owned()
                            })?;
                        (Some(stamp), Some(minute), "floating", None)
                    }
                }
                Some(TemporalKind::Instant) => {
                    if parse_instant_ms(raw).is_none() {
                        return Err("error: park cannot parse the task due instant".to_owned());
                    }
                    let name = supplied_zone.unwrap_or(&world.zone);
                    let zone = FireZone::named(name)
                        .map_err(|_| "error: park cannot resolve the task due zone".to_owned())?;
                    let canonical = temporal::canonical(raw);
                    let stamp = crate::native::world::local_stamp(name, &canonical)
                        .ok_or_else(|| "error: park cannot project the zoned due".to_owned())?;
                    (
                        Some(stamp),
                        Some(canonical),
                        "zoned",
                        Some(zone.name().to_owned()),
                    )
                }
                Some(TemporalKind::MonthDay) | None => {
                    return Err("error: park cannot parse this task due value".to_owned());
                }
            }
        }
        None => (None, None, "all-day", None),
    };
    let mut row = new_entity_row(Kind::Task, id, title, &cx.now);
    row.date = due;
    row.fields.insert("status", Val::Enum("open"));
    row.fields.insert("starred", Val::Bool(false));
    if let Some(priority) = input.get("priority").and_then(Value::as_i64) {
        if !(0..=9).contains(&priority) {
            return Ok(refused(
                "task_can_be_added",
                "task priority must be between 0 and 9",
            ));
        }
        if priority > 0 {
            row.fields.insert("priority", Val::Num(priority));
        }
    }
    if let Some(description) = text(input, "description").filter(|value| !value.is_empty()) {
        row.fields
            .insert("description", Val::Text(description.to_owned()));
    }
    if input.get("done_at").is_some_and(|value| !value.is_null()) {
        return Err("error: task.add with a completion time is not safely projectable".to_owned());
    }
    let parent = match text(input, "parent_id") {
        Some(parent_id) => {
            let key = key_of(world, parent_id);
            match key {
                Some(key)
                    if key.0 == Kind::Task
                        && world.rows.get(&key).is_some_and(|row| !row.trashed) =>
                {
                    Some((key, Via::Subtask))
                }
                Some(key)
                    if key.0 == Kind::List
                        && world.rows.get(&key).is_some_and(|row| !row.trashed) =>
                {
                    Some((key, Via::ListColumn))
                }
                Some(_) => {
                    return Ok(refused(
                        "task_can_be_added",
                        "a task needs a task or list parent",
                    ));
                }
                None => {
                    return Ok(refused(
                        "task_can_be_added",
                        "that task or list is not here",
                    ));
                }
            }
        }
        None => None,
    };
    row.extra.insert("due_timing", due_timing.to_owned());
    if let Some(raw) = due_raw {
        row.extra.insert("due_raw", raw);
    }
    if let Some(zone) = due_zone {
        row.extra.insert("due_zone", zone);
    }
    let series_id = rule.as_ref().map(|_| format!("park-series-{id}"));
    if let Some(rule) = rule {
        row.extra.insert("rrule", rule);
    }
    if let Some(series_id) = series_id.as_ref() {
        row.extra.insert("series_id", series_id.clone());
    }
    row.extra.insert("anchor", anchor.to_owned());
    world.rows.insert(row.key(), row);
    if let Some((parent, via)) = parent {
        edge(world, parent, (Kind::Task, id.to_owned()), via);
    }
    Ok(ok(json!({"id": id, "series_id": series_id})))
}

/// Complete a task and, when its rule lands again, project the successor under a placeholder ID.
/// The Vault returns the real `next_id`/`series_id`; `PendingAtomicPlan` replaces these aliases
/// in later inputs and the cached world after the atomic commit.
fn complete_task(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let key = (Kind::Task, id.to_owned());
    let Some(row) = world.rows.get(&key).filter(|row| !row.trashed).cloned() else {
        return Ok(refused("task_is_live", &gone(world, id)));
    };
    if row.field("status") == Some(&Val::Enum("done"))
        || row.field("status") == Some(&Val::Enum("completed"))
    {
        let series_id = row.extra.get("series_id").cloned().or_else(|| {
            row.extra
                .contains_key("rrule")
                .then(|| format!("park-series-{id}"))
        });
        return Ok(ok(json!({
            "id": id,
            "status": "done",
            "series_id": series_id,
            "next_id": null,
            "next_due": null
        })));
    }
    let Some(done_at) = crate::native::dates::Stamp::parse(&cx.now) else {
        return Err("error: park has an invalid task completion time".to_owned());
    };
    let mut next_id = None;
    let mut next_due = None;
    let mut series_id = row.extra.get("series_id").cloned();
    if let (Some(rule), Some(due)) = (row.extra.get("rrule"), row.extra.get("due_raw")) {
        let timing = row
            .extra
            .get("due_timing")
            .map(String::as_str)
            .unwrap_or("all-day");
        let anchor = row
            .extra
            .get("anchor")
            .map(String::as_str)
            .unwrap_or("scheduled");
        let computed = next_task_due(
            world,
            cx,
            rule,
            due,
            timing,
            row.extra.get("due_zone"),
            anchor,
        )?;
        if let Some(due) = computed {
            let placeholder = format!("park-next-{id}");
            let series = series_id
                .clone()
                .unwrap_or_else(|| format!("park-series-{id}"));
            let mut successor = row.clone();
            successor.id.clone_from(&placeholder);
            successor.created.clone_from(&cx.now);
            successor.updated.clone_from(&cx.now);
            successor.fields.insert("status", Val::Enum("open"));
            successor.fields.remove("completed");
            successor.extra.insert("series_id", series.clone());
            successor.date = task_stamp(&due, timing, row.extra.get("due_zone"));
            successor.extra.insert("due_raw", due.clone());
            world.rows.insert(successor.key(), successor);
            for edge in world
                .edges
                .iter()
                .filter(|edge| edge.from == key)
                .cloned()
                .collect::<Vec<_>>()
            {
                world.edges.push(Edge {
                    from: (edge.from.0, placeholder.clone()),
                    to: edge.to,
                    via: edge.via,
                });
            }
            for edge in world
                .edges
                .iter()
                .filter(|edge| edge.to == key)
                .cloned()
                .collect::<Vec<_>>()
            {
                world.edges.push(Edge {
                    from: edge.from,
                    to: (edge.to.0, placeholder.clone()),
                    via: edge.via,
                });
            }
            next_id = Some(placeholder);
            next_due = Some(due);
            series_id = Some(series);
        }
    }
    let row = world
        .rows
        .get_mut(&key)
        .expect("task row was checked above");
    row.fields.insert("status", Val::Enum("completed"));
    row.fields.insert("completed", Val::Date(done_at));
    if let Some(series) = series_id.as_ref() {
        row.extra.insert("series_id", series.clone());
    }
    row.updated.clone_from(&cx.now);
    Ok(ok(json!({
        "id": id,
        "status": "done",
        "series_id": series_id,
        "next_id": next_id,
        "next_due": next_due
    })))
}

fn task_stamp(
    raw: &str,
    timing: &str,
    zone: Option<&String>,
) -> Option<crate::native::dates::Stamp> {
    if timing == "zoned" {
        crate::native::world::local_stamp(zone.map(String::as_str).unwrap_or("UTC"), raw)
    } else {
        crate::native::dates::Stamp::parse(raw)
    }
}

fn next_task_due(
    world: &World,
    cx: &Cx,
    rule: &str,
    due: &str,
    timing: &str,
    zone_name: Option<&String>,
    anchor: &str,
) -> Result<Option<String>, String> {
    use centraid_vault::time::{
        ExpandInput, FireZone, NextOccurrenceInput, RecurrenceAnchor, Semantics, expand,
        next_occurrence, parse_instant_ms,
    };
    let zone = FireZone::named(zone_name.map(String::as_str).unwrap_or(&world.zone))
        .map_err(|_| "error: park cannot resolve the task recurrence zone".to_owned())?;
    let anchor = RecurrenceAnchor::from_stored(Some(anchor));
    if timing == "floating" {
        use centraid_vault::time::zone::{add_wall_days, parse_wall_iso, wall_epoch, wall_iso};
        let after = if anchor == RecurrenceAnchor::Completion {
            let instant = parse_instant_ms(&cx.now)
                .ok_or_else(|| "error: park cannot parse task completion time".to_owned())?;
            wall_iso(zone.zoned_parts(instant), true)
        } else {
            due.to_owned()
        };
        let after_wall = parse_wall_iso(&after)
            .ok_or_else(|| "error: park cannot parse floating task wall time".to_owned())?;
        let horizon = wall_iso(add_wall_days(after_wall, 3_660), true);
        let start = if anchor == RecurrenceAnchor::Completion {
            after.as_str()
        } else {
            due
        };
        let next = expand(
            &ExpandInput::new(rule, start, &after, &horizon)
                .with_semantics(Semantics::Floating)
                .at_most(4_000),
        )
        .into_iter()
        .find(|occurrence| {
            parse_wall_iso(&occurrence.start)
                .is_some_and(|wall| wall_epoch(wall) > wall_epoch(after_wall))
        })
        .and_then(|occurrence| centraid_vault::time::temporal::floating_minute(&occurrence.start));
        return Ok(next);
    }
    Ok(next_occurrence(&NextOccurrenceInput {
        rrule: rule,
        scheduled_start: due,
        after: &cx.now,
        zone: Some(&zone),
        anchor,
    }))
}

/// Close or reopen a task without creating a successor, matching the vault's idempotent settle
/// commands.
fn settle_task(
    world: &mut World,
    cx: &Cx,
    input: &Value,
    status: &'static str,
) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let key = (Kind::Task, id.to_owned());
    let Some(row) = world.rows.get(&key).filter(|row| !row.trashed) else {
        return Ok(refused("task_is_live", &gone(world, id)));
    };
    if status == "open" {
        let next_id = text(input, "next_id");
        let next_due = text(input, "next_due");
        if next_id.is_some() != next_due.is_some() {
            return Ok(refused(
                "task_reopen_successor_matches_completion",
                "the repeating task's successor details are incomplete",
            ));
        }
        if let Some(next_id) = next_id {
            let next_key = (Kind::Task, next_id.to_owned());
            let expected_series = row.extra.get("series_id").map(String::as_str);
            let valid_successor = next_due.is_some_and(|next_due| {
                world.rows.get(&next_key).is_some_and(|successor| {
                    !successor.trashed
                        && successor.field("status") == Some(&Val::Enum("open"))
                        && successor.extra.get("series_id").map(String::as_str) == expected_series
                        && successor.extra.get("due_raw").map(String::as_str) == Some(next_due)
                        && successor.updated == row.updated
                })
            });
            if row.field("status") != Some(&Val::Enum("completed"))
                || expected_series.is_none()
                || !valid_successor
            {
                return Ok(refused(
                    "task_reopen_successor_matches_completion",
                    "the repeating task's successor changed since this completion",
                ));
            }
            trash(
                world
                    .rows
                    .get_mut(&next_key)
                    .expect("successor was validated above"),
                cx,
            );
        }
    }
    let row = world.rows.get_mut(&key).expect("task was checked above");
    row.fields.insert("status", Val::Enum(status));
    row.fields.remove("completed");
    row.updated.clone_from(&cx.now);
    Ok(ok(json!({ "id": id, "status": status })))
}

fn cancel_event(world: &mut World, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let key = (Kind::Event, id.to_owned());
    let Some(row) = world.rows.get_mut(&key).filter(|row| !row.trashed) else {
        return Ok(refused("event_is_live", &gone(world, id)));
    };
    row.fields.insert("status", Val::Enum("cancelled"));
    Ok(ok(json!({ "id": id })))
}

/// A guest response changes `event_guest.status`, which World deliberately does not project. The
/// model's Respond verb answers for a linked person; verify that edge and the event's live state,
/// then return the Vault's receipt while leaving World unchanged.
fn respond_event(world: &World, input: &Value) -> Result<Ran, String> {
    let args = input
        .as_object()
        .ok_or_else(|| "error: event.respond requires an object input".to_owned())?;
    for key in args.keys() {
        if !matches!(key.as_str(), "id" | "person_id" | "status") {
            return Err(format!(
                "error: event.respond field `{key}` cannot be verified in World"
            ));
        }
    }
    let id = text(input, "id").unwrap_or_default();
    let key = (Kind::Event, id.to_owned());
    let Some(event) = world.rows.get(&key).filter(|row| !row.trashed) else {
        return Ok(refused(
            "guest_is_invited_and_event_is_not_cancelled",
            &gone(world, id),
        ));
    };
    if event.field("status") == Some(&Val::Enum("cancelled")) {
        return Ok(refused(
            "guest_is_invited_and_event_is_not_cancelled",
            "That event is cancelled.",
        ));
    }
    let person = text(input, "person_id").unwrap_or_default();
    if person.is_empty() {
        return Ok(refused(
            "guest_is_invited_and_event_is_not_cancelled",
            "say which guest answers: a person or an address",
        ));
    }
    let guest_key = (Kind::Person, person.to_owned());
    if world.rows.get(&guest_key).is_none_or(|row| row.trashed)
        || !world
            .edges
            .iter()
            .any(|edge| edge.via == Via::Attendee && edge.from == key && edge.to == guest_key)
    {
        return Ok(refused(
            "guest_is_invited_and_event_is_not_cancelled",
            "That guest is not invited to this event.",
        ));
    }
    let status = text(input, "status").unwrap_or_default();
    if !matches!(status, "accepted" | "declined" | "tentative") {
        return Err("error: event.respond status is not a supported guest answer".to_owned());
    }
    Ok(ok(json!({"id": id, "status": status})))
}

/// Project the event shape produced by the assistant's typed `create event` flow. Calendar
/// membership, reminders, guests, place/location, recurrence and busy metadata are not all held in
/// World, so proposals that state any of those facts remain explicit errors.
fn propose_event(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let (id, title) = create_identity(world, input, Kind::Event)?;
    if title.is_empty() {
        return Ok(refused(
            "event_can_be_proposed",
            "that id is already in use",
        ));
    }
    let args = input
        .as_object()
        .ok_or_else(|| "error: event.propose requires an object input".to_owned())?;
    for key in args.keys() {
        if !matches!(
            key.as_str(),
            "id" | "title" | "starts" | "ends" | "timing" | "zone" | "status" | "description"
        ) {
            return Err(format!(
                "error: event.propose field `{key}` is not represented in World"
            ));
        }
    }
    if text(input, "starts").is_none() || text(input, "ends").is_none() {
        return Err(
            "error: park can project only events with explicit start and end times".to_owned(),
        );
    }
    let status = text(input, "status").unwrap_or("confirmed");
    let status = Kind::Event
        .spec()
        .field("status")
        .and_then(|field| field.model_value(status))
        .ok_or_else(|| format!("error: event status `{status}` is not in World"))?;
    let mut row = new_entity_row(Kind::Event, id, title, &cx.now);
    row.fields.insert("status", Val::Enum(status));
    if let Some(description) = text(input, "description").filter(|value| !value.is_empty()) {
        row.fields
            .insert("description", Val::Text(description.to_owned()));
    }
    world.rows.insert(row.key(), row);
    match edit_event(world, cx, input) {
        Ok(ran) if ran.ok => Ok(ok(json!({"id": id, "guests": 0}))),
        Ok(ran) => {
            world.rows.remove(&(Kind::Event, id.to_owned()));
            Ok(ran)
        }
        Err(error) => {
            world.rows.remove(&(Kind::Event, id.to_owned()));
            Err(error)
        }
    }
}

/// Mirror the scalar fields of the direct edit actions the assistant can express when those
/// fields are present in its World projection. Refuse the whole patch if any supplied property
/// is absent from that projection; silently dropping a field would make later model steps see a
/// state that the real command did not produce.
fn edit_mapped_fields(
    world: &mut World,
    cx: &Cx,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    let action = crate::native::meta::ACTIONS
        .iter()
        .find(|action| action.command == command)
        .ok_or_else(|| format!("error: park has no action metadata for {command}"))?;
    let id = input
        .get(action.id_param)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("error: {command} needs {}", action.id_param))?;
    let key = (action.kind, id.to_owned());
    let Some(row) = world.rows.get(&key) else {
        return Ok(refused("entity_is_live", &gone(world, id)));
    };
    if row.trashed {
        return Ok(refused("entity_is_live", &gone(world, id)));
    }

    let mut name_update: Option<String> = None;
    let mut field_updates: Vec<(&'static str, Option<Val>)> = Vec::new();
    let properties = input
        .as_object()
        .ok_or_else(|| format!("error: {command} input is not an object"))?;
    for (property, value) in properties {
        if property == action.id_param || property == "expected_rev" {
            continue;
        }
        if !action.properties.contains(&property.as_str()) {
            return Err(format!("error: {command} has no property {property}"));
        }
        if matches!(property.as_str(), "name" | "title") {
            let title = value
                .as_str()
                .ok_or_else(|| format!("error: {command} title is not text"))?;
            name_update = Some(title.to_owned());
            continue;
        }
        let canonical = action.property_named(property).unwrap_or(property);
        let field = action
            .kind
            .spec()
            .field(canonical)
            .or_else(|| action.kind.spec().field(property))
            .or_else(|| {
                action
                    .kind
                    .spec()
                    .fields
                    .iter()
                    .find(|field| field.source.column == property)
            })
            .ok_or_else(|| {
                format!("error: {command} property {property} is not in the assistant World")
            })?;
        let projected = if value.is_null() {
            None
        } else {
            let mapped = match field.ty {
                FieldType::Text => value
                    .as_str()
                    .map(|value| Val::Text(value.to_owned()))
                    .ok_or_else(|| format!("error: {command} property {property} is not text"))?,
                FieldType::Number => {
                    let number = value
                        .as_i64()
                        .or_else(|| value.as_f64().map(|number| number as i64))
                        .ok_or_else(|| {
                            format!("error: {command} property {property} is not a number")
                        })?;
                    Val::Num(number)
                }
                FieldType::Money => {
                    let minor = value.as_i64().ok_or_else(|| {
                        format!("error: {command} property {property} is not minor units")
                    })?;
                    Val::Money(minor, world.currency.clone())
                }
                FieldType::Enum => {
                    let raw = value.as_str().ok_or_else(|| {
                        format!("error: {command} property {property} is not an enum value")
                    })?;
                    let mapped = field.model_value(raw).ok_or_else(|| {
                        format!("error: {command} property {property} has an unknown enum value")
                    })?;
                    Val::Enum(mapped)
                }
                FieldType::Bool => Val::Bool(value.as_bool().ok_or_else(|| {
                    format!("error: {command} property {property} is not boolean")
                })?),
                FieldType::Date => {
                    let raw = value.as_str().ok_or_else(|| {
                        format!("error: {command} property {property} is not a date")
                    })?;
                    Val::Date(crate::native::dates::Stamp::parse(raw).ok_or_else(|| {
                        format!("error: {command} property {property} is an invalid date")
                    })?)
                }
            };
            Some(mapped)
        };
        field_updates.push((field.name, projected));
    }

    let row = world.rows.get_mut(&key).expect("checked above");
    if let Some(name) = name_update {
        if name.trim().is_empty() {
            return Ok(refused("title_is_changeable", "a row needs a name"));
        }
        row.name = name;
    }
    for (field, value) in field_updates {
        if let Some(value) = value {
            row.fields.insert(field, value);
        } else {
            row.fields.remove(field);
        }
    }
    row.updated.clone_from(&cx.now);
    Ok(ok(json!({ "id": id })))
}

#[cfg(test)]
mod direct_command_patch_tests {
    use super::*;

    #[test]
    fn note_and_person_creation_patch_the_rows_and_links_the_world_reads() {
        let mut world = World::default();
        let notebook = new_entity_row(
            Kind::Notebook,
            "notebook-1",
            "Field notes",
            "2026-11-28T10:00:00.000Z",
        );
        world.rows.insert(notebook.key(), notebook);
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };

        let note = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "note.create",
            &json!({
                "id":"note-1",
                "title":"Visit notes",
                "body":"Ask about the garden",
                "notebook_id":"notebook-1"
            }),
        )
        .expect("note.create is modeled");
        assert!(note.ok);
        let created_note = &world.rows[&(Kind::Note, "note-1".to_owned())];
        assert_eq!(created_note.name, "Visit notes");
        assert_eq!(
            created_note.field("body"),
            Some(&Val::Text("Ask about the garden".to_owned()))
        );
        assert!(world.linked(
            &(Kind::Note, "note-1".to_owned()),
            &(Kind::Notebook, "notebook-1".to_owned())
        ));

        let person = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "person.add",
            &json!({"id":"person-1","title":"Ari","role":"gardener","cadence_days":14}),
        )
        .expect("person.add is modeled");
        assert!(person.ok);
        let created_person = &world.rows[&(Kind::Person, "person-1".to_owned())];
        assert_eq!(created_person.name, "Ari");
        assert_eq!(
            created_person.field("role"),
            Some(&Val::Text("gardener".to_owned()))
        );
        assert_eq!(created_person.field("cadence"), Some(&Val::Num(14)));
        assert_eq!(created_person.field("starred"), Some(&Val::Bool(false)));
    }

    #[test]
    fn container_create_and_undirected_link_add_remove_match_world_projection() {
        let mut world = World::default();
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };
        let container = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "container.create",
            &json!({"id":"album-1","kind":"album","title":"Trip"}),
        )
        .expect("container.create is modeled");
        assert!(container.ok);
        assert!(
            world
                .rows
                .contains_key(&(Kind::Album, "album-1".to_owned()))
        );

        for (kind, id, title) in [
            (Kind::Note, "note-1", "Trip notes"),
            (Kind::Person, "person-1", "Ari"),
        ] {
            let row = new_entity_row(kind, id, title, &cx.now);
            world.rows.insert(row.key(), row);
        }
        let added = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "link.add",
            &json!({"a":"person-1","b":"note-1"}),
        )
        .expect("link.add is modeled");
        assert_eq!(added.output["added"], true);
        assert!(world.linked(
            &(Kind::Note, "note-1".to_owned()),
            &(Kind::Person, "person-1".to_owned())
        ));
        let removed = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "link.remove",
            &json!({"a":"note-1","b":"person-1"}),
        )
        .expect("link.remove is modeled");
        assert_eq!(removed.output["removed"], true);
        assert!(!world.linked(
            &(Kind::Note, "note-1".to_owned()),
            &(Kind::Person, "person-1".to_owned())
        ));
    }

    #[test]
    fn task_add_patches_due_status_and_parent_edge_for_nonrepeating_tasks() {
        let mut world = World::default();
        let list = new_entity_row(Kind::List, "list-1", "Errands", "2026-11-28T10:00:00.000Z");
        world.rows.insert(list.key(), list);
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };
        let added = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.add",
            &json!({
                "id":"task-new",
                "title":"Pick up keys",
                "due":"2026-11-29",
                "description":"At the front desk",
                "priority":3,
                "parent_id":"list-1"
            }),
        )
        .expect("task.add is modeled for ordinary one-off tasks");
        assert_eq!(added.output["id"], "task-new");
        let task = &world.rows[&(Kind::Task, "task-new".to_owned())];
        assert_eq!(task.name, "Pick up keys");
        assert_eq!(task.field("status"), Some(&Val::Enum("open")));
        assert_eq!(task.field("priority"), Some(&Val::Num(3)));
        assert_eq!(
            task.field("description"),
            Some(&Val::Text("At the front desk".to_owned()))
        );
        assert_eq!(
            task.extra.get("due_timing").map(String::as_str),
            Some("all-day")
        );
        assert!(world.linked(
            &(Kind::Task, "task-new".to_owned()),
            &(Kind::List, "list-1".to_owned())
        ));

        let repeating = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.add",
            &json!({"id":"task-repeat","title":"Repeat","rule":"FREQ=WEEKLY"}),
        );
        assert!(
            repeating.is_ok_and(|result| result.ok
                && world.rows[&(Kind::Task, "task-repeat".to_owned())]
                    .extra
                    .get("rrule")
                    .is_some_and(|rule| rule == "FREQ=WEEKLY")),
            "supported recurrence must be retained in the projected row"
        );

        world
            .rows
            .get_mut(&(Kind::List, "list-1".to_owned()))
            .unwrap()
            .trashed = true;
        let before = world.clone();
        assert!(
            apply(
                &mut world,
                &mut BTreeMap::new(),
                &cx,
                "task.add",
                &json!({"id":"task-under-trashed-list","title":"Must refuse","parent_id":"list-1"}),
            )
            .is_ok_and(|result| !result.ok),
            "a task must not claim a deleted list parent"
        );
        assert!(drift(&world, &before).is_empty());

        for (id, unsupported) in [
            ("task-zoned", json!({"due":"2026-11-29T09:30:00+01:00"})),
            ("task-complete", json!({"done_at":"2026-11-28T10:30:00Z"})),
            ("task-scheduled", json!({"scheduled_on":"2026-11-29"})),
        ] {
            let mut input = json!({"id":id,"title":"Must refuse"});
            input
                .as_object_mut()
                .unwrap()
                .extend(unsupported.as_object().unwrap().clone());
            let before = world.clone();
            assert!(
                apply(&mut world, &mut BTreeMap::new(), &cx, "task.add", &input).is_err(),
                "unsupported task shape must refuse without claiming a lossy write: {input}"
            );
            assert!(drift(&world, &before).is_empty());
        }
    }

    fn task(rule: Option<&str>) -> Row {
        let mut extra = BTreeMap::new();
        if let Some(rule) = rule {
            extra.insert("rrule", rule.to_owned());
        }
        Row {
            kind: Kind::Task,
            id: "task-1".to_owned(),
            name: "Review plan".to_owned(),
            date: None,
            fields: BTreeMap::from([("status", Val::Enum("open"))]),
            trashed: false,
            created: "2026-01-01T00:00:00.000Z".to_owned(),
            updated: "2026-01-01T00:00:00.000Z".to_owned(),
            extra,
        }
    }

    #[test]
    fn task_complete_and_settle_patch_exactly_the_world_facts_the_vault_reads() {
        let mut world = World::default();
        world
            .rows
            .insert((Kind::Task, "task-1".to_owned()), task(None));
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };

        let completed = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.complete",
            &json!({"id":"task-1"}),
        )
        .expect("non-repeating task can be completed in the patch");
        assert!(completed.ok);
        let completed_at = {
            let row = world.rows.get(&(Kind::Task, "task-1".to_owned())).unwrap();
            assert_eq!(row.field("status"), Some(&Val::Enum("completed")));
            assert_eq!(
                row.field("completed"),
                Some(&Val::Date(
                    crate::native::dates::Stamp::parse("2026-11-28T10:30:00.000Z").unwrap()
                ))
            );
            row.field("completed").cloned()
        };
        let completed_again = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.complete",
            &json!({"id":"task-1"}),
        )
        .expect("repeat completion is idempotent");
        assert!(completed_again.ok);
        assert_eq!(
            world
                .rows
                .get(&(Kind::Task, "task-1".to_owned()))
                .unwrap()
                .field("completed"),
            completed_at.as_ref()
        );

        let cancelled = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.cancel",
            &json!({"id":"task-1"}),
        )
        .expect("task cancellation is patchable");
        assert!(cancelled.ok);
        let row = world.rows.get(&(Kind::Task, "task-1".to_owned())).unwrap();
        assert_eq!(row.field("status"), Some(&Val::Enum("cancelled")));
        assert_eq!(row.field("completed"), None);

        let reopened = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.reopen",
            &json!({"id":"task-1"}),
        )
        .expect("task reopening is patchable");
        assert!(reopened.ok);
        assert_eq!(
            world
                .rows
                .get(&(Kind::Task, "task-1".to_owned()))
                .unwrap()
                .field("status"),
            Some(&Val::Enum("open"))
        );
    }

    #[test]
    fn recurring_task_completion_projects_the_successor_and_aliasable_receipt() {
        let mut world = World {
            zone: "Etc/UTC".to_owned(),
            ..World::default()
        };
        let mut row = task(Some("FREQ=DAILY"));
        row.extra.insert("due_raw", "2026-11-28".to_owned());
        row.extra.insert("due_timing", "all-day".to_owned());
        row.extra.insert("anchor", "scheduled".to_owned());
        row.date = crate::native::world::parse_day("2026-11-28");
        world.rows.insert(row.key(), row);
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };

        let completed = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "task.complete",
            &json!({"id":"task-1"}),
        )
        .expect("supported daily task completion projects its successor");
        assert!(completed.ok);
        assert_eq!(completed.output["next_due"], "2026-11-29");
        let next_id = completed.output["next_id"].as_str().unwrap();
        let series_id = completed.output["series_id"].as_str().unwrap();
        let next = &world.rows[&(Kind::Task, next_id.to_owned())];
        assert_eq!(next.field("status"), Some(&Val::Enum("open")));
        assert_eq!(next.date, crate::native::world::parse_day("2026-11-29"));
        assert_eq!(
            next.extra.get("series_id").map(String::as_str),
            Some(series_id)
        );
        assert_eq!(
            world.rows[&(Kind::Task, "task-1".to_owned())].field("status"),
            Some(&Val::Enum("completed"))
        );
    }

    #[test]
    fn recurring_task_next_due_uses_vault_floating_and_zoned_rules() {
        let world = World {
            zone: "America/Los_Angeles".to_owned(),
            ..World::default()
        };
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };
        assert_eq!(
            next_task_due(
                &world,
                &cx,
                "FREQ=DAILY",
                "2026-11-28T09:00",
                "floating",
                None,
                "scheduled",
            )
            .expect("floating recurrence uses the shared expander"),
            Some("2026-11-29T09:00".to_owned())
        );
        assert_eq!(
            next_task_due(
                &world,
                &cx,
                "FREQ=DAILY",
                "2026-11-28T09:00:00.000Z",
                "zoned",
                Some(&"America/Los_Angeles".to_owned()),
                "scheduled",
            )
            .expect("zoned recurrence uses the shared next occurrence engine"),
            Some("2026-11-29T09:00:00.000Z".to_owned())
        );
    }

    #[test]
    fn recurring_task_without_a_due_completes_without_a_successor() {
        let mut world = World::default();
        let row = task(Some("FREQ=WEEKLY"));
        world.rows.insert(row.key(), row);
        let result = apply(
            &mut world,
            &mut BTreeMap::new(),
            &Cx {
                now: "2026-11-28T10:30:00.000Z".to_owned(),
            },
            "task.complete",
            &json!({"id":"task-1"}),
        );
        let completed = result.expect("a rule without due has no next occurrence");
        assert!(completed.ok);
        assert!(completed.output["next_id"].is_null());
        assert!(
            world.rows[&(Kind::Task, "task-1".to_owned())].field("status")
                == Some(&Val::Enum("completed"))
        );
    }

    #[test]
    fn event_cancel_updates_its_model_visible_status_and_unknown_commands_still_fail() {
        let mut world = World::default();
        world.rows.insert(
            (Kind::Event, "event-1".to_owned()),
            Row {
                kind: Kind::Event,
                id: "event-1".to_owned(),
                name: "Dentist".to_owned(),
                date: None,
                fields: BTreeMap::from([("status", Val::Enum("confirmed"))]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::new(),
            },
        );
        let cancelled = apply(
            &mut world,
            &mut BTreeMap::new(),
            &Cx {
                now: "2026-11-28T10:30:00.000Z".to_owned(),
            },
            "event.cancel",
            &json!({"id":"event-1"}),
        )
        .expect("event cancellation is patchable");
        assert!(cancelled.ok);
        assert_eq!(
            world
                .rows
                .get(&(Kind::Event, "event-1".to_owned()))
                .unwrap()
                .field("status"),
            Some(&Val::Enum("cancelled"))
        );
        let after_cancel = world.clone();
        assert!(
            apply(
                &mut world,
                &mut BTreeMap::new(),
                &Cx {
                    now: "2026-11-28T10:30:00.000Z".to_owned(),
                },
                "not.a.registered.command",
                &json!({"id":"event-1"}),
            )
            .is_err(),
            "unknown commands remain explicitly unsupported"
        );
        assert_eq!(
            (
                &world.rows,
                &world.edges,
                &world.me,
                &world.currency,
                &world.calendar,
                &world.locker_key,
                &world.areas,
                &world.health_store,
                &world.zone,
                &world.older,
            ),
            (
                &after_cancel.rows,
                &after_cancel.edges,
                &after_cancel.me,
                &after_cancel.currency,
                &after_cancel.calendar,
                &after_cancel.locker_key,
                &after_cancel.areas,
                &after_cancel.health_store,
                &after_cancel.zone,
                &after_cancel.older,
            ),
            "an unknown command must not mutate World"
        );
    }

    #[test]
    fn note_edit_patches_supported_body_and_refuses_unprojected_format_atomically() {
        let mut world = World::default();
        world.rows.insert(
            (Kind::Note, "note-1".to_owned()),
            Row {
                kind: Kind::Note,
                id: "note-1".to_owned(),
                name: "Planning".to_owned(),
                date: None,
                fields: BTreeMap::from([("body", Val::Text("old".to_owned()))]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::new(),
            },
        );
        let cx = Cx {
            now: "2026-11-28T10:30:00.000Z".to_owned(),
        };
        let edited = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "note.edit",
            &json!({"id":"note-1", "expected_rev":1, "body":"new"}),
        )
        .expect("projected note body is patchable");
        assert!(edited.ok);
        assert_eq!(
            world
                .rows
                .get(&(Kind::Note, "note-1".to_owned()))
                .unwrap()
                .field("body"),
            Some(&Val::Text("new".to_owned()))
        );

        let before = world.clone();
        let unsupported = apply(
            &mut world,
            &mut BTreeMap::new(),
            &cx,
            "note.edit",
            &json!({"id":"note-1", "body":"must not land", "format":"rich"}),
        );
        assert!(unsupported.is_err());
        assert!(
            drift(&world, &before).is_empty(),
            "patch refusal must be atomic"
        );
    }
}

/// Apply the event editor fields represented in World. Zoned instants are kept as UTC in the
/// parked world and projected into the named zone for model-facing dates.
fn edit_event(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let args = input
        .as_object()
        .ok_or_else(|| "error: event.edit requires an object input".to_owned())?;
    for key in args.keys() {
        if !matches!(
            key.as_str(),
            "id" | "starts" | "ends" | "timing" | "zone" | "title" | "description" | "status"
        ) {
            return Err(format!(
                "error: event.edit field `{key}` is not represented in World"
            ));
        }
    }
    let title = input
        .get("title")
        .map(|value| {
            value
                .as_str()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .ok_or_else(|| "error: an event needs a title".to_owned())
        })
        .transpose()?;
    let description = input
        .get("description")
        .map(|value| match value {
            Value::Null => Ok(None),
            Value::String(text) => Ok((!text.is_empty()).then(|| Val::Text(text.clone()))),
            _ => Err("error: event description must be text or null".to_owned()),
        })
        .transpose()?;
    let status = input
        .get("status")
        .map(|value| {
            let status = value
                .as_str()
                .ok_or_else(|| "error: event status must be text".to_owned())?;
            Kind::Event
                .spec()
                .field("status")
                .and_then(|field| field.model_value(status))
                .map(Val::Enum)
                .ok_or_else(|| format!("error: event status `{status}` is not in World"))
        })
        .transpose()?;
    let changes_time = ["starts", "ends", "timing", "zone"]
        .iter()
        .any(|field| input.get(*field).is_some());
    let key = (Kind::Event, id.to_owned());
    let Some(existing) = world.rows.get(&key) else {
        return Ok(refused("event_is_live", &gone(world, id)));
    };
    if existing.trashed {
        return Ok(refused("event_is_live", &gone(world, id)));
    }
    // Stage the whole patch on a copy. A malformed time field must not leave title/status edits
    // behind in the parked projection when the command is refused.
    let mut row = existing.clone();
    let mut changed = false;
    if let Some(title) = title
        && row.name != title
    {
        row.name = title.to_owned();
        changed = true;
    }
    if let Some(description) = description {
        match description {
            Some(value) if row.fields.get("description") != Some(&value) => {
                row.fields.insert("description", value);
                changed = true;
            }
            None if row.fields.remove("description").is_some() => changed = true,
            _ => {}
        }
    }
    if let Some(status) = status
        && row.fields.get("status") != Some(&status)
    {
        row.fields.insert("status", status);
        changed = true;
    }
    if !changes_time {
        if changed {
            row.updated.clone_from(&cx.now);
        }
        world.rows.insert(key, row);
        return Ok(ok(json!({"id": id})));
    }
    let starts = match input.get("starts") {
        Some(Value::String(starts)) => starts.as_str(),
        Some(_) => return Err("error: event start must be text".to_owned()),
        None => row
            .extra
            .get("starts_raw")
            .map(String::as_str)
            .ok_or_else(|| "error: event start is unavailable in World".to_owned())?,
    };
    let stated_ends = match input.get("ends") {
        Some(Value::String(ends)) => ends.as_str(),
        Some(_) => return Err("error: event end must be text".to_owned()),
        None => return Err("error: event end is unavailable in input".to_owned()),
    };
    let timing = text(input, "timing")
        .or_else(|| row.extra.get("timing").map(String::as_str))
        .unwrap_or("floating")
        .to_owned();
    let zone = input
        .get("zone")
        .and_then(Value::as_str)
        .or_else(|| row.extra.get("zone").map(String::as_str))
        .map(str::to_owned);
    let normalize_zoned = |raw: &str| -> Result<String, String> {
        use centraid_vault::time::{
            FireZone, parse_instant_ms,
            temporal::{self, Kind as TemporalKind},
            zone::parse_wall_iso,
        };

        match temporal::classify(raw) {
            Some(TemporalKind::Instant) => parse_instant_ms(raw)
                .map(centraid_vault::clock::format_iso_ms)
                .ok_or_else(|| "error: event instant is invalid".to_owned()),
            Some(TemporalKind::FloatingDateTime) => {
                let zone = zone
                    .as_deref()
                    .ok_or_else(|| "error: event time zone is missing".to_owned())?;
                let fire_zone = FireZone::named(zone)
                    .map_err(|_| "error: event time zone is invalid".to_owned())?;
                let wall = parse_wall_iso(raw)
                    .ok_or_else(|| "error: event wall time is invalid".to_owned())?;
                fire_zone
                    .resolve_wall_time(wall)
                    .map(|resolved| resolved.instant)
                    .ok_or_else(|| {
                        "error: event wall time does not exist in its time zone".to_owned()
                    })
            }
            _ => Err("error: zoned event time needs an instant or wall time".to_owned()),
        }
    };
    let starts = if timing == "zoned" {
        normalize_zoned(starts)?
    } else {
        starts.to_owned()
    };
    let ends = if timing == "zoned" {
        normalize_zoned(stated_ends)?
    } else {
        stated_ends.to_owned()
    };
    let parse_stamp = |raw: &str| -> Result<crate::native::dates::Stamp, String> {
        if timing == "all-day" {
            return crate::native::dates::Stamp::parse(raw)
                .filter(|stamp| stamp.time.is_none())
                .ok_or_else(|| "error: event day is invalid".to_owned());
        }
        if timing == "zoned" {
            let zone = zone
                .as_deref()
                .ok_or_else(|| "error: event time zone is missing".to_owned())?;
            let instant = centraid_vault::time::parse_instant_ms(raw)
                .ok_or_else(|| "error: event instant is invalid".to_owned())?;
            let tz = jiff::tz::TimeZone::get(zone)
                .map_err(|_| "error: event time zone is invalid".to_owned())?;
            let datetime = jiff::Timestamp::from_millisecond(instant)
                .map_err(|_| "error: event instant is out of range".to_owned())?
                .to_zoned(tz)
                .datetime();
            return Ok(crate::native::dates::Stamp {
                date: datetime.date(),
                time: Some(datetime.time()),
            });
        }
        crate::native::dates::Stamp::parse(raw)
            .filter(|stamp| stamp.time.is_some())
            .ok_or_else(|| "error: floating event time is invalid".to_owned())
    };
    let start_stamp = parse_stamp(&starts)?;
    let end_stamp = parse_stamp(&ends)?;
    let duration = if timing == "zoned" {
        let start = centraid_vault::time::parse_instant_ms(&starts)
            .ok_or_else(|| "error: event instant is invalid".to_owned())?;
        let end = centraid_vault::time::parse_instant_ms(&ends)
            .ok_or_else(|| "error: event instant is invalid".to_owned())?;
        end.checked_sub(start)
            .filter(|millis| *millis > 0)
            .ok_or_else(|| "error: event end must follow its start".to_owned())?
            / 60_000
    } else {
        let millis = end_stamp.at().duration_since(start_stamp.at()).as_millis();
        i64::try_from(millis)
            .ok()
            .filter(|millis| *millis > 0)
            .ok_or_else(|| "error: event end must follow its start".to_owned())?
            / 60_000
    };
    let time_changed = row.date != Some(start_stamp)
        || row.extra.get("starts_raw").map(String::as_str) != Some(starts.as_str())
        || row.extra.get("ends_raw").map(String::as_str) != Some(ends.as_str())
        || row.extra.get("timing").map(String::as_str) != Some(timing.as_str())
        || row.extra.get("zone").map(String::as_str) != zone.as_deref()
        || row.fields.get("duration") != Some(&Val::Num(duration));
    if time_changed {
        row.date = Some(start_stamp);
        row.fields.insert("duration", Val::Num(duration));
        row.extra.insert("starts_raw", starts);
        row.extra.insert("ends_raw", ends);
        row.extra.insert("timing", timing.clone());
        if let Some(zone) = zone {
            row.extra.insert("zone", zone);
        } else {
            row.extra.remove("zone");
        }
        changed = true;
    }
    if changed {
        row.updated.clone_from(&cx.now);
    }
    world.rows.insert(key, row);
    Ok(ok(json!({"id": id})))
}

#[cfg(test)]
mod event_edit_atomicity_tests {
    use super::*;

    #[test]
    fn zoned_end_only_edit_uses_the_existing_start_and_resolves_the_wall_clock() {
        let id = "event-1";
        let mut world = World::default();
        world.rows.insert(
            (Kind::Event, id.to_owned()),
            Row {
                kind: Kind::Event,
                id: id.to_owned(),
                name: "Call Riley".to_owned(),
                date: Some(crate::native::dates::Stamp::parse("2026-11-29T14:00").unwrap()),
                fields: BTreeMap::from([("duration", Val::Num(45))]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::from([
                    ("starts_raw", "2026-11-29T22:00:00.000Z".to_owned()),
                    ("ends_raw", "2026-11-29T22:45:00.000Z".to_owned()),
                    ("timing", "zoned".to_owned()),
                    ("zone", "America/Los_Angeles".to_owned()),
                ]),
            },
        );

        let changed = apply(
            &mut world,
            &mut BTreeMap::new(),
            &Cx {
                now: "2026-01-02T00:00:00.000Z".to_owned(),
            },
            "event.edit",
            &json!({"id": id, "ends": "2026-11-29T15:00"}),
        )
        .expect("end-only event.edit projects from existing World start");

        assert!(changed.ok);
        let row = world.rows.get(&(Kind::Event, id.to_owned())).unwrap();
        assert_eq!(row.fields.get("duration"), Some(&Val::Num(60)));
        assert_eq!(
            row.extra.get("starts_raw").map(String::as_str),
            Some("2026-11-29T22:00:00.000Z")
        );
        assert_eq!(
            row.extra.get("ends_raw").map(String::as_str),
            Some("2026-11-29T23:00:00.000Z")
        );
        assert_eq!(
            row.extra.get("zone").map(String::as_str),
            Some("America/Los_Angeles")
        );
    }

    #[test]
    fn explicit_null_start_or_end_is_not_treated_as_omitted() {
        let id = "event-1";
        let mut world = World::default();
        world.rows.insert(
            (Kind::Event, id.to_owned()),
            Row {
                kind: Kind::Event,
                id: id.to_owned(),
                name: "Call Riley".to_owned(),
                date: Some(crate::native::dates::Stamp::parse("2026-11-29T14:00").unwrap()),
                fields: BTreeMap::from([("duration", Val::Num(45))]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::from([
                    ("starts_raw", "2026-11-29T22:00:00.000Z".to_owned()),
                    ("ends_raw", "2026-11-29T22:45:00.000Z".to_owned()),
                    ("timing", "zoned".to_owned()),
                    ("zone", "America/Los_Angeles".to_owned()),
                ]),
            },
        );

        for field in ["starts", "ends"] {
            let before = world.clone();
            let input = if field == "starts" {
                json!({"id": id, "starts": null, "ends": "2026-11-29T15:00"})
            } else {
                json!({"id": id, "ends": null})
            };
            let result = apply(
                &mut world,
                &mut BTreeMap::new(),
                &Cx {
                    now: "2026-01-02T00:00:00.000Z".to_owned(),
                },
                "event.edit",
                &input,
            );

            assert!(result.is_err(), "explicit null `{field}` must refuse");
            assert!(
                drift(&world, &before).is_empty(),
                "explicit null `{field}` must leave World unchanged"
            );
        }
    }

    #[test]
    fn invalid_time_does_not_leave_title_or_description_changes_in_world() {
        let id = "event-1";
        let mut world = World::default();
        world.rows.insert(
            (Kind::Event, id.to_owned()),
            Row {
                kind: Kind::Event,
                id: id.to_owned(),
                name: "Dentist".to_owned(),
                date: Some(crate::native::dates::Stamp::parse("2026-06-15T09:00").unwrap()),
                fields: BTreeMap::from([
                    ("description", Val::Text("old note".to_owned())),
                    ("duration", Val::Num(60)),
                    ("status", Val::Enum("confirmed")),
                ]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::from([
                    ("starts_raw", "2026-06-15T09:00".to_owned()),
                    ("ends_raw", "2026-06-15T10:00".to_owned()),
                    ("timing", "floating".to_owned()),
                ]),
            },
        );
        let before = world.clone();
        let result = apply(
            &mut world,
            &mut BTreeMap::new(),
            &Cx {
                now: "2026-06-01T00:00:00.000Z".to_owned(),
            },
            "event.edit",
            &json!({
                "id": id,
                "title": "Changed title",
                "description": "changed note",
                "starts": "2026-06-15T11:00",
                "ends": "not-a-time"
            }),
        );

        assert!(result.is_err(), "invalid time must refuse the whole patch");
        assert!(
            drift(&world, &before).is_empty(),
            "refusal must leave World unchanged"
        );
    }
}

#[cfg(test)]
mod task_edit_patch_tests {
    use super::*;

    #[test]
    fn zoned_task_edit_patch_keeps_the_same_local_wall_time_and_utc_instant() {
        let id = "task-1";
        let mut world = World::default();
        world.rows.insert(
            (Kind::Task, id.to_owned()),
            Row {
                kind: Kind::Task,
                id: id.to_owned(),
                name: "Call mum".to_owned(),
                date: Some(crate::native::dates::Stamp::parse("2026-03-07T09:00").unwrap()),
                fields: BTreeMap::new(),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::from([
                    ("due_raw", "2026-03-07T17:00:00.000Z".to_owned()),
                    ("due_timing", "zoned".to_owned()),
                    ("due_zone", "America/Los_Angeles".to_owned()),
                ]),
            },
        );
        let changed = apply(
            &mut world,
            &mut BTreeMap::new(),
            &Cx {
                now: "2026-01-02T00:00:00.000Z".to_owned(),
            },
            "task.edit",
            &json!({
                "id": id,
                "due": "2026-03-08T09:30:00.000Z",
                "zone": "America/Los_Angeles"
            }),
        )
        .expect("task.edit patch applies");
        assert!(changed.ok);
        let row = world.rows.get(&(Kind::Task, id.to_owned())).unwrap();
        let stamp = row.date.unwrap();
        assert_eq!(
            format!("{}T{}", stamp.date, stamp.time.unwrap()),
            "2026-03-08T01:30:00"
        );
        assert_eq!(
            row.extra.get("due_raw").map(String::as_str),
            Some("2026-03-08T09:30:00.000Z")
        );
        assert_eq!(
            row.extra.get("due_zone").map(String::as_str),
            Some("America/Los_Angeles")
        );
        assert_eq!(
            row.extra.get("due_timing").map(String::as_str),
            Some("zoned")
        );
    }

    #[test]
    fn zoned_event_edit_patch_keeps_instant_zone_wall_time_and_duration_across_dst() {
        let id = "event-1";
        let mut world = World::default();
        world.rows.insert(
            (Kind::Event, id.to_owned()),
            Row {
                kind: Kind::Event,
                id: id.to_owned(),
                name: "Dentist".to_owned(),
                date: Some(crate::native::dates::Stamp::parse("2026-03-07T09:30").unwrap()),
                fields: BTreeMap::from([("duration", Val::Num(60))]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::from([
                    ("starts_raw", "2026-03-07T17:30:00.000Z".to_owned()),
                    ("ends_raw", "2026-03-07T18:30:00.000Z".to_owned()),
                    ("timing", "zoned".to_owned()),
                    ("zone", "America/Los_Angeles".to_owned()),
                ]),
            },
        );
        let changed = apply(
            &mut world,
            &mut BTreeMap::new(),
            &Cx {
                now: "2026-01-02T00:00:00.000Z".to_owned(),
            },
            "event.edit",
            &json!({
                "id": id,
                "starts": "2026-03-08T09:30:00.000Z",
                "ends": "2026-03-08T10:30:00.000Z",
                "timing": "zoned",
                "zone": "America/Los_Angeles"
            }),
        )
        .expect("event.edit patch applies");
        assert!(changed.ok);
        let row = world.rows.get(&(Kind::Event, id.to_owned())).unwrap();
        let stamp = row.date.unwrap();
        assert_eq!(
            format!("{}T{}", stamp.date, stamp.time.unwrap()),
            "2026-03-08T01:30:00"
        );
        assert_eq!(row.fields.get("duration"), Some(&Val::Num(60)));
        assert_eq!(
            row.extra.get("starts_raw").map(String::as_str),
            Some("2026-03-08T09:30:00.000Z")
        );
        assert_eq!(
            row.extra.get("ends_raw").map(String::as_str),
            Some("2026-03-08T10:30:00.000Z")
        );
        assert_eq!(
            row.extra.get("zone").map(String::as_str),
            Some("America/Los_Angeles")
        );
    }
}

/// Apply the task editor fields the assistant can plan. In particular a timed reschedule keeps
/// the vault's UTC instant as `due_raw` while the model-facing date is shown in the named zone.
fn edit_task(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let key = (Kind::Task, id.to_owned());
    let Some(row) = world.rows.get_mut(&key) else {
        return Ok(refused("task_is_live", &gone(world, id)));
    };
    if row.trashed {
        return Ok(refused("task_is_live", &gone(world, id)));
    }
    let mut changed = false;
    if let Some(title) = text(input, "title") {
        let title = title.trim();
        if !title.is_empty() && row.name != title {
            row.name = title.to_owned();
            changed = true;
        }
    }
    if let Some(priority) = input.get("priority").and_then(Value::as_i64) {
        let value = (priority > 0).then_some(Val::Num(priority));
        if row.fields.get("priority") != value.as_ref() {
            if let Some(value) = value {
                row.fields.insert("priority", value);
            } else {
                row.fields.remove("priority");
            }
            changed = true;
        }
    }
    if let Some(due) = input.get("due") {
        if due.is_null() {
            changed |= row.date.take().is_some();
            for field in ["due_raw", "due_timing", "due_zone"] {
                changed |= row.extra.remove(field).is_some();
            }
        } else if let Some(raw) = due.as_str() {
            let zone = input.get("zone").and_then(Value::as_str);
            let stamp = if let Some(zone) = zone {
                let instant = centraid_vault::time::parse_instant_ms(raw)
                    .ok_or_else(|| "error: task due instant is invalid".to_owned())?;
                let tz = jiff::tz::TimeZone::get(zone)
                    .map_err(|_| "error: task due time zone is invalid".to_owned())?;
                let datetime = jiff::Timestamp::from_millisecond(instant)
                    .map_err(|_| "error: task due instant is out of range".to_owned())?
                    .to_zoned(tz)
                    .datetime();
                crate::native::dates::Stamp {
                    date: datetime.date(),
                    time: Some(datetime.time()),
                }
            } else {
                crate::native::dates::Stamp::parse(raw)
                    .ok_or_else(|| "error: task due date is invalid".to_owned())?
            };
            let timing = if zone.is_some() {
                "zoned"
            } else if stamp.time.is_some() {
                "floating"
            } else {
                "all-day"
            };
            if row.date != Some(stamp)
                || row.extra.get("due_raw").map(String::as_str) != Some(raw)
                || row.extra.get("due_timing").map(String::as_str) != Some(timing)
                || row.extra.get("due_zone").map(String::as_str) != zone
            {
                row.date = Some(stamp);
                row.extra.insert("due_raw", raw.to_owned());
                row.extra.insert("due_timing", timing.to_owned());
                if let Some(zone) = zone {
                    row.extra.insert("due_zone", zone.to_owned());
                } else {
                    row.extra.remove("due_zone");
                }
                changed = true;
            }
        } else {
            return Err("error: task due must be text or null".to_owned());
        }
    }
    if let Some(description) = input.get("description") {
        let next = description.as_str().filter(|text| !text.is_empty());
        let before = row.fields.get("description").and_then(|value| match value {
            Val::Text(text) => Some(text.as_str()),
            _ => None,
        });
        if before != next {
            if let Some(text) = next {
                row.fields.insert("description", Val::Text(text.to_owned()));
            } else {
                row.fields.remove("description");
            }
            changed = true;
        }
    }
    if changed {
        row.updated.clone_from(&cx.now);
    }
    Ok(ok(json!({"id": id})))
}

// ---------------------------------------------------------------------
// the shared shapes
// ---------------------------------------------------------------------

/// The key of the row with this id, whatever its kind.
fn key_of(world: &World, id: &str) -> Option<Key> {
    world.rows.keys().find(|(_, row)| row == id).cloned()
}

/// The sentence the vault says for an id that cannot be acted on: not there, or in the trash.
fn gone(world: &World, id: &str) -> String {
    match key_of(world, id).and_then(|key| world.rows.get(&key)) {
        Some(row) if row.trashed => format!("“{}” is in the trash; restore it first", row.name),
        _ => format!("there is nothing with the id `{id}`"),
    }
}

/// The containers the model takes out of the world when they go to the trash.
fn is_container(_kind: Kind) -> bool {
    false
}

/// The kinds that leave the model's world when they go to the trash.
fn leaves_when_trashed(kind: Kind) -> bool {
    is_container(kind)
}

/// What goes to the trash with a holder, and comes back with it (the vault's `members`).
fn members(_world: &World, _holder: &Key) -> Vec<Key> {
    Vec::new()
}

fn trash_with(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    cx: &Cx,
    key: &Key,
    out: &mut Vec<String>,
) {
    let kids = members(world, key);
    if leaves_when_trashed(key.0) {
        // a row the model has no trash for leaves the world, with the edges it held
        let held: Vec<Edge> = world
            .edges
            .iter()
            .filter(|edge| edge.from == *key || edge.to == *key)
            .cloned()
            .collect();
        unlink(world, |edge| !(edge.from == *key || edge.to == *key));
        if let Some(mut row) = world.rows.remove(key) {
            row.extra.insert("purge_at", purge_at(&cx.now));
            bin.insert(key.1.clone(), (row, held));
        }
    } else if let Some(row) = world.rows.get_mut(key) {
        trash(row, cx);
    }
    out.push(key.1.clone());
    for kid in kids {
        if world.rows.get(&kid).is_some_and(|row| !row.trashed) {
            trash_with(world, bin, cx, &kid, out);
        }
    }
}

fn trash_entity(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    cx: &Cx,
    input: &Value,
) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let Some(key) = key_of(world, id).filter(|key| world.rows[key].trashed.eq(&false)) else {
        return Ok(refused("entity_can_be_trashed", &gone(world, id)));
    };
    let mut trashed = Vec::new();
    trash_with(world, bin, cx, &key, &mut trashed);
    Ok(ok(
        json!({"trashed": trashed, "purge_at": purge_at(&cx.now)}),
    ))
}

fn restore_with(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    cx: &Cx,
    key: &Key,
    stamp: &str,
    out: &mut Vec<String>,
) {
    if let Some((mut row, held)) = bin.remove(&key.1) {
        row.extra.remove("purge_at");
        row.updated = cx.now.clone();
        world.rows.insert(row.key(), row);
        for edge in held {
            world.edges.push(edge);
        }
        world.edges.sort();
        world.edges.dedup();
    } else if let Some(row) = world.rows.get_mut(key) {
        untrash(row, cx);
    }
    out.push(key.1.clone());
    // what went to the trash WITH the holder comes back with it; what was already there stays
    for kid in members(world, key) {
        let with_it = world.rows.get(&kid).is_some_and(|row| {
            row.trashed && row.extra.get("purge_at").map(String::as_str) == Some(stamp)
        });
        if with_it {
            restore_with(world, bin, cx, &kid, stamp, out);
        }
    }
}

fn restore_entity(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    cx: &Cx,
    input: &Value,
) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let (key, row) = match bin.get(id) {
        Some((row, _)) => (row.key(), row.clone()),
        None => match key_of(world, id)
            .and_then(|key| world.rows.get(&key).map(|row| (key, row.clone())))
        {
            Some(found) => found,
            None => {
                return Ok(refused(
                    "entity_is_in_the_trash",
                    &format!("there is nothing with the id `{id}`"),
                ));
            }
        },
    };
    let trashed = row.trashed || bin.contains_key(id);
    if !trashed {
        return Ok(refused(
            "entity_is_in_the_trash",
            &format!("“{}” is not in the trash", row.name),
        ));
    }
    let stamp = row.extra.get("purge_at").cloned().unwrap_or_default();
    let mut restored = Vec::new();
    restore_with(world, bin, cx, &key, &stamp, &mut restored);
    Ok(ok(json!({"restored": restored})))
}

/// A purge, as far as the model reads one: a row that is in the trash goes.
fn purge_entity(world: &mut World, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default().to_owned();
    match key_of(world, &id) {
        Some(key) if world.rows[&key].trashed => {
            world.rows.remove(&key);
            unlink(world, |edge| !(edge.from == key || edge.to == key));
            Ok(ok(json!({"purged": [id]})))
        }
        Some(key) => Ok(refused(
            "entity_can_be_purged",
            &format!(
                "“{}” is not in the trash; move it there first",
                world.rows[&key].name
            ),
        )),
        None => Ok(refused(
            "entity_can_be_purged",
            &format!("there is nothing with the id `{id}`"),
        )),
    }
}

fn retitle(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let title = text(input, "title").unwrap_or_default().trim().to_owned();
    let Some(key) = key_of(world, id).filter(|key| !world.rows[key].trashed) else {
        return Ok(refused("title_is_changeable", &gone(world, id)));
    };
    if title.is_empty() {
        return Ok(refused(
            "title_is_changeable",
            &format!("a {} needs a name", key.0.name()),
        ));
    }
    if let Some(row) = world.rows.get_mut(&key) {
        row.name = if title.is_empty() {
            "untitled".to_owned()
        } else {
            title
        };
        row.updated = cx.now.clone();
    }
    Ok(ok(json!({"id": id})))
}

fn flag_entity(world: &mut World, input: &Value, on: bool) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    let flag = text(input, "flag").unwrap_or("starred");
    let Some(key) = key_of(world, id).filter(|key| !world.rows[key].trashed) else {
        return Ok(refused("entity_takes_a_flag", &gone(world, id)));
    };
    if let Some(row) = world.rows.get_mut(&key)
        && matches!(flag, "starred" | "pinned")
    {
        row.fields.insert(
            if flag == "starred" {
                "starred"
            } else {
                "pinned"
            },
            Val::Bool(on),
        );
    }
    Ok(ok(json!({"changed": true})))
}

/// A tag: a word the member puts on a row. The world does not read tags, so the patch is the
/// vault's refusals and nothing else: the row is there and live, and the label is a word.
fn tag_entity(world: &mut World, input: &Value) -> Result<Ran, String> {
    let id = text(input, "id").unwrap_or_default();
    if key_of(world, id).is_none_or(|key| world.rows[&key].trashed) {
        return Ok(refused("entity_takes_a_tag", &gone(world, id)));
    }
    if text(input, "label").is_none_or(|label| label.trim().is_empty()) {
        return Ok(refused(
            "label_is_a_word",
            "a label needs at least one character",
        ));
    }
    Ok(ok(json!({"changed": true})))
}

/// An edge the model reads: a photograph in an album (`contains`) or of a person (`depicts`), a line with a person (`with`), what a note, task, event or document is
/// `about`, and who attends an event.
fn edge_entity(world: &mut World, input: &Value, add: bool) -> Result<Ran, String> {
    let (from, to) = (
        text(input, "from").unwrap_or_default(),
        text(input, "to").unwrap_or_default(),
    );
    let via = match text(input, "rel") {
        Some("contains") => Via::Entry,
        Some("about") => Via::About,
        Some("with") => Via::With,
        Some("depicts") => Via::Depicts,
        Some("attendee") => Via::Attendee,
        other => return Err(format!("error: park has no patch for an edge of {other:?}")),
    };
    let (Some(from), Some(to)) = (key_of(world, from), key_of(world, to)) else {
        let predicate = if add {
            "edge_joins_what_it_may"
        } else {
            "edge_ends_exist"
        };
        return Ok(refused(predicate, "there is nothing with that id"));
    };
    let held = world
        .edges
        .iter()
        .any(|edge| edge.via == via && edge.from == from && edge.to == to);
    if add {
        edge(world, from, to, via);
    } else {
        if !held {
            return Ok(refused("edge_ends_exist", "that edge is not there"));
        }
        unlink(world, |edge| {
            !(edge.via == via && edge.from == from && edge.to == to)
        });
    }
    Ok(ok(json!({})))
}

fn link_entity(world: &mut World, input: &Value, add: bool) -> Result<Ran, String> {
    let (a_id, b_id) = (
        text(input, "a").unwrap_or_default(),
        text(input, "b").unwrap_or_default(),
    );
    if a_id.is_empty() || b_id.is_empty() || a_id == b_id {
        return Ok(refused(
            if add {
                "link_joins_linkable_items"
            } else {
                "link_ends_exist"
            },
            "a thing cannot be linked to itself",
        ));
    }
    let (Some(a), Some(b)) = (key_of(world, a_id), key_of(world, b_id)) else {
        return Ok(refused(
            if add {
                "link_joins_linkable_items"
            } else {
                "link_ends_exist"
            },
            "there is nothing with that id",
        ));
    };
    // The world reads the hand-made undirected link in a canonical direction. Event/person links
    // are attendees; a person linked to another kind is represented from that other row's side.
    let (from, to, via) =
        if a.0 == Kind::Event && b.0 == Kind::Person || b.0 == Kind::Event && a.0 == Kind::Person {
            (a, b, Via::Attendee)
        } else if a.0 == Kind::Person && b.0 != Kind::Person {
            (b, a, Via::About)
        } else {
            (a, b, Via::About)
        };
    let exists = world
        .edges
        .iter()
        .any(|edge| edge.via == via && edge.from == from && edge.to == to);
    if add {
        if exists {
            return Ok(ok(json!({"added": false})));
        }
        edge(world, from, to, via);
        Ok(ok(json!({"added": true})))
    } else if !exists {
        Ok(refused("link_ends_exist", "that link is not there"))
    } else {
        unlink(world, |edge| {
            !(edge.via == via && edge.from == from && edge.to == to)
        });
        Ok(ok(json!({"removed": true})))
    }
}

// ---------------------------------------------------------------------
// people
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// tasks
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// events
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// notes
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// documents and containers
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// the session's side
// ---------------------------------------------------------------------

use crate::native::session::Session;

impl Session {
    /// Remember the sealed fields a Locker write sets (#1135): the world reads a sealed cell as a
    /// presence bit, so a secret the member typed is a change the diff and the change line can only
    /// learn here.
    pub(crate) fn note_sealed_moves(&mut self, command: &str, input: &Value) {
        if !matches!(command, "locker.add_item" | "locker.edit_item") {
            return;
        }
        let Some(item) = input["item_id"].as_str() else {
            return;
        };
        for (name, column) in crate::native::meta::REVEAL_FIELDS {
            let value = input.get(*column).cloned().or_else(|| {
                input
                    .get("fields")
                    .and_then(Value::as_array)
                    .and_then(|fields| {
                        fields.iter().find_map(|field| {
                            (field.get("field_key").and_then(Value::as_str) == Some(column))
                                .then(|| field.get("value").cloned())
                                .flatten()
                        })
                    })
            });
            if value.is_some_and(|value| {
                !crate::native::member::typed_secrets(&serde_json::json!({ *column: value }))
                    .is_empty()
            }) {
                let name = if *column == "content" { "notes" } else { *name };
                self.sealed_moves
                    .entry(item.to_owned())
                    .or_default()
                    .insert(name);
            }
        }
        let has_custom_secret =
            input
                .get("fields")
                .and_then(Value::as_array)
                .is_some_and(|fields| {
                    fields.iter().any(|field| {
                        matches!(
                            field.get("kind").and_then(Value::as_str),
                            Some("sealed" | "otp" | "file")
                        ) && field
                            .get("value")
                            .and_then(Value::as_str)
                            .is_some_and(|value| {
                                !value.is_empty()
                                && value
                                    != centraid_vault::commands::locker::schema::SEALED_PLACEHOLDER
                            })
                    })
                });
        if has_custom_secret {
            self.sealed_moves
                .entry(item.to_owned())
                .or_default()
                .insert("secret");
        }
    }

    /// Run one write step: the vault runs it ([`Writes::Run`]), or the patched world takes it
    /// and the step is parked ([`Writes::Park`]), or both ([`Writes::Shadow`]). The clock moves
    /// on first in every mode, so a session's writes land in the order they were made.
    pub(crate) fn write_step(&mut self, call: &Call, input: &Value) -> Result<Ran, String> {
        let command = call.command;
        self.note_sealed_moves(command, input);
        match self.flags.writes {
            Writes::Run => self.door.step(call, input.clone()),
            Writes::Park => {
                self.park_first();
                self.door.advance();
                let ran = self.patch(command, input, None)?;
                if ran.ok {
                    self.park.steps.push(ParkedStep {
                        call: self.park.calls.len(),
                        act: *call,
                        input: input.clone(),
                        output: ran.output.clone(),
                    });
                }
                Ok(ran)
            }
            Writes::Shadow => {
                let real = self.door.step(call, input.clone())?;
                if real.ok {
                    match self.patch(command, input, Some(&real.output)) {
                        Ok(ran) if ran.ok => {}
                        Ok(ran) => self.park.drift.push(format!(
                            "{command}: the vault ran it, the patch refused it ({}: {})",
                            ran.predicate.unwrap_or_default(),
                            ran.reason.unwrap_or_default()
                        )),
                        Err(error) => self.park.drift.push(format!("{command}: {error}")),
                    }
                } else if let Ok(ran) = self.patch(command, input, None) {
                    if ran.ok {
                        self.park.drift.push(format!(
                            "{command}: the vault refused it ({}), the patch ran it",
                            real.predicate.clone().unwrap_or_default()
                        ));
                    } else if ran.predicate != real.predicate || ran.reason != real.reason {
                        self.park.drift.push(format!(
                            "{command}: refused as {:?} / {:?}, the patch said {:?} / {:?}",
                            real.predicate, real.reason, ran.predicate, ran.reason
                        ));
                    }
                }
                Ok(real)
            }
        }
    }

    fn patch(&mut self, command: &str, input: &Value, real: Option<&Value>) -> Result<Ran, String> {
        let now = centraid_vault::clock::format_iso_ms(self.door.now_ms());
        let cx = Cx { now };
        let world = self
            .park
            .world
            .as_mut()
            .ok_or("error: a parking session has no patched world")?;
        if command == "person.move"
            && let Some(list_id) = input.get("list_id").and_then(Value::as_str)
        {
            world.hydrate_people_list(self.door.as_ref(), list_id)?;
        }
        let ran = apply(world, &mut self.park.bin, &cx, command, input)?;
        if ran.ok
            && let Some(real) = real
        {
            remap_patch_output(world, &ran.output, real);
        }
        Ok(ran)
    }

    /// The world after a write: the vault's, re-read ([`Writes::Run`]); the patched one
    /// ([`Writes::Park`]); or the vault's, held to the patched one first ([`Writes::Shadow`]).
    pub(crate) fn settle(&mut self) -> Result<(), String> {
        match self.flags.writes {
            Writes::Run => {
                self.world = self.load_world()?;
            }
            Writes::Park => {
                self.world = self
                    .park
                    .world
                    .clone()
                    .ok_or("error: a parking session has no patched world")?;
            }
            Writes::Shadow => {
                let real = self.load_world()?;
                if let Some(patched) = &self.park.world {
                    let apart = drift(patched, &real);
                    self.park.drift.extend(apart);
                }
                // the next write is held to the vault's world, not to a patched one that already
                // parted from it
                self.park.world = Some(real.clone());
                self.world = real;
            }
        }
        Ok(())
    }

    /// Where the patched world and the vault parted ([`Writes::Shadow`]), and clear the list.
    pub fn take_drift(&mut self) -> Vec<String> {
        std::mem::take(&mut self.park.drift)
    }

    /// The steps parked since the last settle ([`Writes::Park`]).
    #[must_use]
    pub fn parked(&self) -> &[ParkedStep] {
        &self.park.steps
    }
}

/// Replace IDs the patch had to synthesize with the IDs a command actually minted. The same
/// returned output fields are consumed by `PendingAtomicPlan` in Park mode.
fn remap_patch_output(world: &mut World, predicted: &Value, actual: &Value) {
    let aliases: BTreeMap<String, String> = predicted
        .as_object()
        .into_iter()
        .flat_map(|fields| fields.iter())
        .filter_map(|(field, value)| {
            Some((
                value.as_str()?.to_owned(),
                actual.get(field)?.as_str()?.to_owned(),
            ))
        })
        .filter(|(predicted, actual)| predicted != actual)
        .collect();
    if aliases.is_empty() {
        return;
    }
    let old_rows = std::mem::take(&mut world.rows);
    world.rows = old_rows
        .into_values()
        .map(|mut row| {
            if let Some(actual) = aliases.get(&row.id) {
                row.id.clone_from(actual);
            }
            for value in row.extra.values_mut() {
                if let Some(actual) = aliases.get(value) {
                    value.clone_from(actual);
                }
            }
            (row.key(), row)
        })
        .collect();
    for edge in &mut world.edges {
        if let Some(actual) = aliases.get(&edge.from.1) {
            edge.from.1.clone_from(actual);
        }
        if let Some(actual) = aliases.get(&edge.to.1) {
            edge.to.1.clone_from(actual);
        }
    }
}

#[cfg(test)]
mod failed_world_reload_tests {
    use std::collections::BTreeMap;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use super::*;
    use crate::native::door::{AtomicDone, AtomicFailure, AtomicPlan, Door, Inverse, Ran};
    use centraid_domain::row::{Cell, Row as VaultRow};

    struct FailingDoor(Arc<AtomicBool>);

    impl Door for FailingDoor {
        fn table(&self, table: &str, _: &str, _: &str, _: &str) -> Result<Vec<VaultRow>, String> {
            if self.0.load(Ordering::Relaxed) {
                return Err("injected read failure".to_owned());
            }
            if table != "vault" {
                return Ok(Vec::new());
            }
            Ok(vec![BTreeMap::from([
                ("id".to_owned(), Cell::Text("vault".to_owned())),
                ("self_id".to_owned(), Cell::Text("member".to_owned())),
                ("currency".to_owned(), Cell::Text("USD".to_owned())),
            ])])
        }

        fn table_where(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<Vec<VaultRow>, String> {
            if self.0.load(Ordering::Relaxed) {
                return Err("injected read failure".to_owned());
            }
            Ok(Vec::new())
        }

        fn search(
            &self,
            _: &str,
            _: &str,
            _: usize,
        ) -> Result<Vec<centraid_search::Target>, String> {
            Ok(Vec::new())
        }

        fn act(&self, _: &Call, _: Value) -> Result<Ran, String> {
            Ok(Ran {
                ok: false,
                output: Value::Null,
                reason: None,
                predicate: None,
                inverse: None,
            })
        }

        fn advance(&self) {}
        fn now_ms(&self) -> i64 {
            1_795_687_200_000
        }
        fn mint_id(&self) -> String {
            "generated-id".to_owned()
        }
    }

    struct PartialDoor;

    impl Door for PartialDoor {
        fn table(&self, table: &str, _: &str, _: &str, _: &str) -> Result<Vec<VaultRow>, String> {
            if table != "vault" {
                return Ok(Vec::new());
            }
            Ok(vec![BTreeMap::from([
                ("id".to_owned(), Cell::Text("vault".to_owned())),
                ("self_id".to_owned(), Cell::Text("member".to_owned())),
                ("currency".to_owned(), Cell::Text("USD".to_owned())),
            ])])
        }

        fn table_where(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<Vec<VaultRow>, String> {
            Ok(Vec::new())
        }

        fn search(
            &self,
            _: &str,
            _: &str,
            _: usize,
        ) -> Result<Vec<centraid_search::Target>, String> {
            Ok(Vec::new())
        }

        fn act(&self, _: &Call, _: Value) -> Result<Ran, String> {
            panic!("an atomic confirmation must never fall back to sequential writes")
        }

        fn advance(&self) {}
        fn now_ms(&self) -> i64 {
            1_795_687_200_000
        }
        fn mint_id(&self) -> String {
            "generated-id".to_owned()
        }
    }

    struct CommitThenUnreadableDoor {
        unreadable: Arc<AtomicBool>,
        commits: Arc<AtomicUsize>,
    }

    impl Door for CommitThenUnreadableDoor {
        fn table(&self, table: &str, _: &str, _: &str, _: &str) -> Result<Vec<VaultRow>, String> {
            if self.unreadable.load(Ordering::Relaxed) {
                return Err("injected post-commit refresh failure".to_owned());
            }
            if table != "vault" {
                return Ok(Vec::new());
            }
            Ok(vec![BTreeMap::from([
                ("id".to_owned(), Cell::Text("vault".to_owned())),
                ("self_id".to_owned(), Cell::Text("member".to_owned())),
                ("currency".to_owned(), Cell::Text("USD".to_owned())),
            ])])
        }

        fn table_where(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<Vec<VaultRow>, String> {
            if self.unreadable.load(Ordering::Relaxed) {
                return Err("injected post-commit refresh failure".to_owned());
            }
            Ok(Vec::new())
        }

        fn search(
            &self,
            _: &str,
            _: &str,
            _: usize,
        ) -> Result<Vec<centraid_search::Target>, String> {
            Ok(Vec::new())
        }

        fn act(&self, _: &Call, _: Value) -> Result<Ran, String> {
            panic!("Park confirmation must use the atomic door")
        }

        fn act_atomic(&self, plan: &mut dyn AtomicPlan) -> Result<AtomicDone, AtomicFailure> {
            let step = plan.next(&[]).expect("the pending write has a step");
            assert_eq!(step.call.command, "task.complete");
            let ran = Ran {
                ok: true,
                output: json!({"id":"task"}),
                reason: None,
                predicate: None,
                inverse: Some(Inverse {
                    app: "task".to_owned(),
                    wire: vec![1],
                }),
            };
            assert!(plan.next(std::slice::from_ref(&ran)).is_none());
            self.commits.fetch_add(1, Ordering::Relaxed);
            self.unreadable.store(true, Ordering::Relaxed);
            Ok(AtomicDone {
                runs: vec![ran],
                ..AtomicDone::default()
            })
        }

        fn advance(&self) {}
        fn now_ms(&self) -> i64 {
            1_795_687_200_000
        }
        fn mint_id(&self) -> String {
            "generated-id".to_owned()
        }
    }

    #[test]
    fn a_door_without_atomic_support_refuses_the_whole_confirmation() {
        let now = "2026-11-27T10:00:00".parse().expect("civil time parses");
        let mut session = crate::native::session::Session::with_door(
            Box::new(PartialDoor),
            now,
            "Member",
            crate::native::session::Flags {
                writes: Writes::Park,
                ..Default::default()
            },
        )
        .expect("initial world loads");
        let before = session.world.clone();
        session.park.pending = Some(PendingWrite {
            id: "pending".to_owned(),
            turn: 1,
            verbs: vec!["complete"],
            steps: vec![
                ParkedStep {
                    call: 0,
                    act: Call::bare("task.complete"),
                    input: json!({"id":"one"}),
                    output: json!({}),
                },
                ParkedStep {
                    call: 0,
                    act: Call::bare("task.complete"),
                    input: json!({"id":"two"}),
                    output: json!({}),
                },
            ],
            preview: Vec::new(),
            changes: Vec::new(),
            more: 0,
            inverses: Vec::new(),
            not_undoable: Vec::new(),
            base: BTreeMap::new(),
            before,
            calls: Vec::new(),
        });

        let result = session.confirm("pending");
        let Confirmed::Refused {
            step,
            landed,
            undo,
            predicate,
            reason,
            ..
        } = &result
        else {
            panic!("door without atomic support must refuse: {result:?}")
        };
        assert_eq!(*step, 0);
        assert_eq!(*landed, 0);
        assert!(undo.is_empty());
        assert_eq!(predicate, "door");
        assert!(reason.contains("atomic"), "{reason}");
    }

    #[test]
    fn committed_confirmation_stays_done_when_refresh_fails_and_replay_does_not_write_again() {
        let unreadable = Arc::new(AtomicBool::new(false));
        let commits = Arc::new(AtomicUsize::new(0));
        let now = "2026-11-27T10:00:00".parse().expect("civil time parses");
        let mut session = crate::native::session::Session::with_door(
            Box::new(CommitThenUnreadableDoor {
                unreadable,
                commits: Arc::clone(&commits),
            }),
            now,
            "Member",
            crate::native::session::Flags {
                writes: Writes::Park,
                ..Default::default()
            },
        )
        .expect("initial world loads");
        let before = session.world.clone();
        session.park.pending = Some(PendingWrite {
            id: "pending".to_owned(),
            turn: 1,
            verbs: vec!["complete"],
            steps: vec![ParkedStep {
                call: 0,
                act: Call::bare("task.complete"),
                input: json!({"id":"task"}),
                output: json!({}),
            }],
            preview: vec!["Complete task".to_owned()],
            changes: Vec::new(),
            more: 0,
            inverses: Vec::new(),
            not_undoable: Vec::new(),
            base: BTreeMap::new(),
            before,
            calls: Vec::new(),
        });

        let result = session.confirm("pending");
        let Confirmed::Done { steps, undo, .. } = &result else {
            panic!("a committed atomic write cannot become a refusal: {result:?}")
        };
        assert_eq!(*steps, 1);
        assert_eq!(undo.len(), 1, "keep the committed Undo receipt");
        assert!(
            session.park.world.is_none(),
            "failed refresh must not bless stale data"
        );
        assert_eq!(commits.load(Ordering::Relaxed), 1);

        assert_eq!(
            session.confirm("pending"),
            result,
            "replay returns the saved answer"
        );
        assert_eq!(commits.load(Ordering::Relaxed), 1, "replay cannot recommit");
        assert!(
            session.park_begin_turn().is_err(),
            "a new turn must refuse while the committed world cannot be refreshed"
        );
    }

    #[test]
    fn dismiss_keeps_the_pre_turn_world_when_the_fresh_read_fails() {
        let fail = Arc::new(AtomicBool::new(false));
        let now = "2026-11-27T10:00:00".parse().expect("civil time parses");
        let mut session = crate::native::session::Session::with_door(
            Box::new(FailingDoor(Arc::clone(&fail))),
            now,
            "Member",
            crate::native::session::Flags {
                writes: Writes::Park,
                ..Default::default()
            },
        )
        .expect("the initial world loads");
        let before = session.world.clone();
        session.park.before = Some(before.clone());
        session.park.world = Some(before.clone());
        session.world.me = "speculative member state".to_owned();
        session.park.world.as_mut().unwrap().me = "speculative member state".to_owned();
        session.park.steps.push(ParkedStep {
            call: 0,
            act: Call::bare("task.add"),
            input: json!({"title":"speculative"}),
            output: json!({}),
        });
        fail.store(true, Ordering::Relaxed);

        let next = "2026-11-28T10:00:00".parse().expect("civil time parses");
        assert!(session.set_clock(next, "Etc/UTC").is_err());

        assert_eq!(session.world.me, before.me);
        assert_eq!(session.world.currency, before.currency);
        assert_eq!(session.park.world.as_ref().unwrap().me, before.me);
        assert!(session.park.steps.is_empty());
    }
}

/// Where two worlds part, field by field: what a patch got wrong. `updated` is left out (a
/// trigger stamps it from the host clock).
pub(crate) fn drift(patched: &World, real: &World) -> Vec<String> {
    let mut out = Vec::new();
    let keys: std::collections::BTreeSet<&Key> =
        patched.rows.keys().chain(real.rows.keys()).collect();
    for key in keys {
        let name = |row: &Row| format!("{} {} ({})", key.0.name(), row.name, key.1);
        match (patched.rows.get(key), real.rows.get(key)) {
            (Some(row), None) => out.push(format!("{}: only the patch has it", name(row))),
            (None, Some(row)) => out.push(format!("{}: only the vault has it", name(row))),
            (Some(a), Some(b)) => {
                let mut parts = Vec::new();
                if a.name != b.name {
                    parts.push(format!("name {:?} / {:?}", a.name, b.name));
                }
                if a.date != b.date {
                    parts.push(format!("date {:?} / {:?}", a.date, b.date));
                }
                if a.fields != b.fields {
                    parts.push(format!("fields {:?} / {:?}", a.fields, b.fields));
                }
                if a.trashed != b.trashed {
                    parts.push(format!("trashed {} / {}", a.trashed, b.trashed));
                }
                if a.created != b.created {
                    parts.push(format!("created {} / {}", a.created, b.created));
                }
                if a.extra != b.extra {
                    parts.push(format!("extra {:?} / {:?}", a.extra, b.extra));
                }
                if !parts.is_empty() {
                    out.push(format!("{}: {}", name(a), parts.join("; ")));
                }
            }
            (None, None) => {}
        }
    }
    let edges = |world: &World| -> std::collections::BTreeSet<(Key, Key, Via)> {
        world
            .edges
            .iter()
            .map(|edge| (edge.from.clone(), edge.to.clone(), edge.via))
            .collect()
    };
    let (a, b) = (edges(patched), edges(real));
    for edge in a.difference(&b) {
        out.push(format!("edge {:?} only in the patch", edge));
    }
    for edge in b.difference(&a) {
        out.push(format!("edge {:?} only in the vault", edge));
    }
    if patched.areas != real.areas {
        out.push(format!("areas {:?} / {:?}", patched.areas, real.areas));
    }
    out
}

// ---------------------------------------------------------------------
// the Locker (a parked turn sees the plain half; the sealed cells are placeholders, `Flags::secrets`)
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// park, confirm, dismiss
// ---------------------------------------------------------------------

fn substitute(value: &mut Value, aliases: &BTreeMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(real) = aliases.get(text.as_str()) {
                text.clone_from(real);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| substitute(item, aliases)),
        Value::Object(map) => map.values_mut().for_each(|item| substitute(item, aliases)),
        _ => {}
    }
}

fn strings<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
    match value {
        Value::String(text) => out.push(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        Value::Object(map) => map.values().for_each(|item| strings(item, out)),
        _ => {}
    }
}

/// How a row reads: the fields the model sees, its trash state and its edges. What a stale check
/// compares, since a timestamp is not stamped by every write.
fn fingerprint(world: &World, key: &Key) -> String {
    let Some(row) = world.rows.get(key) else {
        return "absent".to_owned();
    };
    let mut edges: Vec<String> = world
        .edges
        .iter()
        .filter(|edge| edge.from == *key || edge.to == *key)
        .map(|edge| format!("{:?}>{:?}:{:?}", edge.from, edge.to, edge.via))
        .collect();
    edges.sort();
    format!(
        "{:?}|{}",
        crate::native::act::snapshot(row),
        edges.join(",")
    )
}

impl Session {
    /// The pending write, while the member has not answered it.
    #[must_use]
    pub fn pending(&self) -> Option<&PendingWrite> {
        self.park.pending.as_ref()
    }

    /// A write call parked: its verb and the lines it showed (`Session::execute`, `Session::undo`).
    pub(crate) fn park_call(
        &mut self,
        verb: Verb,
        lines: Vec<(Key, usize, String)>,
        changes: Vec<RowChange>,
        more: usize,
    ) {
        if self.flags.writes == Writes::Park {
            self.park.call = Some(ParkedCall {
                verb,
                lines,
                changes,
                more,
                text: String::new(),
            });
        }
    }

    /// The step is final: keep the text of the call that parked, and, when the turn ends, make the
    /// turn's pending write.
    pub(crate) fn park_capture(&mut self, outcome: &mut crate::native::session::Outcome) {
        if self.flags.writes != Writes::Park {
            return;
        }
        if let Some(mut call) = self.park.call.take() {
            call.text.clone_from(&outcome.text);
            self.park.calls.push(call);
        }
        if outcome.ends_turn && !self.park.steps.is_empty() {
            let pending = self.make_pending();
            outcome
                .effect
                .insert("pending".to_owned(), pending.to_json());
            self.park.pending = Some(pending);
        }
    }

    fn make_pending(&mut self) -> PendingWrite {
        let before = self
            .park
            .before
            .clone()
            .unwrap_or_else(|| self.world.clone());
        let steps = self.park.steps.clone();
        let calls = self.park.calls.clone();
        let (inverses, not_undoable) =
            self.writes
                .iter()
                .filter(|(turn, ..)| *turn == self.turn)
                .fold(
                    (Vec::new(), Vec::new()),
                    |(mut inverses, mut notes), (_, list, more)| {
                        inverses.extend(list.iter().map(|inverse| {
                            (inverse.act.command.to_owned(), inverse.input.clone())
                        }));
                        notes.extend(more.iter().cloned());
                        (inverses, notes)
                    },
                );
        let mut ids = Vec::new();
        for step in &steps {
            strings(&step.input, &mut ids);
        }
        let base = before
            .rows
            .keys()
            .filter(|key| ids.contains(&key.1.as_str()))
            .map(|key| (key.clone(), fingerprint(&before, key)))
            .collect();
        PendingWrite {
            id: self.door.mint_id(),
            turn: self.turn,
            verbs: calls.iter().map(|call| call.verb.spec().name).collect(),
            preview: calls
                .iter()
                .flat_map(|call| call.lines.iter().map(|(_, _, line)| line.clone()))
                .collect(),
            changes: calls
                .iter()
                .flat_map(|call| call.changes.iter().cloned())
                .collect(),
            more: calls.iter().map(|call| call.more).sum(),
            steps,
            inverses,
            not_undoable,
            base,
            before,
            calls,
        }
    }

    /// The first parked step of a turn: the world it plans against, kept to read the after-state
    /// back against.
    pub(crate) fn park_first(&mut self) {
        if self.park.before.is_none() {
            self.park.before = Some(self.world.clone());
        }
    }

    /// A turn begins: the pending write of the last one, if the member did not answer it, is
    /// dismissed (one per session), and the world is read afresh so the turn plans against what
    /// the vault holds now.
    pub(crate) fn park_begin_turn(&mut self) -> Result<(), String> {
        if self.flags.writes != Writes::Park {
            return Ok(());
        }
        self.discard()?;
        self.park.memory = Some(Memory {
            writes: self.writes.len(),
            undone: self.undone.clone(),
            noops: self.noops.clone(),
            acted: self.acted.clone(),
            created: self.created.clone(),
            marks: self.marks.clone(),
        });
        Ok(())
    }

    /// Put the session back as the turn found it and read the vault again: nothing the parked
    /// steps did is left, in the world or in what the conversation remembers.
    pub(crate) fn discard(&mut self) -> Result<(), String> {
        let turn_base = self.park.before.clone();
        if let Some(memory) = self.park.memory.take()
            && (self.park.pending.is_some() || !self.park.steps.is_empty())
        {
            self.writes.truncate(memory.writes);
            self.undone = memory.undone;
            self.noops = memory.noops;
            self.acted = memory.acted;
            self.created = memory.created;
            self.marks = memory.marks;
        }
        self.park.steps.clear();
        self.park.calls.clear();
        self.park.call = None;
        self.park.before = None;
        self.park.pending = None;
        match self.load_world() {
            Ok(world) => {
                self.park.world = Some(world.clone());
                self.world = world;
                Ok(())
            }
            Err(error) => {
                if let Some(world) = turn_base {
                    // A failed re-read is not permission to keep the speculative patched world.
                    // Restore the known pre-turn state, but still surface that the live vault
                    // could not be read; the caller must not continue on this stale snapshot.
                    self.park.world = Some(world.clone());
                    self.world = world;
                }
                Err(error)
            }
        }
    }

    /// The member dismissed the card: the vault is untouched and the session is as it was before
    /// the turn. `false` when `id` is not the pending write.
    pub fn dismiss(&mut self, id: &str) -> Result<bool, String> {
        if self
            .park
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != id)
        {
            return Ok(false);
        }
        self.discard()?;
        Ok(true)
    }

    /// The member tapped the card: run the steps through the door, in order, with a key per step
    /// so a confirm sent twice writes once. The after-write observation is read back from the
    /// vault, not from the patch. See [`Confirmed`].
    pub fn confirm(&mut self, id: &str) -> Confirmed {
        if let Some((done, outcome)) = &self.park.confirmed
            && done == id
        {
            return outcome.clone();
        }
        let Some(pending) = self.park.pending.clone().filter(|pending| pending.id == id) else {
            return Confirmed::Unknown;
        };
        // A SECRET THE MEMBER TYPED NEEDS LOCKER OPEN: nothing has run, so the card stays.
        if pending
            .steps
            .iter()
            .any(|step| self.door.locked_for(step.act.command, &step.input))
        {
            return Confirmed::Locked;
        }
        let outcome = self.run_pending(&pending);
        if matches!(outcome, Confirmed::Locked) {
            // Core can discover a newly locked sealed step while it owns the transaction boundary.
            // Keep the card pending so the member can unlock and confirm again.
            return outcome;
        }
        // the pending write is answered either way: a stale or refused one is not offered again
        self.park.steps.clear();
        self.park.calls.clear();
        self.park.before = None;
        self.park.pending = None;
        if !matches!(outcome, Confirmed::Done { .. }) {
            if let Some(memory) = self.park.memory.take() {
                self.writes.truncate(memory.writes);
                self.undone = memory.undone;
                self.noops = memory.noops;
                self.acted = memory.acted;
                self.created = memory.created;
                self.marks = memory.marks;
            }
            if let Ok(world) = self.load_world() {
                self.park.world = Some(world.clone());
                self.world = world;
            } else {
                // The card has been answered. If the vault cannot be re-read, fall back to the
                // exact pre-turn world rather than leaving the patch in the live session.
                self.park.world = Some(pending.before.clone());
                self.world = pending.before.clone();
            }
        }
        self.park.confirmed = Some((id.to_owned(), outcome.clone()));
        outcome
    }

    fn run_pending(&mut self, pending: &PendingWrite) -> Confirmed {
        self.sealed_moves.clear();
        for step in &pending.steps {
            self.note_sealed_moves(step.act.command, &step.input);
        }
        let Ok(fresh) = self.load_world() else {
            return Confirmed::Refused {
                step: 0,
                command: String::new(),
                predicate: "door".to_owned(),
                reason: "the vault could not be read".to_owned(),
                landed: 0,
                undo: Vec::new(),
            };
        };
        let stale: Vec<String> = pending
            .base
            .iter()
            .filter(|(key, print)| fingerprint(&fresh, key) != **print)
            .map(|(key, _)| {
                let name = fresh
                    .rows
                    .get(key)
                    .or_else(|| pending.before.rows.get(key))
                    .map_or_else(String::new, |row| row.name.clone());
                format!("{} {name}", key.0.name())
            })
            .collect();
        if !stale.is_empty() {
            return Confirmed::Stale { rows: stale };
        }
        let mut plan = PendingAtomicPlan::new(pending);
        let committed = match self.door.act_atomic(&mut plan) {
            Ok(done) if done.runs.len() == pending.steps.len() => done,
            Ok(done) => {
                let index = plan.step_index(done.runs.len());
                return Confirmed::Refused {
                    step: done.runs.len(),
                    command: index.map_or_else(String::new, |index| {
                        pending.steps[index].act.command.to_owned()
                    }),
                    predicate: "door".to_owned(),
                    reason: "the vault returned an incomplete atomic result".to_owned(),
                    landed: 0,
                    undo: Vec::new(),
                };
            }
            Err(failure) if failure.locked => return Confirmed::Locked,
            Err(failure) => {
                let index = plan.step_index(failure.step);
                let step = index.and_then(|index| pending.steps.get(index));
                return Confirmed::Refused {
                    step: failure.step,
                    command: step.map_or_else(String::new, |step| step.act.command.to_owned()),
                    predicate: failure
                        .ran
                        .as_ref()
                        .and_then(|ran| ran.predicate.clone())
                        .unwrap_or_else(|| "door".to_owned()),
                    reason: failure
                        .ran
                        .as_ref()
                        .and_then(|ran| ran.reason.clone())
                        .unwrap_or(failure.reason),
                    landed: 0,
                    undo: Vec::new(),
                };
            }
        };
        self.bind_pending_document_body_inverses(pending, &plan, &committed.settled_entities);
        let settled_ids: std::collections::BTreeSet<&str> = committed
            .settled_entities
            .iter()
            .map(|entity| entity.id.as_str())
            .collect();
        let undo = committed
            .runs
            .into_iter()
            .enumerate()
            .map(|(execution_index, ran)| {
                let body_edit_net_noop = plan
                    .step_index(execution_index)
                    .and_then(|step_index| pending.steps.get(step_index))
                    .is_some_and(|step| {
                        step.act.command == "document.edit"
                            && step.input.get("body_text").is_some()
                            && step
                                .input
                                .get("id")
                                .and_then(Value::as_str)
                                .is_some_and(|id| !settled_ids.contains(id))
                    });
                if body_edit_net_noop {
                    crate::native::door::Inverse::default()
                } else {
                    ran.inverse.unwrap_or_default()
                }
            })
            .collect();
        let aliases = plan.aliases;
        let texts = pending
            .calls
            .iter()
            .map(|call| call.text.clone())
            .collect::<Vec<_>>();
        let after = match self.load_world() {
            Ok(after) => after,
            Err(_) => {
                // AtomicDone proves the outer transaction committed. Preserve its success and
                // Undo receipts, but invalidate the patched cache instead of presenting it as a
                // verified read. park_begin_turn reloads before the next turn can act.
                self.remap(&aliases);
                self.park.world = None;
                return Confirmed::Done {
                    text: texts.join("\n"),
                    diff: Value::Null,
                    steps: pending.steps.len(),
                    undo,
                };
            }
        };
        self.remap(&aliases);
        self.world = after.clone();
        self.park.world = Some(after);
        let diff = self.diff_since(&pending.before);
        Confirmed::Done {
            text: texts.join("\n"),
            diff: self.diff_json(&diff),
            steps: pending.steps.len(),
            undo,
        }
    }

    /// Bind private body-edit Undo to the actual committed document heads. Park cannot predict a
    /// revision. If a turn edits one document more than once, one inverse restores the original
    /// body at the final revision; intermediate bodies never enter World or become separately
    /// undoable states.
    fn bind_pending_document_body_inverses(
        &mut self,
        pending: &PendingWrite,
        plan: &PendingAtomicPlan<'_>,
        settled: &[centraid_vault::SettledEntity],
    ) {
        let expected_ids: std::collections::BTreeSet<String> = pending
            .steps
            .iter()
            .filter(|step| {
                step.act.command == "document.edit" && step.input.get("body_text").is_some()
            })
            .filter_map(|step| {
                step.input
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        if expected_ids.is_empty() {
            return;
        }
        let mut last_step = BTreeMap::<String, usize>::new();
        for execution_index in 0..pending.steps.len() {
            let Some(step_index) = plan.step_index(execution_index) else {
                continue;
            };
            let step = &pending.steps[step_index];
            if step.act.command == "document.edit"
                && step.input.get("body_text").is_some()
                && let Some(id) = step.input.get("id").and_then(Value::as_str)
            {
                last_step.insert(id.to_owned(), execution_index);
            }
        }
        let settled_revisions: BTreeMap<String, i64> = settled
            .iter()
            .map(|entity| (entity.id.clone(), entity.revision_head))
            .collect();
        let changed_ids: std::collections::BTreeSet<String> = expected_ids
            .iter()
            .filter(|id| settled_revisions.contains_key(*id))
            .cloned()
            .collect();
        for (turn, inverses, not_undoable) in &mut self.writes {
            if *turn != pending.turn {
                continue;
            }
            let original = std::mem::take(inverses);
            let mut first = BTreeMap::<String, crate::native::session::Inverse>::new();
            let mut last_position = BTreeMap::<String, usize>::new();
            for (position, inverse) in original.iter().enumerate() {
                if inverse.act.command != "document.edit"
                    || inverse.input.get("body_text").is_none()
                {
                    continue;
                }
                if let Some(id) = inverse.input.get("id").and_then(Value::as_str)
                    && changed_ids.contains(id)
                    && last_step.contains_key(id)
                    && settled_revisions.contains_key(id)
                {
                    first
                        .entry(id.to_owned())
                        .or_insert_with(|| inverse.clone());
                    last_position.insert(id.to_owned(), position);
                }
            }
            for (position, inverse) in original.into_iter().enumerate() {
                if inverse.act.command == "document.edit"
                    && inverse.input.get("body_text").is_some()
                    && let Some(id) = inverse.input.get("id").and_then(Value::as_str)
                    && expected_ids.contains(id)
                {
                    if changed_ids.contains(id)
                        && let (Some(revision), Some(last)) =
                            (settled_revisions.get(id), last_position.get(id))
                        && last == &position
                        && let Some(mut canonical) = first.remove(id)
                    {
                        canonical.input["expected_rev"] = json!(revision);
                        inverses.push(canonical);
                    }
                    continue;
                }
                inverses.push(inverse);
            }
            for id in &changed_ids {
                let has_guarded = inverses.iter().any(|inverse| {
                    inverse.act.command == "document.edit"
                        && inverse.input.get("body_text").is_some()
                        && inverse.input.get("id").and_then(Value::as_str) == Some(id.as_str())
                        && inverse
                            .input
                            .get("expected_rev")
                            .and_then(Value::as_i64)
                            .is_some()
                });
                if !has_guarded {
                    not_undoable.push(
                        "a document body change has no committed revision receipt".to_owned(),
                    );
                }
            }
        }
        self.writes.retain(|(turn, inverses, notes)| {
            *turn != pending.turn || !inverses.is_empty() || !notes.is_empty()
        });
    }

    /// A row the patch gave an id the vault replaced keeps its `#n` and its place in the undo
    /// memory.
    fn remap(&mut self, aliases: &BTreeMap<String, String>) {
        if aliases.is_empty() {
            return;
        }
        let rename = |key: &mut Key| {
            if let Some(real) = aliases.get(&key.1) {
                key.1.clone_from(real);
            }
        };
        let numbers = std::mem::take(&mut self.numbers);
        self.numbers = numbers
            .into_iter()
            .map(|(mut key, n)| {
                rename(&mut key);
                (key, n)
            })
            .collect();
        self.by_number.iter_mut().for_each(rename);
        for result in &mut self.results {
            result.keys.iter_mut().for_each(rename);
        }
        for (_, inverses, _) in &mut self.writes {
            for inverse in inverses {
                substitute(&mut inverse.input, aliases);
                rename(&mut inverse.key);
            }
        }
    }
}
