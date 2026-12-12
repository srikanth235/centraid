//! CHAT'S LIVE HALF (#1217): the model's lifecycle from the phone's facts, the transfer the shell
//! runs, and the turns that stream in through `Event.assist` until the vault holds them.

use centraid_api_proto::core_v1 as wire;
use serde_json::Value as Json;

use super::blocks;
use super::chat::{
    app_from_route, app_of_kind, app_words, assist_route_to_room_key, chat_item,
    finished_which_for_file, format_bytes,
};
use super::door::Door;
use super::field::Fields;
use super::screen::{Event, Input, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::kit::read::Page;
use crate::strings::{Locale, chat as words, fill};

const EN: Locale = Locale::En;
pub(super) const DRAFT: &str = "chat_draft";
const DRAFT_MAX_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Ready,
    NoEngine,
}

fn engine(of: Engine) -> Page<Engine> {
    Page::Ready {
        data: of,
        note: None,
    }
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
    saved_ordinal: Option<i64>,
    retry_of: Option<Last>,
    question: String,
    attachments: Vec<wire::AssistAttachment>,
    text: String,
    activity: String,
    activity_steps: Vec<String>,
    end: End,
    answer: Option<wire::AssistAnswer>,
    cards: Vec<wire::AssistCard>,
    change: Option<Change>,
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
    cache_dir: String,
    plan: Option<wire::AssistPlan>,
    load: Option<Page<Engine>>,
    vision_ready: bool,
    queue: Vec<wire::AssistFile>,
    active_file: Option<wire::AssistFile>,
    total_bytes: u64,
    done_bytes: u64,
    download_gen: u64,
    paused: bool,
    ask_cellular: bool,
    deletes: Vec<String>,
    session_id: Option<u64>,
    next_turn_id: u64,
    live_turns: Vec<LiveTurn>,
    editing: Option<Last>,
    too_long: bool,
    pub(super) picked: Vec<wire::AssistAttachment>,
    pub(super) saved_attachments: Vec<wire::AssistAttachment>,
    pub(super) saved_image_missing: bool,
    needs_source: bool,
    pub(super) find_text: String,
    pub(super) find_offset: usize,
    suggestions: Option<Vec<String>>,
    pub(super) examples_open: bool,
    snippets: Vec<String>,
    quotes: Vec<String>,
    forks: Vec<String>,
    /// Stored messages an Edit or a Try again replaced: the live turn now stands for them.
    pub(super) hidden_vault: usize,
    pub(super) thread_id: Option<String>,
    pub(super) thread_title: Option<String>,
}

fn assist_call(
    door: &dyn Door,
    kind: wire::assist_request::Kind,
) -> Option<wire::assist_response::Kind> {
    let req = wire::Request {
        kind: Some(wire::request::Kind::Assist(wire::AssistRequest {
            kind: Some(kind),
        })),
    };
    match door.call(&req).ok()?.kind {
        Some(wire::response::Kind::Assist(resp)) => resp.kind,
        _ => None,
    }
}

/// Whether a model this release runs is on the phone already, from the phone's last facts.
pub(super) fn model_downloaded(door: &dyn Door) -> bool {
    let Some(facts) = door.device_facts() else {
        return false;
    };
    let plan = assist_call(
        door,
        wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
            models_dir: facts.models_dir,
            facts: facts.facts,
            intent: wire::AssistIntent::Status as i32,
            mobile_data: wire::AssistMobileData::Keep as i32,
        }),
    );
    matches!(
        plan,
        Some(wire::assist_response::Kind::Plan(plan))
            if plan.mock
                || matches!(
                    plan.stand(),
                    wire::AssistStand::UseCurrent | wire::AssistStand::UsePrevious
                )
    )
}

fn action(sel: &mut Sel, id: &str, label: &str, handler: Handler) -> wire::RoomAction {
    wire::RoomAction {
        selector_id: sel.on(id.to_owned(), handler),
        label: label.to_owned(),
        enabled: true,
        ..wire::RoomAction::default()
    }
}

fn iconic(mut action: wire::RoomAction, icon: &str) -> wire::RoomAction {
    action.icon = icon.to_owned();
    action
}

fn tag(sel: &mut Sel, id: &str, label: &str, tag: String) -> wire::RoomAction {
    action(sel, id, label, Handler::Tag(tag))
}

fn tz(door: &dyn Door) -> String {
    door.time_zone()
        .map(|tz| tz.name().to_owned())
        .unwrap_or_default()
}

pub(super) fn branch_action(sel: &mut Sel, key: &str, ordinal: i64) -> wire::RoomAction {
    iconic(
        tag(
            sel,
            &format!("{key}/branch"),
            &words::branch_here(EN),
            format!("chat:branch:{ordinal}"),
        ),
        "GitBranch",
    )
}

fn is_document(attachment: &wire::AssistAttachment) -> bool {
    matches!(
        attachment.kind,
        Some(wire::assist_attachment::Kind::VaultDoc(_))
    )
}

fn kind_word(kind: &str) -> String {
    match kind {
        "task" => "reminder".to_owned(),
        "txn" => "transaction".to_owned(),
        "" | "entity" => "item".to_owned(),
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
    pub(super) fn decorate(&mut self, sel: &mut Sel, messages: &mut [wire::RoomChatMessage]) {
        self.snippets.clear();
        self.quotes.clear();
        self.forks.clear();
        let ready = self.is_ready();
        let count = messages.len();
        for (index, message) in messages.iter_mut().enumerate() {
            if ready
                && !message.streaming
                && !message.text.is_empty()
                && message.change.is_none()
                && (!message.mine || message.items.is_empty())
            {
                let (label, seed) = if message.mine {
                    (words::fork_question(EN), message.text.clone())
                } else {
                    let quoted = message
                        .text
                        .lines()
                        .map(|s| format!("> {s}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    (words::fork_answer(EN), format!("{quoted}\n\n"))
                };
                if seed.chars().count() <= DRAFT_MAX_CHARS {
                    message.actions.push(iconic(
                        tag(
                            sel,
                            &format!("{}/fork", message.key),
                            &label,
                            format!("chat:fork:{}", self.forks.len()),
                        ),
                        "NewChat",
                    ));
                    self.forks.push(seed);
                }
            }
            if message.mine || message.streaming || message.text.is_empty() {
                continue;
            }
            if message.change.is_none() {
                message.read_aloud_label = words::read_aloud(EN);
                message.stop_reading_label = words::stop_reading(EN);
            }
            let key = &message.key;
            message.parts = super::chat_text::parts(sel, key, &message.text, &mut self.snippets);
            if !ready {
                continue;
            }
            message.actions.push(iconic(
                tag(
                    sel,
                    &format!("{key}/quote"),
                    &words::quote(EN),
                    format!("chat:quote:{}", self.quotes.len()),
                ),
                "MessageCircle",
            ));
            self.quotes.push(message.text.clone());
            if index + 1 == count
                && message.change.is_none()
                && message.reply_chips.is_empty()
                && message.text.chars().count() >= 400
            {
                for (kind, label) in [
                    ("continue", words::continue_answer(EN)),
                    ("shorter", words::shorter(EN)),
                ] {
                    message.reply_chips.push(tag(
                        sel,
                        &format!("{key}/{kind}"),
                        &label,
                        format!("chat:refine:{kind}"),
                    ));
                }
            }
        }
    }

    pub(super) fn is_ready(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| p.mock) || self.load == Some(engine(Engine::Ready))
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
        let facts = door.device_facts()?;
        self.models_dir = facts.models_dir;
        self.cache_dir = facts.cache_dir;
        let resp = assist_call(
            door,
            wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
                models_dir: self.models_dir.clone(),
                facts: facts.facts,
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
        let changed = self.plan.as_ref().is_some_and(|old| {
            (&old.load_path, &old.projector_path, &old.adapter_path)
                != (&plan.load_path, &plan.projector_path, &plan.adapter_path)
        });
        if !plan.mock
            && ready_stand
            && !plan.load_path.is_empty()
            && (self.load.is_none() || changed || plan.reload)
        {
            self.start_load(door, &plan);
        }
        self.plan = Some(plan);
    }

    fn start_load(&mut self, door: &dyn Door, plan: &wire::AssistPlan) {
        self.vision_ready = false;
        let status = assist_call(
            door,
            wire::assist_request::Kind::Status(wire::AssistStatusRequest {
                model_path: plan.load_path.clone(),
                projector_path: plan.projector_path.clone(),
            }),
        );
        let state = match status {
            Some(wire::assist_response::Kind::Status(s)) => s.state(),
            _ => wire::AssistModelState::Unspecified,
        };
        self.load = Some(match state {
            wire::AssistModelState::NoEngine => engine(Engine::NoEngine),
            _ => {
                let started = assist_call(
                    door,
                    wire::assist_request::Kind::Load(wire::AssistLoadRequest {
                        model_path: plan.load_path.clone(),
                        projector_path: plan.projector_path.clone(),
                        adapter_path: plan.adapter_path.clone(),
                        cache_dir: self.cache_dir.clone(),
                        detach: true,
                    }),
                );
                match started {
                    Some(wire::assist_response::Kind::Status(s))
                        if s.state() == wire::AssistModelState::Ready =>
                    {
                        self.vision_ready = s.vision() == wire::AssistVisionState::Ready;
                        engine(Engine::Ready)
                    }
                    Some(wire::assist_response::Kind::Status(s))
                        if s.state() == wire::AssistModelState::Loading =>
                    {
                        Page::Loading
                    }
                    _ => Page::Failed,
                }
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

    pub(super) fn suggestions(&mut self, door: &dyn Door) -> &[String] {
        if self.suggestions.is_none() {
            let prompts = match assist_call(
                door,
                wire::assist_request::Kind::Suggest(wire::AssistSuggestRequest {
                    app: String::new(),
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
            return Some(if waiting {
                P::WaitingWifi
            } else {
                P::Downloading
            });
        }
        let Some(plan) = &self.plan else {
            return Some(P::Checking);
        };
        if plan.mock {
            return None;
        }
        match plan.refusal() {
            wire::AssistPlanRefusal::NoMemory => return Some(P::Unsupported),
            wire::AssistPlanRefusal::NoSpace => return Some(P::LowStorage),
            _ => {}
        }
        if plan.stand() == wire::AssistStand::NeedsModel {
            return Some(if self.ask_cellular {
                P::AskMobileData
            } else if plan.update_needed && plan.offer_bytes == 0 {
                P::LoadFailed
            } else if plan.update_needed {
                P::UpdateNeeded
            } else {
                P::Offer
            });
        }
        match self.load {
            Some(Page::Ready {
                data: Engine::Ready,
                ..
            }) => None,
            Some(Page::Failed) => Some(P::LoadFailed),
            Some(Page::Ready {
                data: Engine::NoEngine,
                ..
            }) => Some(P::Unsupported),
            _ => Some(P::Loading),
        }
    }

    fn progress(&self, door: &dyn Door) -> wire::RoomChatProgress {
        let running = self
            .active_file
            .as_ref()
            .and_then(|f| door.download_progress(&f.file_name))
            .map_or(0, |p| p.done_bytes);
        let done = self
            .done_bytes
            .saturating_add(running)
            .min(self.total_bytes);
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
            courtyard: true,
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
                setup.icon = "Smartphone".to_owned();
                setup.title = words::offer_title(EN);
                setup.body = fill(&words::offer_body(EN), &[("size", &size)]);
                setup.actions = vec![wifi(sel), mobile(sel)];
            }
            P::AskMobileData => {
                setup.icon = "Smartphone".to_owned();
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
                setup.icon = "Refresh".to_owned();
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
                setup.icon = "AlertTriangle".to_owned();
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
                setup.icon = "Smartphone".to_owned();
            }
            P::LoadFailed => {
                setup.title = words::load_failed(EN);
                setup.actions = vec![tag(
                    sel,
                    "assist/check",
                    &words::setup_check_again(EN),
                    "chat:plan:check".into(),
                )];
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
        empty_thread: bool,
    ) -> Option<wire::RoomChatComposer> {
        if !self.is_ready() || self.phase(door).is_some() {
            return None;
        }
        let photos = self.vision_ready || self.plan.as_ref().is_some_and(|p| p.mock);
        let (text_selector_id, draft) = draft(sel, fields);
        let streaming = self.streaming();
        let mut suggestions = Vec::new();
        if empty_thread && draft.value.is_empty() && !streaming && self.picked.is_empty() {
            if self.examples_open {
                for (i, prompt) in self.suggestions(door).iter().enumerate() {
                    suggestions.push(tag(
                        sel,
                        &format!("suggest/{i}"),
                        prompt,
                        format!("chat:suggest:{i}"),
                    ));
                }
            }
            let label = if self.examples_open {
                words::hide_examples(EN)
            } else {
                words::show_examples(EN)
            };
            suggestions.push(tag(
                sel,
                "composer/examples",
                &label,
                "chat:examples".to_owned(),
            ));
        } else {
            self.examples_open = false;
        }
        let attachments = self
            .picked
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut chip = blocks::chip(&p.label, wire::RoomTone::Neutral);
                chip.remove_selector_id = sel.on(
                    format!("composer/attachment/{i}/remove"),
                    Handler::Tag(format!("chat:unattach:{i}")),
                );
                chip
            })
            .collect();
        Some(wire::RoomChatComposer {
            voice_label: words::voice(EN),
            end_voice_label: words::end_voice(EN),
            voice_error: words::voice_error(EN),
            placeholder: words::composer_placeholder(EN),
            attach_label: words::composer_attach(EN),
            send_label: words::composer_send(EN),
            enabled: true,
            note: if self.needs_source {
                words::reattach(EN)
            } else if self.too_long {
                words::too_long(EN)
            } else {
                String::new()
            },
            text_selector_id,
            draft: Some(draft),
            send_selector_id: sel.on("composer/send", Handler::Tag("chat:send".to_owned())),
            attach_selector_id: if photos {
                sel.on("composer/attach", Handler::Tag("chat:attach".to_owned()))
            } else {
                String::new()
            },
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
            let mut q_actions = vec![iconic(
                tag(
                    sel,
                    &format!("live/{id}/q/copy"),
                    &words::copy(EN),
                    format!("chat:copy:q:{id}"),
                ),
                "Copy",
            )];
            if is_newest && turn.change.is_none() {
                q_actions.push(iconic(
                    tag(
                        sel,
                        &format!("live/{id}/q/edit"),
                        &words::edit(EN),
                        format!("chat:edit:{id}"),
                    ),
                    "Pencil",
                ));
            }
            out.push(wire::RoomChatMessage {
                key: format!("live/{id}/q"),
                mine: true,
                text: turn.question.clone(),
                items: turn
                    .attachments
                    .iter()
                    .map(|attachment| wire::RoomChatItem {
                        title: attachment.label.clone(),
                        meta: if is_document(attachment) {
                            crate::strings::shared::link_kind_document(EN)
                        } else {
                            words::image_attachment(EN)
                        },
                        ..Default::default()
                    })
                    .collect(),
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
            activity_steps: turn.activity_steps.clone(),
            activity_label: if turn.activity_steps.is_empty() {
                String::new()
            } else {
                words::activity_label(EN)
            },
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
                message.chips.push(blocks::chip(
                    &words::notice_truncated(EN),
                    wire::RoomTone::Seam,
                ));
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
                if !is_newest && chip.kind() != wire::AssistChipKind::OpenRoute {
                    continue;
                }
                let handler = match chip.kind() {
                    wire::AssistChipKind::OpenRoute => assist_route_to_room_key(&chip.payload)
                        .map_or_else(
                            || Handler::Tag(format!("chat:chip:{id}:{}", chip.id)),
                            Handler::Open,
                        ),
                    _ => Handler::Tag(format!("chat:chip:{id}:{}", chip.id)),
                };
                message.reply_chips.push(action(
                    sel,
                    &format!("live/{id}/chip/{idx}"),
                    &chip.label,
                    handler,
                ));
            }
        }
        match turn.end {
            End::Streaming => {}
            End::Answered => {}
            End::Stopped => message.chips.push(wire::RoomChip {
                icon: "Stop".to_owned(),
                selector_id: String::new(),
                ..blocks::chip(&words::outcome_stopped(EN), wire::RoomTone::Neutral)
            }),
            End::Failed => {
                if !turn.text.is_empty() {
                    message.chips.push(wire::RoomChip {
                        icon: "AlertCircle".to_owned(),
                        selector_id: String::new(),
                        ..blocks::chip(&words::did_not_finish(EN), wire::RoomTone::Warning)
                    });
                }
                message.notice = words::failed_notice(EN);
            }
        }
        if let Some(change) = &turn.change {
            message.change = Some(change_card(sel, id, change));
        }
        if turn.end != End::Streaming {
            if !turn.text.is_empty() {
                message.actions.push(iconic(
                    tag(
                        sel,
                        &format!("live/{id}/a/copy"),
                        &words::copy(EN),
                        format!("chat:copy:a:{id}"),
                    ),
                    "Copy",
                ));
            }
            if let Some(ordinal) = turn.saved_ordinal
                && turn.change.is_none()
            {
                message
                    .actions
                    .push(branch_action(sel, &message.key, ordinal));
            }
            if is_newest && turn.change.is_none() {
                message.actions.push(iconic(
                    tag(
                        sel,
                        &format!("live/{id}/a/retry"),
                        &words::try_again(EN),
                        format!("chat:retry:{id}"),
                    ),
                    "Refresh",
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
            if self.load != Some(Page::Loading) {
                return None;
            }
            self.load = Some(match status.state() {
                wire::AssistModelState::Ready => engine(Engine::Ready),
                wire::AssistModelState::NoEngine => engine(Engine::NoEngine),
                _ => Page::Failed,
            });
            self.vision_ready = status.vision() == wire::AssistVisionState::Ready;
            if self.load == Some(Page::Failed) {
                let _ = self.refresh_plan(
                    e.door,
                    wire::AssistIntent::Status,
                    wire::AssistMobileData::Keep,
                );
            }
            return Some(self.next_delete());
        }
        if self.session_id != Some(event.session_id) {
            return None;
        }
        if let Some(K::Saved(saved)) = &event.kind {
            if let Some(target) = self.turn_mut(event.turn_id).and_then(|t| t.retry_of.take()) {
                self.drop_last(&target);
            }
            if self
                .thread_id
                .as_ref()
                .is_some_and(|id| *id != saved.thread_id)
            {
                for turn in &mut self.live_turns {
                    if turn.turn_id != event.turn_id
                        && let Some(change) = &mut turn.change
                    {
                        change.undo.clear();
                        if change.state == ChangeState::Proposed {
                            change.state = ChangeState::Dismissed;
                        }
                    }
                }
            }
            if let Some(turn) = self.turn_mut(event.turn_id) {
                turn.saved_ordinal = Some(saved.assistant_ordinal);
            }
            self.thread_id = Some(saved.thread_id.clone());
            if !saved.thread_title.is_empty() {
                self.thread_title = Some(saved.thread_title.clone());
            }
            return Some(Outcome::default());
        }
        let turn = self.turn_mut(event.turn_id)?;
        if turn.end != End::Streaming {
            return None;
        }
        match event.kind.as_ref()? {
            K::Activity(activity) => {
                let (_, app) = app_of_kind(&activity.app);
                let app = if app.is_empty() {
                    app_words(&activity.app)
                } else {
                    app
                };
                let preview = centraid_domain::catalogue::ACTIONS
                    .iter()
                    .any(|a| a.name() == activity.tool);
                let (status, step) = if preview {
                    (words::previewing(EN), words::preview_step(EN))
                } else {
                    (words::activity(EN), words::lookup(EN))
                };
                turn.activity = fill(&status, &[("app", &app)]);
                turn.activity_steps.push(fill(&step, &[("app", &app)]));
            }
            K::Cards(cards) => turn.cards.clone_from(&cards.cards),
            K::Token(token) => {
                if turn.text.is_empty() || !turn.activity_steps.is_empty() {
                    turn.activity = words::writing(EN);
                }
                turn.text.push_str(&token.text);
            }
            K::Pending(pending) => turn.change = Some(proposed(pending.clone())),
            K::Answer(answer) => {
                turn.activity.clear();
                turn.end = End::Answered;
                turn.text = if answer.pending.is_some() {
                    String::new()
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
        turn.change = None;
        match reason {
            R::Cancelled => turn.end = End::Stopped,
            R::TooLong | R::ModelAbsent => {
                turn.end = End::Failed;
                if fields.value(DRAFT).unwrap_or_default().is_empty() && self.picked.is_empty() {
                    if let Some(failed) = self.live_turns.pop() {
                        set_draft(fields, &failed.question);
                        self.picked = failed.attachments;
                    }
                    self.too_long = reason == R::TooLong;
                }
                if reason == R::ModelAbsent {
                    self.plan = None;
                    self.load = None;
                }
            }
            R::VisionAbsent => {
                turn.end = End::Failed;
                self.vision_ready = false;
                return Some(Outcome::refuse(&words::photo_unavailable(EN)));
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
        let models_dir = door.device_facts()?.models_dir;
        if self.active_file.is_some() {
            return Some(Outcome::default());
        }
        if self.load == Some(engine(Engine::Ready))
            && let Some(plan) = self.plan.as_ref()
        {
            let status = assist_call(
                door,
                wire::assist_request::Kind::Status(wire::AssistStatusRequest {
                    model_path: plan.load_path.clone(),
                    projector_path: plan.projector_path.clone(),
                }),
            );
            if matches!(status, Some(wire::assist_response::Kind::Status(s)) if s.state() != wire::AssistModelState::Ready)
            {
                self.load = None;
                self.vision_ready = false;
            }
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
                allow_cellular: file.allow_mobile_data && !file.waits_for_wifi,
            }),
        });
        Outcome::effect(&format!("chat:download:{}", self.download_gen), effect)
    }

    fn finished(&mut self, door: &dyn Door, ok: bool) -> Outcome {
        let which = self
            .active_file
            .as_ref()
            .map_or(wire::AssistFinishedWhich::Model, finished_which_for_file);
        let facts = door
            .device_facts()
            .and_then(|f| f.facts)
            .unwrap_or_default();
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

    fn ensure_session(&mut self, door: &dyn Door, thread_id: Option<&str>) -> Option<u64> {
        if let Some(id) = self.session_id {
            return Some(id);
        }
        let resp = assist_call(
            door,
            wire::assist_request::Kind::Start(wire::AssistStartRequest {
                app: String::new(),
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
        retry: Option<Last>,
        origin: &super::ui::ChatOrigin,
    ) -> Outcome {
        let Some(session_id) = self.ensure_session(door, thread) else {
            return Outcome::refuse(&words::failed_notice(EN));
        };
        // Keep the original exchange visible until a branch actually saves. A retry
        // of an interrupted attempt inherits its target, an ordinary send never does.
        let retry_of = match retry {
            Some(Last::Live(id))
                if self
                    .live_turns
                    .last()
                    .is_some_and(|t| t.turn_id == id && t.saved_ordinal.is_none()) =>
            {
                self.live_turns.pop().and_then(|t| t.retry_of)
            }
            other => other,
        };
        let regenerate = retry_of.is_some() && self.thread_id.is_some();
        self.next_turn_id = self.next_turn_id.saturating_add(1);
        let turn_id = self.next_turn_id;
        for previous in &mut self.live_turns {
            if previous.turn_id.saturating_add(2) <= turn_id {
                for attachment in &mut previous.attachments {
                    if matches!(
                        attachment.kind,
                        Some(wire::assist_attachment::Kind::ImageBytes(_))
                    ) {
                        attachment.kind = None;
                    }
                    attachment.ocr_lines.clear();
                }
            }
        }
        self.too_long = false;
        self.live_turns.push(LiveTurn {
            turn_id,
            saved_ordinal: None,
            retry_of,
            question: question.clone(),
            attachments: attachments.clone(),
            text: String::new(),
            activity: if attachments.is_empty() {
                words::thinking(EN)
            } else if attachments.iter().any(is_document) {
                words::reading_document(EN)
            } else {
                words::reading_photo(EN)
            },
            activity_steps: Vec::new(),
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
                focused_entity_id: origin.focused.clone(),
                visible_entity_ids: origin.visible.clone(),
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
        if let Some(ordinal) = tag.strip_prefix("chat:branch:") {
            let id = self.thread_id.as_deref()?;
            let ordinal = ordinal.parse::<i64>().ok()?;
            return Some(
                match door.command_result(
                    "thread.branch",
                    &serde_json::json!({"id":id,"ordinal":ordinal}),
                ) {
                    Ok(value) => Outcome::push(&format!("chat/{}", value.get("id")?.as_str()?)),
                    Err(error) => Outcome::refuse(&error.0),
                },
            );
        }
        if let Some(index) = tag.strip_prefix("chat:fork:") {
            let seed = self.forks.get(index.parse::<usize>().ok()?)?;
            return Some(Outcome {
                nav: super::screen::Nav::ChatDraft(seed.clone()),
                ..Default::default()
            });
        }
        if let Some(index) = tag.strip_prefix("chat:snippet:") {
            return Some(copy(self.snippets.get(index.parse::<usize>().ok()?)?));
        }
        if let Some(index) = tag.strip_prefix("chat:quote:") {
            let quote = self.quotes.get(index.parse::<usize>().ok()?)?;
            let current = e.ui.fields.value(DRAFT).unwrap_or_default();
            let quoted = quote
                .lines()
                .map(|line| format!("> {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            let draft = format!("{quoted}\n\n{current}");
            if draft.chars().count() > DRAFT_MAX_CHARS {
                return Some(Outcome::refuse(&words::draft_full(EN)));
            }
            set_draft(&mut e.ui.fields, &draft);
            return Some(Outcome::default());
        }
        if let Some(kind) = tag.strip_prefix("chat:refine:") {
            let request = if kind == "continue" {
                words::continue_answer(EN)
            } else {
                words::shorter(EN)
            };
            let current = e.ui.fields.value(DRAFT).unwrap_or_default();
            if !current.is_empty() {
                return Some(Outcome::refuse(&words::keep_draft(EN)));
            }
            set_draft(&mut e.ui.fields, &request);
            return Some(Outcome::default());
        }
        if let Some(index) = tag
            .strip_prefix("chat:unattach:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            if index < self.picked.len() {
                let removed = self.picked.remove(index);
                if self.editing == Some(Last::Vault)
                    && self.saved_image_missing
                    && !is_document(&removed)
                {
                    self.needs_source = true;
                }
            }
            return Some(Outcome::default());
        }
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
                return Some(self.plan_and_fetch(
                    door,
                    self.mobile_intent(),
                    wire::AssistMobileData::Keep,
                ));
            }
            "chat:plan:ask_cellular" => {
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
                let _ =
                    self.refresh_plan(door, self.mobile_intent(), wire::AssistMobileData::Allow);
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
                self.load = None;
                self.plan = None;
                let _ = self.refresh_plan(
                    door,
                    wire::AssistIntent::Status,
                    wire::AssistMobileData::Keep,
                );
                return Some(Outcome::default());
            }
            "chat:attach" => {
                return Some(Outcome::effect(
                    "chat:picked",
                    wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto {
                        for_chat: true,
                        ..wire::ShellPickPhoto::default()
                    }),
                ));
            }
            "chat:picked" => {
                if let Input::Effect(result) = input
                    && let Some(wire::shell_effect_result::Outcome::Picked(picked)) =
                        &result.outcome
                    && let Some(item) = picked.items.first()
                    && matches!(item.media_type.as_str(), "image/jpeg" | "image/png")
                    && !item.chat_image.is_empty()
                    && item.chat_image.len() <= 1024 * 1024
                {
                    self.picked.retain(is_document);
                    self.needs_source = false;
                    self.picked.push(wire::AssistAttachment {
                        label: item.name.clone(),
                        ocr_lines: item.ocr_lines.clone(),
                        kind: Some(wire::assist_attachment::Kind::ImageBytes(
                            wire::AssistImageBytes {
                                mime: item.media_type.clone(),
                                content: item.chat_image.clone(),
                            },
                        )),
                    });
                } else if matches!(input, Input::Effect(result) if matches!(result.outcome, Some(wire::shell_effect_result::Outcome::Failed(_) | wire::shell_effect_result::Outcome::Picked(_))))
                {
                    return Some(Outcome::refuse(&words::photo_unreadable(EN)));
                }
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
                self.picked.clear();
                self.needs_source = false;
                set_draft(&mut e.ui.fields, "");
                return Some(Outcome::default());
            }
            "chat:send" => {
                if self.streaming() {
                    return Some(Outcome::default());
                }
                let text =
                    e.ui.fields
                        .value(DRAFT)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                if self.needs_source {
                    return Some(Outcome::refuse(&words::reattach(EN)));
                }
                let text = if !text.is_empty() {
                    text
                } else if !self.picked.is_empty() {
                    words::describe_image(EN)
                } else {
                    return Some(Outcome::default());
                };
                set_draft(&mut e.ui.fields, "");
                let attachments = std::mem::take(&mut self.picked);
                let retry = self.editing.take();
                return Some(self.send(door, thread, text, attachments, retry, &e.ui.chat_origin));
            }
            _ => {}
        }
        if tag == "chat:examples" {
            self.examples_open = !self.examples_open;
            return Some(Outcome::default());
        }
        if let Some(i) = tag.strip_prefix("chat:suggest:") {
            let prompt = self.suggestions.as_ref()?.get(i.parse::<usize>().ok()?)?;
            if !e.ui.fields.value(DRAFT).unwrap_or_default().is_empty() {
                return Some(Outcome::refuse(&words::keep_draft(EN)));
            }
            set_draft(&mut e.ui.fields, prompt);
            self.examples_open = false;
            return Some(Outcome::default());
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
        if (tag.starts_with("chat:edit:") || tag.starts_with("chat:retry:"))
            && (self.editing.is_some()
                || !self.picked.is_empty()
                || !e.ui.fields.value(DRAFT).unwrap_or_default().is_empty())
        {
            return Some(Outcome::refuse(&words::keep_draft(EN)));
        }
        if let Some(id) = tag.strip_prefix("chat:edit:") {
            let last = match id {
                "vault" => self.last(vault_last).filter(|(l, _)| *l == Last::Vault),
                id => {
                    let id = id.parse::<u64>().ok()?;
                    self.last(vault_last).filter(|(l, _)| *l == Last::Live(id))
                }
            }?;
            self.needs_source = last.0 == Last::Vault && self.saved_image_missing;
            self.picked = match last.0 {
                Last::Vault => self.saved_attachments.clone(),
                Last::Live(id) => self
                    .live_turns
                    .iter()
                    .find(|turn| turn.turn_id == id)?
                    .attachments
                    .clone(),
            };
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
            let attachments = match &last {
                Last::Live(id) => self
                    .live_turns
                    .iter()
                    .find(|t| t.turn_id == *id)?
                    .attachments
                    .clone(),
                Last::Vault if self.saved_image_missing => {
                    self.editing = Some(Last::Vault);
                    self.needs_source = true;
                    self.picked.clone_from(&self.saved_attachments);
                    set_draft(&mut e.ui.fields, &question);
                    return Some(Outcome::default());
                }
                Last::Vault => self.saved_attachments.clone(),
            };
            return Some(self.send(
                door,
                thread,
                question,
                attachments,
                Some(last),
                &e.ui.chat_origin,
            ));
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
        if let Some(rest) = tag.strip_prefix("chat:chip:") {
            let (owner, chip_id) = rest.split_once(':')?;
            let owner = owner.parse().ok()?;
            let chip_kind = self
                .turn_mut(owner)?
                .answer
                .as_ref()?
                .chips
                .iter()
                .find(|chip| chip.id == chip_id)?
                .kind();
            let session_id = self.ensure_session(door, thread)?;
            self.next_turn_id = self.next_turn_id.saturating_add(1);
            let turn_id = self.next_turn_id;
            let resp = assist_call(
                door,
                wire::assist_request::Kind::ChipTap(wire::AssistChipTapRequest {
                    session_id,
                    turn_id,
                    chip_id: chip_id.to_owned(),
                    tz: tz(door),
                    field_name: String::new(),
                    value: String::new(),
                }),
            );
            let Some(wire::assist_response::Kind::Sent(sent)) = resp else {
                return Some(Outcome::refuse(&words::failed_notice(EN)));
            };
            let Some(wire::assist_sent::Outcome::Answered(mut answer)) = sent.outcome else {
                return Some(Outcome::refuse(&words::failed_notice(EN)));
            };
            let turn = self.turn_mut(owner)?;
            if chip_kind == wire::AssistChipKind::ShowMore {
                let mut previous = turn.answer.take()?.cards;
                let mut seen = previous
                    .iter()
                    .map(|c| (c.entity.clone(), c.id.clone()))
                    .collect::<std::collections::BTreeSet<_>>();
                previous.extend(
                    answer
                        .cards
                        .drain(..)
                        .filter(|c| seen.insert((c.entity.clone(), c.id.clone()))),
                );
                answer.cards = previous;
                answer.text.clone_from(&turn.text);
            } else {
                turn.text.clone_from(&answer.text);
            }
            turn.change = answer.pending.clone().map(proposed);
            turn.answer = Some(*answer);
            return Some(Outcome::default());
        }
        if let Some(rest) = tag.strip_prefix("chat:field:") {
            let mut parts = rest.split(':');
            let owner: u64 = parts.next()?.parse().ok()?;
            let field_idx: usize = parts.next()?.parse().ok()?;
            let opt_idx: usize = parts.next()?.parse().ok()?;
            let (field_name, chip_id, value) = {
                let change = self.turn_mut(owner)?.change.as_ref()?;
                if change.state != ChangeState::Proposed {
                    return Some(Outcome::default());
                }
                let field = change.pending.fields.get(field_idx)?;
                let option = field.options.get(opt_idx)?;
                (field.name.clone(), option.id.clone(), option.value.clone())
            };
            let session_id = self.ensure_session(door, thread)?;
            self.next_turn_id = self.next_turn_id.saturating_add(1);
            let turn_id = self.next_turn_id;
            let resp = assist_call(
                door,
                wire::assist_request::Kind::ChipTap(wire::AssistChipTapRequest {
                    session_id,
                    turn_id,
                    chip_id,
                    tz: tz(door),
                    field_name,
                    value,
                }),
            );
            let Some(wire::assist_response::Kind::Sent(sent)) = resp else {
                return Some(Outcome::refuse(&words::failed_notice(EN)));
            };
            let Some(wire::assist_sent::Outcome::Answered(answer)) = sent.outcome else {
                return Some(Outcome::refuse(&words::failed_notice(EN)));
            };
            let turn = self.turn_mut(owner)?;
            turn.text = if answer.pending.is_some() {
                String::new()
            } else {
                answer.text.clone()
            };
            turn.change = answer.pending.clone().map(proposed);
            turn.answer = Some(*answer);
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
            .filter(|c| c.state == ChangeState::Proposed && (!confirm || !needs_input(&c.pending)))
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
        let result = if inverse.app == "shell" && inverse.action == "history.restore_many" {
            restore_receipt(input).and_then(|receipt| door.undo_assist_receipt(&receipt).ok())
        } else {
            door.act(&Act::new(&inverse.action, Json::Object(input)))
                .ok()
                .map(|_| ())
        };
        match result {
            Some(()) => {
                if let Some(slot) = change.undone.get_mut(step) {
                    *slot = true;
                }
                Outcome::default()
            }
            None => {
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

/// The scalar Assist value wire encodes each revision-receipt array as JSON text.
fn restore_receipt(input: serde_json::Map<String, Json>) -> Option<Json> {
    let mut receipt = serde_json::Map::new();
    for (key, value) in input {
        if !matches!(
            key.as_str(),
            "items"
                | "trash_items"
                | "statement_layouts"
                | "checkpoints"
                | "measurements"
                | "budgets"
        ) {
            return None;
        }
        let rows = serde_json::from_str::<Vec<Json>>(value.as_str()?).ok()?;
        receipt.insert(key, Json::Array(rows));
    }
    (!receipt.is_empty()).then_some(Json::Object(receipt))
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

/// The columns a member never reads on a card: the vault's own bookkeeping.
const INTERNAL_COLUMNS: &[&str] = &[
    "archived",
    "position",
    "starred",
    "deleted",
    "deleted at",
    "created at",
    "updated at",
    "edit version",
    "rev",
    "revision",
    "sort",
    "order",
];

/// The edit lines worth a member's eye: a value that really moved, not a column filling in from
/// empty and not the vault's bookkeeping. A plain add has none, so its card is title and meta.
fn shown_changes(raw: &str) -> String {
    raw.lines()
        .filter_map(|line| {
            let (name, moved) = line.split_once(": ")?;
            let (from, _) = moved.split_once(" → ")?;
            (from != "empty" && !INTERNAL_COLUMNS.contains(&name)).then_some(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn needs_input(pending: &wire::AssistPending) -> bool {
    !pending.ready
}

fn change_fields(sel: &mut Sel, turn_id: u64, change: &Change) -> Vec<wire::RoomChatChangeField> {
    change
        .pending
        .fields
        .iter()
        .enumerate()
        .map(|(field_idx, field)| {
            let value = if !field.display_value.is_empty() {
                field.display_value.clone()
            } else if field.missing || field.ambiguous {
                "Choose…".to_owned()
            } else {
                String::new()
            };
            let choices = if change.state == ChangeState::Proposed {
                field
                    .options
                    .iter()
                    .enumerate()
                    .map(|(opt_idx, option)| {
                        tag(
                            sel,
                            &format!("live/{turn_id}/field/{field_idx}/choice/{opt_idx}"),
                            &option.label,
                            format!("chat:field:{turn_id}:{field_idx}:{opt_idx}"),
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
            wire::RoomChatChangeField {
                key: field.name.clone(),
                label: field.label.clone(),
                value,
                missing: field.missing,
                ambiguous: field.ambiguous,
                question: if change.state == ChangeState::Proposed
                    && (field.missing || field.ambiguous)
                {
                    field.question.clone()
                } else {
                    String::new()
                },
                action: None,
                choices,
            }
        })
        .collect()
}

// Describe the operation that Core previewed. Never infer a write from the question.
fn step_labels(step: &wire::AssistPendingStep) -> Option<(String, String)> {
    let kind = kind_word(&step.kind);
    let (action, result) = match step.verb.as_str() {
        "add" | "create" => (words::change_add(EN), words::change_added(EN)),
        "complete" => (words::change_complete(EN), words::change_completed(EN)),
        "edit" | "update" | "rename" => (words::change_edit(EN), words::change_updated(EN)),
        "reschedule" => (words::change_reschedule(EN), words::change_rescheduled(EN)),
        "trash" => (words::change_trash(EN), words::change_trashed(EN)),
        "delete" => (words::change_delete(EN), words::change_deleted(EN)),
        "remove" => (words::change_remove(EN), words::change_removed(EN)),
        "cancel" => (words::change_cancel(EN), words::change_canceled(EN)),
        _ => return None,
    };
    Some((
        fill(&action, &[("kind", &kind)]),
        fill(&result, &[("kind", &crate::strings::enum_words(&kind))]),
    ))
}

fn change_card(sel: &mut Sel, turn_id: u64, change: &Change) -> wire::RoomChatChange {
    let total = change.pending.steps.len() + change.pending.more as usize;
    let labels = if total > 1 {
        let count = total.to_string();
        Some((
            fill(&words::change_many(EN), &[("count", &count)]),
            fill(&words::change_done_many(EN), &[("count", &count)]),
        ))
    } else {
        change.pending.steps.first().and_then(step_labels)
    };
    let specific = labels.is_some();
    let (confirm_label, result_label) =
        labels.unwrap_or_else(|| (words::change_apply(EN), words::change_done(EN)));
    let waiting_input = change.state == ChangeState::Proposed && needs_input(&change.pending);
    let mut card = wire::RoomChatChange {
        destructive: change.pending.destructive,
        remaining: match change.pending.more {
            0 => String::new(),
            1 => words::one_more_change(EN),
            count => fill(&words::more_changes(EN), &[("count", &count.to_string())]),
        },
        fields: change_fields(sel, turn_id, change),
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
            title: match step_labels(step) {
                _ if step.title.is_empty() => step.summary.clone(),
                None if !step.summary.is_empty() => step.summary.clone(),
                Some((action, _)) if total > 1 && change.state == ChangeState::Proposed => fill(
                    &words::change_step(EN),
                    &[("action", &action), ("name", &step.title)],
                ),
                _ => step.title.clone(),
            },
            meta,
            changes: shown_changes(&step.changes),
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
                row.undo = Some(iconic(
                    tag(
                        sel,
                        &format!("live/{turn_id}/change/{idx}/undo"),
                        &words::undo(EN),
                        format!("chat:undo:{turn_id}:{idx}"),
                    ),
                    "Reset",
                ));
            }
        }
        card.steps.push(row);
    }
    if change.state == ChangeState::Proposed
        && !change.pending.editor_route.is_empty()
        && let Some(route_key) = assist_route_to_room_key(&change.pending.editor_route)
    {
        card.open_editor = Some(action(
            sel,
            &format!("live/{turn_id}/change/open_editor"),
            &words::change_editor(EN),
            Handler::Open(route_key),
        ));
    }
    let all_undone = change.state == ChangeState::Done
        && !change.undone.is_empty()
        && change.undone.iter().all(|u| *u);
    card.state = match &change.state {
        ChangeState::Proposed if waiting_input => wire::RoomChatChangeState::NeedsInput,
        ChangeState::Proposed => wire::RoomChatChangeState::Proposed,
        ChangeState::Done if all_undone => wire::RoomChatChangeState::Undone,
        ChangeState::Done => wire::RoomChatChangeState::Done,
        ChangeState::NotDone(_) => wire::RoomChatChangeState::NotDone,
        ChangeState::Dismissed => wire::RoomChatChangeState::Dismissed,
    } as i32;
    match &change.state {
        ChangeState::Proposed => {
            card.heading = if waiting_input {
                words::change_need(EN)
            } else if !specific {
                words::change_review(EN)
            } else {
                fill(&words::change_question(EN), &[("action", &confirm_label)])
            };
            let mut confirm_action = tag(
                sel,
                &format!("live/{turn_id}/change/confirm"),
                &confirm_label,
                format!("chat:confirm:{turn_id}"),
            );
            confirm_action.enabled = !waiting_input;
            card.actions = vec![
                confirm_action,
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
            card.heading = result_label;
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
        suggest: None,
        submit_selector_id: String::new(),
        row: false,
    };
    (
        sel.on("composer/text", Handler::Field(DRAFT.to_owned())),
        text,
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::room::door::{Done, Refused};
    use crate::room::ui::Ui;

    struct ProposalDoor {
        sends: RefCell<Vec<bool>>,
        chip_taps: RefCell<Vec<wire::AssistChipTapRequest>>,
        next_pending: wire::AssistPending,
    }

    impl Door for ProposalDoor {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
            let Some(wire::request::Kind::Assist(assist)) = &request.kind else {
                return Err(Refused("unexpected request".to_owned()));
            };
            match &assist.kind {
                Some(wire::assist_request::Kind::Send(send)) => {
                    self.sends.borrow_mut().push(send.regenerate);
                    Ok(wire::Response {
                        kind: Some(wire::response::Kind::Assist(wire::AssistResponse {
                            kind: Some(wire::assist_response::Kind::Sent(
                                wire::AssistSent::default(),
                            )),
                        })),
                    })
                }
                Some(wire::assist_request::Kind::ChipTap(tap)) => {
                    self.chip_taps.borrow_mut().push(tap.clone());
                    Ok(wire::Response {
                        kind: Some(wire::response::Kind::Assist(wire::AssistResponse {
                            kind: Some(wire::assist_response::Kind::Sent(wire::AssistSent {
                                outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(
                                    wire::AssistAnswer {
                                        text: String::new(),
                                        pending: Some(self.next_pending.clone()),
                                        ..Default::default()
                                    },
                                ))),
                                ..Default::default()
                            })),
                        })),
                    })
                }
                _ => Err(Refused("unexpected assist request".to_owned())),
            }
        }
    }

    #[test]
    fn an_interrupted_retry_only_branches_again_on_explicit_retry() {
        let mut state = AssistChatState {
            session_id: Some(7),
            thread_id: Some("original".into()),
            ..Default::default()
        };
        let door = ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::default(),
            next_pending: Default::default(),
        };
        let mut ui = Ui::default();
        let mut e = Event {
            ui: &mut ui,
            door: &door,
        };
        for (id, tag, reason) in [
            (1, "chat:retry:vault", wire::AssistRefusalReason::Cancelled),
            (2, "chat:retry:1", wire::AssistRefusalReason::NoToolFits),
        ] {
            state
                .handle_event(&mut e, Some("original"), Some("First"), tag, &Input::Tap)
                .unwrap();
            state
                .on_assist(
                    &mut e,
                    &wire::AssistEvent {
                        session_id: 7,
                        turn_id: id,
                        kind: Some(wire::assist_event::Kind::Failed(wire::AssistRefusal {
                            reason: reason as i32,
                            ..Default::default()
                        })),
                    },
                )
                .unwrap();
            assert_eq!(state.hidden_vault, 0);
        }
        set_draft(&mut e.ui.fields, "New question");
        state
            .handle_event(
                &mut e,
                Some("original"),
                Some("First"),
                "chat:send",
                &Input::Tap,
            )
            .unwrap();
        assert_eq!(*door.sends.borrow(), [true, true, false]);
        assert_eq!(state.live_turns.last().unwrap().question, "New question");
    }

    fn incomplete_pending() -> wire::AssistPending {
        wire::AssistPending {
            pending_id: "p1".to_owned(),
            ready: false,
            op: "transaction.add".to_owned(),
            editor_route: "@screen.money/txn/new".to_owned(),
            steps: vec![wire::AssistPendingStep {
                verb: "add".to_owned(),
                kind: "txn".to_owned(),
                title: "Coffee".to_owned(),
                ..Default::default()
            }],
            fields: vec![
                wire::AssistProposalField {
                    name: "amount".to_owned(),
                    label: "Amount".to_owned(),
                    display_value: "$5.00".to_owned(),
                    ..Default::default()
                },
                wire::AssistProposalField {
                    name: "account".to_owned(),
                    label: "Account".to_owned(),
                    display_value: String::new(),
                    missing: true,
                    question: "Which account?".to_owned(),
                    options: vec![
                        wire::AssistProposalOption {
                            id: "opt-checking".to_owned(),
                            label: "Checking".to_owned(),
                            value: "acc_checking".to_owned(),
                        },
                        wire::AssistProposalOption {
                            id: "opt-cash".to_owned(),
                            label: "Cash".to_owned(),
                            value: "acc_cash".to_owned(),
                        },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn activity_shows_real_operations_and_stops_with_the_answer() {
        use wire::assist_event::Kind as K;
        let mut state = AssistChatState {
            session_id: Some(7),
            live_turns: vec![LiveTurn {
                turn_id: 1,
                saved_ordinal: None,
                retry_of: None,
                question: "Today?".into(),
                attachments: Vec::new(),
                text: String::new(),
                activity: words::thinking(EN),
                activity_steps: Vec::new(),
                end: End::Streaming,
                answer: None,
                cards: Vec::new(),
                change: None,
            }],
            ..Default::default()
        };
        let door = ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::default(),
            next_pending: Default::default(),
        };
        let mut ui = Ui::default();
        let mut event = Event {
            ui: &mut ui,
            door: &door,
        };
        let push = |kind| wire::AssistEvent {
            session_id: 7,
            turn_id: 1,
            kind: Some(kind),
        };
        let lookup = push(K::Activity(wire::AssistActivity {
            app: "calendar".into(),
            tool: "event".into(),
        }));
        state.on_assist(&mut event, &lookup);
        assert_eq!(state.live_turns[0].activity, "Looking in Calendar…");
        let token = push(K::Token(wire::AssistToken {
            text: "Lunch".into(),
        }));
        state.on_assist(&mut event, &token);
        assert_eq!(state.live_turns[0].activity, "Writing reply…");
        let stop = push(K::Failed(wire::AssistRefusal {
            reason: wire::AssistRefusalReason::Cancelled as i32,
            ..Default::default()
        }));
        state.on_assist(&mut event, &stop);
        assert!(state.on_assist(&mut event, &token).is_none());
        let answer = &state.messages(&mut Sel::new())[1];
        assert!(!answer.streaming);
        assert!(answer.activity.is_empty());
        assert_eq!(answer.activity_steps, ["Calendar · Lookup"]);
        assert_eq!(answer.text, "Lunch");
    }

    #[test]
    fn action_labels_follow_the_preview_and_include_unlisted_items() {
        let mut pending = incomplete_pending();
        pending.ready = true;
        pending.fields.clear();
        pending.steps[0].verb = "reschedule".into();
        pending.steps[0].kind = "event".into();
        pending.steps[0].changes = "starts: today → Friday".into();
        let mut change = proposed(pending);
        let card = change_card(&mut Sel::new(), 1, &change);
        assert_eq!(card.heading, "Reschedule event?");
        assert_eq!(card.actions[0].label, "Reschedule event");
        assert_eq!(card.steps[0].changes, "starts: today → Friday");
        change.pending.more = 3;
        let bulk = change_card(&mut Sel::new(), 1, &change);
        assert_eq!(bulk.actions[0].label, "Apply 4 changes");
        assert!(bulk.steps[0].title.starts_with("Reschedule event"));
        change.state = ChangeState::Done;
        let result = change_card(&mut Sel::new(), 1, &change);
        assert_eq!(result.heading, "4 changes applied");
        assert!(result.actions.is_empty());
    }

    #[test]
    fn a_plain_add_shows_no_column_diffs() {
        let raw = "Bring Ana a card\narchived: empty → false\nposition: empty → 1796153788.0\ntitle: empty → Bring Ana a card";
        assert_eq!(shown_changes(raw), "");
    }

    #[test]
    fn an_edit_keeps_the_values_that_moved_and_drops_bookkeeping() {
        let raw = "Call plumber\ndue: today → Fri 9 Oct\nposition: 1.0 → 2.0\npriority: empty → 2";
        assert_eq!(shown_changes(raw), "due: today → Fri 9 Oct");
    }

    #[test]
    fn incomplete_proposal_renders_needs_input_with_disabled_confirm_and_open_editor() {
        let mut sel = Sel::new();
        let card = change_card(&mut sel, 1, &proposed(incomplete_pending()));
        let handlers = sel.finish().expect("valid selectors");

        assert_eq!(card.state, wire::RoomChatChangeState::NeedsInput as i32);
        assert_eq!(card.heading, "Choose the missing details");
        assert_eq!(card.actions[0].label, "Add transaction");
        assert_eq!(card.fields.len(), 2);
        assert_eq!(card.fields[0].label, "Amount");
        assert_eq!(card.fields[0].value, "$5.00");
        assert!(!card.fields[0].missing);
        assert_eq!(card.fields[1].label, "Account");
        assert_eq!(card.fields[1].value, "Choose…");
        assert!(card.fields[1].missing);
        assert_eq!(card.fields[1].question, "Which account?");
        assert_eq!(card.fields[1].choices.len(), 2);
        assert_eq!(card.fields[1].choices[0].label, "Checking");
        assert!(card.fields[1].choices[0].enabled);

        assert_eq!(card.actions.len(), 2);
        assert!(!card.actions[0].enabled);
        assert!(card.actions[1].enabled);

        let editor = card.open_editor.expect("open_editor populated");
        assert_eq!(editor.label, "Edit details");
        assert_eq!(
            handlers.get(&editor.selector_id),
            Some(&Handler::Open("money/txn/new".to_owned()))
        );
    }

    #[test]
    fn tapping_field_choice_dispatches_chip_tap_and_promotes_proposal_to_ready() {
        let mut state = AssistChatState {
            session_id: Some(7),
            next_turn_id: 1,
            live_turns: vec![LiveTurn {
                turn_id: 1,
                saved_ordinal: None,
                retry_of: None,
                question: "Log $5 coffee".to_owned(),
                attachments: Vec::new(),
                text: String::new(),
                activity: String::new(),
                activity_steps: Vec::new(),
                end: End::Answered,
                answer: None,
                cards: Vec::new(),
                change: Some(proposed(incomplete_pending())),
            }],
            ..Default::default()
        };

        let mut sel = Sel::new();
        let initial_msgs = state.messages(&mut sel);
        let handlers = sel.finish().expect("valid selectors");
        let initial_card = initial_msgs[1].change.as_ref().expect("proposal card");
        let choice_selector = &initial_card.fields[1].choices[0].selector_id;
        let Handler::Tag(choice_tag) = handlers
            .get(choice_selector)
            .cloned()
            .expect("choice handler")
        else {
            panic!("expected tag handler for field choice");
        };

        let ready_pending = wire::AssistPending {
            pending_id: "p1".to_owned(),
            ready: true,
            op: "transaction.add".to_owned(),
            editor_route: "@screen.money/txn/new".to_owned(),
            steps: vec![wire::AssistPendingStep {
                verb: "add".to_owned(),
                kind: "txn".to_owned(),
                title: "Coffee".to_owned(),
                ..Default::default()
            }],
            fields: vec![
                wire::AssistProposalField {
                    name: "amount".to_owned(),
                    label: "Amount".to_owned(),
                    display_value: "$5.00".to_owned(),
                    ..Default::default()
                },
                wire::AssistProposalField {
                    name: "account".to_owned(),
                    label: "Account".to_owned(),
                    display_value: "Checking".to_owned(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let door = ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::new(Vec::new()),
            next_pending: ready_pending,
        };
        let mut ui = Ui::default();
        let mut event = Event {
            ui: &mut ui,
            door: &door,
        };

        let outcome = state.handle_event(&mut event, None, None, &choice_tag, &Input::Tap);
        assert!(outcome.is_some());

        let taps = door.chip_taps.borrow();
        assert_eq!(taps.len(), 1);
        assert_eq!(taps[0].session_id, 7);
        assert_eq!(taps[0].chip_id, "opt-checking");
        assert_eq!(taps[0].field_name, "account");
        assert_eq!(taps[0].value, "acc_checking");

        let mut sel2 = Sel::new();
        let updated_msgs = state.messages(&mut sel2);
        let updated_card = updated_msgs[1].change.as_ref().expect("updated card");
        assert_eq!(
            updated_card.state,
            wire::RoomChatChangeState::Proposed as i32
        );
        assert!(updated_card.actions[0].enabled);
        assert_eq!(updated_card.fields[1].value, "Checking");
        assert!(!updated_card.fields[1].missing);
    }
}
