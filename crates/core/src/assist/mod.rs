//! Core assistant hub: sessions, `TurnEngine`, `SAVEPOINT` confirmation, 0-ms chip execution,
//! `turn_context` checkpointing, and digest-addressed bundle lifecycle.

pub mod asset;
pub mod attach;
mod changes;
pub mod dev_manifest;
pub(crate) mod doc_answer;
pub mod door;
pub mod files;
#[cfg(debug_assertions)]
pub mod mock;
mod query;
mod said;
pub mod starters;
pub mod store;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::exec::SlotValue;
use centraid_assist::host::ModelHost;
use centraid_assist::model::{BundlePaths, CancelFlag, EngineHandle, ModelError};
use centraid_assist::result::{Card, Chip, ChipKind, Guide};
use centraid_assist::state::SessionState;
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
    if VALID_SCOPES.contains(&app) {
        Ok(Some(app.to_owned()))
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
    last_ordinal: AtomicI64,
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
            files: files::State::with_manifest(dev_manifest::wanted()),
            mock: AtomicBool::new(mock_wanted()),
        }
    }

    /// Answer with the deterministic stand-in model whenever no real model is loaded. Debug
    /// builds only: a release build carries no mock.
    #[cfg(debug_assertions)]
    pub fn use_mock_model(&self) {
        self.mock.store(true, Ordering::SeqCst);
    }

    /// Plan Chat's model against `manifest` instead of the committed one. Debug builds only: a
    /// release build always plans against `model.json`.
    #[cfg(debug_assertions)]
    pub fn use_manifest(&self, manifest: centraid_assist::bundle::ModelManifest) {
        self.files.use_manifest(manifest);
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

    fn start_with(
        &self,
        state: SessionState,
        thread: Option<String>,
        initial_chips: Vec<Chip>,
        last_ordinal: Option<i64>,
    ) -> u64 {
        let mut sessions = locked(&self.sessions);
        sessions.last += 1;
        let id = sessions.last;
        sessions.slots.insert(
            id,
            Arc::new(Slot {
                state: Mutex::new(state),
                last_chips: Mutex::new(initial_chips),
                last_pending_wire: Mutex::new(None),
                last_tz: Mutex::new("UTC".to_owned()),
                cancel: Mutex::new(CancelFlag::new()),
                running: AtomicBool::new(false),
                last_saved: AtomicBool::new(thread.is_some()),
                last_ordinal: AtomicI64::new(last_ordinal.unwrap_or(-1)),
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

fn bind_saved_proposal(state: &mut SessionState, saved: &store::Saved, text: &str) {
    if let Some(proposal) = &mut state.pending_proposal {
        proposal
            .pre_images
            .retain(|id, _| !id.starts_with("proposal/"));
        proposal.pre_images.insert(
            format!("proposal/{}/{}", saved.thread_id, saved.assistant_ordinal),
            changes::digest(&serde_json::json!(["proposed", saved.created_at, text])),
        );
    }
}

fn inverse_calls(inverses: &[wire::AssistUndo]) -> Vec<centraid_assist::exec::ActCall> {
    inverses
        .iter()
        .rev()
        .filter(|undo| !undo.action.is_empty())
        .map(|undo| {
            if undo.action.is_empty() {
                return None;
            }
            let schema = crate::catalog::app(&undo.app)
                .and_then(|app| app.manifest().action(&undo.action))
                .or_else(|| {
                    crate::catalog::app(crate::shell::ID)
                        .and_then(|app| app.manifest().action(&undo.action))
                });
            let input = crate::act::decode_input(
                schema.map_or(&serde_json::Value::Null, |entry| &entry.input),
                &undo.input,
            )
            .ok()?;
            let slots = input
                .as_object()?
                .iter()
                .map(|(k, v)| (k.clone(), SlotValue::Json(v.clone())))
                .collect();
            Some(centraid_assist::exec::ActCall {
                op: undo.action.clone(),
                slots,
            })
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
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
        outcome: Some(wire::assist_sent::Outcome::Refused(refusal)),
        thread_id: saved.map_or_else(String::new, |s| s.thread_id.clone()),
        thread_title: saved.map_or_else(String::new, |s| s.title.clone()),
    }))
}

fn settled_response(
    pending_id: &str,
    outcome: wire::AssistSettleOutcome,
    line: String,
    undo: Vec<wire::AssistUndo>,
) -> wire::AssistResponse {
    response(wire::assist_response::Kind::Settled(wire::AssistSettled {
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
            let loaded = hub.files.load(&host, paths).map_err(invalid)?;
            Ok(status_response(
                &host,
                &loaded.base_path.to_string_lossy(),
                loaded
                    .mmproj_path
                    .as_deref()
                    .and_then(Path::to_str)
                    .unwrap_or_default(),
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
            let initial_chips: Vec<Chip> =
                store::reopened_show_more_chip(&reopened.state, reopened.last_card_count)
                    .into_iter()
                    .collect();
            let session_id = hub.start_with(
                reopened.state,
                Some(asked.thread_id.clone()),
                initial_chips,
                reopened.last_assistant_ordinal,
            );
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
            let session_id = hub.start_with(state, None, Vec::new(), None);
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
            let mut plan = hub.files.plan(
                &asked.models_dir,
                &facts,
                intent,
                files::Data::of(asked.mobile_data),
            );
            plan.busy = hub.turn_running();
            Ok(response(wire::assist_response::Kind::Plan(plan)))
        }
        K::Finished(asked) => {
            let facts = files::Facts::of(asked.facts.as_ref());
            let host = hub.host();
            let plan = hub
                .files
                .finished(
                    asked.ok,
                    &asked.models_dir,
                    &facts,
                    hub.turn_running(),
                    &host,
                )
                .map_err(invalid)?;
            Ok(response(wire::assist_response::Kind::Plan(plan)))
        }
        K::Cancel(asked) => {
            if let Some(slot) = hub.slot(asked.session_id) {
                locked(&slot.cancel).cancel();
            }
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
            let starters = if scope.is_none() {
                let zone = if asked.zone.is_empty() {
                    "UTC"
                } else {
                    asked.zone.as_str()
                };
                handle
                    .with_vault(|vault| {
                        let now = vault.clock().now_ms();
                        Ok(vault
                            .read(|connection| Ok(starters::starters(connection, now, zone)))?)
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| wire::AssistStarter {
                        title: s.title,
                        question: s.question,
                        meta: s.meta,
                        app: s.app,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Ok(response(wire::assist_response::Kind::Suggestions(
                wire::AssistSuggestions { prompts, starters },
            )))
        }
    }
}

/// A room's send: checked here, run on the core's own thread, told only through events.
fn send_detached(handle: &Handle, asked: &wire::AssistSendRequest) -> Result<wire::AssistResponse> {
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
    Ok(response(wire::assist_response::Kind::Sent(
        wire::AssistSent::default(),
    )))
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
        let ready = status.state == wire::AssistModelState::Ready as i32;
        emit(&owned, 0, 0, wire::assist_event::Kind::Loaded(status));
        if ready && let Some(engine) = owned.assist.host().engine() {
            engine.warm_prefix(
                centraid_assist::state::static_system_prefix(),
                centraid_assist::model::LoraMode::On,
            );
        }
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
    let running = Running(&slot.running);
    let cancel = CancelFlag::new();
    *locked(&slot.cancel) = cancel.clone();

    let mut state = locked(&slot.state);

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
        drop(running);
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
            drop(running);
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
                drop(running);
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

    // A retry sees the prefix, never the old answer, pending proposal or working sets.
    let mut branch = if asked.regenerate
        && slot.last_saved.load(Ordering::SeqCst)
        && let Some(original) = locked(&slot.thread).clone()
    {
        let history = handle.with_vault(|v| Ok(v.recent_chat_exchanges(&original, true)?))?;
        Some(SessionState {
            scope_app: state.scope_app.clone(),
            recent_turns: history
                .into_iter()
                .map(|(user, assistant)| centraid_assist::state::RecentTurn { user, assistant })
                .collect(),
            ..SessionState::default()
        })
    } else {
        None
    };
    let prompt_state = branch.as_mut().unwrap_or(&mut state);
    let door = handle
        .assist_door()
        .with_focus(&asked.focused_entity_id, &asked.visible_entity_ids)
        .with_working_sets(&prompt_state.working_sets);
    let engine = TurnEngine::compiled();
    let vision = resolved_attachments.vision_input();
    let ocr_lines = &resolved_attachments.ocr_lines;

    let mut read_ran = false;
    let mut read_apps: Vec<String> = Vec::new();
    let outcome = engine.run_turn(
        model.as_ref(),
        &door,
        prompt_state,
        &text,
        ocr_lines,
        vision,
        &tz,
        cancel,
        &mut |event| match event {
            TurnEvent::Activity { app, op } => {
                read_ran = true;
                if !centraid_domain::catalogue::ACTIONS
                    .iter()
                    .any(|action| action.name() == op)
                    && centraid_vault::roster::is_app(&app)
                    && !read_apps.contains(&app)
                {
                    read_apps.push(app.clone());
                }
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
                let wire_pending =
                    door::proposal_to_wire(&proposal, locked(&door.pending).as_ref());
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
            let answered_state = branch.as_ref().unwrap_or(&state);
            let pending = pending
                .map(|p| *p)
                .or_else(|| answered_state.pending_proposal.clone());
            let wire_pending = pending.as_ref().map(|prop| {
                let door_cached = locked(&door.pending);
                let slot_cached = locked(&slot.last_pending_wire);
                door::proposal_to_wire(prop, door_cached.as_ref().or(slot_cached.as_ref()))
            });
            let parked = wire_pending.is_some();
            let checkpoint = answered_state.to_checkpoint();
            let scope = answered_state.scope_app.clone();
            let refs = store::refs_of(&asked.attachments, Some(&resolved_attachments));
            let thread = locked(&slot.thread).clone();
            let said = store::Said {
                outcome: if parked { "proposed" } else { "answered" },
                text: reply_text.clone(),
                refusal: None,
                notice: None,
                cards: cards.clone(),
                apps: read_apps.clone(),
            };
            let saved = store::save(
                handle,
                &store::Turned {
                    key: &format!("thread.save_turn:{session_id}:{turn_id}"),
                    thread: thread.as_deref(),
                    revise_last: branch.is_some(),
                    append_to: None,
                    scope: scope.as_deref(),
                    question: text.trim(),
                    attachments: &refs,
                    said: &said,
                    checkpoint: Some(&checkpoint),
                },
            );
            if let Some(new_state) = branch {
                if saved.is_none() {
                    *locked(&slot.last_pending_wire) = None;
                    drop(running);
                    return Ok(refusal_response(
                        handle,
                        session_id,
                        turn_id,
                        wire::AssistRefusalReason::QueryFailed,
                        String::new(),
                        None,
                        true,
                    ));
                }
                *state = new_state;
            }
            *locked(&slot.last_pending_wire) = wire_pending.clone();
            *locked(&slot.last_chips) = chips.clone();
            *locked(&slot.last_attachments) = refs;
            slot.last_saved.store(saved.is_some(), Ordering::SeqCst);
            if let Some(s) = &saved {
                bind_saved_proposal(&mut state, s, &reply_text);
                slot.last_ordinal
                    .store(s.assistant_ordinal, Ordering::SeqCst);
                *locked(&slot.thread) = Some(s.thread_id.clone());
                emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Saved(wire::AssistSaved {
                        thread_id: s.thread_id.clone(),
                        thread_title: s.title.clone(),
                        assistant_ordinal: s.assistant_ordinal,
                    }),
                );
            }
            let found_nothing = read_ran
                && cards.is_empty()
                && !parked
                && guide.is_none()
                && state
                    .working_sets
                    .last()
                    .is_some_and(|s| s.total_count == 0);
            let wire_answer = wire::AssistAnswer {
                text: reply_text,
                cards: cards.iter().map(card_to_wire).collect(),
                notices: Vec::new(),
                pending: wire_pending,
                chips: chips.iter().map(chip_to_wire).collect(),
                guide: guide.as_ref().map(guide_to_wire),
                found_nothing,
            };
            // The turn is over before its answer is seen: a follow-up sent at once is not "busy".
            drop(running);
            emit(
                handle,
                session_id,
                turn_id,
                wire::assist_event::Kind::Answer(Box::new(wire_answer.clone())),
            );
            Ok(response(wire::assist_response::Kind::Sent(
                wire::AssistSent {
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
            drop(running);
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
            drop(running);
            Ok(refusal_response(
                handle, session_id, turn_id, reason, detail, None, true,
            ))
        }
    }
}

/// 0-ms Rust execution of `AssistChipTapRequest` (Proposal pill edits or quick-tap chips) without
/// touching the LLM.
fn chip_tap(handle: &Handle, asked: &wire::AssistChipTapRequest) -> Result<wire::AssistResponse> {
    let hub = &handle.assist;
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    let slot = hub
        .slot(session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if slot.running.swap(true, Ordering::SeqCst) {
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

    let running = Running(&slot.running);
    let tz = if asked.tz.is_empty() {
        locked(&slot.last_tz).clone()
    } else {
        asked.tz.clone()
    };

    let mut state = locked(&slot.state);
    let door = handle.assist_door().with_working_sets(&state.working_sets);

    let is_field_edit = !asked.field_name.is_empty();
    let (outcome, tap_key, is_show_more) = if is_field_edit {
        let outcome = TurnEngine::compiled().apply_proposal_field(
            &asked.field_name,
            &asked.value,
            &door,
            &mut state,
            &tz,
            &mut |_| {},
        );
        (
            outcome,
            format!("field:{}:{}", asked.field_name, asked.chip_id),
            false,
        )
    } else {
        let chip = locked(&slot.last_chips)
            .iter()
            .find(|c| c.id == asked.chip_id)
            .cloned()
            .ok_or_else(|| invalid(format!("unknown chip `{}`", asked.chip_id)))?;
        let outcome =
            TurnEngine::compiled().handle_chip_tap(&chip, &door, &mut state, &tz, &mut |_| {});
        (
            outcome,
            format!("chip:{}", chip.id),
            chip.kind == ChipKind::ShowMore,
        )
    };

    let TurnOutcome::Answered {
        text,
        cards,
        chips,
        guide,
        pending,
    } = outcome
    else {
        let TurnOutcome::Refused { detail, .. } = outcome else {
            unreachable!()
        };
        drop(running);
        return Ok(refusal_response(
            handle,
            session_id,
            turn_id,
            wire::AssistRefusalReason::NoToolFits,
            detail,
            None,
            true,
        ));
    };
    *locked(&slot.last_chips) = chips.clone();
    let pending = pending
        .as_deref()
        .map(|proposal| door::proposal_to_wire(proposal, locked(&door.pending).as_ref()));
    *locked(&slot.last_pending_wire) = pending.clone();
    if let Some(verified) = &pending {
        emit(
            handle,
            session_id,
            turn_id,
            wire::assist_event::Kind::Pending(verified.clone()),
        );
    }
    if slot.last_saved.load(Ordering::SeqCst)
        && let Some(thread) = locked(&slot.thread).clone()
        && let Some(question) = state
            .recent_turns
            .last()
            .map(|t| t.user.as_str())
            .or_else(|| is_show_more.then_some("Show more"))
    {
        let checkpoint = state.to_checkpoint();
        let refs = locked(&slot.last_attachments);
        let said = store::Said {
            outcome: if pending.is_some() {
                "proposed"
            } else {
                "answered"
            },
            text: text.clone(),
            refusal: None,
            notice: None,
            cards: cards.clone(),
            apps: Vec::new(),
        };
        let saved = store::save(
            handle,
            &store::Turned {
                key: &format!("thread.save_turn:{session_id}:{turn_id}:{tap_key}"),
                thread: Some(&thread),
                revise_last: !is_show_more,
                append_to: is_show_more.then(|| slot.last_ordinal.load(Ordering::SeqCst)),
                scope: state.scope_app.as_deref(),
                question,
                attachments: &refs,
                said: &said,
                checkpoint: Some(&checkpoint),
            },
        );
        if let Some(saved) = &saved {
            slot.last_ordinal
                .store(saved.assistant_ordinal, Ordering::SeqCst);
            if pending.is_some() {
                bind_saved_proposal(&mut state, saved, &text);
            }
        }
        slot.last_saved.store(saved.is_some(), Ordering::SeqCst);
    }
    let cards = cards.iter().map(card_to_wire).collect::<Vec<_>>();
    if !cards.is_empty() {
        emit(
            handle,
            session_id,
            turn_id,
            wire::assist_event::Kind::Cards(wire::AssistCards {
                cards: cards.clone(),
            }),
        );
    }
    let wire_answer = wire::AssistAnswer {
        text,
        cards,
        pending,
        chips: chips.iter().map(chip_to_wire).collect(),
        guide: guide.as_ref().map(guide_to_wire),
        ..Default::default()
    };
    // The turn is over before its answer is seen: a follow-up sent at once is not "busy".
    drop(running);
    emit(
        handle,
        session_id,
        turn_id,
        wire::assist_event::Kind::Answer(Box::new(wire_answer.clone())),
    );
    Ok(response(wire::assist_response::Kind::Sent(
        wire::AssistSent {
            outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(wire_answer))),
            thread_id: locked(&slot.thread).clone().unwrap_or_default(),
            thread_title: String::new(),
        },
    )))
}

fn confirm(handle: &Handle, asked: &wire::AssistConfirmRequest) -> Result<wire::AssistResponse> {
    let slot = handle
        .assist
        .slot(asked.session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if slot.running.swap(true, Ordering::SeqCst) {
        return Err(invalid("a turn is still running in that chat"));
    }
    let _running = Running(&slot.running);
    let (proposal, working_sets) = {
        let state = locked(&slot.state);
        let prop = match state.pending_proposal.as_ref() {
            Some(prop) if prop.id == asked.pending_id => state.pending_proposal.clone(),
            _ => None,
        };
        (prop, state.working_sets.clone())
    };
    let Some(proposal) = proposal else {
        return Ok(settled_response(
            &asked.pending_id,
            wire::AssistSettleOutcome::NothingWaiting,
            "Nothing waiting.".to_owned(),
            Vec::new(),
        ));
    };
    if !proposal.ready {
        return Ok(settled_response(
            &asked.pending_id,
            wire::AssistSettleOutcome::Refused,
            "This change still needs details before applying.".to_owned(),
            Vec::new(),
        ));
    }
    let tz = locked(&slot.last_tz).clone();
    let door = handle.assist_door().with_working_sets(&working_sets);
    let committed = door
        .commit_pending_detailed(&proposal, &tz)
        .map_err(invalid)?;

    {
        let mut state = locked(&slot.state);
        state.pending_proposal = None;
        state.proposal_choices.clear();
    }
    *locked(&slot.last_pending_wire) = None;
    let (wire_outcome, word, line) = match committed.outcome {
        CommitOutcome::Applied {
            line,
            committed_entities,
        } => {
            let mut state = locked(&slot.state);
            for entity in &mut state.salience_ring {
                entity.last_committed = false;
            }
            state.set_visible_entities(committed_entities);
            state.last_undo_calls = if committed.complete_undo {
                inverse_calls(&committed.undo)
            } else {
                Vec::new()
            };
            state.last_undo_summary = (!state.last_undo_calls.is_empty()).then(|| {
                proposal
                    .calls
                    .iter()
                    .map(|call| call.op.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            });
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
        let steps = settled_steps(&proposal, &committed.undo);
        store::settle(
            handle,
            &thread,
            &format!("thread.settle_proposal:{}:{word}", asked.pending_id),
            &store::Settling {
                outcome: word,
                text: &line,
                steps: if word == "applied" { &steps } else { &[] },
            },
            &locked(&slot.state).to_checkpoint(),
            slot.last_ordinal.load(Ordering::SeqCst),
        );
    }

    Ok(settled_response(
        &asked.pending_id,
        wire_outcome,
        line,
        committed.undo,
    ))
}

/// The item an inverse acts on: its `id`, or the first item of the revision receipt it restores.
fn inverse_target(inverse: &wire::AssistUndo) -> Option<String> {
    let text = |name: &str| match inverse.input.get(name)?.kind.as_ref()? {
        wire::value::Kind::Text(text) => Some(text.clone()),
        _ => None,
    };
    if let Some(id) = text("id") {
        return Some(id);
    }
    ["items", "trash_items"].into_iter().find_map(|name| {
        let rows: Vec<serde_json::Value> = serde_json::from_str(&text(name)?).ok()?;
        rows.first()?.get("id")?.as_str().map(str::to_owned)
    })
}

/// The verb of each write a confirmed proposal made and the item it touched, from the inverse of
/// each (which names it), in the order of the steps.
fn settled_steps(
    proposal: &centraid_assist::state::Proposal,
    undo: &[wire::AssistUndo],
) -> Vec<(String, Option<String>)> {
    proposal
        .calls
        .iter()
        .enumerate()
        .map(|(at, call)| {
            let (_, _, command) = door::resolve_op(&call.op);
            let verb = command.split('.').nth(1).unwrap_or(&command).to_owned();
            let verb = verb.chars().take(16).collect::<String>();
            let entity = undo.get(at).and_then(inverse_target);
            (verb, entity)
        })
        .collect()
}

fn dismiss(handle: &Handle, asked: &wire::AssistDismissRequest) -> Result<wire::AssistResponse> {
    let slot = handle
        .assist
        .slot(asked.session_id)
        .ok_or_else(|| invalid("no such chat"))?;
    if slot.running.swap(true, Ordering::SeqCst) {
        return Err(invalid("a turn is still running in that chat"));
    }
    let _running = Running(&slot.running);
    let dismissed = {
        let mut state = locked(&slot.state);
        if state
            .pending_proposal
            .as_ref()
            .is_some_and(|p| p.id == asked.pending_id)
        {
            state.retract_pending();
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
                &store::Settling {
                    outcome: "dismissed",
                    text: "Not done.",
                    steps: &[],
                },
                &locked(&slot.state).to_checkpoint(),
                slot.last_ordinal.load(Ordering::SeqCst),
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
        &asked.pending_id,
        outcome,
        line,
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests {
    use centraid_assist::exec::{ActCall, QueryCall};
    use centraid_assist::state::{Proposal, ProposalField, ProposalOption};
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
        assert!(scope_of("agenda").is_err());
    }

    #[test]
    fn chip_tap_executes_zero_ms_show_more_pagination_and_proposal_pill_resolution() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        for i in 1..=8 {
            let add = vec![ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([("title".to_owned(), SlotValue::Text(format!("Task {i}")))]),
            }];
            let preview = door.dry_run_savepoint(&add, "UTC").unwrap();
            door.commit_pending(&preview.proposal, "UTC").unwrap();
        }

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
        let set_handle = "@s1".to_owned();

        let chip_id = {
            let slot = handle.assist.slot(session_id).unwrap();
            assert_eq!(
                locked(&slot.state).register_working_set(page0.working_set),
                set_handle
            );
            let chip_id = {
                let state = locked(&slot.state);
                let set = state
                    .working_set(&set_handle)
                    .expect("the working set is registered");
                centraid_assist::turn::page_chip_id(set)
            };
            locked(&slot.last_chips).push(Chip {
                id: chip_id.clone(),
                label: "Show more".to_owned(),
                kind: ChipKind::ShowMore,
                payload: set_handle,
            });
            chip_id
        };

        let tapped = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::ChipTap(
                    wire::AssistChipTapRequest {
                        session_id,
                        turn_id: 1,
                        chip_id: chip_id.clone(),
                        tz: "UTC".to_owned(),
                        field_name: String::new(),
                        value: String::new(),
                    },
                )),
            },
        )
        .expect("show more succeeds");
        let Some(wire::assist_response::Kind::Sent(sent)) = tapped.kind else {
            panic!("expected Sent");
        };
        let Some(wire::assist_sent::Outcome::Answered(ans)) = sent.outcome.clone() else {
            panic!("expected Answered, got {:?}", sent.outcome);
        };
        assert_eq!(ans.cards.len(), 2, "remaining 2 tasks returned on page 1");
        assert!(ans.chips.is_empty(), "no further pages");

        {
            let slot = handle.assist.slot(session_id).unwrap();
            locked(&slot.state).pending_proposal = Some(Proposal {
                id: "proposal-1".to_owned(),
                op: "task.add".to_owned(),
                calls: vec![ActCall {
                    op: "task.add".to_owned(),
                    slots: BTreeMap::new(),
                }],
                ready: false,
                destructive: false,
                fields: vec![ProposalField {
                    step_idx: 0,
                    name: "title".to_owned(),
                    label: "Title".to_owned(),
                    display_value: String::new(),
                    missing: true,
                    ambiguous: false,
                    question: "What should the reminder say?".to_owned(),
                    options: vec![ProposalOption {
                        id: "opt-dentist".to_owned(),
                        label: "Call dentist".to_owned(),
                        value: "Call dentist".to_owned(),
                    }],
                }],
                missing_slots: vec!["0:title".to_owned()],
                editor_route: Some("@screen.reminders.new".to_owned()),
                summary_lines: Vec::new(),
                pre_images: BTreeMap::new(),
            });
        }

        let refused_unready = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Confirm(
                    wire::AssistConfirmRequest {
                        session_id,
                        pending_id: "proposal-1".to_owned(),
                    },
                )),
            },
        )
        .expect("confirm answers");
        let Some(wire::assist_response::Kind::Settled(unready_settled)) = refused_unready.kind
        else {
            panic!("expected Settled");
        };
        assert_eq!(
            unready_settled.outcome,
            wire::AssistSettleOutcome::Refused as i32
        );

        let resolved = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::ChipTap(
                    wire::AssistChipTapRequest {
                        session_id,
                        turn_id: 2,
                        chip_id: "opt-dentist".to_owned(),
                        tz: "UTC".to_owned(),
                        field_name: "title".to_owned(),
                        value: "Call dentist".to_owned(),
                    },
                )),
            },
        )
        .expect("0-ms proposal pill edit succeeds");
        let pending = match resolved.kind {
            Some(wire::assist_response::Kind::Sent(wire::AssistSent {
                outcome: Some(wire::assist_sent::Outcome::Answered(ans)),
                ..
            })) if ans.pending.is_some() => ans.pending.unwrap(),
            other => panic!("expected parked AssistPending, got {other:?}"),
        };
        assert!(pending.ready, "proposal transitioned to SAVEPOINT-ready");
        assert_eq!(pending.op, "task.add");
        assert!(!pending.fields.is_empty());

        let settled = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Confirm(
                    wire::AssistConfirmRequest {
                        session_id,
                        pending_id: pending.pending_id,
                    },
                )),
            },
        )
        .expect("confirm succeeds");
        let Some(wire::assist_response::Kind::Settled(settled)) = settled.kind else {
            panic!("expected Settled");
        };
        assert_eq!(settled.outcome, wire::AssistSettleOutcome::Applied as i32);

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

    #[test]
    fn picking_a_choice_option_the_way_the_chat_screen_sends_it_completes_that_item() {
        use centraid_assist::exec::{Handle as IrHandle, build_proposal_fields};
        use centraid_assist::ground::AmbiguousGroup;
        use centraid_assist::state::EntityHandle;

        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        for title in ["Call the dentist", "Book dentist appointment"] {
            let add = vec![ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([("title".to_owned(), SlotValue::Text(title.to_owned()))]),
            }];
            let preview = door.dry_run_savepoint(&add, "UTC").unwrap();
            door.commit_pending(&preview.proposal, "UTC").unwrap();
        }
        let tasks = door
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
        let candidates: Vec<EntityHandle> = tasks
            .cards
            .iter()
            .map(|c| EntityHandle {
                handle: String::new(),
                kind: "task".to_owned(),
                entity_id: c.id.clone(),
                title: c.title.clone(),
                exact: false,
                last_committed: false,
                deleted: false,
            })
            .collect();
        let wanted = candidates
            .iter()
            .find(|c| c.title == "Call the dentist")
            .unwrap()
            .entity_id
            .clone();

        let started = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Start(
                    wire::AssistStartRequest::default(),
                )),
            },
        )
        .expect("starts");
        let Some(wire::assist_response::Kind::Started(started)) = started.kind else {
            panic!("expected Started");
        };
        let session_id = started.session_id;

        let calls = vec![ActCall {
            op: "task.complete".to_owned(),
            slots: BTreeMap::from([(
                "id".to_owned(),
                SlotValue::Handle(IrHandle::Ambiguous("@?1".to_owned())),
            )]),
        }];
        let ambiguous = [AmbiguousGroup {
            handle: "@?1".to_owned(),
            surface: "dentist".to_owned(),
            candidates,
        }];
        let (field_name, chip_id, value) = {
            let slot = handle.assist.slot(session_id).unwrap();
            let mut state = locked(&slot.state);
            let fields =
                build_proposal_fields(&calls, &ambiguous, &state, TurnEngine::compiled().catalog());
            let field = fields.iter().find(|f| f.ambiguous).expect("a choice field");
            let option = field
                .options
                .iter()
                .find(|o| o.label == "Call the dentist")
                .expect("the option");
            let picked = (field.name.clone(), option.id.clone(), option.value.clone());
            state.pending_proposal = Some(Proposal {
                id: "proposal-choice".to_owned(),
                op: "task.complete".to_owned(),
                calls: calls.clone(),
                ready: false,
                destructive: false,
                fields,
                missing_slots: vec!["0:id".to_owned()],
                editor_route: None,
                summary_lines: Vec::new(),
                pre_images: BTreeMap::new(),
            });
            picked
        };

        let resolved = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::ChipTap(
                    wire::AssistChipTapRequest {
                        session_id,
                        turn_id: 1,
                        chip_id,
                        tz: "UTC".to_owned(),
                        field_name,
                        value,
                    },
                )),
            },
        )
        .expect("the pick answers");
        let pending = match resolved.kind {
            Some(wire::assist_response::Kind::Sent(wire::AssistSent {
                outcome: Some(wire::assist_sent::Outcome::Answered(ans)),
                ..
            })) if ans.pending.is_some() => ans.pending.unwrap(),
            other => panic!("expected a ready change card, got {other:?}"),
        };
        assert!(pending.ready);
        {
            let slot = handle.assist.slot(session_id).unwrap();
            let state = locked(&slot.state);
            let bound = &state.pending_proposal.as_ref().unwrap().calls[0].slots["id"];
            assert_eq!(bound, &SlotValue::Handle(IrHandle::Entity(wanted)));
        }

        let settled = answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Confirm(
                    wire::AssistConfirmRequest {
                        session_id,
                        pending_id: pending.pending_id,
                    },
                )),
            },
        )
        .expect("confirm answers");
        let Some(wire::assist_response::Kind::Settled(settled)) = settled.kind else {
            panic!("expected Settled");
        };
        assert_eq!(settled.outcome, wire::AssistSettleOutcome::Applied as i32);
    }

    #[test]
    fn availability_checklist_and_sleep_answers_match_real_vault_records() {
        use centraid_assist::model::{
            CancelFlag, GenerateOutput, GenerateRequest, Model, ModelError,
        };

        struct OneTurnModel {
            ir: String,
        }
        impl Model for OneTurnModel {
            fn has_vision(&self) -> bool {
                false
            }
            fn has_adapter(&self) -> bool {
                true
            }
            fn generate(
                &self,
                req: &GenerateRequest,
                _: &mut dyn FnMut(&str),
            ) -> std::result::Result<GenerateOutput, ModelError> {
                assert!(
                    req.gbnf_grammar.is_some(),
                    "checklist/document must not hit free-form chat model"
                );
                Ok(GenerateOutput {
                    text: self.ir.clone(),
                    decision_prob: Some(1.0),
                    tokens_generated: 4,
                })
            }
        }

        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let ev = vec![ActCall {
            op: "event.propose".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Design review".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-18T13:30".to_owned()),
                ),
                (
                    "ends".to_owned(),
                    SlotValue::Text("2026-12-18T14:30".to_owned()),
                ),
            ]),
        }];
        let pe = door.dry_run_savepoint(&ev, "UTC").unwrap();
        door.commit_pending(&pe.proposal, "UTC").unwrap();

        let note = vec![ActCall {
            op: "note.create".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Packing list".to_owned()),
                ),
                (
                    "body".to_owned(),
                    SlotValue::Text("- [x] Passport\n- [ ] Charger".to_owned()),
                ),
            ]),
        }];
        let pn = door.dry_run_savepoint(&note, "UTC").unwrap();
        door.commit_pending(&pn.proposal, "UTC").unwrap();

        let engine = TurnEngine::compiled();

        let mut avail_state = SessionState::default();
        let busy_out = engine
            .run_turn(
                &OneTurnModel {
                    ir: centraid_domain::chat_dialect::select_scalar("free_at('2026-12-18 14:00')"),
                },
                &door,
                &mut avail_state,
                "am i free on 2026-12-18 at 14:00",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("busy turn");
        match busy_out {
            TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("No, you're busy"), "{text}");
                assert!(text.contains("Design review"), "{text}");
            }
            other => panic!("unexpected: {other:?}"),
        }

        let free_out = engine
            .run_turn(
                &OneTurnModel {
                    ir: centraid_domain::chat_dialect::select_scalar("free_at('2026-12-18 16:00')"),
                },
                &door,
                &mut avail_state,
                "am i free on 2026-12-18 at 16:00",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("free turn");
        match free_out {
            TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("Yes, you're free"), "{text}");
            }
            other => panic!("unexpected: {other:?}"),
        }

        let mut note_state = SessionState::default();
        let checklist_out = engine
            .run_turn(
                &OneTurnModel {
                    ir: centraid_domain::chat_dialect::select_where(
                        "*",
                        "notes",
                        "about('Packing list')",
                    ),
                },
                &door,
                &mut note_state,
                "which items on my Packing list are still not done",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("checklist turn");
        match checklist_out {
            TurnOutcome::Answered { text, .. } => {
                assert!(
                    text.contains("Still unchecked in Packing list: Charger."),
                    "{text}"
                );
                assert!(!text.contains("Passport"), "{text}");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}
