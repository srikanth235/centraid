//! Core assistant hub: sessions, `TurnEngine`, `SAVEPOINT` confirmation, 0-ms chip execution,
//! `turn_context` checkpointing, and digest-addressed bundle lifecycle.

pub mod asset;
pub mod attach;
mod changes;
pub mod dev_manifest;
pub mod door;
pub mod files;
#[cfg(test)]
mod find_tests;
mod listing;
#[cfg(debug_assertions)]
pub mod mock;
mod query;
pub mod reply;
mod said;
pub mod starters;
pub mod store;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::exec::SlotValue;
use centraid_assist::host::ModelHost;
use centraid_assist::model::{BundlePaths, CancelFlag, EngineHandle, LoraMode, ModelError};
use centraid_assist::result::{Chip, ChipKind, Guide, Ran};
use centraid_assist::state::SessionState;
use centraid_assist::suggest::suggest_in;
use centraid_assist::turn::{CommitOutcome, TurnEngine, TurnEvent, TurnOutcome};

use crate::error::{CoreError, Result};
use crate::events::EventQueue;
use crate::handle::HandleState as Handle;

const MAX_SESSIONS: usize = 8;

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
    active: Mutex<Option<CancelFlag>>,
    pub(crate) thread: Mutex<Option<String>>,
    pub(crate) last_attachments: Mutex<Vec<store::AttachmentRef>>,
    pub(crate) last_saved: AtomicBool,
    last_ordinal: AtomicI64,
}

struct Running {
    slot: Arc<Slot>,
    cancel: CancelFlag,
}

impl Drop for Running {
    fn drop(&mut self) {
        *locked(&self.slot.active) = None;
    }
}

#[derive(Default)]
struct Sessions {
    last: u64,
    slots: BTreeMap<u64, Arc<Slot>>,
}

struct ModelLoad {
    owner: std::sync::Weak<Hub>,
    request: wire::AssistLoadRequest,
    delivering: Option<wire::AssistStatus>,
}

pub(crate) struct LoadDelivery<'a>(&'a Hub);

impl Drop for LoadDelivery<'_> {
    fn drop(&mut self) {
        *locked(&self.0.loading) = None;
    }
}

/// Handle-owned assistant sessions, model host slot, and bundle file state.
pub struct Hub {
    host: Mutex<Arc<ModelHost>>,
    loading: Mutex<Option<ModelLoad>>,
    warming: Mutex<()>,
    warm_cancel: Mutex<Option<CancelFlag>>,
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
            loading: Mutex::new(None),
            warming: Mutex::new(()),
            warm_cancel: Mutex::new(None),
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

    /// Evaluates the router and general-chat prefixes, ending on the router so that it is the
    /// pinned one.
    fn warm_router(&self) {
        let cancel = CancelFlag::new();
        // Before the engine is read, so an unload that misses the flag leaves no engine.
        *locked(&self.warm_cancel) = Some(cancel.clone());
        let Some(engine) = self.host().engine() else {
            return;
        };
        let router = centraid_assist::state::static_system_prefix();
        for (prefix, mode) in [
            (router, LoraMode::On),
            (centraid_assist::prompt::OPEN_CHAT_PREFIX, LoraMode::Off),
            (router, LoraMode::On),
        ] {
            if cancel.is_cancelled() || self.turn_running() {
                return;
            }
            engine.warm_prefix(prefix, mode, &cancel);
        }
    }

    fn cancel_warm(&self) {
        if let Some(cancel) = locked(&self.warm_cancel).take() {
            cancel.cancel();
        }
    }

    fn turn_running(&self) -> bool {
        locked(&self.sessions)
            .slots
            .values()
            .any(|slot| locked(&slot.active).is_some())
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
    ) -> Result<u64> {
        let mut sessions = locked(&self.sessions);
        if sessions.slots.len() == MAX_SESSIONS {
            let idle = sessions
                .slots
                .iter()
                .find_map(|(id, slot)| locked(&slot.active).is_none().then_some(*id))
                .ok_or_else(|| invalid("all chats are busy"))?;
            sessions.slots.remove(&idle);
        }
        sessions.last += 1;
        let id = sessions.last;
        sessions.slots.insert(
            id,
            Arc::new(Slot {
                state: Mutex::new(state),
                last_chips: Mutex::new(initial_chips),
                last_pending_wire: Mutex::new(None),
                last_tz: Mutex::new("UTC".to_owned()),
                active: Mutex::new(None),
                last_saved: AtomicBool::new(thread.is_some()),
                last_ordinal: AtomicI64::new(last_ordinal.unwrap_or(-1)),
                thread: Mutex::new(thread),
                last_attachments: Mutex::new(Vec::new()),
            }),
        );
        Ok(id)
    }

    fn reserve(&self, id: u64) -> Result<Option<Running>> {
        let sessions = locked(&self.sessions);
        let slot = sessions
            .slots
            .get(&id)
            .ok_or_else(|| invalid("no such chat"))?;
        let mut active = locked(&slot.active);
        if active.is_some() {
            return Ok(None);
        }
        let cancel = CancelFlag::new();
        *active = Some(cancel.clone());
        Ok(Some(Running {
            slot: Arc::clone(slot),
            cancel,
        }))
    }

    pub(crate) fn cancel_all(&self) {
        *locked(&self.loading) = None;
        self.cancel_warm();
        for slot in locked(&self.sessions).slots.values() {
            if let Some(cancel) = locked(&slot.active).as_ref() {
                cancel.cancel();
            }
        }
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
    pub fn assist(&self) -> &Hub {
        &self.assist
    }

    pub(crate) fn begin_load_delivery(
        &self,
        status: &wire::AssistStatus,
    ) -> Option<LoadDelivery<'_>> {
        let foreground = self.foreground_if_shelved();
        let owner = foreground.as_deref().unwrap_or(self);
        let mut loading = locked(&self.assist.loading);
        let current = loading.as_mut()?;
        if owner.is_closed() || !current.owner.ptr_eq(&Arc::downgrade(&owner.assist)) {
            *loading = None;
            return None;
        }
        current.delivering = Some(*status);
        Some(LoadDelivery(&self.assist))
    }
}

// ---------------------------------------------------------------------------
// Wire conversions
// ---------------------------------------------------------------------------

fn item_to_wire(item: &reply::Item) -> wire::AssistCard {
    wire::AssistCard {
        entity: item.kind.clone(),
        id: item.id.clone(),
        qualifier: item.qualifier.clone(),
    }
}

fn chip_to_wire(chip: &Chip) -> wire::AssistChip {
    let kind = match chip.kind {
        ChipKind::ResolveSlot => wire::AssistChipKind::ResolveSlot,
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

fn assist_event(session_id: u64, turn_id: u64, kind: wire::assist_event::Kind) -> wire::Event {
    wire::Event {
        kind: Some(wire::event::Kind::Assist(wire::AssistEvent {
            session_id,
            turn_id,
            kind: Some(kind),
        })),
    }
}

fn emit(handle: &Handle, session_id: u64, turn_id: u64, kind: wire::assist_event::Kind) {
    handle
        .events()
        .respond(assist_event(session_id, turn_id, kind));
}

fn file_bytes(path: &str) -> u64 {
    if path.is_empty() {
        return 0;
    }
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn model_status(host: &ModelHost, model_path: &str, projector_path: &str) -> wire::AssistStatus {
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
    wire::AssistStatus {
        state: state as i32,
        model_bytes,
        vision: vision as i32,
        projector_bytes,
    }
}

fn refusal_response(
    handle: &Handle,
    session_id: u64,
    turn_id: u64,
    reason: wire::AssistRefusalReason,
    detail: String,
) -> wire::AssistResponse {
    let refusal = wire::AssistRefusal {
        reason: reason as i32,
        detail,
    };
    if reason != wire::AssistRefusalReason::Busy {
        emit(
            handle,
            session_id,
            turn_id,
            wire::assist_event::Kind::Failed(refusal.clone()),
        );
    }
    response(wire::assist_response::Kind::Sent(wire::AssistSent {
        outcome: Some(wire::assist_sent::Outcome::Refused(refusal)),
        ..Default::default()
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
        K::Status(asked) => Ok(response(wire::assist_response::Kind::Status(model_status(
            &hub.host(),
            &asked.model_path,
            &asked.projector_path,
        )))),
        K::Load(asked) if asked.detach => load_detached(handle, asked),
        K::Load(asked) => Ok(response(wire::assist_response::Kind::Status(load_model(
            hub, asked,
        )?))),
        K::Unload(_) => {
            let host = hub.host();
            host.unload();
            hub.cancel_warm();
            Ok(response(wire::assist_response::Kind::Status(model_status(
                &host, "", "",
            ))))
        }
        K::Start(asked) if !asked.thread_id.is_empty() => {
            let reopened =
                store::reopen(handle, &asked.thread_id)?.ok_or_else(|| invalid("no such chat"))?;
            let scope_app = reopened.scope.clone().unwrap_or_default();
            let session_id = hub.start_with(
                reopened.state,
                Some(asked.thread_id.clone()),
                Vec::new(),
                None,
            )?;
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
            let session_id = hub.start_with(state, None, Vec::new(), None)?;
            Ok(response(wire::assist_response::Kind::Started(
                wire::AssistStarted {
                    session_id,
                    thread_id: String::new(),
                    scope_app: scope.unwrap_or_default(),
                },
            )))
        }
        K::Send(asked) => send(handle, asked),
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
            let runs_here = hub.host().runs_on_this_phone();
            let intent = if runs_here {
                intent
            } else {
                wire::AssistIntent::Status
            };
            let mut plan = hub
                .files
                .plan(
                    &asked.models_dir,
                    &facts,
                    intent,
                    files::Data::of(asked.mobile_data),
                )
                .map_err(|error| CoreError::Unavailable {
                    reason: format!("cannot inspect the model directory: {error}"),
                })?;
            plan.busy = hub.turn_running();
            if !runs_here {
                refuse_this_phone(&mut plan);
            }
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
            if plan.reload {
                let owner = Arc::downgrade(hub);
                let _ = std::thread::Builder::new().spawn(move || {
                    if let Some(owner) = owner.upgrade() {
                        let _warming = locked(&owner.warming);
                        owner.warm_router();
                    }
                });
            }
            Ok(response(wire::assist_response::Kind::Plan(plan)))
        }
        K::Cancel(asked) => {
            if let Some(slot) = hub.slot(asked.session_id)
                && let Some(cancel) = locked(&slot.active).as_ref()
            {
                cancel.cancel();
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
                let visibility =
                    crate::device::CalendarVisibility::read(handle.device()?.as_ref())?;
                handle
                    .with_vault(|vault| {
                        let now = vault.clock().now_ms();
                        Ok(vault.read(|connection| {
                            Ok(starters::starters(
                                connection,
                                now,
                                zone,
                                handle.hour_cycle_12(),
                                &visibility.hidden,
                            ))
                        })?)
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

fn send(handle: &Handle, asked: &wire::AssistSendRequest) -> Result<wire::AssistResponse> {
    if !asked.regenerate && asked.text.trim().is_empty() {
        return Err(invalid("a message with no text"));
    }
    attach::validate(&asked.attachments)?;
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    let running = handle.assist.reserve(session_id)?;
    if handle.is_closed() {
        return Err(CoreError::Closed);
    }
    let busy = wire::AssistRefusalReason::Busy;
    if !asked.detach {
        let Some(running) = running else {
            return Ok(refusal_response(
                handle,
                session_id,
                turn_id,
                busy,
                String::new(),
            ));
        };
        let reply = run_turn(handle, asked, &running)?;
        return Ok(reply.finish(&handle.events(), asked, running));
    }

    if let Some(running) = running {
        let owned = crate::handle::Handle::of(handle).ok_or(CoreError::Closed)?;
        let asked = asked.clone();
        std::thread::Builder::new()
            .spawn(move || {
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_turn(&owned, &asked, &running)
                }))
                .unwrap_or_else(|_| {
                    Err(CoreError::Invariant {
                        context: "chat turn panicked".to_owned(),
                    })
                })
                .unwrap_or_else(|error| {
                    Reply::refused(wire::AssistRefusalReason::Unspecified, error.to_string())
                });
                let queue = owned.events();
                drop(owned);
                reply.finish(&queue, &asked, running);
            })
            .map_err(|error| CoreError::Invariant {
                context: format!("cannot start a chat turn: {error}"),
            })?;
    } else {
        let failed = wire::assist_event::Kind::Failed(wire::AssistRefusal {
            reason: busy as i32,
            detail: String::new(),
        });
        // A busy retry owns no worker. Never acknowledge it without a queued refusal.
        if !handle
            .events()
            .push(assist_event(session_id, turn_id, failed))
        {
            return Err(invalid("a turn is still running in that chat"));
        }
    }
    Ok(response(wire::assist_response::Kind::Sent(
        wire::AssistSent::default(),
    )))
}

struct Reply {
    outcome: wire::assist_sent::Outcome,
    saved: Option<store::Saved>,
}

impl Reply {
    fn refused(reason: wire::AssistRefusalReason, detail: String) -> Self {
        Self {
            outcome: wire::assist_sent::Outcome::Refused(wire::AssistRefusal {
                reason: reason as i32,
                detail,
            }),
            saved: None,
        }
    }

    fn finish(
        self,
        queue: &EventQueue,
        asked: &wire::AssistSendRequest,
        running: Running,
    ) -> wire::AssistResponse {
        use wire::assist_event::Kind;
        use wire::assist_sent::Outcome;

        let (session, turn) = (asked.session_id, asked.turn_id);
        if let Some(saved) = &self.saved {
            let event = Kind::Saved(wire::AssistSaved {
                thread_id: saved.thread_id.clone(),
                thread_title: saved.title.clone(),
                assistant_ordinal: saved.assistant_ordinal,
            });
            let event = assist_event(session, turn, event);
            if asked.detach {
                queue.publish_when_ready(event, || {});
            } else {
                queue.respond(event);
            }
        }
        let terminal = match &self.outcome {
            Outcome::Answered(answer) => Kind::Answer(answer.clone()),
            Outcome::Refused(refusal) => Kind::Failed(refusal.clone()),
        };
        let terminal = assist_event(session, turn, terminal);
        if asked.detach {
            queue.publish_when_ready(terminal, move || drop(running));
        } else {
            drop(running);
            queue.respond(terminal);
        }
        let (thread_id, thread_title) = self
            .saved
            .map(|s| (s.thread_id, s.title))
            .unwrap_or_default();
        response(wire::assist_response::Kind::Sent(wire::AssistSent {
            outcome: Some(self.outcome),
            thread_id,
            thread_title,
        }))
    }
}

/// Nothing is offered or loaded; files already held keep their paths so they can be removed.
fn refuse_this_phone(plan: &mut wire::AssistPlan) {
    plan.stand = wire::AssistStand::NeedsModel as i32;
    plan.refusal = wire::AssistPlanRefusal::UnsupportedPhone as i32;
    plan.offer = wire::AssistOffer::Unspecified as i32;
    plan.offer_bytes = 0;
    plan.need_bytes = 0;
    plan.free_bytes = 0;
    plan.update_needed = false;
    plan.fetch.clear();
}

fn load_model(hub: &Hub, asked: &wire::AssistLoadRequest) -> Result<wire::AssistStatus> {
    let host = hub.host();
    let paths = BundlePaths {
        base_path: PathBuf::from(&asked.model_path),
        mmproj_path: (!asked.projector_path.is_empty())
            .then(|| PathBuf::from(&asked.projector_path)),
        adapter_path: (!asked.adapter_path.is_empty()).then(|| PathBuf::from(&asked.adapter_path)),
        kv_cache_dir: (!asked.cache_dir.is_empty()).then(|| PathBuf::from(&asked.cache_dir)),
    };
    let loaded = hub.files.load(&host, paths).map_err(invalid)?;
    Ok(model_status(
        &host,
        &loaded.base_path.to_string_lossy(),
        loaded
            .mmproj_path
            .as_deref()
            .and_then(Path::to_str)
            .unwrap_or_default(),
    ))
}

fn load_detached(handle: &Handle, asked: &wire::AssistLoadRequest) -> Result<wire::AssistResponse> {
    let foreground = handle.foreground_if_shelved();
    let owner = foreground.as_deref().unwrap_or(handle);
    if let Some(diagnostic_id) = owner.poisoned_as() {
        return Err(CoreError::Poisoned { diagnostic_id });
    }
    let mut loading = locked(&handle.assist.loading);
    if handle.is_closed() || owner.is_closed() {
        return Err(CoreError::Closed);
    }
    // Loaded is broadcast without a request id. Only identical loads can share a completion.
    let target = Arc::downgrade(&owner.assist);
    if let Some(current) = loading.as_ref() {
        if !current.owner.ptr_eq(&target) || current.request != *asked {
            return Err(invalid("a different model is already loading"));
        }
        // A room asking during dispatch could have missed the broadcast already.
        if let Some(status) = current.delivering {
            return Ok(response(wire::assist_response::Kind::Status(status)));
        }
    } else {
        let hub = Arc::clone(&owner.assist);
        let queue = handle.events();
        let owner_queue = owner.events();
        let request = asked.clone();
        std::thread::Builder::new()
            .spawn(move || finish_load(&hub, &owner_queue, &queue, &request))
            .map_err(|error| CoreError::Invariant {
                context: format!("cannot start a model load: {error}"),
            })?;
        *loading = Some(ModelLoad {
            owner: target,
            request: asked.clone(),
            delivering: None,
        });
    }
    Ok(response(wire::assist_response::Kind::Status(
        wire::AssistStatus {
            state: wire::AssistModelState::Loading as i32,
            ..wire::AssistStatus::default()
        },
    )))
}

fn finish_load(
    hub: &Hub,
    owner_queue: &EventQueue,
    queue: &EventQueue,
    asked: &wire::AssistLoadRequest,
) {
    if queue.is_closed() {
        return;
    }
    let status = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if owner_queue.is_closed() {
            return wire::AssistStatus::default();
        }
        load_model(hub, asked).unwrap_or_else(|_| model_status(&hub.host(), &asked.model_path, ""))
    }))
    .unwrap_or_default();
    let ready = status.state() == wire::AssistModelState::Ready;
    queue.publish_when_ready(
        assist_event(0, 0, wire::assist_event::Kind::Loaded(status)),
        || {},
    );
    if ready && !queue.is_closed() && !owner_queue.is_closed() {
        let _warming = locked(&hub.warming);
        hub.warm_router();
    }
}

fn run_turn(handle: &Handle, asked: &wire::AssistSendRequest, running: &Running) -> Result<Reply> {
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    let slot = &running.slot;
    let mut state = locked(&slot.state);
    if running.cancel.is_cancelled() {
        return Ok(Reply::refused(
            wire::AssistRefusalReason::Cancelled,
            String::new(),
        ));
    }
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

    let Some(model) = handle.assist.engine() else {
        return Ok(Reply::refused(
            wire::AssistRefusalReason::ModelAbsent,
            String::new(),
        ));
    };

    let resolved_attachments = if asked.attachments.is_empty() {
        attach::ResolvedAttachments::default()
    } else {
        if attach::carries_image(&asked.attachments) && !model.has_vision() {
            return Ok(Reply::refused(
                wire::AssistRefusalReason::VisionAbsent,
                String::new(),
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
                return Ok(Reply::refused(reason, String::new()));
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
        .with_source(asked)
        .with_focus(&asked.focused_entity_id, &asked.visible_entity_ids)
        .with_working_sets(&prompt_state.working_sets);
    let engine = TurnEngine::compiled();
    let vision = resolved_attachments.vision_input();
    let ocr_lines = &resolved_attachments.ocr_lines;

    let mut read_apps: Vec<String> = Vec::new();
    let shape = asked
        .attachments
        .is_empty()
        .then(|| reply::shape(&text))
        .flatten();
    let outcome = if shape.is_some() {
        prompt_state.record_turn(&text, "");
        Ok(TurnOutcome::Answered {
            text: String::new(),
            cards: Vec::new(),
            ran: Ran::Told,
            chips: Vec::new(),
            guide: None,
            pending: None,
        })
    } else {
        engine.run_turn(
            model.as_ref(),
            &door,
            prompt_state,
            &text,
            ocr_lines,
            vision,
            &tz,
            running.cancel.clone(),
            &mut |event| match event {
                TurnEvent::Planned { app } => emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Activity(wire::AssistActivity {
                        app,
                        tool: String::new(),
                        planned: true,
                    }),
                ),
                TurnEvent::Activity { app, op } => {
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
                        wire::assist_event::Kind::Activity(wire::AssistActivity {
                            app,
                            tool: op,
                            planned: false,
                        }),
                    );
                }
                TurnEvent::Cards(_) => {}
                TurnEvent::Token(piece) => emit(
                    handle,
                    session_id,
                    turn_id,
                    wire::assist_event::Kind::Token(wire::AssistToken { text: piece }),
                ),
                TurnEvent::Pending(proposal) => {
                    let wire_pending =
                        card_of(handle, &tz, &proposal, locked(&door.pending).as_ref());
                    *locked(&slot.last_pending_wire) = Some(wire_pending.clone());
                    emit(
                        handle,
                        session_id,
                        turn_id,
                        wire::assist_event::Kind::Pending(wire_pending),
                    );
                }
            },
        )
    };

    match outcome {
        Ok(TurnOutcome::Answered {
            text: engine_text,
            cards,
            ran,
            chips,
            guide,
            pending,
        }) => {
            let answered = answer_of(
                handle,
                &tz,
                &text,
                engine_text,
                &cards,
                &ran,
                shape,
                &read_apps,
            );
            let answered_state = branch.as_mut().unwrap_or(&mut state);
            answered_state.replace_recent_reply(&answered.text);
            let pending = pending.map(|p| *p);
            if pending.is_none() {
                answered_state.pending_proposal = None;
            }
            let wire_pending = pending.as_ref().map(|prop| {
                let door_cached = locked(&door.pending);
                let slot_cached = locked(&slot.last_pending_wire);
                card_of(
                    handle,
                    &tz,
                    prop,
                    door_cached.as_ref().or(slot_cached.as_ref()),
                )
            });
            let parked = wire_pending.is_some();
            let checkpoint = answered_state.to_checkpoint();
            let scope = answered_state.scope_app.clone();
            let refs = store::refs_of(&asked.attachments, Some(&resolved_attachments));
            let thread = locked(&slot.thread).clone();
            let said = store::Said {
                outcome: if parked { "proposed" } else { "answered" },
                text: answered.text.clone(),
                refusal: None,
                notice: None,
                reply: answered.reply.clone(),
                items: answered.items.clone(),
            };
            let saved = store::save(
                handle,
                &store::Turned {
                    key: &format!("thread.save_turn:{session_id}:{turn_id}"),
                    thread: thread.as_deref(),
                    revise_last: branch.is_some(),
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
                    return Ok(Reply::refused(
                        wire::AssistRefusalReason::Unspecified,
                        String::new(),
                    ));
                }
                *state = new_state;
            }
            *locked(&slot.last_pending_wire) = wire_pending.clone();
            *locked(&slot.last_chips) = chips.clone();
            *locked(&slot.last_attachments) = refs;
            slot.last_saved.store(saved.is_some(), Ordering::SeqCst);
            if let Some(s) = &saved {
                bind_saved_proposal(&mut state, s, &answered.text);
                slot.last_ordinal
                    .store(s.assistant_ordinal, Ordering::SeqCst);
                *locked(&slot.thread) = Some(s.thread_id.clone());
            }
            let wire_answer = wire::AssistAnswer {
                text: answered.text,
                cards: answered.items.iter().map(item_to_wire).collect(),
                notices: Vec::new(),
                pending: wire_pending,
                chips: chips.iter().map(chip_to_wire).collect(),
                guide: guide.as_ref().map(guide_to_wire),
                reply: answered
                    .reply
                    .as_ref()
                    .map(reply::Reply::write)
                    .unwrap_or_default(),
            };
            Ok(Reply {
                outcome: wire::assist_sent::Outcome::Answered(Box::new(wire_answer)),
                saved,
            })
        }
        Ok(TurnOutcome::Refused { reason, detail }) => {
            let wire_reason = match reason.as_str() {
                "unparsable" | "parse_error" | "ast_guard" => wire::AssistRefusalReason::Unparsable,
                "query_failed" => wire::AssistRefusalReason::QueryFailed,
                "grounding_failed" => wire::AssistRefusalReason::Unspecified,
                _ => wire::AssistRefusalReason::NoToolFits,
            };
            Ok(Reply::refused(wire_reason, detail))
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
            Ok(Reply::refused(reason, detail))
        }
    }
}

struct Answered {
    text: String,
    reply: Option<reply::Reply>,
    items: Vec<reply::Item>,
}

#[allow(clippy::too_many_arguments)]
fn answer_of(
    handle: &Handle,
    tz: &str,
    question: &str,
    text: String,
    cards: &[centraid_assist::result::Card],
    ran: &Ran,
    shape: Option<(reply::Cannot, Option<&'static str>)>,
    apps: &[String],
) -> Answered {
    let plain = |text: String, reply: Option<reply::Reply>| Answered {
        text,
        reply,
        items: Vec::new(),
    };
    let with_cards = |text: String, reply: Option<reply::Reply>| Answered {
        text,
        reply,
        items: cards
            .iter()
            .map(|c| reply::Item {
                kind: c.entity.clone(),
                id: c.id.clone(),
                qualifier: c.qualifier.clone(),
            })
            .filter(store::is_entity_backed_item)
            .collect(),
    };
    if let Some((what, metric)) = shape {
        let reply = reply::Reply::Cannot {
            what,
            metric: metric.map(str::to_owned),
        };
        let text = said(handle, tz, |_, cx| {
            Some(reply::cannot_words(cx, what, metric))
        });
        return plain(text.unwrap_or_default(), Some(reply));
    }
    match ran {
        Ran::Told => with_cards(text, None),
        Ran::Talked { attached: true } => with_cards(text, Some(reply::Reply::Attached)),
        Ran::Talked { attached: false } => with_cards(text, Some(reply::Reply::Talk)),
        Ran::Read {
            set,
            reduced,
            shared_name,
        } => said(handle, tz, |conn, cx| {
            let (reply, items) = reply::plan::plan(
                conn,
                cx,
                &reply::plan::Read {
                    question,
                    set,
                    reduced: reduced.as_ref(),
                    shared_name: shared_name.as_deref(),
                    summary: &text,
                    apps,
                },
            )?;
            Some(Answered {
                text: reply::sentence(conn, cx, &reply, &items),
                reply: Some(reply),
                items,
            })
        })
        .unwrap_or_else(|| with_cards(text, None)),
    }
}

fn card_of(
    handle: &Handle,
    tz: &str,
    proposal: &centraid_assist::state::Proposal,
    cached: Option<&wire::AssistPending>,
) -> wire::AssistPending {
    let mut pending = door::proposal_to_wire(proposal, cached);
    pending.fields = said(handle, tz, |conn, cx| {
        Some(reply::card::fields(&mut reply::On(conn), cx, proposal))
    })
    .unwrap_or_default();
    pending
}

fn said<T>(
    handle: &Handle,
    tz: &str,
    with: impl FnOnce(&centraid_vault::rusqlite::Connection, &reply::Context) -> Option<T>,
) -> Option<T> {
    let twelve = handle.hour_cycle_12();
    let imperial = handle
        .device()
        .ok()
        .and_then(|device| device.get("settings.units").ok()?)
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|units| units["value"] == "imperial");
    handle
        .with_vault(|vault| {
            let cx = reply::Context::new(tz, vault.clock().now_ms(), twelve, imperial);
            Ok(vault.read(|conn| Ok(cx.as_ref().and_then(|cx| with(conn, cx))))?)
        })
        .ok()
        .flatten()
}

/// 0-ms Rust execution of `AssistChipTapRequest` (Proposal pill edits or quick-tap chips) without
/// touching the LLM.
fn chip_tap(handle: &Handle, asked: &wire::AssistChipTapRequest) -> Result<wire::AssistResponse> {
    let (session_id, turn_id) = (asked.session_id, asked.turn_id);
    let Some(running) = handle.assist.reserve(session_id)? else {
        return Ok(refusal_response(
            handle,
            session_id,
            turn_id,
            wire::AssistRefusalReason::Busy,
            String::new(),
        ));
    };
    let slot = Arc::clone(&running.slot);
    let tz = if asked.tz.is_empty() {
        locked(&slot.last_tz).clone()
    } else {
        asked.tz.clone()
    };

    let mut state = locked(&slot.state);
    let door = handle.assist_door().with_working_sets(&state.working_sets);

    let is_field_edit = !asked.field_name.is_empty();
    let (outcome, tap_key) = if is_field_edit {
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
        )
    } else {
        let chip = locked(&slot.last_chips)
            .iter()
            .find(|c| c.id == asked.chip_id)
            .cloned()
            .ok_or_else(|| invalid(format!("unknown chip `{}`", asked.chip_id)))?;
        let outcome =
            TurnEngine::compiled().handle_chip_tap(&chip, &door, &mut state, &tz, &mut |_| {});
        (outcome, format!("chip:{}", chip.id))
    };

    let TurnOutcome::Answered {
        text,
        cards,
        ran,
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
        ));
    };
    *locked(&slot.last_chips) = chips.clone();
    let pending = pending
        .as_deref()
        .map(|proposal| card_of(handle, &tz, proposal, locked(&door.pending).as_ref()));
    *locked(&slot.last_pending_wire) = pending.clone();
    if let Some(verified) = &pending {
        emit(
            handle,
            session_id,
            turn_id,
            wire::assist_event::Kind::Pending(verified.clone()),
        );
    }
    let question = state
        .recent_turns
        .last()
        .map(|t| t.user.as_str())
        .unwrap_or_default()
        .to_owned();
    let answered = if pending.is_none() && matches!(ran, Ran::Read { .. }) {
        answer_of(handle, &tz, &question, text, &cards, &ran, None, &[])
    } else {
        Answered {
            text,
            reply: None,
            items: Vec::new(),
        }
    };
    if slot.last_saved.load(Ordering::SeqCst)
        && let Some(thread) = locked(&slot.thread).clone()
        && let Some(question) = state.recent_turns.last().map(|t| t.user.as_str())
    {
        let checkpoint = state.to_checkpoint();
        let refs = locked(&slot.last_attachments);
        let said = store::Said {
            outcome: if pending.is_some() {
                "proposed"
            } else {
                "answered"
            },
            text: answered.text.clone(),
            refusal: None,
            notice: None,
            reply: answered.reply.clone(),
            items: answered.items.clone(),
        };
        let saved = store::save(
            handle,
            &store::Turned {
                key: &format!("thread.save_turn:{session_id}:{turn_id}:{tap_key}"),
                thread: Some(&thread),
                revise_last: true,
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
                bind_saved_proposal(&mut state, saved, &answered.text);
            }
        }
        slot.last_saved.store(saved.is_some(), Ordering::SeqCst);
    }
    let wire_answer = wire::AssistAnswer {
        text: answered.text,
        cards: answered.items.iter().map(item_to_wire).collect(),
        pending,
        chips: chips.iter().map(chip_to_wire).collect(),
        guide: guide.as_ref().map(guide_to_wire),
        reply: answered
            .reply
            .as_ref()
            .map(reply::Reply::write)
            .unwrap_or_default(),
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
    let running = handle
        .assist
        .reserve(asked.session_id)?
        .ok_or_else(|| invalid("a turn is still running in that chat"))?;
    let slot = &running.slot;
    let (proposal, working_sets) = {
        let state = locked(&slot.state);
        let prop = match state.pending_proposal.as_ref() {
            Some(prop) if prop.id == asked.pending_id => state.pending_proposal.clone(),
            _ => None,
        };
        (prop, state.working_sets.clone())
    };
    let Some(mut proposal) = proposal else {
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
    if !reply::change::without(&mut proposal, &asked.left_out) {
        return Err(invalid("those steps cannot be left out"));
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
    let (wire_outcome, word, told) = match committed.outcome {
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
            drop(state);
            let made = settled_steps(&proposal, &committed.undo);
            let steps: Vec<_> = proposal
                .calls
                .iter()
                .zip(&made)
                .map(|(call, (verb, _))| {
                    let (_, _, command) = door::resolve_op(&call.op);
                    let kind = command.split('.').next().unwrap_or_default();
                    reply::change::Step::made(call, verb, kind)
                })
                .collect();
            let first = made.first().and_then(|(_, id)| id.as_deref());
            let told = said(handle, &tz, |conn, cx| {
                Some(reply::change::did(&mut reply::On(conn), cx, &steps, first))
            })
            .unwrap_or_else(|| reply::change::Settled::plain(line));
            (wire::AssistSettleOutcome::Applied, Some("applied"), told)
        }
        CommitOutcome::Stale { line } => {
            let told = said(handle, &tz, |conn, _| {
                Some(reply::change::stale(&mut reply::On(conn), &proposal.calls))
            })
            .unwrap_or_else(|| reply::change::Settled::plain(line));
            (wire::AssistSettleOutcome::Stale, Some("stale"), told)
        }
        CommitOutcome::Refused { line } => (
            wire::AssistSettleOutcome::Refused,
            Some("failed"),
            reply::change::Settled::plain(line),
        ),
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
                text: &told.kept,
                steps: if word == "applied" { &steps } else { &[] },
            },
            &locked(&slot.state).to_checkpoint(),
            slot.last_ordinal.load(Ordering::SeqCst),
        );
    }

    Ok(settled_response(
        &asked.pending_id,
        wire_outcome,
        told.said,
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
    let running = handle
        .assist
        .reserve(asked.session_id)?
        .ok_or_else(|| invalid("a turn is still running in that chat"))?;
    let slot = &running.slot;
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
    use centraid_assist::exec::ActCall;
    use centraid_assist::model::{GenerateOutput, GenerateRequest, Model, ModelLoader};
    use centraid_assist::state::{Proposal, ProposalField, ProposalOption};
    use centraid_assist::turn::VaultDoor;
    use std::time::Duration;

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
    fn a_stall_combines_only_adjacent_fragments_from_one_turn() {
        let queue = EventQueue::new();
        for _ in 0..crate::events::EVENT_QUEUE_CAP {
            assert!(queue.push(wire::Event::default()));
        }
        let token = |session, turn, text: &str| {
            assist_event(
                session,
                turn,
                wire::assist_event::Kind::Token(wire::AssistToken {
                    text: text.to_owned(),
                }),
            )
        };
        for _ in 0..=crate::events::EVENT_QUEUE_CAP {
            queue.respond(token(1, 1, "a"));
        }
        queue.respond(token(2, 1, "b"));
        queue.respond(token(2, 2, "c"));
        queue.close();
        let mut emitted = Vec::new();
        loop {
            match queue.next(Duration::ZERO) {
                crate::events::Next::Closed => break,
                crate::events::Next::Event(event) => {
                    if matches!(event.kind, Some(wire::event::Kind::Assist(_))) {
                        emitted.push(event);
                    }
                }
                other => panic!("unexpected event queue state {other:?}"),
            }
        }
        assert_eq!(
            emitted,
            [
                token(1, 1, &"a".repeat(crate::events::EVENT_QUEUE_CAP + 1)),
                token(2, 1, "b"),
                token(2, 2, "c"),
            ]
        );
    }

    #[test]
    fn a_full_chat_hub_admits_another_session_only_after_a_turn_finishes() {
        let hub = Hub::new();
        let start = || hub.start_with(SessionState::default(), None, Vec::new(), None);
        let mut running = Vec::new();
        for _ in 0..MAX_SESSIONS {
            let id = start().expect("session available");
            running.push(hub.reserve(id).expect("known session").expect("idle"));
        }
        assert!(start().is_err());
        drop(running.pop());
        let id = start().expect("one session is now idle");
        assert!(hub.reserve(id).expect("known session").is_some());
        assert_eq!(locked(&hub.sessions).slots.len(), MAX_SESSIONS);
    }

    #[test]
    fn detached_loads_share_one_completion_during_a_queue_stall() {
        let (_dir, handle) = open_test_core();
        let queue = handle.events();
        for _ in queue.depth()..crate::events::EVENT_QUEUE_CAP {
            assert!(queue.push(wire::Event::default()));
        }
        let mut request = wire::AssistLoadRequest {
            detach: true,
            ..Default::default()
        };
        let started = load_detached(&handle, &request).expect("admitted");
        queue.wait_for_stall();
        assert_eq!(
            load_detached(&handle, &request).expect("same load"),
            started
        );
        request.model_path = "different".to_owned();
        assert!(load_detached(&handle, &request).is_err());

        loop {
            let event = handle
                .next_event(Duration::from_secs(10))
                .expect("queue open")
                .expect("loaded");
            if let Some(wire::event::Kind::Assist(event)) = event.kind {
                let Some(wire::assist_event::Kind::Loaded(status)) = event.kind else {
                    panic!("expected a model status");
                };
                assert_eq!(status.state(), wire::AssistModelState::Absent);
                break;
            }
        }
        assert!(locked(&handle.assist.loading).is_none());
        for _ in queue.depth()..crate::events::EVENT_QUEUE_CAP {
            assert!(queue.push(wire::Event::default()));
        }
        load_detached(&handle, &request).expect("next load");
        queue.wait_for_stall();
        handle.close();
        assert!(locked(&handle.assist.loading).is_none());
        assert!(matches!(
            load_detached(&handle, &request),
            Err(CoreError::Closed)
        ));
    }

    #[test]
    fn a_detached_send_can_be_stopped_before_the_worker_reads_its_session() {
        let (_dir, handle) = open_test_core();
        let session_id = handle
            .assist
            .start_with(SessionState::default(), None, Vec::new(), None)
            .expect("session");
        let slot = handle.assist.slot(session_id).expect("a live session");
        let paused = locked(&slot.state);
        let asked = wire::AssistSendRequest {
            session_id,
            turn_id: 1,
            detach: true,
            text: "hello".to_owned(),
            ..Default::default()
        };
        send(&handle, &asked).expect("send accepted");
        assert!(handle.assist.turn_running());
        answer(
            &handle,
            &wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Cancel(
                    wire::AssistCancelRequest { session_id },
                )),
            },
        )
        .expect("stop accepted");
        drop(paused);
        loop {
            let event = handle
                .next_event(Duration::from_secs(10))
                .expect("queue open")
                .expect("terminal event");
            if let Some(wire::event::Kind::Assist(event)) = event.kind {
                assert_eq!(event.turn_id, asked.turn_id);
                let Some(wire::assist_event::Kind::Failed(refusal)) = event.kind else {
                    panic!("expected a cancellation");
                };
                assert_eq!(refusal.reason(), wire::AssistRefusalReason::Cancelled);
                break;
            }
        }
        assert!(!handle.assist.turn_running());
    }

    #[test]
    fn locker_is_rejected_as_session_scope() {
        assert!(scope_of("locker").is_err());
        assert_eq!(scope_of("").unwrap(), None);
        assert_eq!(scope_of("reminders").unwrap().as_deref(), Some("reminders"));
        assert!(scope_of("agenda").is_err());
    }

    #[test]
    fn a_change_with_a_missing_detail_waits_until_a_tap_fills_it() {
        let (_dir, handle) = open_test_core();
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
                        left_out: Vec::new(),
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
                        left_out: Vec::new(),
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
        use centraid_assist::exec::{Handle as IrHandle, ReadPlan, build_proposal_fields};
        use centraid_assist::ground::AmbiguousGroup;
        use centraid_assist::state::EntityHandle;
        use centraid_assist::turn::VaultDoor;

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
                &ReadPlan {
                    kind: "task".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters: BTreeMap::new(),
                    aggregate: None,
                    page: Some(0),
                    ..Default::default()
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
                        left_out: Vec::new(),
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
                    clarify_prob: None,
                    tokens_generated: 4,
                })
            }
        }

        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let ev = vec![ActCall {
            op: "event.add".to_owned(),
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
            op: "note.add".to_owned(),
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
                        "note",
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

    #[test]
    fn grouped_event_counts_and_money_currency_queries_run_end_to_end() {
        use centraid_assist::model::{
            CancelFlag, GenerateOutput, GenerateRequest, Model, ModelError,
        };

        struct ScriptedIr(String);
        impl Model for ScriptedIr {
            fn has_vision(&self) -> bool {
                false
            }
            fn has_adapter(&self) -> bool {
                true
            }
            fn generate(
                &self,
                _req: &GenerateRequest,
                _: &mut dyn FnMut(&str),
            ) -> std::result::Result<GenerateOutput, ModelError> {
                Ok(GenerateOutput {
                    text: self.0.clone(),
                    decision_prob: Some(1.0),
                    clarify_prob: None,
                    tokens_generated: 4,
                })
            }
        }

        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        for (title, starts, ends) in [
            ("Event A", "2024-05-10T09:00", "2024-05-10T10:00"),
            ("Event B", "2024-05-10T11:00", "2024-05-10T12:00"),
            ("Event C", "2024-05-11T09:00", "2024-05-11T10:00"),
        ] {
            let calls = vec![ActCall {
                op: "event.add".to_owned(),
                slots: BTreeMap::from([
                    ("title".to_owned(), SlotValue::Text(title.to_owned())),
                    ("starts".to_owned(), SlotValue::Text(starts.to_owned())),
                    ("ends".to_owned(), SlotValue::Text(ends.to_owned())),
                ]),
            }];
            let p = door.dry_run_savepoint(&calls, "UTC").unwrap();
            door.commit_pending(&p.proposal, "UTC").unwrap();
        }
        let hdfc = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC", "type": "checking", "currency": "INR" }),
                "seed-hdfc",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": hdfc,
                    "amount": "500.00", "flow": "out",
                    "posted_on": "2026-12-18",
                    "title": "Coffee House"
                }),
                "seed-coffee-txn",
            )
            .unwrap();

        let engine = TurnEngine::compiled();

        let grouped_out = engine
            .run_turn(
                &ScriptedIr(format!(
                    "{} GROUP BY day",
                    centraid_domain::chat_dialect::select_cols("day, count(*)", "event")
                )),
                &door,
                &mut SessionState::default(),
                "which day has the most events",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        match grouped_out {
            TurnOutcome::Answered { text, .. } => {
                let event_lines: Vec<&str> = text.lines().filter(|l| l.contains(": ")).collect();
                assert_eq!(event_lines.len(), 2, "{text}");
                assert!(
                    event_lines[0].contains("Fri 10 May 2024: 2 events"),
                    "{text}"
                );
                assert!(
                    event_lines[1].contains("Sat 11 May 2024: 1 event"),
                    "{text}"
                );
            }
            other => panic!("unexpected: {other:?}"),
        }

        let bare_over_out = engine
            .run_turn(
                &ScriptedIr(centraid_domain::chat_dialect::select_where(
                    "*",
                    "txn",
                    "amount > 200",
                )),
                &door,
                &mut SessionState::default(),
                "show transactions over 200",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        match bare_over_out {
            TurnOutcome::Answered { text, cards, .. } => {
                assert_eq!(cards.len(), 1, "{text}");
                assert_eq!(cards[0].title, "Coffee House");
            }
            other => panic!("unexpected: {other:?}"),
        }

        let usd_over_out = engine
            .run_turn(
                &ScriptedIr(centraid_domain::chat_dialect::select_where(
                    "*",
                    "txn",
                    "amount > '200 USD'",
                )),
                &door,
                &mut SessionState::default(),
                "show transactions over 200 dollars",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        match usd_over_out {
            TurnOutcome::Answered { text, cards, .. } => {
                assert!(cards.is_empty(), "{cards:?}");
                assert!(
                    text.contains("Nothing in your vault answers that."),
                    "{text}"
                );
            }
            other => panic!("unexpected: {other:?}"),
        }

        let usd_write_out = engine
            .run_turn(
                &ScriptedIr(
                    "do(txn.add(title='Lunch', amount=18, flow='out', posted_on=at('today')))"
                        .to_owned(),
                ),
                &door,
                &mut SessionState::default(),
                "log 18 dollars for lunch today",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        match usd_write_out {
            TurnOutcome::Answered { text, pending, .. } => {
                assert!(pending.is_none(), "must refuse USD write on INR-only vault");
                assert!(text.contains("INR") && text.contains("USD"), "{text}");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    type Warmed = Vec<(String, LoraMode)>;

    #[derive(Default)]
    struct Recorder {
        warmed: Mutex<Warmed>,
        chat_prefixes: Mutex<Vec<String>>,
        on_warm: Mutex<Option<Box<dyn Fn() + Send>>>,
        cancelled: Mutex<Vec<bool>>,
    }

    impl Model for Recorder {
        fn generate(
            &self,
            request: &GenerateRequest,
            on_token: &mut dyn FnMut(&str),
        ) -> std::result::Result<GenerateOutput, ModelError> {
            if request.gbnf_grammar.is_none() {
                locked(&self.chat_prefixes).push(request.static_prefix.clone());
            }
            on_token("CHAT()");
            Ok(GenerateOutput {
                text: "CHAT()".to_owned(),
                decision_prob: Some(1.0),
                clarify_prob: None,
                tokens_generated: 1,
            })
        }

        fn warm_prefix(&self, prefix: &str, mode: LoraMode, cancel: &CancelFlag) {
            locked(&self.warmed).push((prefix.to_owned(), mode));
            if let Some(during) = locked(&self.on_warm).as_ref() {
                during();
            }
            locked(&self.cancelled).push(cancel.is_cancelled());
        }

        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }
    }

    struct Records(Arc<Recorder>);

    impl ModelLoader for Records {
        fn load(&self, _: &BundlePaths) -> std::result::Result<EngineHandle, ModelError> {
            Ok(Arc::clone(&self.0) as EngineHandle)
        }
    }

    fn recording(hub: &Hub) -> Arc<Recorder> {
        let model = Arc::new(Recorder::default());
        let host = Arc::new(ModelHost::new(Box::new(Records(Arc::clone(&model)))));
        host.load(BundlePaths {
            base_path: PathBuf::from("base"),
            mmproj_path: None,
            adapter_path: None,
            kv_cache_dir: None,
        })
        .expect("the stand-in loads");
        hub.use_host(host);
        model
    }

    #[test]
    fn warm_up_ends_on_the_router_prefix_and_yields_to_a_turn() {
        let hub = Hub::new();
        let model = recording(&hub);
        hub.warm_router();
        let router = centraid_assist::state::static_system_prefix().to_owned();
        let open = centraid_assist::prompt::OPEN_CHAT_PREFIX.to_owned();
        assert_eq!(
            *locked(&model.warmed),
            [
                (router.clone(), LoraMode::On),
                (open, LoraMode::Off),
                (router, LoraMode::On),
            ]
        );

        locked(&model.warmed).clear();
        let session = hub
            .start_with(SessionState::default(), None, Vec::new(), None)
            .expect("a chat starts");
        let _running = hub.reserve(session).expect("the chat is free");
        hub.warm_router();
        assert!(locked(&model.warmed).is_empty());
    }

    #[test]
    fn an_unload_or_a_close_cancels_the_warm_up() {
        for close in [false, true] {
            let hub = Arc::new(Hub::new());
            let model = recording(&hub);
            let weak = Arc::downgrade(&hub);
            *locked(&model.on_warm) = Some(Box::new(move || {
                let hub = weak.upgrade().expect("the hub lives");
                if close {
                    hub.cancel_all();
                } else {
                    hub.cancel_warm();
                }
            }));
            hub.warm_router();
            assert_eq!(locked(&model.warmed).len(), 1);
            assert_eq!(*locked(&model.cancelled), [true]);
        }

        let (_dir, handle) = open_test_core();
        let model = recording(handle.assist());
        let flag = CancelFlag::new();
        *locked(&handle.assist().warm_cancel) = Some(flag.clone());
        let unload = wire::AssistRequest {
            kind: Some(wire::assist_request::Kind::Unload(
                wire::AssistUnloadRequest {},
            )),
        };
        answer(&handle, &unload).expect("unloads");
        assert!(flag.is_cancelled());
        assert!(handle.assist().host().engine().is_none());
        assert!(locked(&model.warmed).is_empty());
    }

    #[test]
    fn general_chat_reads_the_prefix_that_warm_up_evaluates() {
        let (_dir, handle) = open_test_core();
        let model = recording(handle.assist());
        let ask = |kind| {
            answer(&handle, &wire::AssistRequest { kind: Some(kind) })
                .expect("answers")
                .kind
        };
        let Some(wire::assist_response::Kind::Started(started)) = ask(
            wire::assist_request::Kind::Start(wire::AssistStartRequest::default()),
        ) else {
            panic!("no chat started");
        };
        ask(wire::assist_request::Kind::Send(wire::AssistSendRequest {
            session_id: started.session_id,
            turn_id: 1,
            text: "Explain compound interest simply.".to_owned(),
            tz: "UTC".to_owned(),
            ..wire::AssistSendRequest::default()
        }));
        assert_eq!(
            *locked(&model.chat_prefixes),
            [centraid_assist::prompt::OPEN_CHAT_PREFIX.to_owned()]
        );
    }

    #[test]
    fn a_phone_that_cannot_run_the_engine_is_offered_nothing() {
        let (dir, handle) = open_test_core();
        handle
            .assist()
            .use_host(Arc::new(ModelHost::unsupported_phone()));
        for intent in [
            wire::AssistIntent::Status,
            wire::AssistIntent::Download,
            wire::AssistIntent::Update,
        ] {
            let request = wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
                    models_dir: dir.path().join("models").to_string_lossy().into_owned(),
                    facts: Some(wire::AssistFacts {
                        network: wire::AssistNetwork::Wifi as i32,
                        free_bytes: 64 << 30,
                        memory_bytes: 8 << 30,
                    }),
                    intent: intent as i32,
                    mobile_data: wire::AssistMobileData::Allow as i32,
                })),
            };
            let Some(wire::assist_response::Kind::Plan(plan)) =
                answer(&handle, &request).expect("plans").kind
            else {
                panic!("no plan");
            };
            assert_eq!(plan.refusal(), wire::AssistPlanRefusal::UnsupportedPhone);
            assert_eq!(plan.stand(), wire::AssistStand::NeedsModel);
            assert_eq!((plan.offer_bytes, plan.fetch.len()), (0, 0));
        }
    }
}
