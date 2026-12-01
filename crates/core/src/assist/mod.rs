//! Core assistant hub: sessions, `TurnEngine`, `SAVEPOINT` confirmation, 0-ms chip execution,
//! `turn_context` checkpointing, and digest-addressed bundle lifecycle.

pub mod asset;
pub mod attach;
pub mod door;
pub mod files;
#[cfg(debug_assertions)]
pub mod mock;
pub mod store;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::host::ModelHost;
use centraid_assist::ir::SlotValue;
use centraid_assist::manifest::CatalogManifest;
use centraid_assist::model::{BundlePaths, CancelFlag, EngineHandle, ModelError};
use centraid_assist::result::{Card, Chip, ChipKind, Guide};
use centraid_assist::state::{RecentTurn, SALIENCE_RING_CAP, SessionState};
use centraid_assist::suggest::suggest_in;
use centraid_assist::turn::{CommitOutcome, TurnEngine, TurnEvent, TurnOutcome};

use crate::error::{CoreError, Result};
use crate::handle::HandleState as Handle;

const MAX_SESSIONS: usize = 8;
const EVENT_PATIENCE: Duration = Duration::from_secs(3);

const VALID_SCOPES: [&str; 8] = [
    "reminders",
    "calendar",
    "people",
    "photos",
    "notes",
    "money",
    "health",
    "docs",
];

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn invalid(detail: impl Into<String>) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.into(),
    }
}

/// Validates an assistant scope app ID. Locker is never a valid scope.
fn scope_of(app: &str) -> Result<Option<String>> {
    if app.is_empty() {
        return Ok(None);
    }
    let normalized = centraid_vault::roster::legacy(app, "");
    if VALID_SCOPES.contains(&normalized) {
        Ok(Some(normalized.to_owned()))
    } else {
        Err(invalid(format!(
            "`{app}` is not an app the assistant reads"
        )))
    }
}

pub(crate) struct Slot {
    pub(crate) state: Mutex<SessionState>,
    pub(crate) last_chips: Mutex<Vec<Chip>>,
    pub(crate) last_pending_wire: Mutex<Option<wire::AssistPending>>,
    pub(crate) last_tz: Mutex<String>,
    pub(crate) cancel: Mutex<CancelFlag>,
    pub(crate) running: AtomicBool,
    pub(crate) thread: Mutex<Option<String>>,
    pub(crate) last_attachments: Mutex<Vec<store::AttachmentRef>>,
    pub(crate) last_saved: AtomicBool,
}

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

/// Handle-owned assistant sessions, model host slot, and bundle file state.
pub struct Hub {
    host: Mutex<Arc<ModelHost>>,
    sessions: Mutex<Sessions>,
    pub(crate) files: files::State,
    mock: AtomicBool,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    #[must_use]
    pub fn new() -> Self {
        Self {
            host: Mutex::new(Arc::new(ModelHost::without_engine())),
            sessions: Mutex::new(Sessions::default()),
            files: files::State::default(),
            mock: AtomicBool::new(mock_wanted()),
        }
    }

    /// Answer with the deterministic stand-in model whenever no real model is loaded. Debug
    /// builds only: a release build carries no mock.
    #[cfg(debug_assertions)]
    pub fn use_mock_model(&self) {
        self.mock.store(true, Ordering::SeqCst);
    }

    fn mock_on(&self) -> bool {
        self.mock.load(Ordering::SeqCst)
    }

    /// The model a turn runs on: the loaded one, else the stand-in when it is on.
    fn engine(&self) -> Option<EngineHandle> {
        self.host().engine().or_else(|| self.mock_engine())
    }

    #[cfg(debug_assertions)]
    fn mock_engine(&self) -> Option<EngineHandle> {
        self.mock_on()
            .then(|| Arc::new(mock::MockModel) as EngineHandle)
    }

    #[cfg(not(debug_assertions))]
    fn mock_engine(&self) -> Option<EngineHandle> {
        None
    }

    fn turn_running(&self) -> bool {
        locked(&self.sessions)
            .slots
            .values()
            .any(|slot| slot.running.load(Ordering::SeqCst))
    }

    pub fn use_host(&self, host: Arc<ModelHost>) {
        *locked(&self.host) = host;
    }

    #[must_use]
    pub fn host(&self) -> Arc<ModelHost> {
        Arc::clone(&locked(&self.host))
    }

    fn start_with(&self, state: SessionState, thread: Option<String>) -> u64 {
        let mut sessions = locked(&self.sessions);
        sessions.last += 1;
        let id = sessions.last;
        sessions.slots.insert(
            id,
            Arc::new(Slot {
                state: Mutex::new(state),
                last_chips: Mutex::new(Vec::new()),
                last_pending_wire: Mutex::new(None),
                last_tz: Mutex::new("UTC".to_owned()),
                cancel: Mutex::new(CancelFlag::new()),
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
                Some(oldest) => {
                    sessions.slots.remove(&oldest);
                }
                None => break,
            }
        }
        id
    }

    pub(crate) fn slot(&self, id: u64) -> Option<Arc<Slot>> {
        locked(&self.sessions).slots.get(&id).cloned()
    }
}

#[cfg(debug_assertions)]
fn mock_wanted() -> bool {
    mock::wanted()
}

#[cfg(not(debug_assertions))]
fn mock_wanted() -> bool {
    false
}

impl Handle {
    #[must_use]
    pub const fn assist(&self) -> &Hub {
        &self.assist
    }
}

// ---------------------------------------------------------------------------
// Wire conversions
// ---------------------------------------------------------------------------

fn card_to_wire(card: &Card) -> wire::AssistCard {
    wire::AssistCard {
        app: card.app.clone(),
        entity: card.entity.clone(),
        id: card.id.clone(),
        qualifier: card.qualifier.clone(),
        title: card.title.clone(),
        subtitle: card.subtitle.clone(),
        meta: card.meta.clone(),
    }
}

fn chip_to_wire(chip: &Chip) -> wire::AssistChip {
    let kind = match chip.kind {
        ChipKind::ResolveSlot => wire::AssistChipKind::ResolveSlot,
        ChipKind::ShowMore => wire::AssistChipKind::ShowMore,
        ChipKind::OpenRoute => wire::AssistChipKind::OpenRoute,
    };
    wire::AssistChip {
        id: chip.id.clone(),
        label: chip.label.clone(),
        kind: kind as i32,
        payload: chip.payload.clone(),
    }
}

fn guide_to_wire(guide: &Guide) -> wire::AssistGuide {
    wire::AssistGuide {
        id: guide.id.clone(),
        title: guide.title.clone(),
        route: guide.route.clone(),
    }
}

fn pending_from_proposal(
    proposal: &centraid_assist::state::PendingProposal,
    cached: Option<&wire::AssistPending>,
) -> wire::AssistPending {
    if let Some(hit) = cached
        && hit.pending_id == proposal.pending_id
    {
        return hit.clone();
    }
    let verbs: Vec<String> = proposal
        .calls
        .iter()
        .map(|c| c.op.split('.').nth(1).unwrap_or(&c.op).to_owned())
        .collect();
    let steps: Vec<wire::AssistPendingStep> = proposal
        .calls
        .iter()
        .map(|c| {
            let verb = c.op.split('.').nth(1).unwrap_or(&c.op).to_owned();
            let kind = c.op.split('.').next().unwrap_or("item").to_owned();
            let title = c
                .slots
                .get("title")
                .or_else(|| c.slots.get("name"))
                .map(|v| match v {
                    SlotValue::Text(s) | SlotValue::Enum(s) => s.clone(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let summary = if title.is_empty() {
                format!("{verb} {kind}")
            } else {
                format!("{verb} {kind} \"{title}\"")
            };
            wire::AssistPendingStep {
                verb,
                kind,
                title,
                summary,
                destructive: proposal.destructive,
                when: String::new(),
                changes: String::new(),
            }
        })
        .collect();
    wire::AssistPending {
        pending_id: proposal.pending_id.clone(),
        verbs,
        steps,
        destructive: proposal.destructive,
        more: 0,
    }
}

fn response(kind: wire::assist_response::Kind) -> wire::AssistResponse {
    wire::AssistResponse { kind: Some(kind) }
}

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

fn file_bytes(path: &str) -> u64 {
    if path.is_empty() {
        return 0;
    }
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn status_response(
    host: &ModelHost,
    model_path: &str,
    projector_path: &str,
) -> wire::AssistResponse {
    let model_bytes = file_bytes(model_path);
    let projector_bytes = file_bytes(projector_path);
    let engine = host.engine();
    let state = if engine.is_some() {
        wire::AssistModelState::Ready
    } else if model_bytes == 0 {
        wire::AssistModelState::Absent
    } else if !host.has_engine() {
        wire::AssistModelState::NoEngine
    } else {
        wire::AssistModelState::Present
    };
    let vision = if projector_path.is_empty() {
        wire::AssistVisionState::Unspecified
    } else if engine.as_ref().is_some_and(|m| m.has_vision()) {
        wire::AssistVisionState::Ready
    } else if projector_bytes > 0 {
        wire::AssistVisionState::Present
    } else {
        wire::AssistVisionState::Absent
    };
    response(wire::assist_response::Kind::Status(wire::AssistStatus {
        state: state as i32,
        model_bytes,
        vision: vision as i32,
        projector_bytes,
        other_model_files: Vec::new(),
        adapter_files: Vec::new(),
    }))
}

fn refusal_response(
    handle: &Handle,
    session_id: u64,
    turn_id: u64,
    reason: wire::AssistRefusalReason,
    detail: String,
    saved: Option<&store::Saved>,
    emit_event: bool,
) -> wire::AssistResponse {
    let refusal = wire::AssistRefusal {
        reason: reason as i32,
        detail,
    };
    if emit_event {
        emit(
            handle,
            session_id,
            turn_id,
            wire::assist_event::Kind::Failed(refusal.clone()),
        );
    }
    response(wire::assist_response::Kind::Sent(wire::AssistSent {
        session_id,
        turn_id,
        outcome: Some(wire::assist_sent::Outcome::Refused(refusal)),
        thread_id: saved.map_or_else(String::new, |s| s.thread_id.clone()),
        thread_title: saved.map_or_else(String::new, |s| s.title.clone()),
    }))
}

fn settled_response(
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

// ---------------------------------------------------------------------------
// Request dispatch
// ---------------------------------------------------------------------------

/// Answers one `Request::Assist`.
///
/// # Errors
/// Returns [`CoreError::InvalidRequest`] for malformed requests, unknown sessions, or disallowed
/// app scopes (such as Locker).
pub fn answer(handle: &Handle, request: &wire::AssistRequest) -> Result<wire::AssistResponse> {
    use wire::assist_request::Kind as K;
    let Some(kind) = &request.kind else {
        return Err(invalid("an assist request names no kind"));
    };
    let hub = &handle.assist;
    match kind {
        K::Status(asked) => Ok(status_response(
            &hub.host(),
            &asked.model_path,
            &asked.projector_path,
        )),
        K::Load(asked) if asked.detach => load_detached(handle, asked),
        K::Load(asked) => {
            let host = hub.host();
            let paths = BundlePaths {
                base_path: PathBuf::from(&asked.model_path),
                mmproj_path: (!asked.projector_path.is_empty())
                    .then(|| PathBuf::from(&asked.projector_path)),
                adapter_path: (!asked.adapter_path.is_empty())
                    .then(|| PathBuf::from(&asked.adapter_path)),
                kv_cache_dir: (!asked.cache_dir.is_empty())
                    .then(|| PathBuf::from(&asked.cache_dir)),
            };
            host.load(paths).map_err(|e| invalid(e.to_string()))?;
            Ok(status_response(
                &host,
                &asked.model_path,
                &asked.projector_path,
            ))
        }
        K::Unload(_) => {
            let host = hub.host();
            host.unload();
            Ok(status_response(&host, "", ""))
        }
        K::Start(asked) if !asked.thread_id.is_empty() => {
            let reopened =
                store::reopen(handle, &asked.thread_id)?.ok_or_else(|| invalid("no such chat"))?;
            let scope_app = reopened.scope.clone().unwrap_or_default();
            let session_id = hub.start_with(reopened.state, Some(asked.thread_id.clone()));
            Ok(response(wire::assist_response::Kind::Started(
                wire::AssistStarted {
                    session_id,
                    thread_id: asked.thread_id.clone(),
                    scope_app,
                },
            )))
        }
        K::Start(asked) => {
            let scope = scope_of(&asked.app)?;
            let state = SessionState {
                scope_app: scope.clone(),
                ..SessionState::default()
            };
            let session_id = hub.start_with(state, None);
            Ok(response(wire::assist_response::Kind::Started(
                wire::AssistStarted {
                    session_id,
                    thread_id: String::new(),
                    scope_app: scope.unwrap_or_default(),
                },
            )))
        }
        K::Send(asked) if asked.detach => send_detached(handle, asked),
        K::Send(asked) => send(handle, asked, false),
        K::ChipTap(asked) => chip_tap(handle, asked),
        K::Confirm(asked) => confirm(handle, asked),
        K::Dismiss(asked) => dismiss(handle, asked),
        K::Plan(_) if hub.mock_on() && hub.host().engine().is_none() => Ok(response(
            wire::assist_response::Kind::Plan(wire::AssistPlan {
                stand: wire::AssistStand::UseCurrent as i32,
                mock: true,
                ..wire::AssistPlan::default()
            }),
        )),
        K::Plan(asked) => {
            let facts = files::Facts::of(asked.facts.as_ref());
            let intent =
                wire::AssistIntent::try_from(asked.intent).unwrap_or(wire::AssistIntent::Status);
            Ok(response(wire::assist_response::Kind::Plan(hub.files.plan(
                &asked.models_dir,
                &facts,
                intent,
                files::Data::of(asked.mobile_data),
            ))))
        }
        K::Finished(asked) => {
            let facts = files::Facts::of(asked.facts.as_ref());
            let host = hub.host();
            let plan = hub.files.finished(
                asked.ok,
                &asked.models_dir,
                &facts,
                hub.turn_running(),
                &host,
            );
            Ok(response(wire::assist_response::Kind::Plan(plan)))
        }
        K::Opened(asked) => {
            let plan = hub.files.opened(&asked.models_dir, hub.turn_running());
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
            if let Some(slot) = hub.slot(asked.session_id) {
                locked(&slot.cancel).cancel();
            }
            Ok(response(wire::assist_response::Kind::Ack(
                wire::AssistAck {},
            )))
        }
        K::Clear(asked) => {
            let slot = hub
                .slot(asked.session_id)
                .ok_or_else(|| invalid("no such chat"))?;
            locked(&slot.cancel).cancel();
            let mut state = locked(&slot.state);
            let scope = state.scope_app.clone();
            *state = SessionState {
                scope_app: scope,
                ..SessionState::default()
            };
            locked(&slot.last_chips).clear();
            *locked(&slot.last_pending_wire) = None;
            *locked(&slot.thread) = None;
            slot.last_saved.store(false, Ordering::SeqCst);
            locked(&slot.last_attachments).clear();
            *locked(&slot.cancel) = CancelFlag::new();
            Ok(response(wire::assist_response::Kind::Ack(
                wire::AssistAck {},
            )))
        }
        K::Suggest(asked) => {
            let scope = scope_of(&asked.app)?;
            let prompts = suggest_in(scope.as_deref())
                .into_iter()
                .map(|s| s.text)
                .collect();
            Ok(response(wire::assist_response::Kind::Suggestions(
                wire::AssistSuggestions { prompts },
            )))
        }
    }
}

/// A room's send: checked here, run on the core's own thread, told only through events.
fn send_detached(
    handle: &Handle,
    asked: &wire::AssistSendRequest,
) -> Result<wire::AssistResponse> {
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    if handle.assist.slot(session_id).is_none() {
        return Err(invalid("no such chat"));
    }
    if !asked.regenerate && asked.text.trim().is_empty() {
        return Err(invalid("a message with no text"));
    }
    attach::validate(&asked.attachments)?;
    let owned = crate::handle::Handle::of(handle).ok_or(CoreError::Closed)?;
    let asked = asked.clone();
    std::thread::spawn(move || {
        if let Err(error) = send(&owned, &asked, true) {
            emit(
                &owned,
                session_id,
                turn_id,
                wire::assist_event::Kind::Failed(wire::AssistRefusal {
                    reason: wire::AssistRefusalReason::Unspecified as i32,
                    detail: error.to_string(),
                }),
            );
        }
    });
    Ok(response(wire::assist_response::Kind::Sent(wire::AssistSent {
        session_id,
        turn_id,
        ..wire::AssistSent::default()
    })))
}

fn load_detached(handle: &Handle, asked: &wire::AssistLoadRequest) -> Result<wire::AssistResponse> {
    let owned = crate::handle::Handle::of(handle).ok_or(CoreError::Closed)?;
    let asked = wire::AssistLoadRequest {
        detach: false,
        ..asked.clone()
    };
    std::thread::spawn(move || {
        let status = match answer(
            &owned,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Load(asked.clone())),
            },
        ) {
            Ok(wire::AssistResponse {
                kind: Some(wire::assist_response::Kind::Status(status)),
            }) => status,
            _ => match status_response(&owned.assist.host(), &asked.model_path, "").kind {
                Some(wire::assist_response::Kind::Status(status)) => status,
                _ => wire::AssistStatus::default(),
            },
        };
        emit(&owned, 0, 0, wire::assist_event::Kind::Loaded(status));
    });
    Ok(response(wire::assist_response::Kind::Status(
        wire::AssistStatus {
            state: wire::AssistModelState::Loading as i32,
            ..wire::AssistStatus::default()
        },
    )))
}

fn send(
    handle: &Handle,
    asked: &wire::AssistSendRequest,
    detached: bool,
) -> Result<wire::AssistResponse> {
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
        return Ok(refusal_response(
            handle,
            session_id,
            turn_id,
            wire::AssistRefusalReason::Busy,
            String::new(),
            None,
            detached,
        ));
    }
    let _running = Running(&slot.running);
    let cancel = CancelFlag::new();
    *locked(&slot.cancel) = cancel.clone();

    let mut state = locked(&slot.state);
    // A new message dismisses any unconfirmed proposal waiting in memory.
    state.pending_proposal = None;
    *locked(&slot.last_pending_wire) = None;

    let text = if asked.regenerate && asked.text.trim().is_empty() {
        state
            .recent_turns
            .last()
            .map(|t| t.user.clone())
            .ok_or_else(|| invalid("there is no earlier question to ask again"))?
    } else {
        asked.text.clone()
    };
    let tz = if asked.tz.is_empty() {
        "UTC".to_owned()
    } else {
        asked.tz.clone()
    };
    *locked(&slot.last_tz) = tz.clone();

    let Some(model) = hub.engine() else {
        return Ok(refusal_response(
            handle,
            session_id,
            turn_id,
            wire::AssistRefusalReason::ModelAbsent,
            String::new(),
            None,
            true,
        ));
    };

    let resolved_attachments = if asked.attachments.is_empty() {
        attach::ResolvedAttachments::default()
    } else {
        if attach::carries_image(&asked.attachments) && !model.has_vision() {
            return Ok(refusal_response(
                handle,
                session_id,
                turn_id,
                wire::AssistRefusalReason::VisionAbsent,
                String::new(),
                None,
                true,
            ));
        }
        match attach::resolve(handle, &asked.attachments)? {
            Ok(resolved) => resolved,
            Err(err) => {
                let reason = match err {
                    attach::AttachmentRefusal::Unsupported => {
                        wire::AssistRefusalReason::AttachmentUnsupported
                    }
                    attach::AttachmentRefusal::Unreadable => {
                        wire::AssistRefusalReason::AttachmentUnreadable
                    }
                    attach::AttachmentRefusal::TooLarge => {
                        wire::AssistRefusalReason::AttachmentTooLarge
                    }
                };
                return Ok(refusal_response(
                    handle,
                    session_id,
                    turn_id,
                    reason,
                    String::new(),
                    None,
                    true,
                ));
            }
        }
    };

    let door = handle.assist_door();
    let engine = TurnEngine::new(CatalogManifest::empty());
    let vision = resolved_attachments.vision_input();
    let ocr_lines = &resolved_attachments.ocr_lines;

    let mut read_ran = false;
    let outcome = engine.run_turn(
        model.as_ref(),
        &door,
        &mut state,
        &text,
        ocr_lines,
        vision,
        &tz,
        cancel,
        &mut |event| match event {
            TurnEvent::Activity { app, op } => {
                read_ran = true;
                emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Activity(wire::AssistActivity { app, tool: op }),
                );
            }
            TurnEvent::Cards(cards) => emit(
                handle,
                session_id,
                turn_id,
                wire::assist_event::Kind::Cards(wire::AssistCards {
                    cards: cards.iter().map(card_to_wire).collect(),
                }),
            ),
            TurnEvent::Token(piece) => emit(
                handle,
                session_id,
                turn_id,
                wire::assist_event::Kind::Token(wire::AssistToken { text: piece }),
            ),
            TurnEvent::Pending(proposal) => {
                let wire_pending = pending_from_proposal(&proposal, None);
                *locked(&slot.last_pending_wire) = Some(wire_pending.clone());
                emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Pending(wire_pending),
                );
            }
        },
    );

    match outcome {
        Ok(TurnOutcome::Answered {
            text: reply_text,
            cards,
            chips,
            guide,
            pending,
        }) => {
            let parked = pending.is_some();
            if let Some(prop) = &pending {
                state.pending_proposal = Some(prop.clone());
            }
            *locked(&slot.last_chips) = chips.clone();
            state.last_reply = Some(reply_text.clone());
            state.recent_turns.push(RecentTurn {
                user: text.trim().to_owned(),
                assistant: reply_text.clone(),
            });
            if state.recent_turns.len() > 2 {
                let keep_from = state.recent_turns.len() - 2;
                state.recent_turns.drain(..keep_from);
            }
            let checkpoint = state.to_checkpoint();
            let scope = state.scope_app.clone();
            let refs = store::refs_of(&asked.attachments, Some(&resolved_attachments));
            let thread = locked(&slot.thread).clone();
            let replace =
                asked.regenerate && thread.is_some() && slot.last_saved.load(Ordering::SeqCst);
            let said = store::Said {
                outcome: if parked { "proposed" } else { "answered" },
                text: reply_text.clone(),
                refusal: None,
                notice: None,
                cards: cards.clone(),
            };
            let saved = store::save(
                handle,
                &store::Turned {
                    key: &format!("thread.save_turn:{session_id}:{turn_id}"),
                    thread: thread.as_deref(),
                    replace_last: replace,
                    scope: scope.as_deref(),
                    question: text.trim(),
                    attachments: &refs,
                    said: &said,
                    checkpoint: Some(&checkpoint),
                },
            );
            *locked(&slot.last_attachments) = refs;
            slot.last_saved.store(saved.is_some(), Ordering::SeqCst);
            if let Some(s) = &saved {
                *locked(&slot.thread) = Some(s.thread_id.clone());
                emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Saved(wire::AssistSaved {
                        thread_id: s.thread_id.clone(),
                        thread_title: s.title.clone(),
                    }),
                );
            }
            let cached_pending = locked(&slot.last_pending_wire).clone();
            let found_nothing = read_ran && cards.is_empty() && !parked && guide.is_none();
            let wire_answer = wire::AssistAnswer {
                text: reply_text,
                cards: cards.iter().map(card_to_wire).collect(),
                notices: Vec::new(),
                pending: pending
                    .as_ref()
                    .map(|p| pending_from_proposal(p, cached_pending.as_ref())),
                chips: chips.iter().map(chip_to_wire).collect(),
                guide: guide.as_ref().map(guide_to_wire),
                found_nothing,
            };
            emit(
                handle,
                session_id,
                turn_id,
                wire::assist_event::Kind::Answer(Box::new(wire_answer.clone())),
            );
            Ok(response(wire::assist_response::Kind::Sent(
                wire::AssistSent {
                    session_id,
                    turn_id,
                    outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(wire_answer))),
                    thread_id: saved
                        .as_ref()
                        .map_or_else(String::new, |s| s.thread_id.clone()),
                    thread_title: saved.as_ref().map_or_else(String::new, |s| s.title.clone()),
                },
            )))
        }
        Ok(TurnOutcome::Refused { reason, detail }) => {
            let wire_reason = match reason.as_str() {
                "unparsable" | "ast_guard" => wire::AssistRefusalReason::Unparsable,
                "query_failed" => wire::AssistRefusalReason::QueryFailed,
                _ => wire::AssistRefusalReason::NoToolFits,
            };
            Ok(refusal_response(
                handle,
                session_id,
                turn_id,
                wire_reason,
                detail,
                None,
                true,
            ))
        }
        Err(err) => {
            let (reason, detail) = match err {
                ModelError::Cancelled => (wire::AssistRefusalReason::Cancelled, String::new()),
                ModelError::TooLong => (wire::AssistRefusalReason::TooLong, String::new()),
                ModelError::VisionAbsent => {
                    (wire::AssistRefusalReason::VisionAbsent, String::new())
                }
                ModelError::NoEngine | ModelError::NotLoaded => {
                    (wire::AssistRefusalReason::ModelAbsent, err.to_string())
                }
                ModelError::Engine(msg) => (wire::AssistRefusalReason::ModelFailed, msg),
            };
            Ok(refusal_response(
                handle, session_id, turn_id, reason, detail, None, true,
            ))
        }
    }
}

/// 0-ms Rust execution of `AssistChipTapRequest` without touching the LLM.
fn chip_tap(handle: &Handle, asked: &wire::AssistChipTapRequest) -> Result<wire::AssistResponse> {
    let hub = &handle.assist;
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    let slot = hub
        .slot(session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if slot.running.load(Ordering::SeqCst) {
        return Ok(refusal_response(
            handle,
            session_id,
            turn_id,
            wire::AssistRefusalReason::Busy,
            String::new(),
            None,
            false,
        ));
    }

    let chip = locked(&slot.last_chips)
        .iter()
        .find(|c| c.id == asked.chip_id)
        .cloned()
        .ok_or_else(|| invalid(format!("unknown chip `{}`", asked.chip_id)))?;
    let tz = if asked.tz.is_empty() {
        locked(&slot.last_tz).clone()
    } else {
        asked.tz.clone()
    };

    let door = handle.assist_door();
    let mut state = locked(&slot.state);

    match chip.kind {
        ChipKind::ShowMore => {
            // Payload format: "<set_handle>:<next_page>" (e.g. "@s1:1")
            let (set_handle, next_page) = parse_show_more_payload(&chip.payload);
            let set = state
                .working_sets
                .iter()
                .find(|s| s.handle == set_handle)
                .cloned()
                .ok_or_else(|| invalid(format!("working set `{set_handle}` not found")))?;
            let page_res = door
                .paginate_working_set(&set, next_page, &tz)
                .map_err(invalid)?;

            if let Some(existing) = state
                .working_sets
                .iter_mut()
                .find(|s| s.handle == set_handle)
            {
                *existing = page_res.working_set.clone();
            }

            let mut next_chips = Vec::new();
            if page_res.has_more {
                next_chips.push(Chip {
                    id: format!("show-more:{set_handle}:{}", next_page + 1),
                    label: "Show more".to_owned(),
                    kind: ChipKind::ShowMore,
                    payload: format!("{set_handle}:{}", next_page + 1),
                });
            }
            *locked(&slot.last_chips) = next_chips.clone();

            let wire_cards: Vec<wire::AssistCard> =
                page_res.cards.iter().map(card_to_wire).collect();
            emit(
                handle,
                session_id,
                turn_id,
                wire::assist_event::Kind::Cards(wire::AssistCards {
                    cards: wire_cards.clone(),
                }),
            );
            let wire_answer = wire::AssistAnswer {
                text: format!("Showing {} more.", wire_cards.len()),
                cards: wire_cards,
                notices: Vec::new(),
                pending: None,
                chips: next_chips.iter().map(chip_to_wire).collect(),
                guide: None,
                found_nothing: false,
            };
            emit(
                handle,
                session_id,
                turn_id,
                wire::assist_event::Kind::Answer(Box::new(wire_answer.clone())),
            );
            Ok(response(wire::assist_response::Kind::Sent(
                wire::AssistSent {
                    session_id,
                    turn_id,
                    outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(wire_answer))),
                    thread_id: locked(&slot.thread).clone().unwrap_or_default(),
                    thread_title: String::new(),
                },
            )))
        }
        ChipKind::ResolveSlot => {
            // Payload format: "<slot>=<value>"
            let (slot_name, value) = chip
                .payload
                .split_once('=')
                .ok_or_else(|| invalid("resolve chip payload must be slot=value"))?;
            let mut draft = state
                .pending_draft
                .take()
                .ok_or_else(|| invalid("no pending draft awaiting slot resolution"))?;
            if let Some(call) = draft.calls.first_mut() {
                call.slots
                    .insert(slot_name.to_owned(), SlotValue::Text(value.to_owned()));
            }
            draft.missing_slots.retain(|s| s != slot_name);

            if draft.missing_slots.is_empty() {
                let detailed = door
                    .dry_run_savepoint_detailed(&draft.calls, &tz)
                    .map_err(invalid)?;
                let wire_pending = wire::AssistPending {
                    pending_id: detailed.preview.proposal.pending_id.clone(),
                    verbs: detailed.verbs,
                    steps: detailed.steps,
                    destructive: detailed.preview.proposal.destructive,
                    more: detailed.more,
                };
                state.pending_proposal = Some(detailed.preview.proposal);
                *locked(&slot.last_pending_wire) = Some(wire_pending.clone());
                locked(&slot.last_chips).clear();
                emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Pending(wire_pending.clone()),
                );
                let text = detailed.preview.summary_lines.join("; ");
                let wire_answer = wire::AssistAnswer {
                    text,
                    cards: Vec::new(),
                    notices: Vec::new(),
                    pending: Some(wire_pending),
                    chips: Vec::new(),
                    guide: None,
                    found_nothing: false,
                };
                emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Answer(Box::new(wire_answer.clone())),
                );
                Ok(response(wire::assist_response::Kind::Sent(
                    wire::AssistSent {
                        session_id,
                        turn_id,
                        outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(wire_answer))),
                        thread_id: locked(&slot.thread).clone().unwrap_or_default(),
                        thread_title: String::new(),
                    },
                )))
            } else {
                let remaining = draft.missing_slots.clone();
                state.pending_draft = Some(draft);
                let wire_answer = wire::AssistAnswer {
                    text: format!("Still need: {}", remaining.join(", ")),
                    cards: Vec::new(),
                    notices: Vec::new(),
                    pending: None,
                    chips: Vec::new(),
                    guide: None,
                    found_nothing: false,
                };
                Ok(response(wire::assist_response::Kind::Sent(
                    wire::AssistSent {
                        session_id,
                        turn_id,
                        outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(wire_answer))),
                        thread_id: locked(&slot.thread).clone().unwrap_or_default(),
                        thread_title: String::new(),
                    },
                )))
            }
        }
        ChipKind::OpenRoute => {
            let wire_answer = wire::AssistAnswer {
                text: chip.label.clone(),
                cards: Vec::new(),
                notices: Vec::new(),
                pending: None,
                chips: Vec::new(),
                guide: Some(wire::AssistGuide {
                    id: chip.id,
                    title: chip.label,
                    route: chip.payload,
                }),
                found_nothing: false,
            };
            Ok(response(wire::assist_response::Kind::Sent(
                wire::AssistSent {
                    session_id,
                    turn_id,
                    outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(wire_answer))),
                    thread_id: locked(&slot.thread).clone().unwrap_or_default(),
                    thread_title: String::new(),
                },
            )))
        }
    }
}

fn parse_show_more_payload(payload: &str) -> (String, u32) {
    if let Some((handle, page)) = payload.split_once(':') {
        (handle.to_owned(), page.parse::<u32>().unwrap_or(1))
    } else {
        (payload.to_owned(), 1)
    }
}

fn confirm(handle: &Handle, asked: &wire::AssistConfirmRequest) -> Result<wire::AssistResponse> {
    let slot = handle
        .assist
        .slot(asked.session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if slot.running.load(Ordering::SeqCst) {
        return Err(invalid("a turn is still running in that chat"));
    }
    let proposal = {
        let mut state = locked(&slot.state);
        match state.pending_proposal.as_ref() {
            Some(prop) if prop.pending_id == asked.pending_id => state.pending_proposal.take(),
            _ => None,
        }
    };
    let Some(proposal) = proposal else {
        return Ok(settled_response(
            asked.session_id,
            &asked.pending_id,
            wire::AssistSettleOutcome::NothingWaiting,
            "Nothing waiting.".to_owned(),
            Vec::new(),
        ));
    };
    *locked(&slot.last_pending_wire) = None;

    let tz = locked(&slot.last_tz).clone();
    let door = handle.assist_door();
    let committed = door
        .commit_pending_detailed(&proposal, &tz)
        .map_err(invalid)?;

    let (wire_outcome, word, line) = match committed.outcome {
        CommitOutcome::Applied {
            line,
            committed_entities,
        } => {
            let mut state = locked(&slot.state);
            for entity in &mut state.salience_ring {
                entity.last_committed = false;
            }
            for entity in committed_entities {
                state.salience_ring.insert(0, entity);
            }
            state.salience_ring.truncate(SALIENCE_RING_CAP);
            state.last_undo_summary = Some(line.clone());
            (wire::AssistSettleOutcome::Applied, Some("applied"), line)
        }
        CommitOutcome::Stale { line } => (wire::AssistSettleOutcome::Stale, Some("stale"), line),
        CommitOutcome::Refused { line } => {
            (wire::AssistSettleOutcome::Refused, Some("failed"), line)
        }
    };

    if let Some(word) = word
        && slot.last_saved.load(Ordering::SeqCst)
        && let Some(thread) = locked(&slot.thread).clone()
    {
        store::settle(
            handle,
            &thread,
            &format!("thread.settle_proposal:{}:{word}", asked.pending_id),
            word,
            &line,
        );
    }

    Ok(settled_response(
        asked.session_id,
        &asked.pending_id,
        wire_outcome,
        line,
        committed.undo,
    ))
}

fn dismiss(handle: &Handle, asked: &wire::AssistDismissRequest) -> Result<wire::AssistResponse> {
    let slot = handle
        .assist
        .slot(asked.session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if slot.running.load(Ordering::SeqCst) {
        return Err(invalid("a turn is still running in that chat"));
    }
    let dismissed = {
        let mut state = locked(&slot.state);
        if state
            .pending_proposal
            .as_ref()
            .is_some_and(|p| p.pending_id == asked.pending_id)
        {
            state.pending_proposal = None;
            *locked(&slot.last_pending_wire) = None;
            true
        } else {
            false
        }
    };
    let (outcome, line) = if dismissed {
        if slot.last_saved.load(Ordering::SeqCst)
            && let Some(thread) = locked(&slot.thread).clone()
        {
            store::settle(
                handle,
                &thread,
                &format!("thread.settle_proposal:{}:dismissed", asked.pending_id),
                "dismissed",
                "Not done.",
            );
        }
        (wire::AssistSettleOutcome::Dismissed, "Not done.".to_owned())
    } else {
        (
            wire::AssistSettleOutcome::NothingWaiting,
            "Nothing waiting.".to_owned(),
        )
    };
    Ok(settled_response(
        asked.session_id,
        &asked.pending_id,
        outcome,
        line,
        Vec::new(),
    ))
}

/// Helper for tests and callers to inspect whether a models directory has a verified active bundle.
#[must_use]
pub fn active_bundle_ready(models_dir: &Path) -> bool {
    files::read_active_pointer(models_dir).is_some()
}

#[cfg(test)]
mod tests {
    use centraid_assist::ir::{ActCall, QueryCall};
    use centraid_assist::state::PendingDraft;
    use centraid_assist::turn::VaultDoor as _;

    use super::*;

    fn open_test_core() -> (tempfile::TempDir, crate::Handle) {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        (dir, handle)
    }

    #[test]
    fn locker_is_rejected_as_session_scope() {
        assert!(scope_of("locker").is_err());
        assert_eq!(scope_of("").unwrap(), None);
        assert_eq!(scope_of("reminders").unwrap().as_deref(), Some("reminders"));
        assert_eq!(scope_of("agenda").unwrap().as_deref(), Some("calendar"));
    }

    #[test]
    fn chip_tap_executes_zero_ms_show_more_pagination_and_draft_resolution() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        // Seed 8 tasks so page 0 returns 6 cards (CARD_CAP) and page 1 returns 2 cards.
        for i in 1..=8 {
            let add = vec![ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([("title".to_owned(), SlotValue::Text(format!("Task {i}")))]),
            }];
            let preview = door.dry_run_savepoint(&add, "UTC").unwrap();
            door.commit_pending(&preview.proposal, "UTC").unwrap();
        }

        // Start a session with NO model loaded (proves 0-ms chip tap never touches any LLM).
        let started = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Start(
                    wire::AssistStartRequest::default(),
                )),
            },
        )
        .expect("starts");
        let session_id = match started.kind {
            Some(wire::assist_response::Kind::Started(s)) => s.session_id,
            other => panic!("unexpected: {other:?}"),
        };

        // 1. Seed page 0 working set + [Show more] chip.
        let page0 = door
            .execute_query(
                &QueryCall {
                    kind: "task".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: Some(0),
                },
                "UTC",
            )
            .unwrap();
        assert_eq!(page0.cards.len(), 6);
        assert!(page0.has_more);
        let set_handle = page0.working_set.handle.clone();

        {
            let slot = handle.assist.slot(session_id).unwrap();
            locked(&slot.state).working_sets.push(page0.working_set);
            locked(&slot.last_chips).push(Chip {
                id: "chip-more-1".to_owned(),
                label: "Show more".to_owned(),
                kind: ChipKind::ShowMore,
                payload: format!("{set_handle}:1"),
            });
        }

        let tapped = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::ChipTap(
                    wire::AssistChipTapRequest {
                        session_id,
                        turn_id: 1,
                        chip_id: "chip-more-1".to_owned(),
                        tz: "UTC".to_owned(),
                    },
                )),
            },
        )
        .expect("show more succeeds");
        let Some(wire::assist_response::Kind::Sent(sent)) = tapped.kind else {
            panic!("expected Sent");
        };
        let Some(wire::assist_sent::Outcome::Answered(ans)) = sent.outcome else {
            panic!("expected Answered");
        };
        assert_eq!(ans.cards.len(), 2, "remaining 2 tasks returned on page 1");
        assert!(ans.chips.is_empty(), "no further pages");

        // 2. PendingDraft slot resolution via ResolveSlot chip -> SAVEPOINT dry-run -> AssistPending -> Confirm.
        {
            let slot = handle.assist.slot(session_id).unwrap();
            locked(&slot.state).pending_draft = Some(PendingDraft {
                draft_id: "d1".to_owned(),
                calls: vec![ActCall {
                    op: "task.add".to_owned(),
                    slots: BTreeMap::new(),
                }],
                missing_slots: vec!["title".to_owned()],
            });
            locked(&slot.last_chips).push(Chip {
                id: "chip-title".to_owned(),
                label: "Call dentist".to_owned(),
                kind: ChipKind::ResolveSlot,
                payload: "title=Call dentist".to_owned(),
            });
        }

        let resolved = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::ChipTap(
                    wire::AssistChipTapRequest {
                        session_id,
                        turn_id: 2,
                        chip_id: "chip-title".to_owned(),
                        tz: "UTC".to_owned(),
                    },
                )),
            },
        )
        .expect("resolve chip succeeds");
        let pending_id = match resolved.kind {
            Some(wire::assist_response::Kind::Sent(wire::AssistSent {
                outcome: Some(wire::assist_sent::Outcome::Answered(ans)),
                ..
            })) if ans.pending.is_some() => ans.pending.unwrap().pending_id,
            other => panic!("expected parked AssistPending, got {other:?}"),
        };

        let settled = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Confirm(
                    wire::AssistConfirmRequest {
                        session_id,
                        pending_id,
                    },
                )),
            },
        )
        .expect("confirm succeeds");
        let Some(wire::assist_response::Kind::Settled(settled)) = settled.kind else {
            panic!("expected Settled");
        };
        assert_eq!(settled.outcome, wire::AssistSettleOutcome::Applied as i32);

        // Verify the 9th task ("Call dentist") is now in SQLite and promoted to [LAST_COMMITTED].
        let slot = handle.assist.slot(session_id).unwrap();
        let state = locked(&slot.state);
        assert!(
            state
                .salience_ring
                .first()
                .is_some_and(|e| e.last_committed)
        );
        assert!(state.last_undo_summary.is_some());
    }
}
