//! CHAT'S LIVE HALF (#1217): the model's lifecycle from the phone's facts, the transfer the shell
//! runs, and the turns that stream in through `Event.assist` until the vault holds them.

use centraid_api_proto::core_v1 as wire;
use std::collections::BTreeMap;

use centraid_core::assist::reply::{Item, Reply};
use centraid_domain::apps::chat as reads;
use centraid_domain::read::Args;

use super::blocks;
use super::chat::{
    app_from_route, app_of_kind, app_words, assist_route_to_room_key, finished_which_for_file,
    format_bytes,
};
use super::chat_change::{self, Change};
use super::chat_reply::{self, Press, Replies, Said};
use super::door::Door;
use super::field::Fields;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::kit::read::Page;
use crate::strings::{Locale, chat as words, fill};

const EN: Locale = Locale::En;
pub(super) const DRAFT: &str = "chat_draft";
const EDIT: &str = "chat_edit";
const DRAFT_MAX_CHARS: usize = 4000;
const DID_YOU_MEAN: usize = 2;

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

struct LiveTurn {
    turn_id: u64,
    saved_ordinal: Option<i64>,
    retry_of: Option<Last>,
    question: String,
    attachments: Vec<wire::AssistAttachment>,
    text: String,
    activity: String,
    /// The turn asks a saved question again; once saved, its group of versions: `(head, count)`.
    revises: bool,
    group: Option<(i64, usize)>,
    end: End,
    answer: Option<wire::AssistAnswer>,
    /// The words were no command: two questions that do work stand under them.
    unclear: bool,
    change: Option<Change>,
}

/// A message whose foot depends on where it stands: the note under the model's own words, and the
/// questions offered where nothing was understood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Foot {
    Talk,
    Unclear,
}

#[derive(Clone, Debug)]
struct Starter {
    title: String,
    question: String,
    meta: String,
    app: String,
}

enum Question {
    Typed(String),
    Starter(String),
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
    /// What this phone keeps of the box: the chat it is kept for, and the words.
    kept: Option<(Option<String>, String)>,
    in_place: bool,
    too_long: bool,
    pub(super) picked: Vec<wire::AssistAttachment>,
    pub(super) saved_attachments: Vec<wire::AssistAttachment>,
    starters: Option<Vec<Starter>>,
    starter_calendars: Option<String>,
    snippets: Vec<String>,
    /// Which version of a group of versions shows, by the group's first question; the newest
    /// when absent. Sending anything returns every group to its newest.
    stepped: BTreeMap<i64, usize>,
    /// The saved versions a live turn is stepped back to.
    back: BTreeMap<i64, super::chat_stored::Exchange>,
    /// The words of each saved message drawn, for Copy.
    pub(super) stored_texts: BTreeMap<i64, String>,
    pub(super) replies: Replies,
    pub(super) feet: BTreeMap<String, Foot>,
    /// What each message says, by its key: the note it can be saved as.
    said: BTreeMap<String, (String, String)>,
    /// The item picked in the newest answer, for the question that comes next.
    about: Option<String>,
    written: u64,
    /// A saved message was written again: the room holding it reads it anew.
    pub(super) rewrote: bool,
    /// The detail of a waiting change its sheet was opened for: the turn and the field.
    detail: Option<(u64, usize)>,
    /// Stored exchanges an Edit or a Try again replaced: the live turn now stands for them.
    pub(super) hidden_vault: usize,
    pub(super) thread_id: Option<String>,
    pub(super) thread_title: Option<String>,
}

pub(super) fn assist_call(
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

/// The model's files on this phone, as the plan names them.
pub(super) struct InstalledModel {
    pub models_dir: String,
    pub names: Vec<String>,
    pub bytes: u64,
    /// A turn is running, or a transfer is.
    pub busy: bool,
}

pub(super) fn installed_model(door: &dyn Door) -> Option<InstalledModel> {
    let facts = door.device_facts()?;
    let Some(wire::assist_response::Kind::Plan(plan)) = assist_call(
        door,
        wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
            models_dir: facts.models_dir.clone(),
            facts: facts.facts,
            intent: wire::AssistIntent::Status as i32,
            mobile_data: wire::AssistMobileData::Keep as i32,
        }),
    ) else {
        return None;
    };
    if plan.installed_bytes == 0 {
        return None;
    }
    // A download of what is on offer, or already named, may be running.
    let transfers = if plan.offer_bytes > 0 {
        match assist_call(
            door,
            wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
                models_dir: facts.models_dir.clone(),
                facts: None,
                intent: wire::AssistIntent::Update as i32,
                mobile_data: wire::AssistMobileData::Keep as i32,
            }),
        ) {
            Some(wire::assist_response::Kind::Plan(update)) => update.fetch,
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let names = [&plan.load_path, &plan.projector_path, &plan.adapter_path]
        .into_iter()
        .filter_map(|path| std::path::Path::new(path).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    Some(InstalledModel {
        models_dir: facts.models_dir,
        names,
        bytes: plan.installed_bytes,
        busy: plan.busy
            || plan
                .fetch
                .iter()
                .chain(&transfers)
                .any(|file| door.download_progress(&file.file_name).is_some()),
    })
}

/// Free the model's memory, so its files can go.
pub(super) fn unload_model(door: &dyn Door) {
    let _ = assist_call(
        door,
        wire::assist_request::Kind::Unload(wire::AssistUnloadRequest {}),
    );
}

fn load_request(plan: &wire::AssistPlan, cache_dir: &str) -> wire::assist_request::Kind {
    wire::assist_request::Kind::Load(wire::AssistLoadRequest {
        model_path: plan.load_path.clone(),
        projector_path: plan.projector_path.clone(),
        adapter_path: plan.adapter_path.clone(),
        cache_dir: cache_dir.to_owned(),
        detach: true,
    })
}

pub(super) fn prepare_model(door: &dyn Door) {
    let Some(facts) = door.device_facts() else {
        return;
    };
    let Some(wire::assist_response::Kind::Plan(plan)) = assist_call(
        door,
        wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
            models_dir: facts.models_dir,
            facts: facts.facts,
            intent: wire::AssistIntent::Status as i32,
            mobile_data: wire::AssistMobileData::Keep as i32,
        }),
    ) else {
        return;
    };
    let usable = matches!(
        plan.stand(),
        wire::AssistStand::UseCurrent | wire::AssistStand::UsePrevious
    );
    if plan.mock || !plan.fetch.is_empty() || !usable || plan.load_path.is_empty() {
        return;
    }
    let status = assist_call(
        door,
        wire::assist_request::Kind::Status(wire::AssistStatusRequest {
            model_path: plan.load_path.clone(),
            projector_path: plan.projector_path.clone(),
        }),
    );
    if matches!(status, Some(wire::assist_response::Kind::Status(s)) if s.state() != wire::AssistModelState::NoEngine)
    {
        let _ = assist_call(door, load_request(&plan, &facts.cache_dir));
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

pub(super) fn tz(door: &dyn Door) -> String {
    door.time_zone()
        .map(|tz| tz.name().to_owned())
        .unwrap_or_default()
}

fn is_document(attachment: &wire::AssistAttachment) -> bool {
    matches!(
        attachment.kind,
        Some(wire::assist_attachment::Kind::VaultDoc(_))
    )
}

impl AssistChatState {
    /// Before the messages of one build are drawn. What a tap in the answer just wrote is read
    /// anew at once, before the vault says so.
    pub(super) fn begin(&mut self, door: &dyn Door) {
        let written = door.undo_generation();
        if std::mem::replace(&mut self.written, written) != written {
            self.forget_reads();
        }
        self.stored_texts.clear();
        self.feet.clear();
        self.replies.begin();
    }

    /// The version of a group that shows: the one stepped to, else the newest.
    pub(super) fn step_of(&self, head: i64, count: usize) -> usize {
        self.stepped
            .get(&head)
            .copied()
            .filter(|index| (1..=count).contains(index))
            .unwrap_or(count)
    }

    /// What Edit and Try again would replace: the live turn when there is one, else the stored one.
    fn replace_tags(&self, vault_replaceable: bool) -> (Option<String>, Option<String>) {
        if self.streaming() {
            return (None, None);
        }
        match self.live_turns.last() {
            Some(turn) if turn.change.is_none() => (
                Some(format!("chat:edit:{}", turn.turn_id)),
                Some(format!("chat:retry:{}", turn.turn_id)),
            ),
            Some(_) => (None, None),
            None if vault_replaceable => (
                Some("chat:edit:vault".to_owned()),
                Some("chat:retry:vault".to_owned()),
            ),
            None => (None, None),
        }
    }

    /// Everything that depends on where a message sits: the long-press menu, the question being
    /// edited, what the edit dims, and what stands under the model's own words.
    pub(super) fn decorate(
        &mut self,
        sel: &mut Sel,
        fields: &mut Fields,
        messages: &mut [wire::RoomChatMessage],
        vault_replaceable: bool,
        door: &dyn Door,
    ) {
        self.snippets.clear();
        self.said.clear();
        let last_question = messages.iter().rposition(|m| m.mine);
        let stepped_back = last_question.is_some_and(|i| {
            messages[i]
                .versions
                .as_ref()
                .is_some_and(|versions| versions.later.is_some())
        });
        let (edit_tag, retry_tag) = if stepped_back {
            (None, None)
        } else {
            self.replace_tags(vault_replaceable)
        };
        let last_answer = messages.iter().rposition(|m| !m.mine);
        let editing = if self.in_place { last_question } else { None };
        for (index, message) in messages.iter_mut().enumerate() {
            let offered = editing.is_none() && !message.streaming;
            let latest = Some(index) == last_answer;
            let mut menu = Vec::new();
            if offered
                && !message.text.is_empty()
                && let Some(copy) = copy_tag(&message.key)
            {
                menu.push(iconic(
                    tag(
                        sel,
                        &format!("{}/menu/copy", message.key),
                        &words::copy(EN),
                        copy,
                    ),
                    "Copy",
                ));
            }
            if offered
                && message.mine
                && Some(index) == last_question
                && let Some(edit) = &edit_tag
            {
                menu.push(iconic(
                    tag(
                        sel,
                        &format!("{}/menu/edit", message.key),
                        &words::edit(EN),
                        edit.clone(),
                    ),
                    "Pencil",
                ));
            }
            if offered
                && !message.mine
                && latest
                && message.change.is_none()
                && let Some(retry) = &retry_tag
            {
                menu.push(iconic(
                    tag(
                        sel,
                        &format!("{}/menu/retry", message.key),
                        &words::try_again(EN),
                        retry.clone(),
                    ),
                    "Refresh",
                ));
                if let Some(ended) = message.ended.as_mut()
                    && ended.failed
                {
                    ended.retry = Some(iconic(
                        tag(
                            sel,
                            &format!("{}/ended/retry", message.key),
                            &words::try_again(EN),
                            retry.clone(),
                        ),
                        "Refresh",
                    ));
                }
            }
            if !menu.is_empty() && !message.text.is_empty() {
                message.select_text_label = words::select_text(EN);
                message.share_label = words::share(EN);
            }
            message.menu = menu;
            if editing == Some(index) {
                message.menu.clear();
                message.edit = Some(self.edit_field(sel, fields));
            }
            message.dimmed = editing.is_some_and(|at| index > at);
            if message.mine || message.text.is_empty() {
                continue;
            }
            if message.change.is_none() && !message.streaming {
                message.read_aloud_label = words::read_aloud(EN);
                message.stop_reading_label = words::stop_reading(EN);
            }
            if message
                .reply
                .as_ref()
                .is_some_and(|reply| reply.lead.is_some())
            {
                continue;
            }
            let key = &message.key;
            message.parts = super::chat_text::parts(sel, key, &message.text, &mut self.snippets);
        }
        self.feet_of(sel, door, messages);
    }

    fn feet_of(&mut self, sel: &mut Sel, door: &dyn Door, messages: &mut [wire::RoomChatMessage]) {
        let starters = if messages
            .last()
            .is_some_and(|last| self.feet.get(&last.key) == Some(&Foot::Unclear))
        {
            self.starters(door).to_vec()
        } else {
            Vec::new()
        };
        let feet: Vec<_> = messages
            .iter()
            .map(|message| self.feet.get(&message.key).copied())
            .collect();
        let answers: Vec<usize> = (0..messages.len())
            .filter(|at| !messages[*at].mine)
            .collect();
        for (nth, &at) in answers.iter().enumerate() {
            let key = messages[at].key.clone();
            match feet[at] {
                Some(Foot::Unclear) if at + 1 == messages.len() => {
                    let buttons = starters
                        .iter()
                        .enumerate()
                        .take(DID_YOU_MEAN)
                        .map(|(i, starter)| {
                            tag(
                                sel,
                                &format!("{key}/starter/{i}"),
                                &starter.title,
                                format!("chat:starter:{i}"),
                            )
                        })
                        .collect::<Vec<_>>();
                    if !buttons.is_empty()
                        && let Some(reply) = &mut messages[at].reply
                    {
                        reply.lead = Some(chat_reply::sentence(&words::did_you_mean(EN)));
                        reply.buttons = buttons;
                    }
                }
                Some(Foot::Talk) => {
                    let next = answers.get(nth + 1).and_then(|next| feet[*next]);
                    if next == Some(Foot::Talk) {
                        continue;
                    }
                    let asked = messages[..at]
                        .iter()
                        .rev()
                        .find(|message| message.mine)
                        .map(|message| message.text.clone())
                        .unwrap_or_default();
                    self.said
                        .insert(key.clone(), (asked, messages[at].text.clone()));
                    messages[at].reply = Some(wire::RoomChatReply {
                        note: words::general_answer(EN),
                        buttons: vec![tag(
                            sel,
                            &format!("{key}/note"),
                            &words::save_as_note(EN),
                            format!("chat:note:{key}"),
                        )],
                        ..Default::default()
                    });
                }
                _ => {}
            }
        }
    }

    fn edit_field(&self, sel: &mut Sel, fields: &mut Fields) -> wire::RoomChatEdit {
        let (text_selector_id, draft) = draft_field(sel, fields, EDIT, "edit/text");
        wire::RoomChatEdit {
            text_selector_id,
            draft: Some(draft),
            cancel: Some(tag(
                sel,
                "edit/cancel",
                &crate::strings::shared::kit_cancel(EN),
                "chat:edit:cancel".to_owned(),
            )),
            send: Some(iconic(
                tag(
                    sel,
                    "edit/send",
                    &words::composer_send(EN),
                    "chat:edit:send".to_owned(),
                ),
                "ArrowUp",
            )),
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
                let started = assist_call(door, load_request(plan, &self.cache_dir));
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

    /// The questions an empty chat opens with, as the core reads them from the vault today.
    fn starters(&mut self, door: &dyn Door) -> &[Starter] {
        // Hiding a calendar writes device state and leaves the vault unchanged.
        let visibility = door.device_get(centraid_core::device::HIDDEN_CALENDARS_KEY);
        if self.starters.is_none() || self.starter_calendars != visibility {
            self.starter_calendars = visibility;
            let starters = match assist_call(
                door,
                wire::assist_request::Kind::Suggest(wire::AssistSuggestRequest {
                    app: String::new(),
                    zone: tz(door),
                }),
            ) {
                Some(wire::assist_response::Kind::Suggestions(s)) => s
                    .starters
                    .into_iter()
                    .map(|s| Starter {
                        title: s.title,
                        question: s.question,
                        meta: s.meta,
                        app: s.app,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            self.starters = Some(starters);
        }
        self.starters.as_deref().unwrap_or_default()
    }

    /// The vault changed: today's starters are read again the next time they are drawn.
    pub(super) fn forget_reads(&mut self) {
        self.starters = None;
        self.replies.forget_reads();
        for turn in &mut self.live_turns {
            if let Some(change) = &mut turn.change {
                change.forget_reads();
            }
        }
    }

    /// An empty chat's greeting and the questions it starts with. While Chat is getting ready the
    /// questions are drawn inert (no selector).
    pub(super) fn opening(
        &mut self,
        sel: &mut Sel,
        fields: &Fields,
        door: &dyn Door,
    ) -> (Option<wire::RoomChatGreeting>, Vec<wire::RoomChatStarter>) {
        if self.too_long {
            return (None, Vec::new());
        }
        let phase = self.phase(door);
        if phase == Some(wire::RoomChatPhase::Unsupported) {
            return (None, Vec::new());
        }
        let inert = phase.is_some();
        let greeting = if phase.is_some_and(|phase| phase != wire::RoomChatPhase::Loading) {
            wire::RoomChatGreeting {
                title: words::setup_greeting_title(EN),
                line: words::setup_greeting_line(EN),
            }
        } else {
            wire::RoomChatGreeting {
                title: words::greeting_title(EN),
                line: words::greeting_line(EN),
            }
        };
        if !fields.value(DRAFT).unwrap_or_default().is_empty()
            || self.streaming()
            || !self.picked.is_empty()
        {
            return (Some(greeting), Vec::new());
        }
        let questions: Vec<Starter> = self.starters(door).to_vec();
        let starters = questions
            .into_iter()
            .enumerate()
            .map(|(i, starter)| wire::RoomChatStarter {
                title: starter.title,
                meta: starter.meta,
                app_key: starter.app,
                selector_id: if inert {
                    String::new()
                } else {
                    sel.on(
                        format!("starter/{i}"),
                        Handler::Tag(format!("chat:starter:{i}")),
                    )
                },
            })
            .collect();
        (Some(greeting), starters)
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
            wire::AssistPlanRefusal::NoMemory | wire::AssistPlanRefusal::UnsupportedPhone => {
                return Some(P::Unsupported);
            }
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
        }
    }

    /// The lifecycle block, or `None` once the model is on the phone: loading it, which every launch
    /// does, is said by the composer alone.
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
                &words::use_cellular(EN),
                "chat:plan:ask_cellular".to_owned(),
            )
        };
        let mut setup = wire::RoomChatSetup {
            phase: phase as i32,
            ..wire::RoomChatSetup::default()
        };
        match phase {
            P::Unspecified | P::Loading => return None,
            P::Checking => {
                setup.title = words::checking_title(EN);
                setup.body = words::checking_body(EN);
            }
            P::Offer => {
                setup.icon = "Smartphone".to_owned();
                setup.title = words::offer_title(EN);
                setup.body = words::offer_body(EN);
                setup.size_label = size;
                setup.actions = vec![wifi(sel), mobile(sel)];
            }
            P::AskMobileData => {
                setup.icon = "Smartphone".to_owned();
                setup.title = words::cellular_title(EN);
                setup.body = fill(&words::cellular_body(EN), &[("size", &size)]);
                setup.size_label = size;
                setup.actions = vec![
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
                ];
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
                    &words::waiting_cellular(EN),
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
                setup.body = if self.plan.as_ref().is_some_and(|plan| {
                    matches!(
                        plan.refusal(),
                        wire::AssistPlanRefusal::NoMemory
                            | wire::AssistPlanRefusal::UnsupportedPhone
                    )
                }) {
                    words::memory_body(EN)
                } else {
                    words::empty_body(EN)
                };
                setup.icon = "Smartphone".to_owned();
                setup.actions = vec![action(
                    sel,
                    "assist/chats",
                    &words::open_chats(EN),
                    Handler::Open(super::chat::THREADS.to_owned()),
                )];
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

    /// The composer: disabled while Chat is getting ready, absent while a question is edited in place.
    pub(super) fn first_question_title(&self) -> Option<String> {
        let title = centraid_vault::chat::title_of(&self.live_turns.first()?.question);
        (!title.is_empty()).then_some(title)
    }

    pub(super) fn composer(
        &mut self,
        sel: &mut Sel,
        fields: &mut Fields,
        door: &dyn Door,
    ) -> Option<wire::RoomChatComposer> {
        use wire::RoomChatPhase as P;
        if self.in_place {
            return None;
        }
        if let Some(phase) = self.phase(door) {
            return Some(wire::RoomChatComposer {
                placeholder: match phase {
                    P::Checking | P::Loading | P::Unspecified => words::composer_getting_ready(EN),
                    P::UpdateNeeded => words::composer_after_update(EN),
                    P::Unsupported | P::LoadFailed => words::composer_unavailable(EN),
                    _ => words::composer_after_download(EN),
                },
                send_label: words::composer_send(EN),
                attach_label: words::composer_attach(EN),
                dictate_label: words::dictate(EN),
                dictate_cancel_label: words::dictate_cancel(EN),
                dictate_accept_label: words::dictate_accept(EN),
                listening_label: words::listening(EN),
                stop_label: words::stop(EN),
                voice_label: words::voice(EN),
                end_voice_label: words::end_voice(EN),
                enabled: false,
                ..wire::RoomChatComposer::default()
            });
        }
        let photos = self.vision_ready || self.plan.as_ref().is_some_and(|p| p.mock);
        let (text_selector_id, draft) = draft_field(sel, fields, DRAFT, "composer/text");
        let streaming = self.streaming();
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
            error: if self.too_long {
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
            dictate_cancel_label: words::dictate_cancel(EN),
            dictate_accept_label: words::dictate_accept(EN),
            listening_label: words::listening(EN),
            attachments,
        })
    }

    /// The turn's group of versions, once the vault has saved it as a version of an earlier question.
    fn fill_groups(&mut self, b: &mut Build<'_>) {
        let Some(thread) = self.thread_id.clone() else {
            return;
        };
        for turn in &mut self.live_turns {
            let (true, None, Some(saved)) = (turn.revises, turn.group, turn.saved_ordinal) else {
                continue;
            };
            b.read(&reads::VERSION_GROUP.decl);
            b.read(&reads::VERSIONS.decl);
            let Ok(found) = b.run(
                &reads::VERSION_GROUP,
                &Args::new()
                    .text("thread_id", &thread)
                    .int("ordinal", saved - 1),
            ) else {
                continue;
            };
            let Some(&head) = found.rows.first() else {
                continue;
            };
            if let Ok(versions) = b.run(
                &reads::VERSIONS,
                &Args::new().text("thread_id", &thread).int("head", head),
            ) && versions.rows.len() > 1
            {
                turn.group = Some((head, versions.rows.len()));
            }
        }
    }

    /// The saved version a live turn is stepped back to, as the messages that stand for it.
    fn stepped_messages(
        &mut self,
        b: &mut Build<'_>,
        thread: &str,
        group: (i64, usize, usize),
    ) -> Option<Vec<wire::RoomChatMessage>> {
        let (head, index, count) = group;
        let question = super::chat_stored::version_ordinal(b, thread, head, index).ok()??;
        if let std::collections::btree_map::Entry::Vacant(slot) = self.back.entry(question) {
            slot.insert(super::chat_stored::load_exchange(b, thread, question).ok()?);
        }
        let exchange = &self.back[&question];
        let mut out = Vec::new();
        for (n, row) in exchange.rows.iter().enumerate() {
            let mut drawing = super::chat_stored::Drawing {
                texts: &mut self.stored_texts,
                replies: &mut self.replies,
                feet: &mut self.feet,
                reveal: None,
            };
            let mut message = super::chat_stored::message(b, &mut drawing, row, &exchange.parts);
            if n == 0 {
                message.versions =
                    Some(super::chat_stored::control(&mut b.sel, head, index, count));
            }
            out.push(message);
        }
        Some(out)
    }

    /// The live turns as messages; where each one sits decides what is offered on it.
    pub(super) fn messages(&mut self, b: &mut Build<'_>) -> Vec<wire::RoomChatMessage> {
        self.fill_groups(b);
        let thread = self.thread_id.clone().unwrap_or_default();
        let mut out = Vec::new();
        let mut turns = std::mem::take(&mut self.live_turns);
        for turn in &mut turns {
            let id = turn.turn_id;
            let group = turn
                .group
                .map(|(head, count)| (head, self.step_of(head, count), count));
            if let Some((head, index, count)) = group
                && index < count
                && let Some(mut back) = self.stepped_messages(b, &thread, (head, index, count))
            {
                out.append(&mut back);
                continue;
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
                versions: group.map(|(head, index, count)| {
                    super::chat_stored::control(&mut b.sel, head, index, count)
                }),
                ..wire::RoomChatMessage::default()
            });
            out.push(self.answer_message(b, turn));
        }
        self.live_turns = turns;
        out
    }

    fn answer_message(&mut self, b: &mut Build<'_>, turn: &mut LiveTurn) -> wire::RoomChatMessage {
        let id = turn.turn_id;
        let key = format!("live/{id}/a");
        let mut message = wire::RoomChatMessage {
            key: key.clone(),
            text: turn.text.clone(),
            streaming: turn.end == End::Streaming,
            looking: turn.activity.clone(),
            ended: match turn.end {
                End::Streaming | End::Answered => None,
                End::Stopped => Some(wire::RoomChatEnded {
                    label: words::outcome_stopped(EN),
                    failed: false,
                    retry: None,
                }),
                End::Failed => Some(wire::RoomChatEnded {
                    label: words::did_not_finish(EN),
                    failed: true,
                    retry: None,
                }),
            },
            ..wire::RoomChatMessage::default()
        };
        if let Some(change) = &mut turn.change {
            let said = change.ended();
            if let Some(said) = said {
                let (mut reply, text) = self.replies.draw(b, &key, &said);
                if change.can_undo() {
                    reply.buttons.push(iconic(
                        tag(
                            &mut b.sel,
                            &format!("{key}/undo"),
                            &words::undo(EN),
                            format!("chat:undo:{id}"),
                        ),
                        "Reset",
                    ));
                }
                message.reply = Some(reply);
                message.text = text;
            } else {
                let (asks, card) = change.draw(b, &key, id);
                message.reply = Some(chat_reply::saying(&asks));
                message.change = Some(card);
                message.text = asks;
            }
            return message;
        }
        if turn.unclear {
            self.feet.insert(key, Foot::Unclear);
            message.reply = Some(chat_reply::saying(&turn.text));
            return message;
        }
        let Some(answer) = &turn.answer else {
            return message;
        };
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
                selector_id: b.sel.on(
                    format!("live/{id}/guide/{}", guide.id),
                    Handler::Open(route_key),
                ),
                ..wire::RoomChatItem::default()
            });
        }
        match Reply::read(&answer.reply) {
            Some(Reply::Talk) => {
                self.feet.insert(key, Foot::Talk);
            }
            Some(Reply::Attached) => {}
            Some(reply) => {
                let said = Said::Answer {
                    reply,
                    items: answer
                        .cards
                        .iter()
                        .map(|card| Item {
                            kind: card.entity.clone(),
                            id: card.id.clone(),
                            qualifier: card.qualifier.clone(),
                        })
                        .collect(),
                    kept: turn.text.clone(),
                };
                let (reply, text) = self.replies.draw(b, &key, &said);
                message.reply = Some(reply);
                message.text = text;
            }
            None if turn.end == End::Answered => {
                message.reply = Some(chat_reply::saying(&turn.text));
            }
            None => {}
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
        let answered = self.answer_assist(e, event);
        self.keep_draft(e);
        answered
    }

    fn answer_assist(&mut self, e: &mut Event<'_>, event: &wire::AssistEvent) -> Option<Outcome> {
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
                        change.leave();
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
                if activity.planned {
                    turn.activity = fill(&words::activity(EN), &[("app", &app)]);
                    return Some(Outcome::default());
                }
                let preview = centraid_domain::catalogue::ACTIONS
                    .iter()
                    .any(|a| a.name() == activity.tool);
                let status = if preview {
                    words::previewing(EN)
                } else {
                    words::activity(EN)
                };
                turn.activity = fill(&status, &[("app", &app)]);
            }
            K::Token(token) => {
                turn.activity.clear();
                turn.text.push_str(&token.text);
            }
            K::Pending(pending) => {
                self.dismiss_earlier(event.turn_id);
                if let Some(turn) = self.turn_mut(event.turn_id) {
                    turn.change = Some(Change::new(pending.clone()));
                }
            }
            K::Answer(answer) => {
                self.dismiss_earlier(event.turn_id);
                let turn = self.turn_mut(event.turn_id)?;
                turn.activity.clear();
                turn.end = End::Answered;
                turn.text = if answer.pending.is_some() {
                    String::new()
                } else {
                    answer.text.clone()
                };
                if let Some(pending) = &answer.pending {
                    turn.change = Some(Change::new(pending.clone()));
                }
                turn.answer = Some((**answer).clone());
            }
            K::Failed(refusal) => return self.failed(&mut e.ui.fields, event.turn_id, refusal),
            K::Saved(_) | K::Loaded(_) => {}
        }
        Some(Outcome::default())
    }

    fn dismiss_earlier(&mut self, turn_id: u64) {
        for turn in &mut self.live_turns {
            if turn.turn_id < turn_id
                && let Some(change) = &mut turn.change
            {
                change.dismiss();
            }
        }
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
            R::Unparsable | R::NoToolFits | R::QueryFailed => {
                turn.end = End::Answered;
                turn.unclear = true;
                turn.text = words::not_understood(EN);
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

    fn download_ended(
        &mut self,
        door: &dyn Door,
        outcome: Option<&wire::shell_effect_result::Outcome>,
    ) -> Outcome {
        match outcome {
            Some(wire::shell_effect_result::Outcome::Done(_)) => self.finished(door, true),
            Some(wire::shell_effect_result::Outcome::Failed(failed))
                if failed.cancelled || self.paused =>
            {
                self.paused = true;
                Outcome::default()
            }
            _ => self.finished(door, false),
        }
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
            if self.paused && !self.queue.is_empty() {
                self.active_file = Some(self.queue.remove(0));
                return Outcome::default();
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
            Outcome::refuse(&words::download_failed(EN))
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
        question: Question,
        attachments: Vec<wire::AssistAttachment>,
        retry: Option<Last>,
        origin: &super::ui::ChatOrigin,
    ) -> Outcome {
        let (question, starter) = match question {
            Question::Starter(text) => (text, true),
            Question::Typed(text) => (text, false),
        };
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
        self.stepped.clear();
        let about = self.about.take();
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
            revises: regenerate,
            group: None,
            end: End::Streaming,
            answer: None,
            unclear: false,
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
                focused_entity_id: about.unwrap_or_else(|| origin.focused.clone()),
                visible_entity_ids: origin.visible.clone(),
                starter,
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
            Last::Vault => self.hidden_vault = self.hidden_vault.saturating_add(1),
        }
    }

    /// Put back what was typed here and not sent.
    pub(super) fn restore_draft(&mut self, b: &mut super::screen::Build<'_>) {
        if self.kept.is_some() {
            return;
        }
        let typed = super::chat_draft::text(b.door, self.thread_id.as_deref());
        if !typed.is_empty() && b.ui.fields.value(DRAFT).unwrap_or_default().is_empty() {
            set_draft(&mut b.ui.fields, &typed);
        }
        self.kept = Some((self.thread_id.clone(), typed));
    }

    fn keep_draft(&mut self, e: &Event<'_>) {
        let typed = e.ui.fields.value(DRAFT).unwrap_or_default();
        let Some((thread, words)) = &self.kept else {
            return;
        };
        if words == typed && *thread == self.thread_id {
            return;
        }
        if *thread != self.thread_id {
            super::chat_draft::keep(e.door, thread.as_deref(), "");
        }
        super::chat_draft::keep(e.door, self.thread_id.as_deref(), typed);
        self.kept = Some((self.thread_id.clone(), typed.to_owned()));
    }

    /// An event of the chat's own. `vault_last` is the newest stored question, for a reopened
    /// thread whose last turn an Edit or a Try again replaces.
    pub(super) fn handle_event(
        &mut self,
        e: &mut Event<'_>,
        thread: Option<&str>,
        vault_last: Option<&str>,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        if let Some(id) = tag.strip_prefix("chat:event:") {
            return Some(super::chat::open_event(e.door, id));
        }
        let answered = self.answer_event(e, thread, vault_last, tag, input);
        self.keep_draft(e);
        answered
    }

    #[allow(clippy::too_many_lines)]
    fn answer_event(
        &mut self,
        e: &mut Event<'_>,
        thread: Option<&str>,
        vault_last: Option<&str>,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        let door = e.door;
        if let Some(rest) = tag.strip_prefix("chat:step:") {
            let mut parts = rest.split(':');
            let head: i64 = parts.next()?.parse().ok()?;
            let target: usize = parts.next()?.parse().ok()?;
            let count: usize = parts.next()?.parse().ok()?;
            if target >= count {
                self.stepped.remove(&head);
            } else if target >= 1 {
                self.stepped.insert(head, target);
            }
            return Some(Outcome::default());
        }
        if let Some(ordinal) = tag.strip_prefix("chat:copy:vault:") {
            let text = ordinal
                .parse::<i64>()
                .ok()
                .and_then(|o| self.stored_texts.get(&o).cloned())
                .unwrap_or_default();
            return Some(copy(&text));
        }
        if let Some(index) = tag.strip_prefix("chat:snippet:") {
            return Some(copy(self.snippets.get(index.parse::<usize>().ok()?)?));
        }
        if let Some(index) = tag
            .strip_prefix("chat:unattach:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            if index < self.picked.len() {
                self.picked.remove(index);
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
            return Some(self.download_ended(door, result.outcome.as_ref()));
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
                self.in_place = false;
                self.picked.clear();
                set_draft_of(&mut e.ui.fields, EDIT, "");
                return Some(Outcome::default());
            }
            "chat:edit:send" => {
                if self.streaming() {
                    return Some(Outcome::default());
                }
                let text =
                    e.ui.fields
                        .value(EDIT)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                if text.is_empty() {
                    return Some(Outcome::default());
                }
                set_draft_of(&mut e.ui.fields, EDIT, "");
                self.in_place = false;
                let attachments = std::mem::take(&mut self.picked);
                let retry = self.editing.take();
                return Some(self.send(
                    door,
                    thread,
                    Question::Typed(text),
                    attachments,
                    retry,
                    &e.ui.chat_origin,
                ));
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
                return Some(self.send(
                    door,
                    thread,
                    Question::Typed(text),
                    attachments,
                    retry,
                    &e.ui.chat_origin,
                ));
            }
            _ => {}
        }
        if let Some(i) = tag.strip_prefix("chat:starter:") {
            if self.streaming() {
                return Some(Outcome::default());
            }
            let question = self
                .starters
                .as_ref()?
                .get(i.parse::<usize>().ok()?)?
                .question
                .clone();
            return Some(self.send(
                door,
                thread,
                Question::Starter(question),
                Vec::new(),
                None,
                &e.ui.chat_origin,
            ));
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
            self.in_place = true;
            self.picked = match last.0 {
                Last::Vault => self.saved_attachments.clone(),
                Last::Live(id) => self
                    .live_turns
                    .iter()
                    .find(|turn| turn.turn_id == id)?
                    .attachments
                    .clone(),
            };
            set_draft_of(&mut e.ui.fields, EDIT, &last.1);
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
                Last::Vault => self.saved_attachments.clone(),
            };
            return Some(self.send(
                door,
                thread,
                Question::Typed(question),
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
            return Some(self.undo(door, rest.parse().ok()?));
        }
        if let Some(rest) = tag.strip_prefix("chat:leave:") {
            let (turn, at) = rest.split_once(':')?;
            let change = self.turn_mut(turn.parse().ok()?)?.change.as_mut()?;
            change.leave_out(at.parse().ok()?);
            return Some(Outcome::default());
        }
        if let Some(rest) = tag.strip_prefix("chat:detail:") {
            let (turn, at) = rest.split_once(':')?;
            let (turn, at) = (turn.parse().ok()?, at.parse().ok()?);
            let route = chat_change::detail_route(self.waiting_field(turn, at)?);
            self.detail = Some((turn, at));
            return Some(Outcome::push(&route));
        }
        if let Some(rest) = tag.strip_prefix("chat:field:") {
            let mut parts = rest.split(':');
            let turn = parts.next()?.parse().ok()?;
            let at = parts.next()?.parse().ok()?;
            let option: usize = parts.next()?.parse().ok()?;
            let value = self
                .waiting_field(turn, at)?
                .options
                .get(option)?
                .value
                .clone();
            return Some(self.set_field(door, thread, (turn, at), value));
        }
        if let Some(at) = tag.strip_prefix("chat:press:") {
            let (key, press) = self.replies.pressed(at.parse().ok()?)?;
            match press {
                Press::View(view) => self.replies.look_at(&key, view),
                Press::More => self.replies.show_all(&key),
                Press::Keep(reply) => return Some(self.keep(door, thread, &key, &reply)),
            }
            return Some(Outcome::default());
        }
        if let Some(url) = tag.strip_prefix("chat:go:") {
            if matches!(input, Input::Effect(_)) {
                return Some(super::people_ways::reached(input));
            }
            return Some(Outcome::effect(
                tag,
                wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl {
                    url: url.to_owned(),
                }),
            ));
        }
        if let Some(rest) = tag.strip_prefix("chat:remind:") {
            let (person, date) = rest.split_once(':')?;
            return Some(chat_reply::remind(e, person, date));
        }
        if let Some(key) = tag.strip_prefix("chat:note:") {
            let (asked, text) = self.said.get(key)?;
            let note = Act::new(
                "note.add",
                serde_json::json!({
                    "title": centraid_vault::chat::title_of(asked),
                    "body": text,
                }),
            );
            return Some(match door.act(&note) {
                Ok(done) => Outcome::done(&words::saved_as_note(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            });
        }
        None
    }

    fn waiting_field(&self, turn: u64, at: usize) -> Option<&wire::AssistProposalField> {
        self.live_turns
            .iter()
            .find(|live| live.turn_id == turn)?
            .change
            .as_ref()
            .filter(|change| change.waiting())?
            .pending
            .fields
            .get(at)
    }

    /// The value the detail's sheet was closed with.
    pub(super) fn on_answer(&mut self, door: &dyn Door, thread: Option<&str>, value: &str) {
        if let Some(field) = self.detail.take() {
            let _ = self.set_field(door, thread, field, value.to_owned());
        }
    }

    /// Changes one detail of the waiting change. The core previews the whole change again.
    fn set_field(
        &mut self,
        door: &dyn Door,
        thread: Option<&str>,
        (turn, at): (u64, usize),
        value: String,
    ) -> Outcome {
        let refused = || Outcome::refuse(&words::failed_notice(EN));
        let Some(field_name) = self.waiting_field(turn, at).map(|field| field.name.clone()) else {
            return Outcome::default();
        };
        let Some(session_id) = self.ensure_session(door, thread) else {
            return refused();
        };
        self.next_turn_id = self.next_turn_id.saturating_add(1);
        let answered = assist_call(
            door,
            wire::assist_request::Kind::ChipTap(wire::AssistChipTapRequest {
                session_id,
                turn_id: self.next_turn_id,
                tz: tz(door),
                field_name,
                value,
                ..Default::default()
            }),
        );
        let Some(wire::assist_response::Kind::Sent(wire::AssistSent {
            outcome: Some(wire::assist_sent::Outcome::Answered(answer)),
            ..
        })) = answered
        else {
            return refused();
        };
        if let Some(live) = self.turn_mut(turn) {
            live.text = if answer.pending.is_some() {
                String::new()
            } else {
                answer.text.clone()
            };
            live.change = answer.pending.clone().map(Change::new);
            live.answer = Some(*answer);
        }
        Outcome::default()
    }

    /// A choice made in an answer, kept with it: the same message says the new sentence.
    fn keep(&mut self, door: &dyn Door, thread: Option<&str>, key: &str, reply: &Reply) -> Outcome {
        let refused = || Outcome::refuse(&words::failed_notice(EN));
        let Some((text, about)) = self.replies.kept(door, key, reply) else {
            return refused();
        };
        let live = key
            .strip_prefix("live/")
            .and_then(|rest| rest.split('/').next()?.parse::<u64>().ok());
        let ordinal = match live {
            Some(turn) => self.turn_mut(turn).and_then(|turn| turn.saved_ordinal),
            None => key
                .strip_prefix("msg/")
                .and_then(|ordinal| ordinal.parse().ok()),
        };
        let thread = self.thread_id.clone().or(thread.map(str::to_owned));
        if let Some((thread, ordinal)) = thread.zip(ordinal)
            && door
                .command_result(
                    "thread.revise_reply",
                    &serde_json::json!({
                        "thread_id": thread,
                        "assistant_ordinal": ordinal,
                        "reply": reply,
                        "text": text,
                    }),
                )
                .is_err()
        {
            return refused();
        }
        self.rewrote = live.is_none();
        if let Some(turn) = live.and_then(|turn| self.turn_mut(turn)) {
            turn.text = text;
            if let Some(answer) = &mut turn.answer {
                answer.reply = reply.write();
            }
        }
        self.about = about;
        Outcome::default()
    }

    fn settle(&mut self, door: &dyn Door, turn_id: u64, confirm: bool) -> Outcome {
        let Some(session_id) = self.session_id else {
            return Outcome::default();
        };
        let Some((pending_id, left_out)) = self
            .turn_mut(turn_id)
            .and_then(|turn| turn.change.as_ref()?.asked(confirm))
        else {
            return Outcome::default();
        };
        let kind = if confirm {
            wire::assist_request::Kind::Confirm(wire::AssistConfirmRequest {
                session_id,
                pending_id,
                left_out,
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
        let thread = self.thread_id.clone();
        if let Some(turn) = self.turn_mut(turn_id) {
            let saved = thread.as_deref().zip(turn.saved_ordinal);
            if let Some(change) = &mut turn.change {
                change.settled(door, saved, settled);
            }
        }
        Outcome::default()
    }

    fn undo(&mut self, door: &dyn Door, turn_id: u64) -> Outcome {
        let thread = self.thread_id.clone();
        let Some(turn) = self.turn_mut(turn_id) else {
            return Outcome::default();
        };
        let saved = thread.as_deref().zip(turn.saved_ordinal);
        match &mut turn.change {
            Some(change) => change.undo(door, saved),
            None => Outcome::default(),
        }
    }

    pub(super) fn has_live(&self) -> bool {
        !self.live_turns.is_empty()
    }

    pub(super) fn editing_vault(&self) -> bool {
        self.editing == Some(Last::Vault)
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

/// Rust's own change of the draft (an Edit, a sent message): the shell adopts it by `rev`.
fn set_draft(fields: &mut Fields, text: &str) {
    set_draft_of(fields, DRAFT, text);
}

fn set_draft_of(fields: &mut Fields, name: &str, text: &str) {
    fields.get_or(name, "");
    if let Some(field) = fields.get_mut(name) {
        field.set(text);
    }
}

/// The text field `name` as a block of the thread draws it, with the selector its edits arrive on.
fn draft_field(
    sel: &mut Sel,
    fields: &mut Fields,
    name: &str,
    selector: &str,
) -> (String, wire::RoomText) {
    fields.limit(name, DRAFT_MAX_CHARS);
    let state = fields.get_or(name, "");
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
        compact: false,
        lines: 0,
        read_words: Vec::new(),
    };
    (sel.on(selector, Handler::Field(name.to_owned())), text)
}

/// The tag that copies a message, from the key its room gave it.
fn copy_tag(key: &str) -> Option<String> {
    if let Some(rest) = key.strip_prefix("live/") {
        let (id, side) = rest.split_once('/')?;
        return Some(format!("chat:copy:{side}:{id}"));
    }
    key.strip_prefix("msg/")
        .map(|ordinal| format!("chat:copy:vault:{ordinal}"))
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

    #[test]
    fn pausing_between_two_files_holds_the_next_until_resume() {
        let door = ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::default(),
            next_pending: wire::AssistPending::default(),
        };
        let file = |name: &str| wire::AssistFile {
            file_name: name.to_owned(),
            bytes: 10,
            ..Default::default()
        };
        let fetched = |outcome: &Outcome| {
            matches!(
                outcome.effect,
                Some((_, wire::shell_effect::Kind::ModelDownload(_)))
            )
        };
        let mut state = AssistChatState::default();
        assert!(fetched(
            &state.start_download(vec![file("first.gguf"), file("second.gguf")])
        ));
        state.paused = true;
        assert!(!fetched(&state.finished(&door, true)));
        assert_eq!(state.phase(&door), Some(wire::RoomChatPhase::Paused));
        assert_eq!(
            state.active_file.as_ref().expect("held").file_name,
            "second.gguf"
        );
        assert_eq!(state.done_bytes, 10);
        assert!(fetched(&state.download_active()));
        assert_eq!(state.phase(&door), Some(wire::RoomChatPhase::Downloading));
    }

    #[test]
    fn a_download_that_ends_after_pause_keeps_the_paused_card_even_if_the_platform_says_failed() {
        let door = ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::default(),
            next_pending: wire::AssistPending::default(),
        };
        let mut state = AssistChatState::default();
        let _ = state.start_download(vec![wire::AssistFile {
            file_name: "model.gguf".to_owned(),
            bytes: 10,
            waits_for_wifi: true,
            ..Default::default()
        }]);
        state.paused = true;
        let failed = wire::shell_effect_result::Outcome::Failed(wire::ShellFailed::default());
        let _ = state.download_ended(&door, Some(&failed));
        assert_eq!(state.phase(&door), Some(wire::RoomChatPhase::Paused));
        assert!(state.active_file.is_some());
        assert!(
            state.download_active().effect.is_some(),
            "Resume downloads again"
        );

        state.paused = false;
        let _ = state.download_ended(&door, Some(&failed));
        assert!(
            state.active_file.is_none(),
            "a failure nobody asked for ends the download"
        );
    }

    fn a_turn(question: &str) -> LiveTurn {
        LiveTurn {
            turn_id: 1,
            saved_ordinal: None,
            retry_of: None,
            question: question.to_owned(),
            attachments: Vec::new(),
            text: String::new(),
            activity: String::new(),
            revises: false,
            group: None,
            end: End::Streaming,
            answer: None,
            unclear: false,
            change: None,
        }
    }

    #[test]
    fn a_question_too_long_comes_back_into_an_empty_field_and_never_over_new_words() {
        let too_long = wire::AssistRefusal {
            reason: wire::AssistRefusalReason::TooLong as i32,
            ..Default::default()
        };
        let mut fields = Fields::default();
        let mut state = AssistChatState::default();
        state.live_turns.push(a_turn("A very long question"));
        let _ = state.failed(&mut fields, 1, &too_long);
        assert!(state.live_turns.is_empty());
        assert_eq!(
            fields.value(DRAFT).unwrap_or_default(),
            "A very long question"
        );
        assert!(state.too_long);

        let mut fields = Fields::default();
        set_draft(&mut fields, "Something I typed meanwhile");
        let mut state = AssistChatState::default();
        state.live_turns.push(a_turn("A very long question"));
        let _ = state.failed(&mut fields, 1, &too_long);
        assert_eq!(state.live_turns[0].end, End::Failed);
        assert_eq!(
            fields.value(DRAFT).unwrap_or_default(),
            "Something I typed meanwhile"
        );
    }

    #[test]
    fn a_command_that_cannot_run_is_not_understood_and_only_a_broken_run_did_not_finish() {
        use wire::AssistRefusalReason as R;
        for (reason, unclear) in [
            (R::Unparsable, true),
            (R::NoToolFits, true),
            (R::QueryFailed, true),
            (R::ModelFailed, false),
            (R::Unspecified, false),
        ] {
            let mut state = AssistChatState::default();
            state.live_turns.push(a_turn("Move them to tomorrow"));
            let refusal = wire::AssistRefusal {
                reason: reason as i32,
                ..Default::default()
            };
            let _ = state.failed(&mut Fields::default(), 1, &refusal);
            let turn = &state.live_turns[0];
            assert_eq!(turn.unclear, unclear, "{reason:?}");
            assert_eq!(turn.end == End::Failed, !unclear, "{reason:?}");
        }
    }

    #[test]
    fn a_refused_question_waiting_in_the_field_leaves_no_greeting() {
        let door = ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::default(),
            next_pending: Default::default(),
        };
        let mut fields = Fields::default();
        let mut state = AssistChatState::default();
        state.live_turns.push(a_turn("A very long question"));
        let too_long = wire::AssistRefusal {
            reason: wire::AssistRefusalReason::TooLong as i32,
            ..Default::default()
        };
        let _ = state.failed(&mut fields, 1, &too_long);
        let (greeting, starters) = state.opening(&mut Sel::default(), &fields, &door);
        assert!(greeting.is_none() && starters.is_empty());
    }

    fn incomplete_pending() -> wire::AssistPending {
        wire::AssistPending {
            pending_id: "p1".to_owned(),
            ready: false,
            op: "transaction.add".to_owned(),
            editor_route: "@screen.money/txn/new".to_owned(),
            steps: vec![wire::AssistPendingStep {
                verb: "add".to_owned(),
                kind: "transaction".to_owned(),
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
                            label: "Checking".to_owned(),
                            value: "acc_checking".to_owned(),
                            chosen: false,
                        },
                        wire::AssistProposalOption {
                            label: "Cash".to_owned(),
                            value: "acc_cash".to_owned(),
                            chosen: false,
                        },
                    ],
                    kind: wire::AssistFieldKind::Choice as i32,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    fn door(next_pending: wire::AssistPending) -> ProposalDoor {
        ProposalDoor {
            sends: RefCell::default(),
            chip_taps: RefCell::default(),
            next_pending,
        }
    }

    fn drawn(
        state: &mut AssistChatState,
        door: &ProposalDoor,
    ) -> (
        Vec<wire::RoomChatMessage>,
        super::super::selector::HandlerMap,
    ) {
        let mut ui = Ui::default();
        let mut build = Build::new(&mut ui, door, 1);
        state.begin(door);
        let messages = state.messages(&mut build);
        let handlers = std::mem::take(&mut build.sel)
            .finish()
            .expect("valid selectors");
        (messages, handlers)
    }

    fn lead(message: &wire::RoomChatMessage) -> String {
        message
            .reply
            .as_ref()
            .and_then(|reply| reply.lead.as_ref())
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn where_it_looks_is_said_until_the_first_word_and_a_stop_keeps_what_came() {
        use wire::assist_event::Kind as K;
        let mut state = AssistChatState {
            session_id: Some(7),
            live_turns: vec![a_turn("Today?")],
            ..Default::default()
        };
        let door = door(Default::default());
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
            ..Default::default()
        }));
        state.on_assist(&mut event, &lookup);
        let (messages, _) = drawn(&mut state, &door);
        assert_eq!(messages[1].looking, "Looking in Calendar…");
        let token = push(K::Token(wire::AssistToken {
            text: "Lunch".into(),
        }));
        state.on_assist(&mut event, &token);
        let stop = push(K::Failed(wire::AssistRefusal {
            reason: wire::AssistRefusalReason::Cancelled as i32,
            ..Default::default()
        }));
        state.on_assist(&mut event, &stop);
        assert!(state.on_assist(&mut event, &token).is_none());
        let (messages, _) = drawn(&mut state, &door);
        let answer = &messages[1];
        assert!(!answer.streaming && answer.looking.is_empty());
        assert_eq!(answer.text, "Lunch");
        assert_eq!(
            answer.ended.as_ref().map(|e| e.label.as_str()),
            Some("Stopped")
        );
    }

    #[test]
    fn a_planned_lookup_shows_its_words_and_leaves_no_work() {
        use wire::assist_event::Kind as K;
        let mut state = AssistChatState {
            session_id: Some(7),
            live_turns: vec![a_turn("Spent?")],
            ..Default::default()
        };
        let door = door(Default::default());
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
        let planned = push(K::Activity(wire::AssistActivity {
            app: "money".into(),
            planned: true,
            ..Default::default()
        }));
        state.on_assist(&mut event, &planned);
        assert_eq!(state.live_turns[0].activity, "Looking in Money…");
        let answer = push(K::Answer(Box::new(wire::AssistAnswer {
            text: "Which account?".into(),
            ..Default::default()
        })));
        state.on_assist(&mut event, &answer);
        assert!(state.live_turns[0].activity.is_empty());
    }

    fn turn_with(pending: wire::AssistPending) -> AssistChatState {
        AssistChatState {
            session_id: Some(7),
            next_turn_id: 1,
            live_turns: vec![LiveTurn {
                end: End::Answered,
                change: Some(Change::new(pending)),
                ..a_turn("Log $5 coffee")
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_missing_detail_is_asked_for_and_a_choice_goes_to_the_core_and_readies_the_card() {
        let mut state = turn_with(incomplete_pending());
        let mut ready = incomplete_pending();
        ready.ready = true;
        ready.fields[1].missing = false;
        ready.fields[1].display_value = "Checking".to_owned();
        ready.fields[1].question = String::new();
        let door = door(ready);
        let (messages, handlers) = drawn(&mut state, &door);
        assert_eq!(lead(&messages[1]), "Which account?");
        let card = messages[1].change.as_ref().expect("a card");
        assert!(!card.confirm.as_ref().unwrap().enabled);
        let account = card.fields.iter().find(|f| f.missing).expect("Account");
        assert_eq!(account.label, "Account");
        let choices = &account.menu.as_ref().expect("its choices").sections[0].items;
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].label, "Checking");
        let Some(Handler::Tag(tag)) = handlers.get(&choices[0].selector_id).cloned() else {
            panic!("a choice is a tag");
        };
        let mut ui = Ui::default();
        let mut event = Event {
            ui: &mut ui,
            door: &door,
        };
        assert!(
            state
                .handle_event(&mut event, None, None, &tag, &Input::Tap)
                .is_some()
        );
        {
            let taps = door.chip_taps.borrow();
            assert_eq!(taps.len(), 1);
            assert_eq!(taps[0].session_id, 7);
            assert_eq!(taps[0].field_name, "account");
            assert_eq!(taps[0].value, "acc_checking");
        }
        let (messages, _) = drawn(&mut state, &door);
        let card = messages[1].change.as_ref().expect("the card again");
        assert!(card.confirm.as_ref().unwrap().enabled);
        assert!(card.fields.iter().all(|field| !field.missing));
    }

    #[test]
    fn a_row_can_be_left_out_until_none_is_left() {
        let step = |title: &str| wire::AssistPendingStep {
            verb: "reschedule".into(),
            kind: "task".into(),
            title: title.into(),
            when: "2026-12-31".into(),
            ..Default::default()
        };
        let mut state = turn_with(wire::AssistPending {
            pending_id: "p1".into(),
            ready: true,
            can_leave: true,
            steps: vec![step("Pay rent"), step("Call Ana")],
            ..Default::default()
        });
        let door = door(Default::default());
        for (at, enabled) in [(0, true), (1, false), (1, true)] {
            let (messages, handlers) = drawn(&mut state, &door);
            let row = &messages[1].change.as_ref().unwrap().rows[at];
            assert_eq!(
                handlers.get(&row.selector_id),
                Some(&Handler::Tag(format!("chat:leave:1:{at}")))
            );
            let mut ui = Ui::default();
            let mut event = Event {
                ui: &mut ui,
                door: &door,
            };
            let _ = state.handle_event(
                &mut event,
                None,
                None,
                &format!("chat:leave:1:{at}"),
                &Input::Tap,
            );
            let (messages, _) = drawn(&mut state, &door);
            let card = messages[1].change.as_ref().unwrap();
            assert_eq!(card.confirm.as_ref().unwrap().enabled, enabled);
        }
        let asked = state.live_turns[0].change.as_ref().unwrap().asked(true);
        assert_eq!(asked, Some(("p1".to_owned(), vec![0])));
    }
}
