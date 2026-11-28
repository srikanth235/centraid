//! THE CHAT'S DOOR INTO THE CORE: sessions in memory, turns run on the caller's
//! thread, events onto the queue the shell already drains.
//!
//! `crates/assist` is the plane — the native runtime, its turn loop, the attached and free
//! replies — and holds no vault and no engine. This module is what joins it to a [`Handle`]:
//!
//! * [`door`] is the native runtime's way into the open vault (#1088): the query path a screen
//!   uses for reads, `api::invoke` for the writes a confirmed card makes;
//! * [`attach`] turns an asset id, a document id or picked bytes into what the
//!   plane reads over a question, and refuses what the chat does not read;
//! * [`Hub`] holds the sessions and the model slot;
//! * [`answer`] is `Request::Assist`'s arm.
//!
//! # ONE PLANE, ONE ARM (#1088)
//!
//! A turn is answered by the native plane: the model drives `centraid_assist::native_turn` over
//! the same runtime the fine-tuning loop trains. A turn with an attachment takes the attached path
//! instead (R-1088-9). Everything around the turn is shared: the slot, `BUSY`, stop, the event
//! queue, and the saved turn. A native chat's session lives in its [`Slot`], in memory
//! (R-1088-10): a new chat, a reopened thread, a retry and a turn that did not end each start a
//! fresh one. A write the model makes parks behind a card
//! (R-1088-2): [`Handle::assist_pending`] says what waits, [`Handle::assist_confirm`] makes it, once,
//! and [`Handle::assist_dismiss`] drops it. On the wire the card is `AssistPending` (an event, and
//! the answer's own copy), the tap is `AssistConfirmRequest` or `AssistDismissRequest`, and both
//! answer `AssistSettled`. The vault keeps how each proposal ended (migration 012: `proposed`,
//! `applied`, `dismissed`, `stale`, `failed`), and `chat.thread` sends that word on the wire; a
//! `proposed` message in a thread just reopened has no card waiting on it (R-1088-10).
//!
//! # A TURN RUNS ON THE CALLING THREAD, AND NOTHING HOLDS THE VAULT WHILE THE
//! # MODEL THINKS
//!
//! `Handle::call` is synchronous and the shell never makes it from a UI
//! thread, so a turn needs no thread of its own: it runs where the call
//! arrived and pushes [`wire::AssistEvent`]s onto the event queue as it goes.
//! The vault lock is taken only inside a read ([`door::CoreDoor`]), for as long as
//! one bounded query takes — a generation that lasts seconds holds nothing a
//! tile needs, so the rest of the app keeps reading while the model works.
//!
//! # ONE TURN AT A TIME PER SESSION, AND STOP IS ITS OWN CALL
//!
//! A second send on a running session answers `BUSY` rather than queueing.
//! `AssistCancel` is made from another thread (calls are reentrant) and sets a
//! flag the engine polls; the running send then answers `CANCELLED`.
//!
//! # A SESSION IS MEMORY; WHAT WAS SAID IS THE VAULT'S (R-CHAT-1)
//!
//! A session is a `Mutex<Session>` in a map, beside the native session: what an attachment
//! turn reads, the last two turns. Dropping the handle drops every session. What the member said
//! and was told is saved at the end of each turn through the `thread.save_turn`
//! command ([`store`]) and read back by the `chat.*` app queries, so a chat is
//! backed up with the vault, deletable, and per vault — and a stored thread
//! reopens into a fresh session, whose first question starts the native one afresh.
//! Which thread a session saves into is the [`Slot`]'s: none until its first
//! turn is saved, and none again after a new chat.

pub mod asset;
pub mod files;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::native::park::Confirmed;
use centraid_assist::native_turn::{
    NativeChat, NativePlane, PendingCard, confirmed_line, dismissed_line,
};
use centraid_assist::prompt::Budget;
use centraid_assist::suggest::suggest;
use centraid_assist::turn::Event as TurnEvent;
use centraid_assist::{
    Answered, App, Cancel, Card, Model, ModelHost, ModelState, Notice, Plane, Reading, Refusal,
    Session, VisionState, VisionStatus,
};

use crate::error::{CoreError, Result};
use crate::handle::HandleState as Handle;

pub mod attach;
pub mod door;
pub mod store;

/// How many chats a handle keeps. A shell opens a chat per screen it was
/// opened from; past this the oldest idle one is forgotten.
const MAX_SESSIONS: usize = 8;

/// How long a stalled event consumer may hold a turn up before an event is
/// dropped. The response carries the final state, so a dropped token costs a
/// flicker and a blocked turn costs the whole chat.
const EVENT_PATIENCE: Duration = Duration::from_secs(3);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Slot {
    session: Mutex<Session>,
    /// The native plane's session for this chat: `None` until its first native turn, and `None`
    /// again after a new chat. A reopened thread starts with none (R-1088-10).
    native: Mutex<Option<NativeChat>>,
    cancel: Cancel,
    running: AtomicBool,
    /// The stored thread this chat saves into: `None` until its first turn is
    /// saved, and `None` again after a new chat.
    thread: Mutex<Option<String>>,
    /// What the last turn attached, as the vault keeps it, for a retry that
    /// carries none of its own.
    last_attachments: Mutex<Vec<store::AttachmentRef>>,
    /// Whether the last turn reached the vault. A retry replaces the last
    /// STORED turn, so one that never was must not delete an earlier one.
    last_saved: AtomicBool,
}

/// Clears a session's running flag however the turn ends, a panic included.
struct Running<'a>(&'a AtomicBool);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Sessions {
    last: u64,
    slots: BTreeMap<u64, Arc<Slot>>,
}

/// A handle's chats and its view of the model slot.
pub struct Hub {
    host: Mutex<Arc<ModelHost>>,
    sessions: Mutex<Sessions>,
    /// What the model's download remembers between a plan and a transfer's end.
    pub(crate) files: files::State,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    /// A hub over a model slot of its own, which holds no model and no loader.
    #[must_use]
    pub fn new() -> Self {
        Self {
            host: Mutex::new(Arc::new(ModelHost::new())),
            sessions: Mutex::new(Sessions::default()),
            files: files::State::default(),
        }
    }

    /// Whether a turn is running in any chat.
    fn turn_running(&self) -> bool {
        locked(&self.sessions)
            .slots
            .values()
            .any(|slot| slot.running.load(Ordering::SeqCst))
    }

    /// Share a model slot between handles. A phone holds several vaults and one
    /// model, so the shell's open path hands every handle the same host.
    pub fn use_host(&self, host: Arc<ModelHost>) {
        *locked(&self.host) = host;
    }

    /// The model slot.
    #[must_use]
    pub fn host(&self) -> Arc<ModelHost> {
        Arc::clone(&locked(&self.host))
    }

    fn start(&self, scope: Option<App>) -> u64 {
        self.start_with(Session::new(scope), None)
    }

    /// A session of its own, saving into `thread` when it has one.
    fn start_with(&self, session: Session, thread: Option<String>) -> u64 {
        let mut sessions = locked(&self.sessions);
        sessions.last += 1;
        let id = sessions.last;
        sessions.slots.insert(
            id,
            Arc::new(Slot {
                session: Mutex::new(session),
                native: Mutex::new(None),
                cancel: Cancel::new(),
                running: AtomicBool::new(false),
                last_saved: AtomicBool::new(thread.is_some()),
                thread: Mutex::new(thread),
                last_attachments: Mutex::new(Vec::new()),
            }),
        );
        while sessions.slots.len() > MAX_SESSIONS {
            let idle = sessions
                .slots
                .iter()
                .find(|(_, slot)| !slot.running.load(Ordering::SeqCst))
                .map(|(id, _)| *id);
            match idle {
                Some(oldest) => sessions.slots.remove(&oldest),
                None => break,
            };
        }
        id
    }

    fn slot(&self, id: u64) -> Option<Arc<Slot>> {
        locked(&self.sessions).slots.get(&id).cloned()
    }
}

impl Handle {
    /// The chat's sessions and model slot. A shell hands every handle the same
    /// [`ModelHost`] through [`Hub::use_host`], so one model serves every vault.
    #[must_use]
    pub const fn assist(&self) -> &Hub {
        &self.assist
    }
}

fn invalid(detail: impl Into<String>) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.into(),
    }
}

/// The app a request names: empty is every app, and anything that is not an app the assistant
/// reads is the request's fault.
fn scope_of(app: &str) -> Result<Option<App>> {
    if app.is_empty() {
        return Ok(None);
    }
    // A thread an older build scoped to `agenda` reopens in Calendar (round 10 split the app).
    App::from_id(centraid_vault::roster::legacy(app, ""))
        .map(Some)
        .ok_or_else(|| invalid(format!("`{app}` is not an app the assistant reads")))
}

// ---------------------------------------------------------------------------
// The wire.
// ---------------------------------------------------------------------------

fn card_to_wire(card: &Card) -> wire::AssistCard {
    wire::AssistCard {
        app: card.app.id().to_owned(),
        entity: card.entity.to_owned(),
        id: card.id.clone(),
        qualifier: card.qualifier.clone(),
        title: card.title.clone(),
        subtitle: card.subtitle.clone(),
        meta: card.meta.clone(),
    }
}

fn notices_to_wire(notices: &[Notice]) -> Vec<i32> {
    notices
        .iter()
        .map(|notice| match notice {
            Notice::DocTruncated => wire::AssistNotice::DocTruncated as i32,
        })
        .collect()
}

fn answer_to_wire(answered: &Answered, pending: Option<&PendingCard>) -> wire::AssistAnswer {
    wire::AssistAnswer {
        text: answered.text.clone(),
        cards: answered.cards.iter().map(card_to_wire).collect(),
        notices: notices_to_wire(&answered.notices),
        pending: pending.map(pending_to_wire),
    }
}

/// The confirm card on the wire: what the runtime composed, line for line. The model's own preview
/// text (`PendingCard::preview`) does not cross.
fn pending_to_wire(card: &PendingCard) -> wire::AssistPending {
    wire::AssistPending {
        pending_id: card.id.clone(),
        verbs: card.verbs.clone(),
        steps: card
            .steps
            .iter()
            .map(|step| wire::AssistPendingStep {
                verb: step.verb.clone(),
                kind: step.kind.clone(),
                title: step.title.clone(),
                summary: step.summary.clone(),
                destructive: step.destructive,
                when: step.when.clone(),
                changes: step.changes.clone(),
            })
            .collect(),
        destructive: card.destructive,
        more: u32::try_from(card.more).unwrap_or(u32::MAX),
    }
}

/// What takes each applied write back, on the wire: one entry per write, in order; a write the
/// core cannot take back is an entry with no action.
fn undo_of(outcome: &Confirmed) -> Vec<wire::AssistUndo> {
    let undo = match outcome {
        Confirmed::Done { undo, .. } | Confirmed::Refused { undo, .. } => undo,
        _ => return Vec::new(),
    };
    undo.iter()
        .map(|step| {
            let inverse: wire::ActInverse =
                prost::Message::decode(step.wire.as_slice()).unwrap_or_default();
            wire::AssistUndo {
                app: step.app.clone(),
                action: inverse.action,
                input: inverse.input,
            }
        })
        .collect()
}

/// How a confirm ended, on the wire.
fn settle_outcome_of(outcome: &Confirmed) -> wire::AssistSettleOutcome {
    match outcome {
        Confirmed::Done { .. } => wire::AssistSettleOutcome::Applied,
        Confirmed::Stale { .. } => wire::AssistSettleOutcome::Stale,
        Confirmed::Refused { .. } => wire::AssistSettleOutcome::Refused,
        Confirmed::Locked => wire::AssistSettleOutcome::LockerLocked,
        Confirmed::Unknown => wire::AssistSettleOutcome::NothingWaiting,
    }
}

fn settled(
    session_id: u64,
    pending_id: &str,
    outcome: wire::AssistSettleOutcome,
    line: String,
    undo: Vec<wire::AssistUndo>,
) -> wire::AssistResponse {
    response(wire::assist_response::Kind::Settled(wire::AssistSettled {
        session_id,
        pending_id: pending_id.to_owned(),
        outcome: outcome as i32,
        line,
        undo,
    }))
}

fn refusal_to_wire(refusal: &Refusal) -> wire::AssistRefusal {
    use wire::AssistRefusalReason as R;
    let (reason, detail) = match refusal {
        Refusal::NoToolFits => (R::NoToolFits, String::new()),
        Refusal::QueryFailed(detail) => (R::QueryFailed, detail.clone()),
        Refusal::Unparsable(detail) => (R::Unparsable, detail.clone()),
        Refusal::Cancelled => (R::Cancelled, String::new()),
        Refusal::ModelAbsent => (R::ModelAbsent, String::new()),
        Refusal::ModelFailed(detail) => (R::ModelFailed, detail.clone()),
        Refusal::Busy => (R::Busy, String::new()),
        Refusal::VisionAbsent => (R::VisionAbsent, String::new()),
        Refusal::AttachmentUnsupported => (R::AttachmentUnsupported, String::new()),
        Refusal::AttachmentUnreadable => (R::AttachmentUnreadable, String::new()),
        Refusal::AttachmentTooLarge => (R::AttachmentTooLarge, String::new()),
        Refusal::TooLong => (R::TooLong, String::new()),
    };
    wire::AssistRefusal {
        reason: reason as i32,
        detail,
    }
}

/// The wire's event for a turn's. A pending write's card is `AssistEvent.pending` (#1088); the
/// terminal `answer` gets the same card from the caller, which has seen it go by.
fn event_to_wire(event: &TurnEvent) -> wire::assist_event::Kind {
    use wire::assist_event::Kind as K;
    match event {
        TurnEvent::Activity { app, tool } => K::Activity(wire::AssistActivity {
            app: app.id().to_owned(),
            tool: (*tool).to_owned(),
        }),
        TurnEvent::Cards(cards) => K::Cards(wire::AssistCards {
            cards: cards.iter().map(card_to_wire).collect(),
        }),
        TurnEvent::Reading(reading) => K::Reading(wire::AssistReading {
            kind: match reading {
                Reading::Photo => wire::AssistReadingKind::Photo,
                Reading::Document => wire::AssistReadingKind::Document,
            } as i32,
        }),
        TurnEvent::Token(text) => K::Token(wire::AssistToken { text: text.clone() }),
        TurnEvent::Answer {
            text,
            cards,
            notices,
        } => K::Answer(wire::AssistAnswer {
            text: text.clone(),
            cards: cards.iter().map(card_to_wire).collect(),
            notices: notices_to_wire(notices),
            pending: None,
        }),
        TurnEvent::Failed(refusal) => K::Failed(refusal_to_wire(refusal)),
        TurnEvent::Pending(card) => K::Pending(pending_to_wire(card)),
    }
}

fn state_to_wire(state: ModelState) -> wire::AssistModelState {
    match state {
        ModelState::Absent => wire::AssistModelState::Absent,
        ModelState::NoEngine => wire::AssistModelState::NoEngine,
        ModelState::Present => wire::AssistModelState::Present,
        ModelState::Loading => wire::AssistModelState::Loading,
        ModelState::Ready => wire::AssistModelState::Ready,
    }
}

fn vision_to_wire(state: VisionState) -> wire::AssistVisionState {
    match state {
        VisionState::Absent => wire::AssistVisionState::Absent,
        VisionState::Present => wire::AssistVisionState::Present,
        VisionState::Ready => wire::AssistVisionState::Ready,
    }
}

/// The status answer. `vision` is `None` when the request named no projector,
/// and the answer then leaves that field unspecified.
fn status_to_wire(
    status: centraid_assist::ModelStatus,
    vision: Option<VisionStatus>,
) -> wire::AssistResponse {
    wire::AssistResponse {
        kind: Some(wire::assist_response::Kind::Status(wire::AssistStatus {
            state: state_to_wire(status.state) as i32,
            model_bytes: status.bytes,
            vision: vision.map_or(wire::AssistVisionState::Unspecified, |held| {
                vision_to_wire(held.state)
            }) as i32,
            projector_bytes: vision.map_or(0, |held| held.bytes),
            other_model_files: Vec::new(),
            adapter_files: Vec::new(),
        })),
    }
}

/// Where the files in `models_dir` stand: the current model's presence, the others and the
/// adapters beside it.
fn standing_of(hub: &Hub, models_dir: &str) -> files::Standing {
    let current = asset::path(models_dir, &asset::model());
    let state = hub.host().status(std::path::Path::new(&current)).state;
    let present = !matches!(state, centraid_assist::ModelState::Absent);
    files::standing(
        present,
        &other_model_files(&current),
        &adapter_files(&current),
    )
}

/// The other model files beside `model_path` (sorted names): `.gguf` files that are neither the
/// model, a vision projector nor an adapter ([`adapter_files`]). An unreadable directory has none.
fn other_model_files(model_path: &str) -> Vec<String> {
    gguf_files(model_path, false)
}

/// The assistant's adapter files beside `model_path` (sorted names).
fn adapter_files(model_path: &str) -> Vec<String> {
    gguf_files(model_path, true)
}

fn gguf_files(model_path: &str, adapters: bool) -> Vec<String> {
    let path = std::path::Path::new(model_path);
    let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
        return Vec::new();
    };
    let own = path.file_name();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| Some(entry.file_name().as_os_str()) != own)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".gguf") && !name.contains("mmproj"))
        .filter(|name| name.starts_with(centraid_assist::record::LOCAL_PREFIX) == adapters)
        .collect();
    names.sort();
    names
}

/// The projector's state, when the request named a path for one.
fn vision_of(host: &ModelHost, projector: &str) -> Option<VisionStatus> {
    (!projector.is_empty()).then(|| host.vision_status(std::path::Path::new(projector)))
}

fn response(kind: wire::assist_response::Kind) -> wire::AssistResponse {
    wire::AssistResponse { kind: Some(kind) }
}

/// Push one event, waiting a little for a full queue.
fn emit(handle: &Handle, session_id: u64, turn_id: u64, kind: wire::assist_event::Kind) {
    let event = wire::Event {
        kind: Some(wire::event::Kind::Assist(wire::AssistEvent {
            session_id,
            turn_id,
            kind: Some(kind),
        })),
    };
    let queue = handle.events();
    let started = Instant::now();
    while !queue.push(event.clone()) {
        if handle.is_closed() || started.elapsed() > EVENT_PATIENCE {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

// ---------------------------------------------------------------------------
// The arm.
// ---------------------------------------------------------------------------

/// Answer one `Request::Assist`.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for a malformed request, an unknown session or
/// an app the assistant does not read.
pub fn answer(handle: &Handle, request: &wire::AssistRequest) -> Result<wire::AssistResponse> {
    use wire::assist_request::Kind as K;
    let Some(kind) = &request.kind else {
        return Err(invalid("an assist request names no kind"));
    };
    let hub = &handle.assist;
    match kind {
        K::Status(asked) => {
            let host = hub.host();
            let mut answer = status_to_wire(
                host.status(std::path::Path::new(&asked.model_path)),
                vision_of(&host, &asked.projector_path),
            );
            if let Some(wire::assist_response::Kind::Status(status)) = &mut answer.kind {
                status.other_model_files = other_model_files(&asked.model_path);
                status.adapter_files = adapter_files(&asked.model_path);
            }
            Ok(answer)
        }
        K::Load(asked) => {
            let host = hub.host();
            let status = host
                .load(std::path::Path::new(&asked.model_path))
                .map_err(|error| invalid(error.to_string()))?;
            // GIVE THE MODEL ITS EYES when a projector was named. A projector
            // that will not attach is not a failed load: the text model is
            // loaded, and the answer says the projector is not READY.
            if !asked.projector_path.is_empty()
                && let Err(error) = host.attach_vision(std::path::Path::new(&asked.projector_path))
            {
                tracing::warn!("the vision projector would not attach: {error}");
            }
            Ok(status_to_wire(
                status,
                vision_of(&host, &asked.projector_path),
            ))
        }
        K::Unload(_) => {
            let host = hub.host();
            host.unload();
            // Nothing says which file a shell means, so the answer is the state
            // of the slot: no model is loaded, and an empty path says so.
            Ok(status_to_wire(host.status(std::path::Path::new("")), None))
        }
        K::Start(asked) if !asked.thread_id.is_empty() => {
            // REOPEN A STORED CHAT: the session is rebuilt from its last turns,
            // its scope is the thread's own, and the turns that follow are
            // saved into the same thread.
            let reopened =
                store::reopen(handle, &asked.thread_id)?.ok_or_else(|| invalid("no such chat"))?;
            let session_id = hub.start_with(reopened.session, Some(asked.thread_id.clone()));
            Ok(response(wire::assist_response::Kind::Started(
                wire::AssistStarted {
                    session_id,
                    thread_id: asked.thread_id.clone(),
                    scope_app: reopened
                        .scope
                        .map_or_else(String::new, |app| app.id().to_owned()),
                },
            )))
        }
        K::Start(asked) => {
            let scope = scope_of(&asked.app)?;
            Ok(response(wire::assist_response::Kind::Started(
                wire::AssistStarted {
                    session_id: hub.start(scope),
                    thread_id: String::new(),
                    scope_app: asked.app.clone(),
                },
            )))
        }
        K::Send(asked) => send(handle, asked),
        K::Confirm(asked) => {
            // THE MEMBER'S TAP (R-1088-2): the parked steps run once, and the answer is how it ended
            // and the one line to say. A card that is gone is an outcome, not an error.
            let tapped = handle.assist_confirm(asked.session_id, &asked.pending_id)?;
            Ok(settled(
                asked.session_id,
                &asked.pending_id,
                settle_outcome_of(&tapped.outcome),
                tapped.line,
                undo_of(&tapped.outcome),
            ))
        }
        K::Dismiss(asked) => {
            let dismissed = handle.assist_dismiss(asked.session_id, &asked.pending_id)?;
            let outcome = if dismissed {
                wire::AssistSettleOutcome::Dismissed
            } else {
                wire::AssistSettleOutcome::NothingWaiting
            };
            Ok(settled(
                asked.session_id,
                &asked.pending_id,
                outcome,
                dismissed_line(dismissed),
                Vec::new(),
            ))
        }
        K::Plan(asked) => {
            let facts = files::Facts::of(asked.facts.as_ref());
            let standing = standing_of(hub, &asked.models_dir);
            let intent =
                wire::AssistIntent::try_from(asked.intent).unwrap_or(wire::AssistIntent::Status);
            Ok(response(wire::assist_response::Kind::Plan(hub.files.plan(
                &standing,
                &facts,
                intent,
                files::Data::of(asked.mobile_data),
                &asked.models_dir,
            ))))
        }
        K::Finished(asked) => {
            let facts = files::Facts::of(asked.facts.as_ref());
            let which = wire::AssistFinishedWhich::try_from(asked.which)
                .unwrap_or(wire::AssistFinishedWhich::Unspecified);
            let plan = hub.files.finished(
                which,
                asked.ok,
                || standing_of(hub, &asked.models_dir),
                &facts,
                &asked.models_dir,
                hub.turn_running(),
            );
            Ok(response(wire::assist_response::Kind::Plan(plan)))
        }
        K::Opened(asked) => {
            let standing = standing_of(hub, &asked.models_dir);
            let mut plan = hub.files.plan(
                &standing,
                &files::Facts::default(),
                wire::AssistIntent::Status,
                files::Data::Keep,
                &asked.models_dir,
            );
            plan.reload = hub.files.take_reload(hub.turn_running());
            if !plan.reload {
                plan.load_path = String::new();
            }
            Ok(response(wire::assist_response::Kind::Plan(plan)))
        }
        K::Documents(asked) => {
            let limit = if asked.limit == 0 {
                50
            } else {
                asked.limit.min(200)
            };
            let listed =
                handle.with_vault(|vault| Ok(vault.attachable_documents(limit as usize)?))?;
            Ok(response(wire::assist_response::Kind::Documents(
                wire::AssistDocuments {
                    documents: listed
                        .into_iter()
                        .map(|document| wire::AssistDocument {
                            doc_id: document.document_id,
                            title: document.title,
                            media_type: document.media_type,
                            updated_at: document.updated_at,
                        })
                        .collect(),
                },
            )))
        }
        K::Cancel(asked) => {
            // A late cancel — a finished turn, a forgotten session — is a no-op.
            if let Some(slot) = hub.slot(asked.session_id) {
                slot.cancel.cancel();
            }
            Ok(response(wire::assist_response::Kind::Ack(
                wire::AssistAck {},
            )))
        }
        K::Clear(asked) => {
            let slot = hub
                .slot(asked.session_id)
                .ok_or_else(|| invalid("no such chat"))?;
            slot.cancel.cancel();
            // Waits for a running turn to stop: the lock is the turn's.
            locked(&slot.session).clear();
            *locked(&slot.native) = None;
            // A NEW CHAT IS A NEW THREAD: the old one keeps what it holds.
            *locked(&slot.thread) = None;
            slot.last_saved.store(false, Ordering::SeqCst);
            locked(&slot.last_attachments).clear();
            slot.cancel.reset();
            Ok(response(wire::assist_response::Kind::Ack(
                wire::AssistAck {},
            )))
        }
        K::Suggest(asked) => {
            let scope = scope_of(&asked.app)?;
            let prompts = suggest(&handle.assist_door(), &asked.tz, scope)
                .into_iter()
                .map(|suggestion| suggestion.text)
                .collect();
            Ok(response(wire::assist_response::Kind::Suggestions(
                wire::AssistSuggestions { prompts },
            )))
        }
    }
}

fn sent(
    session_id: u64,
    turn_id: u64,
    outcome: wire::assist_sent::Outcome,
    saved: Option<&store::Saved>,
) -> wire::AssistResponse {
    response(wire::assist_response::Kind::Sent(wire::AssistSent {
        session_id,
        turn_id,
        outcome: Some(outcome),
        thread_id: saved.map_or_else(String::new, |saved| saved.thread_id.clone()),
        thread_title: saved.map_or_else(String::new, |saved| saved.title.clone()),
    }))
}

fn refused(
    session_id: u64,
    turn_id: u64,
    refusal: &Refusal,
    saved: Option<&store::Saved>,
) -> wire::AssistResponse {
    sent(
        session_id,
        turn_id,
        wire::assist_sent::Outcome::Refused(refusal_to_wire(refusal)),
        saved,
    )
}

/// Refuse a turn before the plane ran: the event stream and the response both
/// say so, like every other way a turn ends.
fn refuse(
    handle: &Handle,
    session_id: u64,
    turn_id: u64,
    refusal: &Refusal,
    saved: Option<&store::Saved>,
) -> wire::AssistResponse {
    emit(
        handle,
        session_id,
        turn_id,
        wire::assist_event::Kind::Failed(refusal_to_wire(refusal)),
    );
    refused(session_id, turn_id, refusal, saved)
}

/// What the member was told when a turn ended without an answer: the words
/// that were drawn before it did, and the reason, or a stop.
fn said_of_refusal(refusal: &Refusal, streamed: String, cards: Vec<Card>) -> Option<store::Said> {
    if matches!(refusal, Refusal::Cancelled) {
        return Some(store::Said {
            outcome: "stopped",
            text: streamed,
            cards,
            ..store::Said::default()
        });
    }
    Some(store::Said {
        outcome: "refused",
        text: streamed,
        refusal: Some(store::refusal_word(refusal)?),
        cards,
        ..store::Said::default()
    })
}

fn send(handle: &Handle, asked: &wire::AssistSendRequest) -> Result<wire::AssistResponse> {
    let hub = &handle.assist;
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    let slot = hub
        .slot(session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if !asked.regenerate && asked.text.trim().is_empty() {
        return Err(invalid("a message with no text"));
    }
    attach::validate(&asked.attachments)?;
    if slot.running.swap(true, Ordering::SeqCst) {
        // Not emitted as an event: the turn that is running owns the stream.
        return Ok(refused(session_id, turn_id, &Refusal::Busy, None));
    }
    let _running = Running(&slot.running);
    slot.cancel.reset();

    let mut session = locked(&slot.session);
    let text = if asked.regenerate {
        let earlier = session
            .prepare_regenerate()
            .ok_or_else(|| invalid("there is no earlier question to ask again"))?;
        // EDIT: a regenerate that carries words asks them in place of the question it replaces,
        // and the answer and the turn the core saved for it go the same way as a retry's.
        if asked.text.trim().is_empty() {
            earlier
        } else {
            asked.text.clone()
        }
    } else {
        asked.text.clone()
    };
    let scope = session.scope();

    // SAVING THE TURN (R-CHAT-1). Every way a turn ends — an answer, a stop,
    // any refusal but "busy" — is saved as what the member was shown, in one
    // commit, through `thread.save_turn`. A save that fails loses the history of
    // this turn and nothing else: the answer is still on screen.
    //
    // THE QUESTION IS SAVED WITHOUT A SECRET THE MEMBER TYPED (#1135): a turn that parks a write
    // carrying one saves the question with `«sealed»` in its place, so the thread on disk never
    // holds it; the parked step holds it alone until the confirm seals it.
    let stored_question: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
    let persist = |said: &store::Said,
                   resolved: Option<&centraid_assist::Attachments>|
     -> Option<store::Saved> {
        let refs = if asked.attachments.is_empty() && asked.regenerate {
            locked(&slot.last_attachments).clone()
        } else {
            store::refs_of(&asked.attachments, resolved)
        };
        let thread = locked(&slot.thread).clone();
        let replace =
            asked.regenerate && thread.is_some() && slot.last_saved.load(Ordering::SeqCst);
        let key = format!("thread.save_turn:{session_id}:{turn_id}");
        let saved = store::save(
            handle,
            &store::Turned {
                key: &key,
                thread: thread.as_deref(),
                replace_last: replace,
                scope,
                question: stored_question
                    .borrow()
                    .as_deref()
                    .unwrap_or_else(|| text.trim()),
                attachments: &refs,
                said,
            },
        );
        *locked(&slot.last_attachments) = refs;
        slot.last_saved.store(saved.is_some(), Ordering::SeqCst);
        if let Some(saved) = &saved {
            *locked(&slot.thread) = Some(saved.thread_id.clone());
        }
        saved
    };
    let end_without_a_turn =
        |refusal: &Refusal, resolved: Option<&centraid_assist::Attachments>| {
            let saved = said_of_refusal(refusal, String::new(), Vec::new())
                .and_then(|said| persist(&said, resolved));
            refuse(handle, session_id, turn_id, refusal, saved.as_ref())
        };

    let Some(model) = hub.host().model() else {
        return Ok(end_without_a_turn(&Refusal::ModelAbsent, None));
    };

    // WHAT RIDES ON THE QUESTION. A regenerate carries its attachments again
    // (the shell kept them); with none, the last turn's own are asked again.
    let carried = if asked.attachments.is_empty() && asked.regenerate {
        session.last_attachments().cloned()
    } else if asked.attachments.is_empty() {
        None
    } else {
        // A photo needs a projector, and finding that out costs nothing: say so
        // before a photograph is decoded.
        if attach::carries_image(&asked.attachments) && !model.has_vision() {
            session.note_question(&text);
            return Ok(end_without_a_turn(&Refusal::VisionAbsent, None));
        }
        match attach::resolve(handle, &asked.attachments)? {
            Ok(resolved) => Some(resolved),
            Err(refusal) => {
                session.note_question(&text);
                return Ok(end_without_a_turn(&refusal, None));
            }
        }
    };

    // WHAT WAS DRAWN, for a turn that ends before its answer: the words that
    // streamed and the cards that arrived, which a stop keeps on screen.
    let mut streamed = String::new();
    let mut cards_seen: Vec<Card> = Vec::new();
    let mut pending_seen: Option<PendingCard> = None;
    let mut sink = |event: TurnEvent| {
        match &event {
            TurnEvent::Token(piece) => streamed.push_str(piece),
            TurnEvent::Cards(cards) => cards_seen.clone_from(cards),
            TurnEvent::Pending(card) => pending_seen = Some(card.clone()),
            _ => {}
        }
        let mut kind = event_to_wire(&event);
        // THE ANSWER CARRIES THE CARD TOO: the terminal event is the one a shell settles a turn
        // on, so a dropped `pending` event costs nothing.
        if let wire::assist_event::Kind::Answer(answer) = &mut kind {
            answer.pending = pending_seen.as_ref().map(pending_to_wire);
        }
        emit(handle, session_id, turn_id, kind);
    };
    // EVERY QUESTION GOES TO THE NATIVE PLANE; A TURN WITH AN ATTACHMENT TAKES THE ATTACHED PATH
    // (R-1088-9): a photograph or a document is read over the question, with no tools.
    let attached = carried.as_ref().filter(|held| !held.is_empty());
    let outcome = if let Some(attachments) = attached {
        let plane = Plane {
            model: &*model,
            budget: Budget::DEFAULT,
        };
        plane.run_attached_turn(&mut session, &text, attachments, &slot.cancel, &mut sink)
    } else {
        // The old session only remembers the question, so Retry asks it again.
        session.note_question(&text);
        // THE ONE SWITCH (#1188 G4): a vault turn runs with the adapter on when the record's
        // adapter is the one for the model in use; the attached path above never does.
        let switched = centraid_assist::Switched {
            model: &*model,
            adapter: centraid_assist::adapter::for_vault_turn(
                &centraid_assist::record::record(),
                hub.host().loaded_path().as_deref(),
            ),
        };
        let outcome = native_turn(
            handle,
            &slot,
            &switched,
            &text,
            &asked.tz,
            asked.regenerate,
            &mut sink,
        );
        if pending_seen.is_some() {
            *stored_question.borrow_mut() = locked(&slot.native)
                .as_ref()
                .map(|chat| chat.redacted(text.trim()));
        }
        outcome
    };
    let response = match outcome {
        Ok(answered) => {
            // A native turn that ended in a write waiting for the member's tap is saved as a
            // proposal; the tap settles it (`assist_confirm`, `assist_dismiss`). The sink saw
            // that card as the runtime emitted it, just before the turn returned, so the stored
            // word and the card on the answer cannot disagree.
            let parked = pending_seen.is_some();
            let said = store::Said {
                outcome: store::answered_word(parked),
                text: answered.text.clone(),
                refusal: None,
                notice: store::notice_word(&answered.notices),
                cards: answered.cards.clone(),
            };
            let saved = persist(&said, carried.as_ref());
            sent(
                session_id,
                turn_id,
                wire::assist_sent::Outcome::Answered(answer_to_wire(
                    &answered,
                    pending_seen.as_ref(),
                )),
                saved.as_ref(),
            )
        }
        Err(refusal) => {
            let saved = said_of_refusal(&refusal, streamed, cards_seen)
                .and_then(|said| persist(&said, carried.as_ref()));
            refused(session_id, turn_id, &refusal, saved.as_ref())
        }
    };
    Ok(response)
}

/// One turn on the native plane (#1088): the chat's native session, kept from its last turn or
/// opened fresh, and the model driving it.
///
/// A session is opened fresh when it has none (a new chat, a reopened thread: R-1088-10), when the
/// member asked the question again (a retry cannot take the earlier attempt back out of a session),
/// and after a turn that did not end. Between kept turns the session's clock follows the request and
/// its world is read again (`Session::set_clock`), so a write made elsewhere or by a confirmed card
/// is seen, and the earlier turns' `#n` still mean what they meant.
fn native_turn(
    handle: &Handle,
    slot: &Slot,
    model: &dyn Model,
    text: &str,
    tz: &str,
    regenerate: bool,
    sink: &mut dyn FnMut(TurnEvent),
) -> std::result::Result<Answered, Refusal> {
    let mut held = locked(&slot.native);
    if regenerate || held.is_none() {
        let chat =
            NativeChat::open(Box::new(handle.assist_door()), tz).map_err(Refusal::QueryFailed)?;
        *held = Some(chat);
    }
    let Some(chat) = held.as_mut() else {
        return Err(Refusal::QueryFailed("no native session".to_owned()));
    };
    let outcome = NativePlane::new(model).run_turn(chat, text, tz, &slot.cancel, sink);
    if outcome.is_err() {
        // A turn that did not end (a stop, an engine failure) leaves its session
        // between a question and its answer; the next one starts clean.
        *held = None;
    }
    outcome
}

// ---------------------------------------------------------------------------
// The member's tap on a pending write (#1088, R-1088-2).
// ---------------------------------------------------------------------------

/// What a tap on a pending write did, and the line the member reads for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Confirmation {
    pub outcome: Confirmed,
    /// Composed from the outcome and the chat's copy (`native_turn::confirmed_line`).
    pub line: String,
}

impl Handle {
    /// The write waiting for the member's tap in a chat, if its last turn ended in one. In memory
    /// only (R-1088-10): a reopened thread, a new chat and a new message have none.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] for a chat this handle does not hold.
    pub fn assist_pending(&self, session_id: u64) -> Result<Option<PendingCard>> {
        let slot = self
            .assist
            .slot(session_id)
            .ok_or_else(|| invalid("no such chat"))?;
        Ok(locked(&slot.native).as_ref().and_then(NativeChat::pending))
    }

    /// The member tapped the card: run its steps, once, through the door. The change feed fires for
    /// every step that ran, so every screen that reads those tables refreshes. A card tapped twice
    /// writes once.
    ///
    /// The turn's saved message says how the card ended (migration 012): `applied`, `stale` or
    /// `failed`, with the line the member was told in place of the proposal's words, so a thread
    /// reopened later reads the settled card. A tap on a card that was not waiting records nothing.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] for a chat this handle does not hold, or one whose turn is
    /// still running.
    pub fn assist_confirm(&self, session_id: u64, pending_id: &str) -> Result<Confirmation> {
        let slot = self
            .assist
            .slot(session_id)
            .ok_or_else(|| invalid("no such chat"))?;
        if slot.running.load(Ordering::SeqCst) {
            return Err(invalid("a turn is still running in that chat"));
        }
        let outcome = match locked(&slot.native).as_mut() {
            Some(chat) => chat.confirm(pending_id),
            None => Confirmed::Unknown,
        };
        let line = confirmed_line(&outcome);
        if let Some(word) = store::settled_word(&outcome) {
            store::settle_slot(self, &slot, pending_id, word, &line);
        }
        Ok(Confirmation { outcome, line })
    }

    /// The member dismissed the card: nothing was written. `false` when `pending_id` is not what
    /// the chat is waiting on.
    ///
    /// # Errors
    /// As [`Self::assist_confirm`].
    pub fn assist_dismiss(&self, session_id: u64, pending_id: &str) -> Result<bool> {
        let slot = self
            .assist
            .slot(session_id)
            .ok_or_else(|| invalid("no such chat"))?;
        if slot.running.load(Ordering::SeqCst) {
            return Err(invalid("a turn is still running in that chat"));
        }
        let dismissed = match locked(&slot.native).as_mut() {
            Some(chat) => chat
                .dismiss(pending_id)
                .map_err(|_| invalid("the vault could not be read; try again"))?,
            None => false,
        };
        if dismissed {
            // The sentence the dismissal answered with is the line the thread keeps.
            store::settle_slot(self, &slot, pending_id, "dismissed", &dismissed_line(true));
        }
        Ok(dismissed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_has_its_own_wire_reason() {
        use wire::AssistRefusalReason as R;
        let cases = [
            (Refusal::NoToolFits, R::NoToolFits),
            (Refusal::QueryFailed("x".into()), R::QueryFailed),
            (Refusal::Unparsable("x".into()), R::Unparsable),
            (Refusal::Cancelled, R::Cancelled),
            (Refusal::ModelAbsent, R::ModelAbsent),
            (Refusal::ModelFailed("x".into()), R::ModelFailed),
            (Refusal::Busy, R::Busy),
            (Refusal::VisionAbsent, R::VisionAbsent),
            (Refusal::AttachmentUnsupported, R::AttachmentUnsupported),
            (Refusal::AttachmentUnreadable, R::AttachmentUnreadable),
            (Refusal::AttachmentTooLarge, R::AttachmentTooLarge),
            (Refusal::TooLong, R::TooLong),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for (refusal, reason) in cases {
            assert_eq!(refusal_to_wire(&refusal).reason, reason as i32);
            assert!(seen.insert(reason as i32));
        }
    }

    #[test]
    fn a_pending_card_crosses_as_its_composed_lines_and_never_as_the_models_text() {
        use centraid_assist::native_turn::CardStep;
        let card = PendingCard {
            id: "p1".to_owned(),
            verbs: vec!["delete".to_owned()],
            commands: vec!["schedule.delete_task".to_owned()],
            preview: vec!["deleted: #3 task \"Old\" (gone)".to_owned()],
            steps: vec![CardStep {
                verb: "delete".to_owned(),
                kind: "task".to_owned(),
                title: "Old".to_owned(),
                summary: "Delete task \"Old\"".to_owned(),
                when: String::new(),
                changes: String::new(),
                destructive: true,
            }],
            more: 3,
            destructive: true,
            not_undoable: Vec::new(),
        };
        let wired = pending_to_wire(&card);
        assert_eq!(wired.pending_id, "p1");
        assert_eq!(wired.verbs, ["delete"]);
        assert!(wired.destructive);
        assert_eq!(wired.more, 3);
        assert_eq!(wired.steps.len(), 1);
        assert_eq!(wired.steps[0].summary, "Delete task \"Old\"");
        assert!(wired.steps[0].destructive);
        assert!(
            !format!("{wired:?}").contains('#'),
            "the preview text the model was shown does not cross"
        );
    }

    #[test]
    fn every_confirm_outcome_has_its_own_settle_outcome() {
        use wire::AssistSettleOutcome as S;
        let refused = Confirmed::Refused {
            step: 0,
            command: String::new(),
            predicate: String::new(),
            reason: String::new(),
            landed: 0,
            undo: Vec::new(),
        };
        let done = Confirmed::Done {
            text: String::new(),
            diff: serde_json::Value::Null,
            steps: 1,
            undo: Vec::new(),
        };
        let stale = Confirmed::Stale { rows: Vec::new() };
        let cases = [
            (done, S::Applied),
            (stale, S::Stale),
            (refused, S::Refused),
            (Confirmed::Locked, S::LockerLocked),
            (Confirmed::Unknown, S::NothingWaiting),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for (outcome, expected) in cases {
            assert_eq!(settle_outcome_of(&outcome), expected);
            assert!(seen.insert(expected as i32));
        }
        assert!(
            !seen.contains(&(S::Dismissed as i32)),
            "a dismissal is its own"
        );
    }

    #[test]
    fn a_mixed_chain_has_one_undo_entry_per_write_and_one_with_no_way_back_is_empty() {
        use centraid_assist::native::door::Inverse;
        let back = wire::ActInverse {
            action: "reopen-task".to_owned(),
            input: std::collections::HashMap::new(),
        };
        let done = Confirmed::Done {
            text: String::new(),
            diff: serde_json::Value::Null,
            steps: 3,
            undo: vec![
                Inverse {
                    app: "reminders".to_owned(),
                    wire: prost::Message::encode_to_vec(&back),
                },
                Inverse::default(),
                Inverse {
                    app: "reminders".to_owned(),
                    wire: prost::Message::encode_to_vec(&back),
                },
            ],
        };
        let entries = undo_of(&done);
        let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
        assert_eq!(actions, ["reopen-task", "", "reopen-task"]);
        assert!(entries[1].app.is_empty() && entries[1].input.is_empty());
        let partial = Confirmed::Refused {
            step: 1,
            command: "task.complete".to_owned(),
            predicate: "task_exists".to_owned(),
            reason: "the task is gone".to_owned(),
            landed: 1,
            undo: vec![Inverse {
                app: "reminders".to_owned(),
                wire: prost::Message::encode_to_vec(&back),
            }],
        };
        let partial_undo = undo_of(&partial);
        assert_eq!(partial_undo.len(), 1);
        assert_eq!(partial_undo[0].action, "reopen-task");
    }

    #[test]
    fn an_unknown_app_is_the_requests_fault() {
        assert_eq!(scope_of("").unwrap(), None);
        assert_eq!(scope_of("calendar").unwrap(), Some(App::Calendar));
        assert_eq!(scope_of("reminders").unwrap(), Some(App::Reminders));
        // There is no `agenda` app any more (round 10), and no `tasks` app: the tasks are Reminders'.
        assert_eq!(
            scope_of("agenda").unwrap(),
            Some(App::Calendar),
            "an older thread reopens"
        );
        assert!(matches!(
            scope_of("tasks"),
            Err(CoreError::InvalidRequest { .. })
        ));
        assert_eq!(scope_of("locker").unwrap(), Some(App::Locker));
        assert!(matches!(
            scope_of("nope"),
            Err(CoreError::InvalidRequest { .. })
        ));
    }

    #[test]
    fn a_hub_forgets_its_oldest_idle_chat_past_the_cap() {
        let hub = Hub::new();
        let first = hub.start(None);
        for _ in 0..MAX_SESSIONS {
            hub.start(None);
        }
        assert!(hub.slot(first).is_none());
        assert!(hub.slot(first + 1).is_some());
    }

    #[test]
    fn a_running_chat_is_not_the_one_forgotten() {
        let hub = Hub::new();
        let first = hub.start(None);
        hub.slot(first)
            .unwrap()
            .running
            .store(true, Ordering::SeqCst);
        for _ in 0..MAX_SESSIONS {
            hub.start(None);
        }
        assert!(hub.slot(first).is_some());
        assert!(hub.slot(first + 1).is_none());
    }
}
