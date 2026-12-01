//! CHAT'S LIVE HALF (#1217): the model's lifecycle from the phone's facts, the transfer the shell
//! runs, and the turns that stream in through `Event.assist` until the vault holds them.

use centraid_api_proto::core_v1 as wire;
use serde_json::Value as Json;

use super::blocks;
use super::chat::{
    app_from_route, app_of_kind, assist_route_to_room_key, chat_item, finished_which_for_file,
    format_bytes, scope_words,
};
use super::door::Door;
use super::field::Fields;
use super::screen::{Event, Input, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, chat as words, fill};

const EN: Locale = Locale::En;
pub(super) const DRAFT: &str = "chat_draft";
const DRAFT_MAX_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Load {
    Unknown,
    Loading,
    Ready,
    NoEngine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum End {
    Streaming,
    Answered,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ChangeState {
    Proposed,
    Done,
    NotDone(String),
    Dismissed,
}

#[derive(Clone, Debug)]
struct Change {
    pending: wire::AssistPending,
    state: ChangeState,
    undo: Vec<wire::AssistUndo>,
    undone: Vec<bool>,
    lost: Vec<bool>,
}

#[derive(Clone, Debug)]
struct LiveTurn {
    turn_id: u64,
    question: String,
    attachments: Vec<wire::AssistAttachment>,
    text: String,
    activity: String,
    end: End,
    answer: Option<wire::AssistAnswer>,
    cards: Vec<wire::AssistCard>,
    change: Option<Change>,
}

#[derive(Clone, Debug)]
struct Picked {
    label: String,
    path: String,
    media_type: String,
    ocr_lines: Vec<String>,
}

/// Which earlier question an Edit or a Try again replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Last {
    Live(u64),
    Vault,
}

#[derive(Default)]
pub(super) struct AssistChatState {
    models_dir: String,
    plan: Option<wire::AssistPlan>,
    load: Option<Load>,
    queue: Vec<wire::AssistFile>,
    active_file: Option<wire::AssistFile>,
    total_bytes: u64,
    done_bytes: u64,
    download_gen: u64,
    paused: bool,
    ask_cellular: bool,
    photo_offer: bool,
    deletes: Vec<String>,
    session_id: Option<u64>,
    next_turn_id: u64,
    live_turns: Vec<LiveTurn>,
    editing: Option<Last>,
    too_long: bool,
    picked: Option<Picked>,
    suggestions: Option<Vec<String>>,
    /// Stored messages an Edit or a Try again replaced: the live turn now stands for them.
    pub(super) hidden_vault: usize,
    pub(super) thread_id: Option<String>,
}

fn assist_call(
    door: &dyn Door,
    kind: wire::assist_request::Kind,
) -> Option<wire::assist_response::Kind> {
    let req = wire::Request {
        kind: Some(wire::request::Kind::Assist(wire::AssistRequest { kind: Some(kind) })),
    };
    match door.call(&req).ok()?.kind {
        Some(wire::response::Kind::Assist(resp)) => resp.kind,
        _ => None,
    }
}

fn action(sel: &mut Sel, id: &str, label: &str, handler: Handler) -> wire::RoomAction {
    wire::RoomAction {
        selector_id: sel.on(id.to_owned(), handler),
        label: label.to_owned(),
        enabled: true,
        ..wire::RoomAction::default()
    }
}

fn tag(sel: &mut Sel, id: &str, label: &str, tag: String) -> wire::RoomAction {
    action(sel, id, label, Handler::Tag(tag))
}

fn tz(door: &dyn Door) -> String {
    door.time_zone()
        .map(|tz| tz.name().to_owned())
        .unwrap_or_default()
}

fn facts_of(door: &dyn Door) -> Option<(wire::AssistFacts, String)> {
    door.device_facts()
        .map(|f| (f.facts.unwrap_or_default(), f.models_dir))
}

fn kind_word(kind: &str) -> String {
    match kind {
        "task" => "reminder".to_owned(),
        other => crate::strings::enum_words(other).to_lowercase(),
    }
}

fn value_json(value: &wire::Value) -> Json {
    use wire::value::Kind as V;
    match &value.kind {
        Some(V::Text(s)) => Json::String(s.clone()),
        Some(V::Integer(n)) => Json::from(*n),
        Some(V::Real(r)) => serde_json::Number::from_f64(*r).map_or(Json::Null, Json::Number),
        _ => Json::Null,
    }
}

impl AssistChatState {
    pub(super) fn is_ready(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| p.mock) || self.load == Some(Load::Ready)
    }

    fn streaming(&self) -> bool {
        self.live_turns.iter().any(|t| t.end == End::Streaming)
    }

    fn refresh_plan(
        &mut self,
        door: &dyn Door,
        intent: wire::AssistIntent,
        mobile_data: wire::AssistMobileData,
    ) -> Option<wire::AssistPlan> {
        let (facts, models_dir) = facts_of(door)?;
        self.models_dir = models_dir;
        let resp = assist_call(
            door,
            wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
                models_dir: self.models_dir.clone(),
                facts: Some(facts),
                intent: intent as i32,
                mobile_data: mobile_data as i32,
            }),
        );
        let Some(wire::assist_response::Kind::Plan(plan)) = resp else {
            return None;
        };
        self.adopt(door, plan.clone());
        Some(plan)
    }

    /// Take a plan as where things stand: note what it deletes and load what it names.
    fn adopt(&mut self, door: &dyn Door, plan: wire::AssistPlan) {
        for name in &plan.delete {
            if !self.deletes.contains(name) {
                self.deletes.push(name.clone());
            }
        }
        let ready_stand = matches!(
            plan.stand(),
            wire::AssistStand::UseCurrent | wire::AssistStand::UsePrevious
        );
        if !plan.mock && ready_stand && !plan.load_path.is_empty() && self.load.is_none() {
            self.start_load(door, &plan.load_path);
        }
        self.plan = Some(plan);
    }

    fn start_load(&mut self, door: &dyn Door, model_path: &str) {
        let status = assist_call(
            door,
            wire::assist_request::Kind::Status(wire::AssistStatusRequest {
                model_path: model_path.to_owned(),
                projector_path: String::new(),
            }),
        );
        let state = match status {
            Some(wire::assist_response::Kind::Status(s)) => s.state(),
            _ => wire::AssistModelState::Unspecified,
        };
        self.load = Some(match state {
            wire::AssistModelState::Ready => Load::Ready,
            wire::AssistModelState::NoEngine => Load::NoEngine,
            _ => {
                let _ = assist_call(
                    door,
                    wire::assist_request::Kind::Load(wire::AssistLoadRequest {
                        model_path: model_path.to_owned(),
                        detach: true,
                        ..wire::AssistLoadRequest::default()
                    }),
                );
                Load::Loading
            }
        });
    }

    /// Plan once the phone has said where the files live; again when an answer said no model.
    pub(super) fn prepare(&mut self, door: &dyn Door) {
        if self.plan.is_none() && self.active_file.is_none() {
            let _ = self.refresh_plan(
                door,
                wire::AssistIntent::Status,
                wire::AssistMobileData::Keep,
            );
        }
    }

    pub(super) fn suggestions(&mut self, door: &dyn Door, scope: Option<&str>) -> &[String] {
        if self.suggestions.is_none() {
            let prompts = match assist_call(
                door,
                wire::assist_request::Kind::Suggest(wire::AssistSuggestRequest {
                    app: scope.unwrap_or_default().to_owned(),
                    tz: tz(door),
                }),
            ) {
                Some(wire::assist_response::Kind::Suggestions(s)) => s.prompts,
                _ => Vec::new(),
            };
            self.suggestions = Some(prompts);
        }
        self.suggestions.as_deref().unwrap_or_default()
    }

    fn phase(&self, door: &dyn Door) -> Option<wire::RoomChatPhase> {
        use wire::RoomChatPhase as P;
        if self.active_file.is_some() {
            if self.paused {
                return Some(P::Paused);
            }
            let waiting = self
                .active_file
                .as_ref()
                .and_then(|f| door.download_progress(&f.file_name))
                .is_some_and(|p| p.waiting_for_wifi);
            return Some(if waiting { P::WaitingWifi } else { P::Downloading });
        }
        let Some(plan) = &self.plan else {
            return Some(P::Checking);
        };
        if plan.mock {
            return self.photo_offer.then_some(P::PhotoOffer);
        }
        match plan.refusal() {
            wire::AssistPlanRefusal::NoMemory => return Some(P::Unsupported),
            wire::AssistPlanRefusal::NoSpace => return Some(P::LowStorage),
            _ => {}
        }
        if plan.stand() == wire::AssistStand::NeedsModel {
            return Some(if self.ask_cellular {
                P::AskMobileData
            } else if plan.update_needed {
                P::UpdateNeeded
            } else {
                P::Offer
            });
        }
        match self.load {
            Some(Load::Ready) => self.photo_offer.then_some(P::PhotoOffer),
            Some(Load::NoEngine) => Some(P::Unsupported),
            _ => Some(P::Loading),
        }
    }

    fn progress(&self, door: &dyn Door) -> wire::RoomChatProgress {
        let running = self
            .active_file
            .as_ref()
            .and_then(|f| door.download_progress(&f.file_name))
            .map_or(0, |p| p.done_bytes);
        let done = self.done_bytes.saturating_add(running).min(self.total_bytes);
        let total = self.total_bytes.max(1);
        let fraction_milli = u32::try_from(done.saturating_mul(1000) / total).unwrap_or(1000);
        let label_key = if self.phase(door) == Some(wire::RoomChatPhase::WaitingWifi) {
            words::waiting_progress(EN)
        } else {
            words::downloading_progress(EN)
        };
        wire::RoomChatProgress {
            done_bytes: done,
            total_bytes: self.total_bytes,
            label: fill(
                &label_key,
                &[
                    ("done", &format_bytes(done)),
                    ("total", &format_bytes(self.total_bytes)),
                ],
            ),
            percent_label: fill(
                &words::downloading_percent(EN),
                &[("percent", &(fraction_milli / 10).to_string())],
            ),
            fraction_milli,
        }
    }

    /// The lifecycle block, or `None` once the chat can answer.
    pub(super) fn setup(&self, sel: &mut Sel, door: &dyn Door) -> Option<wire::RoomChatSetup> {
        use wire::RoomChatPhase as P;
        let phase = self.phase(door)?;
        let size = format_bytes(self.plan.as_ref().map_or(0, |p| p.offer_bytes));
        let wifi = |sel: &mut Sel| {
            tag(
                sel,
                "assist/download",
                &words::download_wifi(EN),
                "chat:plan:download".to_owned(),
            )
        };
        let mobile = |sel: &mut Sel| {
            tag(
                sel,
                "assist/mobile",
                &words::use_mobile_data(EN),
                "chat:plan:ask_cellular".to_owned(),
            )
        };
        let mut setup = wire::RoomChatSetup {
            phase: phase as i32,
            ..wire::RoomChatSetup::default()
        };
        match phase {
            P::Unspecified => return None,
            P::Checking => {
                setup.title = words::checking_title(EN);
                setup.body = words::checking_body(EN);
            }
            P::Loading => {
                setup.title = words::loading_title(EN);
            }
            P::Offer => {
                setup.title = words::offer_title(EN);
                setup.body = fill(&words::offer_body(EN), &[("size", &size)]);
                setup.actions = vec![wifi(sel), mobile(sel)];
            }
            P::AskMobileData => {
                setup.title = words::offer_title(EN);
                setup.body = fill(&words::offer_short_body(EN), &[("size", &size)]);
                setup.ask = Some(wire::RoomChatAsk {
                    title: words::cellular_title(EN),
                    body: fill(&words::cellular_body(EN), &[("size", &size)]),
                    actions: vec![
                        tag(
                            sel,
                            "assist/cellular",
                            &words::download_now(EN),
                            "chat:plan:download_cellular".to_owned(),
                        ),
                        tag(
                            sel,
                            "assist/wait_wifi",
                            &words::wait_for_wifi(EN),
                            "chat:plan:wait_wifi".to_owned(),
                        ),
                    ],
                });
            }
            P::UpdateNeeded => {
                setup.title = words::update_needed_title(EN);
                setup.body = fill(&words::update_needed_body(EN), &[("size", &size)]);
                setup.actions = vec![wifi(sel), mobile(sel)];
            }
            P::WaitingWifi => {
                setup.title = words::waiting_title(EN);
                setup.body = words::waiting_body(EN);
                setup.progress = Some(self.progress(door));
                setup.actions = vec![tag(
                    sel,
                    "assist/rest_cellular",
                    &words::waiting_mobile_data(EN),
                    "chat:plan:rest_cellular".to_owned(),
                )];
            }
            P::Downloading => {
                setup.title = words::downloading_title(EN);
                setup.body = words::downloading_body(EN);
                setup.progress = Some(self.progress(door));
                setup.actions = vec![tag(
                    sel,
                    "assist/pause",
                    &words::pause(EN),
                    "chat:download:pause".to_owned(),
                )];
            }
            P::Paused => {
                setup.title = words::paused_title(EN);
                setup.body = words::downloading_body(EN);
                setup.progress = Some(self.progress(door));
                setup.actions = vec![tag(
                    sel,
                    "assist/resume",
                    &words::resume(EN),
                    "chat:download:resume".to_owned(),
                )];
            }
            P::LowStorage => {
                let plan = self.plan.clone().unwrap_or_default();
                setup.title = words::low_storage_title(EN);
                setup.body = fill(
                    &words::low_storage_body(EN),
                    &[
                        ("need", &format_bytes(plan.need_bytes)),
                        ("free", &format_bytes(plan.free_bytes)),
                        (
                            "short",
                            &format_bytes(plan.need_bytes.saturating_sub(plan.free_bytes)),
                        ),
                    ],
                );
                setup.actions = vec![tag(
                    sel,
                    "assist/check",
                    &words::setup_check_again(EN),
                    "chat:plan:check".to_owned(),
                )];
            }
            P::Unsupported => {
                setup.title = words::empty_title(EN);
                setup.body = words::empty_body(EN);
                setup.icon = "Star4".to_owned();
            }
            P::PhotoOffer => {
                setup.title = words::photo_title(EN);
                setup.body = fill(&words::photo_body(EN), &[("size", &size)]);
                setup.actions = vec![
                    wifi(sel),
                    tag(
                        sel,
                        "assist/not_now",
                        &words::not_now(EN),
                        "chat:photo:not_now".to_owned(),
                    ),
                    mobile(sel),
                ];
            }
        }
        Some(setup)
    }

    /// "A newer model is ready", while the chat answers on the one before it.
    pub(super) fn banner(&self, sel: &mut Sel) -> Option<wire::RoomChatBanner> {
        let plan = self.plan.as_ref()?;
        if !self.is_ready() || self.active_file.is_some() || plan.mock {
            return None;
        }
        let offered = matches!(
            plan.offer(),
            wire::AssistOffer::Bundle | wire::AssistOffer::Model | wire::AssistOffer::AdapterOnly
        );
        (offered && plan.offer_bytes > 0).then(|| wire::RoomChatBanner {
            title: words::update_ready(EN),
            meta: format_bytes(plan.offer_bytes),
            action: Some(tag(
                sel,
                "assist/update",
                &words::update(EN),
                "chat:plan:update".to_owned(),
            )),
        })
    }

    pub(super) fn composer(
        &mut self,
        sel: &mut Sel,
        fields: &mut Fields,
        door: &dyn Door,
        scope: Option<&str>,
        empty_thread: bool,
    ) -> Option<wire::RoomChatComposer> {
        if !self.is_ready() || self.phase(door).is_some() {
            return None;
        }
        let (text_selector_id, draft) = draft(sel, fields);
        let streaming = self.streaming();
        let suggestions = if empty_thread && !streaming {
            self.suggestions(door, scope)
                .to_vec()
                .iter()
                .enumerate()
                .map(|(i, prompt)| {
                    tag(
                        sel,
                        &format!("suggest/{i}"),
                        prompt,
                        format!("chat:suggest:{i}"),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let attachments = self
            .picked
            .as_ref()
            .map(|p| {
                let mut chip = blocks::chip(&p.label, wire::RoomTone::Neutral);
                chip.remove_selector_id =
                    sel.on("composer/attachment/remove", Handler::Tag("chat:unattach".to_owned()));
                vec![chip]
            })
            .unwrap_or_default();
        Some(wire::RoomChatComposer {
            placeholder: words::composer_placeholder(EN),
            scope_label: scope.map_or_else(|| words::composer_scope_all(EN), scope_words),
            attach_label: words::composer_attach(EN),
            send_label: words::composer_send(EN),
            enabled: !streaming,
            note: if self.too_long {
                words::too_long(EN)
            } else {
                String::new()
            },
            text_selector_id,
            draft: Some(draft),
            send_selector_id: sel.on("composer/send", Handler::Tag("chat:send".to_owned())),
            attach_selector_id: sel.on("composer/attach", Handler::Tag("chat:attach".to_owned())),
            streaming,
            stop_selector_id: if streaming {
                sel.on("composer/stop", Handler::Tag("chat:stop".to_owned()))
            } else {
                String::new()
            },
            stop_label: words::stop(EN),
            dictate_label: words::dictate(EN),
            listening_label: words::listening(EN),
            attachments,
            suggestions,
            editing: self.editing.as_ref().map(|_| wire::RoomChatEditing {
                title: words::editing_title(EN),
                body: words::editing_body(EN),
                cancel_selector_id: sel.on(
                    "composer/editing/cancel",
                    Handler::Tag("chat:edit:cancel".to_owned()),
                ),
                cancel_label: crate::strings::shared::kit_cancel(EN),
            }),
        })
    }

    /// The live turns as messages. The newest one's question can be edited and its answer asked
    /// again, unless an earlier stored turn is what `last` names.
    pub(super) fn messages(&self, sel: &mut Sel) -> Vec<wire::RoomChatMessage> {
        let mut out = Vec::new();
        let newest = self.live_turns.last().map(|t| t.turn_id);
        for turn in &self.live_turns {
            let id = turn.turn_id;
            let is_newest = Some(id) == newest && turn.end != End::Streaming;
            let mut q_actions = vec![tag(
                sel,
                &format!("live/{id}/q/copy"),
                &words::copy(EN),
                format!("chat:copy:q:{id}"),
            )];
            if is_newest {
                q_actions.push(tag(
                    sel,
                    &format!("live/{id}/q/edit"),
                    &words::edit(EN),
                    format!("chat:edit:{id}"),
                ));
            }
            out.push(wire::RoomChatMessage {
                key: format!("live/{id}/q"),
                mine: true,
                text: turn.question.clone(),
                actions: q_actions,
                ..wire::RoomChatMessage::default()
            });
            out.push(self.answer_message(sel, turn, is_newest));
        }
        out
    }

    fn answer_message(
        &self,
        sel: &mut Sel,
        turn: &LiveTurn,
        is_newest: bool,
    ) -> wire::RoomChatMessage {
        let id = turn.turn_id;
        let mut message = wire::RoomChatMessage {
            key: format!("live/{id}/a"),
            text: turn.text.clone(),
            streaming: turn.end == End::Streaming,
            activity: turn.activity.clone(),
            ..wire::RoomChatMessage::default()
        };
        let cards = turn
            .answer
            .as_ref()
            .map_or(turn.cards.as_slice(), |a| a.cards.as_slice());
        for (idx, card) in cards.iter().enumerate() {
            message.items.push(chat_item(
                sel,
                &format!("live/{id}/card/{idx}"),
                &card.title,
                &card.meta,
                &card.entity,
                &card.id,
            ));
        }
        if let Some(answer) = &turn.answer {
            if answer
                .notices
                .contains(&(wire::AssistNotice::DocTruncated as i32))
            {
                message
                    .chips
                    .push(blocks::chip(&words::notice_truncated(EN), wire::RoomTone::Seam));
            }
            if let Some(guide) = &answer.guide
                && let Some(route_key) = assist_route_to_room_key(&guide.route)
            {
                let (app_key, app_label) = app_from_route(&guide.route);
                message.items.push(wire::RoomChatItem {
                    title: guide.title.clone(),
                    meta: words::guide_open_meta(EN),
                    app_key: app_key.to_owned(),
                    app_label,
                    selector_id: sel.on(
                        format!("live/{id}/guide/{}", guide.id),
                        Handler::Open(route_key),
                    ),
                    ..wire::RoomChatItem::default()
                });
            }
            for (idx, chip) in answer.chips.iter().enumerate() {
                let handler = match chip.kind() {
                    wire::AssistChipKind::OpenRoute => assist_route_to_room_key(&chip.payload)
                        .map_or_else(|| Handler::Tag(format!("chat:chip:{}", chip.id)), Handler::Open),
                    _ => Handler::Tag(format!("chat:chip:{}", chip.id)),
                };
                message.items.push(wire::RoomChatItem {
                    title: chip.label.clone(),
                    selector_id: sel.on(format!("live/{id}/chip/{idx}"), handler),
                    ..wire::RoomChatItem::default()
                });
            }
        }
        match turn.end {
            End::Streaming => {}
            End::Answered => {}
            End::Stopped => message
                .chips
                .push(blocks::chip(&words::outcome_stopped(EN), wire::RoomTone::Neutral)),
            End::Failed => {
                if !turn.text.is_empty() {
                    message
                        .chips
                        .push(blocks::chip(&words::did_not_finish(EN), wire::RoomTone::Warning));
                }
                message.notice = words::failed_notice(EN);
            }
        }
        if let Some(change) = &turn.change {
            message.change = Some(change_card(sel, id, change));
        }
        if turn.end != End::Streaming {
            if !turn.text.is_empty() {
                message.actions.push(tag(
                    sel,
                    &format!("live/{id}/a/copy"),
                    &words::copy(EN),
                    format!("chat:copy:a:{id}"),
                ));
            }
            if is_newest {
                message.actions.push(tag(
                    sel,
                    &format!("live/{id}/a/retry"),
                    &words::try_again(EN),
                    format!("chat:retry:{id}"),
                ));
            }
        }
        message
    }

    fn turn_mut(&mut self, turn_id: u64) -> Option<&mut LiveTurn> {
        self.live_turns.iter_mut().find(|t| t.turn_id == turn_id)
    }

    /// One event of the stream. `Some` when the room must be drawn again.
    pub(super) fn on_assist(
        &mut self,
        e: &mut Event<'_>,
        event: &wire::AssistEvent,
    ) -> Option<Outcome> {
        use wire::assist_event::Kind as K;
        if let Some(K::Loaded(status)) = &event.kind {
            if self.load != Some(Load::Loading) {
                return None;
            }
            self.load = Some(match status.state() {
                wire::AssistModelState::Ready => Load::Ready,
                wire::AssistModelState::NoEngine => Load::NoEngine,
                _ => Load::Unknown,
            });
            return Some(self.next_delete());
        }
        if self.session_id != Some(event.session_id) {
            return None;
        }
        if let Some(K::Saved(saved)) = &event.kind {
            self.thread_id = Some(saved.thread_id.clone());
            return Some(Outcome::default());
        }
        let turn = self.turn_mut(event.turn_id)?;
        match event.kind.as_ref()? {
            K::Activity(activity) => {
                let (_, app) = app_of_kind(&activity.app);
                let app = if app.is_empty() {
                    scope_words(&activity.app)
                } else {
                    app
                };
                turn.activity = fill(&words::activity(EN), &[("app", &app)]);
            }
            K::Reading(reading) => {
                turn.activity = if reading.kind() == wire::AssistReadingKind::Document {
                    words::reading_document(EN)
                } else {
                    words::reading_photo(EN)
                };
            }
            K::Cards(cards) => turn.cards.clone_from(&cards.cards),
            K::Token(token) => {
                turn.activity.clear();
                turn.text.push_str(&token.text);
            }
            K::Pending(pending) => turn.change = Some(proposed(pending.clone())),
            K::Answer(answer) => {
                if turn.end != End::Streaming {
                    return None;
                }
                turn.activity.clear();
                turn.end = End::Answered;
                turn.text = if answer.found_nothing {
                    words::found_nothing(EN)
                } else {
                    answer.text.clone()
                };
                if let Some(pending) = &answer.pending {
                    turn.change = Some(proposed(pending.clone()));
                }
                turn.answer = Some((**answer).clone());
            }
            K::Failed(refusal) => return self.failed(&mut e.ui.fields, event.turn_id, refusal),
            K::Saved(_) | K::Loaded(_) => {}
        }
        Some(Outcome::default())
    }

    fn failed(
        &mut self,
        fields: &mut Fields,
        turn_id: u64,
        refusal: &wire::AssistRefusal,
    ) -> Option<Outcome> {
        use wire::AssistRefusalReason as R;
        let reason = refusal.reason();
        let turn = self.turn_mut(turn_id)?;
        if turn.end != End::Streaming {
            return None;
        }
        turn.activity.clear();
        match reason {
            R::Cancelled => turn.end = End::Stopped,
            R::TooLong => {
                let question = turn.question.clone();
                self.live_turns.retain(|t| t.turn_id != turn_id);
                self.too_long = true;
                set_draft(fields, &question);
                return Some(Outcome::default());
            }
            R::ModelAbsent => {
                turn.end = End::Failed;
                self.plan = None;
                self.load = None;
            }
            R::VisionAbsent => {
                turn.end = End::Failed;
                self.photo_offer = true;
            }
            R::AttachmentUnreadable | R::AttachmentUnsupported | R::AttachmentTooLarge => {
                turn.end = End::Failed;
                return Some(Outcome::refuse(&words::photo_unreadable(EN)));
            }
            _ => turn.end = End::Failed,
        }
        Some(Outcome::default())
    }

    fn next_delete(&mut self) -> Outcome {
        if self.deletes.is_empty() || self.models_dir.is_empty() {
            return Outcome::default();
        }
        let name = self.deletes.remove(0);
        Outcome::effect(
            "chat:delete",
            wire::shell_effect::Kind::DeleteModelFile(wire::DeleteModelFile {
                models_dir: self.models_dir.clone(),
                file_name: name,
            }),
        )
    }

    /// The phone's facts moved: plan again, so the phase follows them.
    pub(super) fn on_device(&mut self, door: &dyn Door) -> Option<Outcome> {
        let (_, models_dir) = facts_of(door)?;
        if self.active_file.is_some() {
            return Some(Outcome::default());
        }
        if models_dir != self.models_dir || !self.is_ready() {
            let _ = self.refresh_plan(
                door,
                wire::AssistIntent::Status,
                wire::AssistMobileData::Keep,
            );
        }
        Some(Outcome::default())
    }

    fn start_download(&mut self, files: Vec<wire::AssistFile>) -> Outcome {
        if files.is_empty() {
            return Outcome::default();
        }
        self.ask_cellular = false;
        self.paused = false;
        self.done_bytes = 0;
        self.total_bytes = files.iter().map(|f| f.bytes).sum();
        self.queue = files;
        self.active_file = None;
        self.download_next()
    }

    fn download_next(&mut self) -> Outcome {
        if self.queue.is_empty() {
            self.active_file = None;
            return Outcome::default();
        }
        let file = self.queue.remove(0);
        self.active_file = Some(file);
        self.download_active()
    }

    fn download_active(&mut self) -> Outcome {
        let Some(file) = &self.active_file else {
            return Outcome::default();
        };
        self.download_gen = self.download_gen.saturating_add(1);
        self.paused = false;
        let sha256 = if file.digest.is_empty() {
            file.sha256.clone()
        } else {
            file.digest.clone()
        };
        let effect = wire::shell_effect::Kind::ModelDownload(wire::ShellModelDownload {
            name: file.file_name.clone(),
            transfer: Some(wire::ModelDownload {
                vision: finished_which_for_file(file) == wire::AssistFinishedWhich::Vision,
                url: file.url.clone(),
                file_name: file.file_name.clone(),
                sha256,
                bytes: file.bytes,
                models_dir: self.models_dir.clone(),
                allow_cellular: file.allow_mobile_data,
            }),
        });
        Outcome::effect(&format!("chat:download:{}", self.download_gen), effect)
    }

    fn finished(&mut self, door: &dyn Door, ok: bool) -> Outcome {
        let which = self
            .active_file
            .as_ref()
            .map_or(wire::AssistFinishedWhich::Model, finished_which_for_file);
        let facts = facts_of(door).map(|(f, _)| f).unwrap_or_default();
        let plan = match assist_call(
            door,
            wire::assist_request::Kind::Finished(wire::AssistFinishedRequest {
                models_dir: self.models_dir.clone(),
                which: which as i32,
                ok,
                facts: Some(facts),
            }),
        ) {
            Some(wire::assist_response::Kind::Plan(plan)) => Some(plan),
            _ => None,
        };
        if ok {
            if let Some(file) = &self.active_file {
                self.done_bytes = self.done_bytes.saturating_add(file.bytes);
            }
            if !self.queue.is_empty() {
                return self.download_next();
            }
        } else {
            self.queue.clear();
        }
        self.active_file = None;
        self.load = None;
        match plan {
            Some(plan) => self.adopt(door, plan),
            None => self.plan = None,
        }
        if ok {
            Outcome::default()
        } else {
            Outcome::refuse(&words::failed_notice(EN))
        }
    }

    fn mobile_intent(&self) -> wire::AssistIntent {
        if self.is_ready() {
            wire::AssistIntent::Update
        } else {
            wire::AssistIntent::Download
        }
    }

    fn plan_and_fetch(
        &mut self,
        door: &dyn Door,
        intent: wire::AssistIntent,
        data: wire::AssistMobileData,
    ) -> Outcome {
        match self.refresh_plan(door, intent, data) {
            Some(plan) if plan.refusal() == wire::AssistPlanRefusal::AskMobileData => {
                self.ask_cellular = true;
                Outcome::default()
            }
            Some(plan) => self.start_download(plan.fetch),
            None => Outcome::default(),
        }
    }

    fn ensure_session(
        &mut self,
        door: &dyn Door,
        scope: Option<&str>,
        thread_id: Option<&str>,
    ) -> Option<u64> {
        if let Some(id) = self.session_id {
            return Some(id);
        }
        let resp = assist_call(
            door,
            wire::assist_request::Kind::Start(wire::AssistStartRequest {
                app: scope.unwrap_or_default().to_owned(),
                thread_id: thread_id.unwrap_or_default().to_owned(),
            }),
        );
        if let Some(wire::assist_response::Kind::Started(started)) = resp {
            self.session_id = Some(started.session_id);
            return Some(started.session_id);
        }
        None
    }

    fn send(
        &mut self,
        door: &dyn Door,
        thread: Option<&str>,
        question: String,
        attachments: Vec<wire::AssistAttachment>,
        regenerate: bool,
    ) -> Outcome {
        let Some(session_id) = self.ensure_session(door, None, thread) else {
            return Outcome::refuse(&words::failed_notice(EN));
        };
        self.next_turn_id = self.next_turn_id.saturating_add(1);
        let turn_id = self.next_turn_id;
        self.too_long = false;
        self.live_turns.push(LiveTurn {
            turn_id,
            question: question.clone(),
            attachments: attachments.clone(),
            text: String::new(),
            activity: String::new(),
            end: End::Streaming,
            answer: None,
            cards: Vec::new(),
            change: None,
        });
        let sent = assist_call(
            door,
            wire::assist_request::Kind::Send(wire::AssistSendRequest {
                session_id,
                text: question,
                tz: tz(door),
                regenerate,
                turn_id,
                attachments,
                detach: true,
            }),
        );
        if !matches!(sent, Some(wire::assist_response::Kind::Sent(_)))
            && let Some(turn) = self.turn_mut(turn_id)
        {
            turn.end = End::Failed;
        }
        Outcome::default()
    }

    /// The newest question that an Edit or a Try again replaces, live or stored.
    fn last(&self, vault_last: Option<&str>) -> Option<(Last, String)> {
        match self.live_turns.last() {
            Some(turn) => Some((Last::Live(turn.turn_id), turn.question.clone())),
            None => vault_last.map(|q| (Last::Vault, q.to_owned())),
        }
    }

    fn drop_last(&mut self, last: &Last) {
        match last {
            Last::Live(id) => self.live_turns.retain(|t| t.turn_id != *id),
            Last::Vault => self.hidden_vault = self.hidden_vault.saturating_add(2),
        }
    }

    fn attachments(&mut self) -> Vec<wire::AssistAttachment> {
        let Some(picked) = self.picked.take() else {
            return Vec::new();
        };
        let Ok(content) = std::fs::read(&picked.path) else {
            return Vec::new();
        };
        vec![wire::AssistAttachment {
            kind: Some(wire::assist_attachment::Kind::ImageBytes(
                wire::AssistImageBytes {
                    content,
                    mime: picked.media_type,
                },
            )),
            label: picked.label,
            ocr_lines: picked.ocr_lines,
        }]
    }

    /// An event of the chat's own. `vault_last` is the newest stored question, for a reopened
    /// thread whose last turn an Edit or a Try again replaces.
    #[allow(clippy::too_many_lines)]
    pub(super) fn handle_event(
        &mut self,
        e: &mut Event<'_>,
        thread: Option<&str>,
        vault_last: Option<&str>,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        let door = e.door;
        if let Some(generation) = tag.strip_prefix("chat:download:")
            && let Ok(generation) = generation.parse::<u64>()
        {
            let Input::Effect(result) = input else {
                return Some(Outcome::default());
            };
            if generation != self.download_gen {
                return Some(Outcome::default());
            }
            return Some(match &result.outcome {
                Some(wire::shell_effect_result::Outcome::Done(_)) => self.finished(door, true),
                Some(wire::shell_effect_result::Outcome::Failed(f)) if f.cancelled => {
                    self.paused = true;
                    Outcome::default()
                }
                _ => self.finished(door, false),
            });
        }
        match tag {
            "chat:download:pause" => {
                let Some(file) = &self.active_file else {
                    return Some(Outcome::default());
                };
                self.paused = true;
                return Some(Outcome::effect(
                    "chat:pause",
                    wire::shell_effect::Kind::ModelDownloadPause(wire::ShellModelDownloadPause {
                        name: file.file_name.clone(),
                        models_dir: self.models_dir.clone(),
                    }),
                ));
            }
            "chat:download:resume" => return Some(self.download_active()),
            "chat:pause" => return Some(Outcome::default()),
            "chat:delete" => return Some(self.next_delete()),
            "chat:plan:download" => {
                self.photo_offer = false;
                return Some(self.plan_and_fetch(
                    door,
                    self.mobile_intent(),
                    wire::AssistMobileData::Keep,
                ));
            }
            "chat:plan:ask_cellular" => {
                self.photo_offer = false;
                self.ask_cellular = true;
                return Some(Outcome::default());
            }
            "chat:plan:download_cellular" => {
                return Some(self.plan_and_fetch(
                    door,
                    self.mobile_intent(),
                    wire::AssistMobileData::Allow,
                ));
            }
            "chat:plan:wait_wifi" => {
                return Some(self.plan_and_fetch(
                    door,
                    self.mobile_intent(),
                    wire::AssistMobileData::WaitForWifi,
                ));
            }
            "chat:plan:rest_cellular" => {
                let _ = self.refresh_plan(
                    door,
                    self.mobile_intent(),
                    wire::AssistMobileData::Allow,
                );
                for file in &mut self.queue {
                    file.allow_mobile_data = true;
                    file.waits_for_wifi = false;
                }
                if let Some(file) = &mut self.active_file {
                    file.allow_mobile_data = true;
                    file.waits_for_wifi = false;
                }
                return Some(self.download_active());
            }
            "chat:plan:update" => {
                return Some(self.plan_and_fetch(
                    door,
                    wire::AssistIntent::Update,
                    wire::AssistMobileData::Keep,
                ));
            }
            "chat:plan:check" => {
                self.plan = None;
                let _ = self.refresh_plan(
                    door,
                    wire::AssistIntent::Status,
                    wire::AssistMobileData::Keep,
                );
                return Some(Outcome::default());
            }
            "chat:photo:not_now" => {
                self.photo_offer = false;
                return Some(Outcome::default());
            }
            "chat:attach" => {
                return Some(Outcome::effect(
                    "chat:picked",
                    wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto {
                        read_text: true,
                        ..wire::ShellPickPhoto::default()
                    }),
                ));
            }
            "chat:picked" => {
                if let Input::Effect(result) = input
                    && let Some(wire::shell_effect_result::Outcome::Picked(picked)) =
                        &result.outcome
                    && let Some(item) = picked.items.first()
                {
                    self.picked = Some(Picked {
                        label: item.name.clone(),
                        path: item.path.clone(),
                        media_type: item.media_type.clone(),
                        ocr_lines: item.ocr_lines.clone(),
                    });
                }
                return Some(Outcome::default());
            }
            "chat:unattach" => {
                self.picked = None;
                return Some(Outcome::default());
            }
            "chat:stop" => {
                if let Some(session_id) = self.session_id {
                    let _ = assist_call(
                        door,
                        wire::assist_request::Kind::Cancel(wire::AssistCancelRequest {
                            session_id,
                        }),
                    );
                }
                return Some(Outcome::default());
            }
            "chat:edit:cancel" => {
                self.editing = None;
                set_draft(&mut e.ui.fields, "");
                return Some(Outcome::default());
            }
            "chat:send" => {
                if self.streaming() {
                    return Some(Outcome::default());
                }
                let text = e
                    .ui
                    .fields
                    .value(DRAFT)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                if text.is_empty() {
                    return Some(Outcome::default());
                }
                set_draft(&mut e.ui.fields, "");
                let attachments = self.attachments();
                let regenerate = match self.editing.take() {
                    Some(last) => {
                        self.drop_last(&last);
                        true
                    }
                    None => false,
                };
                return Some(self.send(door, thread, text, attachments, regenerate));
            }
            _ => {}
        }
        if let Some(i) = tag.strip_prefix("chat:suggest:") {
            let prompt = i
                .parse::<usize>()
                .ok()
                .and_then(|i| self.suggestions.as_ref()?.get(i).cloned())?;
            return Some(self.send(door, thread, prompt, Vec::new(), false));
        }
        if let Some(rest) = tag.strip_prefix("chat:copy:") {
            let (which, id) = rest.split_once(':')?;
            let id = id.parse::<u64>().ok()?;
            let turn = self.live_turns.iter().find(|t| t.turn_id == id)?;
            let text = if which == "q" {
                turn.question.clone()
            } else {
                turn.text.clone()
            };
            return Some(copy(&text));
        }
        if let Some(id) = tag.strip_prefix("chat:edit:") {
            let last = match id {
                "vault" => self.last(vault_last).filter(|(l, _)| *l == Last::Vault),
                id => {
                    let id = id.parse::<u64>().ok()?;
                    self.last(vault_last)
                        .filter(|(l, _)| *l == Last::Live(id))
                }
            }?;
            set_draft(&mut e.ui.fields, &last.1);
            self.editing = Some(last.0);
            return Some(Outcome::default());
        }
        if let Some(id) = tag.strip_prefix("chat:retry:") {
            if self.streaming() {
                return Some(Outcome::default());
            }
            let (last, question) = match id {
                "vault" => self.last(vault_last).filter(|(l, _)| *l == Last::Vault)?,
                id => {
                    let id = id.parse::<u64>().ok()?;
                    self.last(vault_last)
                        .filter(|(l, _)| *l == Last::Live(id))?
                }
            };
            let (regenerate, attachments) = match &last {
                Last::Live(id) => {
                    let turn = self.live_turns.iter().find(|t| t.turn_id == *id)?;
                    // A refused or stopped turn never reached the session's history, so it is
                    // asked again as it was; only an answered one is regenerated.
                    (turn.end == End::Answered, turn.attachments.clone())
                }
                Last::Vault => (true, Vec::new()),
            };
            self.drop_last(&last);
            let text = if regenerate { String::new() } else { question.clone() };
            let outcome = self.send(door, thread, text, attachments, regenerate);
            if let Some(turn) = self.live_turns.last_mut() {
                turn.question = question;
            }
            return Some(outcome);
        }
        if let Some(rest) = tag.strip_prefix("chat:confirm:") {
            return Some(self.settle(door, rest.parse().ok()?, true));
        }
        if let Some(rest) = tag.strip_prefix("chat:dismiss:") {
            return Some(self.settle(door, rest.parse().ok()?, false));
        }
        if let Some(rest) = tag.strip_prefix("chat:undo:") {
            let (id, step) = rest.split_once(':')?;
            return Some(self.undo(door, id.parse().ok()?, step.parse().ok()?));
        }
        if let Some(chip_id) = tag.strip_prefix("chat:chip:") {
            let session_id = self.ensure_session(door, None, thread)?;
            self.next_turn_id = self.next_turn_id.saturating_add(1);
            let turn_id = self.next_turn_id;
            let resp = assist_call(
                door,
                wire::assist_request::Kind::ChipTap(wire::AssistChipTapRequest {
                    session_id,
                    turn_id,
                    chip_id: chip_id.to_owned(),
                    tz: tz(door),
                }),
            );
            if let Some(wire::assist_response::Kind::Sent(sent)) = resp
                && let Some(wire::assist_sent::Outcome::Answered(answer)) = sent.outcome
            {
                let label = self
                    .live_turns
                    .iter()
                    .flat_map(|t| t.answer.iter())
                    .flat_map(|a| a.chips.iter())
                    .find(|c| c.id == chip_id)
                    .map(|c| c.label.clone())
                    .unwrap_or_default();
                self.live_turns.push(LiveTurn {
                    turn_id,
                    question: label,
                    attachments: Vec::new(),
                    text: answer.text.clone(),
                    activity: String::new(),
                    end: End::Answered,
                    cards: Vec::new(),
                    change: answer.pending.clone().map(proposed),
                    answer: Some(*answer),
                });
            }
            return Some(Outcome::default());
        }
        None
    }

    fn settle(&mut self, door: &dyn Door, turn_id: u64, confirm: bool) -> Outcome {
        let Some(session_id) = self.session_id else {
            return Outcome::default();
        };
        let Some(pending_id) = self
            .turn_mut(turn_id)
            .and_then(|t| t.change.as_ref())
            .filter(|c| c.state == ChangeState::Proposed)
            .map(|c| c.pending.pending_id.clone())
        else {
            return Outcome::default();
        };
        let kind = if confirm {
            wire::assist_request::Kind::Confirm(wire::AssistConfirmRequest {
                session_id,
                pending_id,
            })
        } else {
            wire::assist_request::Kind::Dismiss(wire::AssistDismissRequest {
                session_id,
                pending_id,
            })
        };
        let Some(wire::assist_response::Kind::Settled(settled)) = assist_call(door, kind) else {
            return Outcome::refuse(&words::failed_notice(EN));
        };
        let Some(change) = self.turn_mut(turn_id).and_then(|t| t.change.as_mut()) else {
            return Outcome::default();
        };
        use wire::AssistSettleOutcome as S;
        change.state = match settled.outcome() {
            S::Applied => {
                change.undone = vec![false; settled.undo.len()];
                change.lost = vec![false; settled.undo.len()];
                change.undo = settled.undo;
                ChangeState::Done
            }
            S::Dismissed => ChangeState::Dismissed,
            S::Stale => ChangeState::NotDone(words::change_stale(EN)),
            S::NothingWaiting => ChangeState::NotDone(words::change_gone(EN)),
            S::Refused | S::LockerLocked | S::Unspecified => {
                ChangeState::NotDone(if settled.line.is_empty() {
                    words::failed_notice(EN)
                } else {
                    settled.line
                })
            }
        };
        Outcome::default()
    }

    fn undo(&mut self, door: &dyn Door, turn_id: u64, step: usize) -> Outcome {
        let Some(change) = self.turn_mut(turn_id).and_then(|t| t.change.as_mut()) else {
            return Outcome::default();
        };
        let Some(inverse) = change.undo.get(step).cloned() else {
            return Outcome::default();
        };
        if change.undone.get(step).copied().unwrap_or(true) || inverse.action.is_empty() {
            return Outcome::default();
        }
        let mut input: serde_json::Map<String, Json> = inverse
            .input
            .iter()
            .map(|(k, v)| (k.clone(), value_json(v)))
            .collect();
        let takes_ids = centraid_domain::catalogue::ACTIONS
            .iter()
            .find(|a| a.name() == inverse.action)
            .is_some_and(|a| a.input.iter().any(|f| f.name == "ids"));
        if takes_ids && let Some(id) = input.remove("id") {
            input.insert("ids".to_owned(), Json::Array(vec![id]));
        }
        let input = Json::Object(input);
        match door.act(&Act::new(&inverse.action, input)) {
            Ok(_) => {
                if let Some(slot) = change.undone.get_mut(step) {
                    *slot = true;
                }
                Outcome::default()
            }
            Err(_) => {
                if let Some(slot) = change.lost.get_mut(step) {
                    *slot = true;
                }
                Outcome::default()
            }
        }
    }

    pub(super) fn has_live(&self) -> bool {
        !self.live_turns.is_empty()
    }

    pub(super) fn editing_vault(&self) -> bool {
        self.editing == Some(Last::Vault)
    }
}

fn proposed(pending: wire::AssistPending) -> Change {
    Change {
        pending,
        state: ChangeState::Proposed,
        undo: Vec::new(),
        undone: Vec::new(),
        lost: Vec::new(),
    }
}

pub(super) fn copy(text: &str) -> Outcome {
    let mut outcome = Outcome::effect(
        "chat:copied",
        wire::shell_effect::Kind::ClipboardCopy(wire::ShellClipboardCopy {
            text: text.to_owned(),
            ..wire::ShellClipboardCopy::default()
        }),
    );
    outcome.status = Outcome::say(&words::copied(EN)).status;
    outcome
}

fn change_card(sel: &mut Sel, turn_id: u64, change: &Change) -> wire::RoomChatChange {
    let steps_len = change.pending.steps.len();
    let mut card = wire::RoomChatChange {
        destructive: change.pending.destructive,
        ..wire::RoomChatChange::default()
    };
    for (idx, step) in change.pending.steps.iter().enumerate() {
        let (app_key, app_label) = app_of_kind(&step.kind);
        let meta = if step.when.is_empty() {
            app_label.clone()
        } else {
            format!("{app_label} · {}", step.when)
        };
        let mut row = wire::RoomChatChangeStep {
            title: if step.title.is_empty() {
                step.summary.clone()
            } else {
                step.title.clone()
            },
            meta,
            app_key: app_key.to_owned(),
            app_label,
            ..wire::RoomChatChangeStep::default()
        };
        if change.state == ChangeState::Done {
            if change.lost.get(idx).copied().unwrap_or(false) {
                row.note = words::change_no_undo(EN);
            } else if change.undone.get(idx).copied().unwrap_or(false) {
                row.note = words::change_undone(EN);
            } else if change
                .undo
                .get(idx)
                .is_some_and(|inverse| !inverse.action.is_empty())
            {
                row.undo = Some(tag(
                    sel,
                    &format!("live/{turn_id}/change/{idx}/undo"),
                    &words::undo(EN),
                    format!("chat:undo:{turn_id}:{idx}"),
                ));
            }
        }
        card.steps.push(row);
    }
    let all_undone = change.state == ChangeState::Done
        && !change.undone.is_empty()
        && change.undone.iter().all(|u| *u);
    card.state = match &change.state {
        ChangeState::Proposed => wire::RoomChatChangeState::Proposed,
        ChangeState::Done if all_undone => wire::RoomChatChangeState::Undone,
        ChangeState::Done => wire::RoomChatChangeState::Done,
        ChangeState::NotDone(_) => wire::RoomChatChangeState::NotDone,
        ChangeState::Dismissed => wire::RoomChatChangeState::Dismissed,
    } as i32;
    match &change.state {
        ChangeState::Proposed => {
            card.heading = words::change_proposed(EN);
            let confirm_label = match change.pending.steps.first() {
                Some(step) if steps_len == 1 && step.verb == "add" => {
                    fill(&words::change_add(EN), &[("kind", &kind_word(&step.kind))])
                }
                _ => words::change_confirm(EN),
            };
            card.actions = vec![
                tag(
                    sel,
                    &format!("live/{turn_id}/change/confirm"),
                    &confirm_label,
                    format!("chat:confirm:{turn_id}"),
                ),
                tag(
                    sel,
                    &format!("live/{turn_id}/change/dismiss"),
                    &words::not_now(EN),
                    format!("chat:dismiss:{turn_id}"),
                ),
            ];
        }
        ChangeState::Done if all_undone => card.heading = words::change_undone(EN),
        ChangeState::Done => {
            card.heading = if steps_len > 1 {
                fill(
                    &words::change_done_many(EN),
                    &[("count", &steps_len.to_string())],
                )
            } else {
                words::change_done(EN)
            };
            card.note = words::change_made_by(EN);
        }
        ChangeState::NotDone(note) => {
            card.heading = words::change_not_done(EN);
            card.note.clone_from(note);
        }
        ChangeState::Dismissed => card.heading = words::change_dismissed(EN),
    }
    card
}

/// Rust's own change of the draft (an Edit, a sent message): the shell adopts it by `rev`.
fn set_draft(fields: &mut Fields, text: &str) {
    fields.get_or(DRAFT, "");
    if let Some(field) = fields.get_mut(DRAFT) {
        field.set(text);
    }
}

fn draft(sel: &mut Sel, fields: &mut Fields) -> (String, wire::RoomText) {
    fields.limit(DRAFT, DRAFT_MAX_CHARS);
    let state = fields.get_or(DRAFT, "");
    let text = wire::RoomText {
        kind: wire::RoomTextKind::Paragraph as i32,
        value: state.value().to_owned(),
        rev: state.rev(),
        accepted_seq: state.seq(),
        max_chars: u32::try_from(DRAFT_MAX_CHARS).unwrap_or(u32::MAX),
        chips: Vec::new(),
    };
    (sel.on("composer/text", Handler::Field(DRAFT.to_owned())), text)
}
