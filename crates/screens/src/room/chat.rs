use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{chat as reads, entity as entity_reads, locker as locker_reads};
use centraid_domain::read::Args;
use serde_json::json;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

use super::blocks::{self, Confirm, glyph};
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, chat as words, fill, home as home_words, shared};

pub const CHAT: &str = "chat";
pub const THREADS: &str = "chat/threads";
pub const CLEAR: &str = "chat/clear";
pub const CONCEPTS: &str = "chat/concepts";

const EN: Locale = Locale::En;

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(CHAT, || Box::new(ChatRootRoom::default()))
        .exact(THREADS, || Box::new(ThreadsListRoom::default()))
        .exact(CLEAR, || Box::new(ClearChatsConfirm))
        .exact(CONCEPTS, || Box::new(ConceptsRoom))
        .with(Box::new(|key| {
            if let Some(rest) = key.strip_prefix("chat/concept/") {
                if let Some(id) = rest.strip_suffix("/rename") {
                    return Some(Box::new(ConceptRenameForm::new(id.to_owned())));
                }
                if let Some((from, into)) = rest.split_once("/merge/") {
                    return Some(Box::new(ConceptMergeConfirm {
                        from: from.to_owned(),
                        into: into.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(ConceptMergePick { id: id.to_owned() }));
                }
            }
            if let Some(thread_id) = key.strip_prefix("chat/")
                && !thread_id.is_empty()
                && !matches!(thread_id, "threads" | "clear" | "concepts")
                && !thread_id.contains('/')
            {
                return Some(Box::new(ThreadDetailRoom {
                    id: thread_id.to_owned(),
                    revealed: BTreeMap::new(),
                    reveal_targets: BTreeMap::new(),
                    assist: AssistChatState::default(),
                }));
            }
            None
        }))
}

fn chat_band(sel: &mut Sel) -> wire::RoomBand {
    let tabs = vec![
        frame::tab(sel, "tab/home", &home_words::band_home(EN), "Home", false),
        frame::tab(sel, "tab/chat", &words::title(EN), "Star4", true),
        frame::tab(
            sel,
            "tab/backup",
            &home_words::band_backup(EN),
            "Backup",
            false,
        ),
    ];
    frame::band(tabs, None, None, sel)
}

fn handle_shell_band(tag: &str) -> Option<Outcome> {
    match tag {
        "tab:tab/home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/chat" => Some(Outcome::replace(CHAT)),
        "tab:tab/backup" => Some(super::shell::open_backup()),
        _ => None,
    }
}

fn entity_route(kind: &str, id: &str) -> Option<String> {
    let route = super::home::route_for_entity(kind, id);
    (route != super::shell::HOME).then_some(route)
}

/// Maps an assistant `@screen.*` route into a Room navigation key.
pub(crate) fn assist_route_to_room_key(route: &str) -> Option<String> {
    let trimmed = route.trim();
    let rest = trimmed.strip_prefix("@screen.").unwrap_or(trimmed);
    if rest.is_empty() {
        return None;
    }
    let (head, tail) = match rest.split_once('/') {
        Some((h, t)) => (h, Some(t)),
        None => (rest, None),
    };
    let normalized = match head {
        "tasks" | "reminders" => "reminders",
        "agenda" | "calendar" => "calendar",
        "files" | "docs" => "docs",
        "locker" | "people" | "notes" | "photos" | "health" | "money" | "backup" | "settings"
        | "home" | "chat" => head,
        _ => return None,
    };
    Some(match tail {
        Some(t) if !t.is_empty() => format!("{normalized}/{t}"),
        _ => normalized.to_owned(),
    })
}

fn app_from_route(route: &str) -> (&'static str, String) {
    let Some(key) = assist_route_to_room_key(route) else {
        return ("", String::new());
    };
    let head = key.split('/').next().unwrap_or(&key);
    match head {
        "calendar" => ("calendar", home_words::app_calendar(EN)),
        "reminders" => ("reminders", home_words::app_reminders(EN)),
        "people" => ("people", home_words::app_people(EN)),
        "notes" => ("notes", home_words::app_notes(EN)),
        "docs" => ("docs", home_words::app_docs(EN)),
        "photos" => ("photos", home_words::app_photos(EN)),
        "health" => ("health", home_words::app_health(EN)),
        "money" => ("money", crate::strings::money::title(EN)),
        "locker" => ("locker", crate::strings::locker::title(EN)),
        _ => ("", String::new()),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{} MB", bytes.div_ceil(MB))
    } else if bytes >= KB {
        format!("{} KB", bytes.div_ceil(KB))
    } else {
        format!("{bytes} B")
    }
}

fn finished_which_for_file(file: &wire::AssistFile) -> wire::AssistFinishedWhich {
    let lower = file.file_name.to_ascii_lowercase();
    if lower.contains("mmproj") || lower.contains("vision") {
        wire::AssistFinishedWhich::Vision
    } else if lower.contains("adapter") || lower.contains("lora") {
        wire::AssistFinishedWhich::Adapter
    } else {
        wire::AssistFinishedWhich::Model
    }
}

/// A thread's scope (an app key) as the app's name: `money` reads `Money`.
fn scope_words(scope: &str) -> String {
    use crate::strings::room as apps;
    match scope {
        "people" => apps::home_people_tile(EN),
        "money" => apps::home_money_tile(EN),
        "calendar" => apps::home_calendar_tile(EN),
        "reminders" => apps::home_reminders_tile(EN),
        "notes" => apps::home_notes_tile(EN),
        "docs" | "files" => apps::home_docs_tile(EN),
        "photos" => apps::home_photos_tile(EN),
        "health" => apps::home_health_tile(EN),
        "locker" => apps::home_locker_tile(EN),
        other => crate::strings::enum_words(other),
    }
}

/// The composer under a conversation. Sending is off while the assistant isn't available, and
/// `note` says so.
fn composer(scope: Option<&str>, available: bool) -> wire::RoomChatComposer {
    wire::RoomChatComposer {
        placeholder: words::composer_placeholder(EN),
        scope_label: scope.map_or_else(|| words::composer_scope_all(EN), scope_words),
        attach_label: words::composer_attach(EN),
        send_label: words::composer_send(EN),
        enabled: available,
        note: if available {
            String::new()
        } else {
            words::assistant_unavailable(EN)
        },
    }
}

/// A vault item an answer named, as a card in its app's colour.
fn chat_item(
    sel: &mut Sel,
    id: &str,
    title: &str,
    meta: &str,
    kind: &str,
    entity_id: &str,
) -> wire::RoomChatItem {
    let (app_key, app_label) = app_of_kind(kind);
    wire::RoomChatItem {
        title: title.to_owned(),
        meta: meta.to_owned(),
        app_key: app_key.to_owned(),
        app_label,
        selector_id: entity_route(kind, entity_id)
            .map(|route| sel.on(id.to_owned(), Handler::Open(route)))
            .unwrap_or_default(),
        ..wire::RoomChatItem::default()
    }
}

pub(crate) fn app_of_kind(kind: &str) -> (&'static str, String) {
    match kind {
        "event" | "calendar" => ("calendar", home_words::app_calendar(EN)),
        "task" | "task_list" | "list" => ("reminders", home_words::app_reminders(EN)),
        "person" => ("people", home_words::app_people(EN)),
        "note" | "notebook" => ("notes", home_words::app_notes(EN)),
        "document" | "folder" => ("docs", home_words::app_docs(EN)),
        "photo" | "album" | "place" => ("photos", home_words::app_photos(EN)),
        "workout" => ("health", home_words::app_health(EN)),
        "txn" | "account" => ("money", crate::strings::money::title(EN)),
        "locker_item" => ("locker", crate::strings::locker::title(EN)),
        _ => ("", String::new()),
    }
}

#[derive(Clone, Debug)]
struct LiveTurn {
    turn_id: u64,
    question: Option<String>,
    answer: wire::AssistAnswer,
}

#[derive(Default)]
struct AssistChatState {
    models_dir: String,
    plan: Option<wire::AssistPlan>,
    queue: Vec<wire::AssistFile>,
    active_file: Option<wire::AssistFile>,
    completed_files: usize,
    total_files: usize,
    session_id: Option<u64>,
    next_turn_id: u64,
    live_turns: Vec<LiveTurn>,
}

impl AssistChatState {
    fn assist_call(
        door: &dyn super::door::Door,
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

    fn refresh_plan(
        &mut self,
        door: &dyn super::door::Door,
        intent: wire::AssistIntent,
        mobile_data: wire::AssistMobileData,
    ) -> Option<wire::AssistPlan> {
        let resp = Self::assist_call(
            door,
            wire::assist_request::Kind::Plan(wire::AssistPlanRequest {
                models_dir: self.models_dir.clone(),
                facts: Some(wire::AssistFacts::default()),
                intent: intent as i32,
                mobile_data: mobile_data as i32,
            }),
        );
        if let Some(wire::assist_response::Kind::Plan(plan)) = resp {
            self.plan = Some(plan.clone());
            return Some(plan);
        }
        None
    }

    fn is_ready(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| {
            matches!(
                p.stand(),
                wire::AssistStand::UseCurrent | wire::AssistStand::UsePrevious
            )
        })
    }

    fn build_bundle_blocks(&self, sel: &mut Sel) -> Vec<wire::RoomBlock> {
        if self.active_file.is_some() {
            let done = self
                .completed_files
                .saturating_add(1)
                .min(self.total_files.max(1));
            let total = self.total_files.max(1);
            let label = fill(
                &words::setup_downloading(EN),
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            return vec![
                blocks::section(sel, "section/assist_setup", &words::setup_title(EN))
                    .blocks(vec![blocks::prose(&label)])
                    .into_block(),
            ];
        }

        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        let offer = plan.offer();
        let has_offer = matches!(
            offer,
            wire::AssistOffer::Bundle | wire::AssistOffer::Model | wire::AssistOffer::AdapterOnly
        );
        let stand = plan.stand();
        if stand != wire::AssistStand::NeedsModel && (!has_offer || plan.offer_bytes == 0) {
            return Vec::new();
        }

        let size = format_bytes(plan.offer_bytes);
        let mut rows = Vec::new();
        match plan.refusal() {
            wire::AssistPlanRefusal::NoSpace => {
                let msg = fill(
                    &words::setup_no_space(EN),
                    &[
                        ("need", &format_bytes(plan.need_bytes)),
                        ("free", &format_bytes(plan.free_bytes)),
                    ],
                );
                rows.push(blocks::prose(&msg));
                rows.push(
                    blocks::row(
                        sel,
                        "assist/plan/check",
                        &words::setup_check_again(EN),
                        Handler::Tag("chat:plan:check".to_owned()),
                    )
                    .into_block(),
                );
            }
            wire::AssistPlanRefusal::NoMemory => {
                rows.push(blocks::prose(&words::setup_no_memory(EN)));
            }
            wire::AssistPlanRefusal::AskMobileData => {
                let msg = fill(&words::setup_ask_mobile_data(EN), &[("size", &size)]);
                rows.push(blocks::prose(&msg));
                rows.push(
                    blocks::row(
                        sel,
                        "assist/plan/cellular",
                        &words::setup_cellular_action(EN),
                        Handler::Tag("chat:plan:download_cellular".to_owned()),
                    )
                    .into_block(),
                );
                rows.push(
                    blocks::row(
                        sel,
                        "assist/plan/wait_wifi",
                        &words::setup_wait_wifi(EN),
                        Handler::Tag("chat:plan:wait_wifi".to_owned()),
                    )
                    .into_block(),
                );
            }
            wire::AssistPlanRefusal::Unspecified => {
                if stand == wire::AssistStand::NeedsModel {
                    rows.push(blocks::prose(&fill(
                        &words::setup_body(EN),
                        &[("size", &size)],
                    )));
                    rows.push(
                        blocks::row(
                            sel,
                            "assist/plan/download",
                            &fill(&words::setup_action(EN), &[("size", &size)]),
                            Handler::Tag("chat:plan:download".to_owned()),
                        )
                        .into_block(),
                    );
                } else {
                    let body = if offer == wire::AssistOffer::AdapterOnly {
                        fill(&words::update_adapter_body(EN), &[("size", &size)])
                    } else {
                        fill(&words::update_bundle_body(EN), &[("size", &size)])
                    };
                    rows.push(blocks::prose(&body));
                    rows.push(
                        blocks::row(
                            sel,
                            "assist/plan/update",
                            &fill(&words::update_action(EN), &[("size", &size)]),
                            Handler::Tag("chat:plan:update".to_owned()),
                        )
                        .into_block(),
                    );
                }
            }
        }

        let heading = if stand == wire::AssistStand::NeedsModel {
            words::setup_title(EN)
        } else {
            words::update_bundle_title(EN)
        };
        vec![
            blocks::section(sel, "section/assist_setup", &heading)
                .blocks(rows)
                .into_block(),
        ]
    }

    fn build_live_messages(&self, sel: &mut Sel) -> Vec<wire::RoomChatMessage> {
        let mut out = Vec::new();
        for turn in &self.live_turns {
            if let Some(question) = &turn.question {
                out.push(wire::RoomChatMessage {
                    key: format!("live/{}/q", turn.turn_id),
                    mine: true,
                    text: question.clone(),
                    chips: Vec::new(),
                    items: Vec::new(),
                });
            }
            let mut chips = Vec::new();
            for notice in &turn.answer.notices {
                if *notice == wire::AssistNotice::DocTruncated as i32 {
                    chips.push(blocks::chip(
                        &words::notice_truncated(EN),
                        wire::RoomTone::Seam,
                    ));
                }
            }
            let mut items = Vec::new();
            for (idx, card) in turn.answer.cards.iter().enumerate() {
                let card_id = format!("live/{}/card/{idx}", turn.turn_id);
                items.push(chat_item(
                    sel,
                    &card_id,
                    &card.title,
                    &card.meta,
                    &card.entity,
                    &card.id,
                ));
            }
            if let Some(guide) = &turn.answer.guide
                && let Some(route_key) = assist_route_to_room_key(&guide.route)
            {
                let (app_key, app_label) = app_from_route(&guide.route);
                let guide_id = format!("live/{}/guide/{}", turn.turn_id, guide.id);
                items.push(wire::RoomChatItem {
                    title: guide.title.clone(),
                    meta: words::guide_open_meta(EN),
                    app_key: app_key.to_owned(),
                    app_label,
                    selector_id: sel.on(guide_id, Handler::Open(route_key)),
                    ..wire::RoomChatItem::default()
                });
            }
            for (idx, chip) in turn.answer.chips.iter().enumerate() {
                let chip_sel_id = format!("live/{}/chip/{idx}", turn.turn_id);
                let handler = match chip.kind() {
                    wire::AssistChipKind::OpenRoute => assist_route_to_room_key(&chip.payload)
                        .map(Handler::Open)
                        .unwrap_or_else(|| Handler::Tag(format!("chat:chip:{}", chip.id))),
                    wire::AssistChipKind::ResolveSlot
                    | wire::AssistChipKind::ShowMore
                    | wire::AssistChipKind::Unspecified => {
                        Handler::Tag(format!("chat:chip:{}", chip.id))
                    }
                };
                items.push(wire::RoomChatItem {
                    title: chip.label.clone(),
                    selector_id: sel.on(chip_sel_id, handler),
                    ..wire::RoomChatItem::default()
                });
            }
            out.push(wire::RoomChatMessage {
                key: format!("live/{}/a", turn.turn_id),
                mine: false,
                text: turn.answer.text.clone(),
                chips,
                items,
            });
        }
        out
    }

    fn start_bundle_download(&mut self, files: Vec<wire::AssistFile>) -> Outcome {
        if files.is_empty() {
            return Outcome::default();
        }
        self.completed_files = 0;
        self.total_files = files.len();
        self.queue = files;
        self.start_next_download()
    }

    fn start_next_download(&mut self) -> Outcome {
        if self.queue.is_empty() {
            self.active_file = None;
            return Outcome::default();
        }
        let file = self.queue.remove(0);
        let sha256 = if file.digest.is_empty() {
            file.sha256.clone()
        } else {
            file.digest.clone()
        };
        let effect = wire::shell_effect::Kind::ModelDownload(wire::ShellModelDownload {
            name: file.file_name.clone(),
            transfer: Some(wire::ModelDownload {
                vision: false,
                url: file.url.clone(),
                file_name: file.file_name.clone(),
                sha256,
                bytes: file.bytes,
                models_dir: self.models_dir.clone(),
                allow_cellular: file.allow_mobile_data,
            }),
        });
        self.active_file = Some(file);
        Outcome::effect(&format!("chat:download:{}", self.completed_files), effect)
    }

    fn handle_event(
        &mut self,
        door: &dyn super::door::Door,
        scope: Option<&str>,
        thread_id: Option<&str>,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        if tag.starts_with("chat:download:")
            && let Input::Effect(result) = input
        {
            let ok = matches!(
                result.outcome,
                Some(wire::shell_effect_result::Outcome::Done(_))
            );
            let which = self
                .active_file
                .take()
                .map_or(wire::AssistFinishedWhich::Model, |f| {
                    finished_which_for_file(&f)
                });
            let _ = Self::assist_call(
                door,
                wire::assist_request::Kind::Finished(wire::AssistFinishedRequest {
                    models_dir: self.models_dir.clone(),
                    which: which as i32,
                    ok,
                    facts: Some(wire::AssistFacts::default()),
                }),
            );
            if ok {
                self.completed_files += 1;
                if !self.queue.is_empty() {
                    return Some(self.start_next_download());
                }
                if let Some(plan) = self.refresh_plan(
                    door,
                    wire::AssistIntent::Status,
                    wire::AssistMobileData::Keep,
                ) && !plan.load_path.is_empty()
                {
                    let _ = Self::assist_call(
                        door,
                        wire::assist_request::Kind::Load(wire::AssistLoadRequest {
                            model_path: plan.load_path,
                            ..wire::AssistLoadRequest::default()
                        }),
                    );
                }
            } else {
                self.queue.clear();
                self.completed_files = 0;
                self.total_files = 0;
                let _ = self.refresh_plan(
                    door,
                    wire::AssistIntent::Status,
                    wire::AssistMobileData::Keep,
                );
            }
            return Some(Outcome::default());
        }

        match tag {
            "chat:plan:download" => {
                if let Some(plan) = self.refresh_plan(
                    door,
                    wire::AssistIntent::Download,
                    wire::AssistMobileData::Keep,
                ) {
                    return Some(self.start_bundle_download(plan.fetch));
                }
                return Some(Outcome::default());
            }
            "chat:plan:download_cellular" => {
                let intent = if self.is_ready() {
                    wire::AssistIntent::Update
                } else {
                    wire::AssistIntent::Download
                };
                if let Some(plan) = self.refresh_plan(door, intent, wire::AssistMobileData::Allow) {
                    return Some(self.start_bundle_download(plan.fetch));
                }
                return Some(Outcome::default());
            }
            "chat:plan:wait_wifi" => {
                let intent = if self.is_ready() {
                    wire::AssistIntent::Update
                } else {
                    wire::AssistIntent::Download
                };
                let _ = self.refresh_plan(door, intent, wire::AssistMobileData::WaitForWifi);
                return Some(Outcome::default());
            }
            "chat:plan:update" => {
                if let Some(plan) = self.refresh_plan(
                    door,
                    wire::AssistIntent::Update,
                    wire::AssistMobileData::Keep,
                ) {
                    return Some(self.start_bundle_download(plan.fetch));
                }
                return Some(Outcome::default());
            }
            "chat:plan:check" => {
                let _ = self.refresh_plan(
                    door,
                    wire::AssistIntent::Status,
                    wire::AssistMobileData::Keep,
                );
                return Some(Outcome::default());
            }
            _ => {}
        }

        if let Some(chip_id) = tag.strip_prefix("chat:chip:") {
            let session_id = self.ensure_session(door, scope, thread_id)?;
            self.next_turn_id = self.next_turn_id.saturating_add(1);
            let turn_id = self.next_turn_id;
            let resp = Self::assist_call(
                door,
                wire::assist_request::Kind::ChipTap(wire::AssistChipTapRequest {
                    session_id,
                    turn_id,
                    chip_id: chip_id.to_owned(),
                    tz: door
                        .time_zone()
                        .map(|tz| tz.name().to_owned())
                        .unwrap_or_default(),
                }),
            );
            return Some(self.apply_sent(None, turn_id, resp));
        }

        if tag == "chat:send" {
            let Input::Text(text) = input else {
                return Some(Outcome::refuse(&words::assistant_unavailable(EN)));
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Some(Outcome::default());
            }
            let Some(session_id) = self.ensure_session(door, scope, thread_id) else {
                return Some(Outcome::refuse(&words::assistant_unavailable(EN)));
            };
            self.next_turn_id = self.next_turn_id.saturating_add(1);
            let turn_id = self.next_turn_id;
            let resp = Self::assist_call(
                door,
                wire::assist_request::Kind::Send(wire::AssistSendRequest {
                    session_id,
                    text: trimmed.to_owned(),
                    tz: door
                        .time_zone()
                        .map(|tz| tz.name().to_owned())
                        .unwrap_or_default(),
                    regenerate: false,
                    turn_id,
                    attachments: Vec::new(),
                }),
            );
            return Some(self.apply_sent(Some(trimmed.to_owned()), turn_id, resp));
        }

        None
    }

    fn ensure_session(
        &mut self,
        door: &dyn super::door::Door,
        scope: Option<&str>,
        thread_id: Option<&str>,
    ) -> Option<u64> {
        if let Some(id) = self.session_id {
            return Some(id);
        }
        let resp = Self::assist_call(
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

    fn apply_sent(
        &mut self,
        question: Option<String>,
        turn_id: u64,
        resp: Option<wire::assist_response::Kind>,
    ) -> Outcome {
        let Some(wire::assist_response::Kind::Sent(sent)) = resp else {
            return Outcome::refuse(&words::assistant_unavailable(EN));
        };
        match sent.outcome {
            Some(wire::assist_sent::Outcome::Answered(answer)) => {
                self.live_turns.push(LiveTurn {
                    turn_id,
                    question,
                    answer: *answer,
                });
                Outcome::default()
            }
            Some(wire::assist_sent::Outcome::Refused(_)) => {
                Outcome::refuse(&words::outcome_refused(EN))
            }
            None => Outcome::default(),
        }
    }
}

#[derive(Default)]
struct ChatRootRoom {
    assist: AssistChatState,
}

impl RoomScreen for ChatRootRoom {
    fn key(&self) -> String {
        CHAT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.assist.plan.is_none() && self.assist.active_file.is_none() {
            let _ = self.assist.refresh_plan(
                b.door,
                wire::AssistIntent::Status,
                wire::AssistMobileData::Keep,
            );
        }

        let mut blocks_out = Vec::new();
        let question = b.ui.search_term().trim();
        if !question.is_empty() {
            blocks_out.push(blocks::prose(&fill(
                &words::question_context(EN),
                &[("question", question)],
            )));
        }
        blocks_out.extend(self.assist.build_bundle_blocks(&mut b.sel));
        let messages = self.assist.build_live_messages(&mut b.sel);
        blocks_out.push(blocks::block(wire::room_block::Kind::ChatThread(
            wire::RoomChatThread {
                messages,
                composer: Some(composer(None, self.assist.is_ready())),
            },
        )));

        room(wire::RoomKind::AppPlace, CHAT)
            .title(&words::title(EN))
            .key(
                &mut b.sel,
                "key/threads",
                wire::RoomKeyRole::Tool,
                "Clock",
                &words::threads_title(EN),
                Handler::Open(THREADS.to_owned()),
            )
            .band(chat_band(&mut b.sel))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_shell_band(tag) {
            return outcome;
        }
        if let Some(outcome) = self.assist.handle_event(e.door, None, None, tag, input) {
            return outcome;
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct ThreadsListRoom {
    loaded: usize,
}

impl ThreadsListRoom {
    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

impl RoomScreen for ThreadsListRoom {
    fn key(&self) -> String {
        THREADS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            if let Err(sentence) = search_view::load(b.ui, b.door, &["thread"], &query) {
                return room(wire::RoomKind::PushedPage, THREADS)
                    .title(&words::threads_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
            let mut content = search_view::rows(&mut b.sel, b.ui, false);
            if content.is_empty() {
                content.push(blocks::empty(
                    glyph("MessageCircle", ""),
                    &words::threads_empty_title(EN),
                    &fill(&words::threads_empty_body(EN), &[("term", &query)]),
                    None,
                ));
            }
            let mut built = room(wire::RoomKind::PushedPage, THREADS)
                .title(&words::threads_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .ready(content)
                .build();
            if let Some(search) = built.search.as_mut() {
                search_view::decorate(&mut b.sel, search, b.ui);
            }
            return built;
        }
        let page = match b.reload(&reads::THREADS, &Args::new(), self.page_size()) {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, THREADS)
                    .title(&words::threads_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let term = b.ui.search_term().trim().to_lowercase();
        let filtered: Vec<&reads::ThreadSummary> = page
            .rows
            .iter()
            .filter(|t| term.is_empty() || t.title.to_lowercase().contains(&term))
            .collect();

        let blocks_out = if filtered.is_empty() {
            vec![blocks::empty(
                glyph("MessageCircle", ""),
                &words::threads_empty_title(EN),
                &words::threads_empty_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = filtered
                .iter()
                .map(|t| {
                    let day = super::said::day(EN, b.door, &t.at);
                    let scope = t.scope.as_deref().map(scope_words);
                    let meta = scope.as_deref().unwrap_or(&day);
                    blocks::row(
                        &mut b.sel,
                        &format!("thread/{}", t.id),
                        &t.title,
                        Handler::Open(format!("chat/{}", t.id)),
                    )
                    .meta(meta)
                    .swipe(
                        &mut b.sel,
                        &format!("thread/{}/swipe", t.id),
                        &shared::trash_move(EN),
                        Handler::Act(Act::new("entity.trash", json!({ "ids": [t.id] }))),
                    )
                    .into_block()
                })
                .collect();
            let mut section = blocks::section(&mut b.sel, "section/threads", "").blocks(rows);
            if page.next.is_some() && term.is_empty() {
                section = section.next_page(&mut b.sel, "section/threads/next");
            }
            vec![section.into_block()]
        };

        let mut clear_item = blocks::menu_item(
            &mut b.sel,
            "menu/clear",
            &words::clear_action(EN),
            Handler::Open(CLEAR.to_owned()),
        );
        clear_item.destructive = true;
        let menu = blocks::menu(
            "threads/menu",
            vec![blocks::menu_section("", vec![clear_item])],
            &mut b.sel,
        );

        room(wire::RoomKind::PushedPage, THREADS)
            .title(&words::threads_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .menu_key(&mut b.sel, "key/menu", &words::threads_title(EN), menu)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

struct ThreadDetailRoom {
    id: String,
    revealed: BTreeMap<String, Zeroizing<String>>,
    reveal_targets: BTreeMap<String, (String, String, bool)>,
    assist: AssistChatState,
}

impl ThreadDetailRoom {
    fn card_key(ordinal: i64, position: f64, field_id: &str) -> String {
        format!("{ordinal}:{}:{field_id}", position.to_bits())
    }
}

impl RoomScreen for ThreadDetailRoom {
    fn key(&self) -> String {
        format!("chat/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let thread = match b.run(&reads::THREAD_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(row) => row,
                None => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&words::title(EN))
                        .back(&mut b.sel, &words::threads_title(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                }
            },
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::title(EN))
                    .back(&mut b.sel, &words::threads_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let messages = b
            .run(&reads::MESSAGES, &Args::new().text("thread_id", &self.id))
            .map(|a| a.rows)
            .unwrap_or_default();
        let cards = b
            .run(
                &reads::MESSAGE_CARDS,
                &Args::new().text("thread_id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let attachments = b
            .run(
                &reads::MESSAGE_ATTACHMENTS,
                &Args::new().text("thread_id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();

        let mut thread_messages = Vec::new();
        self.reveal_targets.clear();
        for msg in &messages {
            let mut chips = Vec::new();
            match msg.outcome.as_str() {
                "stopped" => chips.push(blocks::chip(
                    &words::outcome_stopped(EN),
                    wire::RoomTone::Neutral,
                )),
                "refused" => chips.push(blocks::chip(
                    &words::outcome_refused(EN),
                    wire::RoomTone::Warning,
                )),
                "proposed" => chips.push(blocks::chip(
                    &words::outcome_proposed(EN),
                    wire::RoomTone::Seam,
                )),
                "applied" => chips.push(blocks::chip(
                    &words::outcome_applied(EN),
                    wire::RoomTone::Neutral,
                )),
                "dismissed" => chips.push(blocks::chip(
                    &words::outcome_dismissed(EN),
                    wire::RoomTone::Neutral,
                )),
                _ => {}
            }
            if msg.notice.as_deref() == Some("doc_truncated") {
                chips.push(blocks::chip(
                    &words::notice_truncated(EN),
                    wire::RoomTone::Seam,
                ));
            }
            let mut items = Vec::new();

            for (idx, att) in attachments
                .iter()
                .filter(|a| a.ordinal == msg.ordinal)
                .enumerate()
            {
                let att_id = format!("msg/{}/att/{idx}", msg.ordinal);
                if att.form == "image" {
                    items.push(wire::RoomChatItem {
                        title: att.label.clone().unwrap_or_default(),
                        meta: att.form.clone(),
                        ..wire::RoomChatItem::default()
                    });
                } else if att.entity_id.is_some() && att.entity_deleted_at.is_none() {
                    let kind = att.entity_kind.as_deref().unwrap_or(&att.form);
                    let eid = att.entity_id.as_deref().unwrap_or_default();
                    let title = att
                        .entity_title
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&att.form);
                    items.push(chat_item(&mut b.sel, &att_id, title, "", kind, eid));
                } else {
                    let tombstone = if att.form == "photo" {
                        words::deleted_photo(EN)
                    } else {
                        words::deleted_item(EN)
                    };
                    items.push(wire::RoomChatItem {
                        title: tombstone,
                        gone: true,
                        ..wire::RoomChatItem::default()
                    });
                }
            }

            for (idx, card) in cards
                .iter()
                .filter(|c| c.ordinal == msg.ordinal)
                .enumerate()
            {
                let card_id = format!("msg/{}/card/{idx}", msg.ordinal);
                if card.entity_id.is_none() || card.entity_deleted_at.is_some() {
                    items.push(wire::RoomChatItem {
                        title: words::deleted_card(EN),
                        gone: true,
                        ..wire::RoomChatItem::default()
                    });
                    continue;
                }
                let title = card
                    .entity_title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Untitled");
                let kind = card.entity_kind.as_deref().unwrap_or_default();
                let eid = card.entity_id.as_deref().unwrap_or_default();
                let meta = match card.qualifier.as_deref() {
                    Some(q) if kind == "locker_item" && q.starts_with("reveal_") => String::new(),
                    Some(q) if q != kind => q.to_owned(),
                    _ => String::new(),
                };
                let mut item = chat_item(&mut b.sel, &card_id, title, &meta, kind, eid);
                if kind == "locker_item"
                    && let Some(column) = card
                        .qualifier
                        .as_deref()
                        .and_then(|qualifier| qualifier.strip_prefix("reveal_"))
                {
                    let fields = b
                        .run(
                            &locker_reads::FIELDS_OF_ITEM,
                            &Args::new().text("item_id", eid),
                        )
                        .map(|answer| answer.rows)
                        .unwrap_or_default();
                    if let Some(field) = fields.iter().find(|field| {
                        field.field_key.as_deref() == Some(column)
                            && matches!(field.kind.as_str(), "sealed" | "otp")
                    }) {
                        let card_key = Self::card_key(msg.ordinal, card.position, &field.id);
                        let reveal_tag = format!("chat:reveal:{card_key}");
                        let mut fact = if let Some(value) = self.revealed.get(&card_key) {
                            let mut fact = blocks::fact(
                                &field.label,
                                value.as_str(),
                                wire::RoomFactKind::Secret,
                            );
                            fact.sealed = false;
                            fact
                        } else {
                            blocks::sealed_fact(
                                &mut b.sel,
                                &field.label,
                                &format!("chat/card/{card_key}"),
                                Handler::Tag(reveal_tag.clone()),
                            )
                        };
                        if self.revealed.contains_key(&card_key) {
                            fact.copy_selector_id = b.sel.on(
                                format!("chat/card/{card_key}/copy"),
                                Handler::Tag(format!("chat:copy:{card_key}")),
                            );
                            fact.reveal_selector_id = b.sel.on(
                                format!("chat/card/{card_key}/hide"),
                                Handler::Tag(format!("chat:hide:{card_key}")),
                            );
                        }
                        self.reveal_targets.insert(
                            card_key.clone(),
                            (eid.to_owned(), field.id.clone(), field.kind == "otp"),
                        );
                        item.secret = Some(fact);
                    }
                }
                items.push(item);
            }

            thread_messages.push(wire::RoomChatMessage {
                key: format!("msg/{}", msg.ordinal),
                mine: msg.role == "user",
                text: msg.text.clone(),
                chips,
                items,
            });
        }

        self.revealed
            .retain(|key, _| self.reveal_targets.contains_key(key));

        if self.assist.plan.is_none() && self.assist.active_file.is_none() {
            let _ = self.assist.refresh_plan(
                b.door,
                wire::AssistIntent::Status,
                wire::AssistMobileData::Keep,
            );
        }

        let mut blocks_out = self.assist.build_bundle_blocks(&mut b.sel);
        thread_messages.extend(self.assist.build_live_messages(&mut b.sel));
        blocks_out.push(blocks::block(wire::room_block::Kind::ChatThread(
            wire::RoomChatThread {
                messages: thread_messages,
                composer: Some(composer(thread.scope.as_deref(), self.assist.is_ready())),
            },
        )));

        let mut trash_item = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] })).then_back()),
        );
        trash_item.destructive = true;
        let menu = blocks::menu(
            "thread/menu",
            vec![blocks::menu_section("", vec![trash_item])],
            &mut b.sel,
        );

        let mut frame = room(wire::RoomKind::PushedPage, &self.key())
            .title(&thread.title)
            .back(&mut b.sel, &words::threads_title(EN))
            .menu_key(&mut b.sel, "key/menu", &words::title(EN), menu);
        if let Some(scope) = thread.scope.as_deref() {
            frame = frame.subtitle(&scope_words(scope));
        }
        let mut frame = frame.ready(blocks_out);
        if !self.revealed.is_empty() {
            frame = frame.secure();
        }
        frame.build()
    }

    fn clear_ephemeral(&mut self) {
        self.revealed.clear();
        self.reveal_targets.clear();
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(card_key) = tag.strip_prefix("chat:reveal:") {
            if let Input::Effect(result) = input {
                let Some((item_id, field_id, otp)) = self.reveal_targets.get(card_key) else {
                    return Outcome::default();
                };
                return match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.cancelled => {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.no_passcode => {
                        Outcome::refuse(&crate::strings::locker::wall_no_passcode(EN))
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.passed => {
                        if e.door.locker_unlock().is_err() {
                            return Outcome::refuse(&crate::strings::locker::wall_unlock_failed(
                                EN,
                            ));
                        }
                        let value = if *otp {
                            e.door
                                .locker_otp_code(item_id, field_id)
                                .map(|code| Zeroizing::new(code.code))
                        } else {
                            e.door.locker_reveal_field(item_id, field_id)
                        };
                        match value {
                            Ok(value) => {
                                self.revealed.insert(card_key.to_owned(), value);
                                Outcome::default()
                            }
                            Err(_) => {
                                Outcome::refuse(&crate::strings::locker::wall_unlock_failed(EN))
                            }
                        }
                    }
                    Some(wire::shell_effect_result::Outcome::Failed(failed))
                        if failed.cancelled =>
                    {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(_)) => {
                        let _ = e.door.locker_unlock_failed();
                        Outcome::refuse(&crate::strings::locker::wall_unlock_failed(EN))
                    }
                    _ => Outcome::refuse(&crate::strings::locker::wall_unlock_failed(EN)),
                };
            }
            if matches!(input, Input::Tap) {
                if !self.reveal_targets.contains_key(card_key) {
                    return Outcome::default();
                }
                return Outcome::effect(
                    &format!("chat:reveal:{card_key}"),
                    wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
                        reason: crate::strings::locker::item_reveal_note(EN),
                        ..wire::ShellOwnerCheck::default()
                    }),
                );
            }
        }
        if let Some(card_key) = tag.strip_prefix("chat:hide:") {
            self.revealed.remove(card_key);
            return Outcome::default();
        }
        if let Some(card_key) = tag.strip_prefix("chat:copy:") {
            if let Some(value) = self.revealed.get(card_key) {
                let Some((item_id, _, _)) = self.reveal_targets.get(card_key) else {
                    return Outcome::default();
                };
                if e.door
                    .command_result("locker.mark_used", &json!({ "item_id": item_id }))
                    .is_err()
                {
                    return Outcome::refuse(&crate::strings::locker::item_copy_failed(EN));
                }
                return Outcome::effect(
                    "locker:copy",
                    super::locker::clipboard_copy(e.door, value.as_str()),
                );
            }
            return Outcome::default();
        }
        if let Some(outcome) = self
            .assist
            .handle_event(e.door, None, Some(&self.id), tag, input)
        {
            return outcome;
        }
        Outcome::default()
    }
}

struct ClearChatsConfirm;

impl RoomScreen for ClearChatsConfirm {
    fn key(&self) -> String {
        CLEAR.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::clear_title(EN),
                body: &words::clear_body(EN),
                warning: "",
                confirm_label: &words::clear_confirm(EN),
                confirm: Handler::Tag("chat:clear_all".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, CLEAR)
            .title(&words::clear_title(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "chat:clear_all" {
            return Outcome::default();
        }
        match e.door.act(&Act::new("thread.clear", json!({}))) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct ConceptsRoom;

impl RoomScreen for ConceptsRoom {
    fn key(&self) -> String {
        CONCEPTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let touch_kinds = b
            .run(
                &reads::CONCEPTS_BY_KIND,
                &Args::new().text("kind", "touch_kind"),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let relations = b
            .run(
                &reads::CONCEPTS_BY_KIND,
                &Args::new().text("kind", "relation"),
            )
            .map(|a| a.rows)
            .unwrap_or_default();

        let make_rows = |sel: &mut Sel, list: &[reads::ConceptRow]| -> Vec<wire::RoomBlock> {
            list.iter()
                .map(|c| {
                    let menu = blocks::menu(
                        &format!("concept/{}/menu", c.id),
                        vec![blocks::menu_section(
                            "",
                            vec![
                                blocks::menu_item(
                                    sel,
                                    &format!("concept/{}/rename", c.id),
                                    &words::concept_rename(EN),
                                    Handler::Open(format!("chat/concept/{}/rename", c.id)),
                                ),
                                blocks::menu_item(
                                    sel,
                                    &format!("concept/{}/merge", c.id),
                                    &words::concept_merge(EN),
                                    Handler::Open(format!("chat/concept/{}/merge", c.id)),
                                ),
                            ],
                        )],
                        sel,
                    );
                    blocks::row(
                        sel,
                        &format!("concept/{}", c.id),
                        &c.title,
                        Handler::Open(format!("chat/concept/{}/rename", c.id)),
                    )
                    .menu(menu)
                    .into_block()
                })
                .collect()
        };

        let touch_rows = make_rows(&mut b.sel, &touch_kinds);
        let rel_rows = make_rows(&mut b.sel, &relations);
        let mut blocks_out = Vec::new();
        if !touch_rows.is_empty() {
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    "section/touch_kinds",
                    &words::touch_kinds_heading(EN),
                )
                .blocks(touch_rows)
                .into_block(),
            );
        }
        if !rel_rows.is_empty() {
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    "section/relations",
                    &words::relations_heading(EN),
                )
                .blocks(rel_rows)
                .into_block(),
            );
        }

        room(wire::RoomKind::PushedPage, CONCEPTS)
            .title(&words::concepts_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }
}

struct ConceptRenameForm {
    id: String,
    loaded: bool,
}

impl ConceptRenameForm {
    fn new(id: String) -> Self {
        Self { id, loaded: false }
    }
}

impl RoomScreen for ConceptRenameForm {
    fn key(&self) -> String {
        format!("chat/concept/{}/rename", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(ans) = b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                && let Some(meta) = ans.rows.into_iter().next()
            {
                b.ui.fields.get_or("name", &meta.title);
            }
            self.loaded = true;
        }
        let field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::concept_name_label(EN),
            wire::RoomTextKind::Line,
            "",
            40,
        )
        .focused()
        .build();
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("concept:rename".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: true,
                drafted: false,
            },
        );
        let form_block = form::form(vec![field], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::concept_rename_title(EN))
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "concept:rename" {
            return Outcome::default();
        }
        let name =
            e.ui.fields
                .value("name")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if name.is_empty() {
            return Outcome::refuse(&shared::write_refused(EN));
        }
        match e.door.act(&Act::new(
            "entity.retitle",
            json!({ "id": self.id, "title": name }),
        )) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct ConceptMergePick {
    id: String,
}

impl RoomScreen for ConceptMergePick {
    fn key(&self) -> String {
        format!("chat/concept/{}/merge", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let kind = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.kind)
            .unwrap_or_else(|| "touch_kind".to_owned());
        let siblings = b
            .run(&reads::CONCEPTS_BY_KIND, &Args::new().text("kind", &kind))
            .map(|a| a.rows)
            .unwrap_or_default();
        let rows: Vec<wire::RoomBlock> = siblings
            .iter()
            .filter(|c| c.id != self.id)
            .map(|c| {
                blocks::row(
                    &mut b.sel,
                    &format!("target/{}", c.id),
                    &c.title,
                    Handler::Open(format!("chat/concept/{}/merge/{}", self.id, c.id)),
                )
                .into_block()
            })
            .collect();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::concept_merge_pick_title(EN))
            .back(&mut b.sel, &words::concepts_title(EN))
            .ready(vec![
                blocks::section(
                    &mut b.sel,
                    "section/targets",
                    &words::concept_merge_pick_title(EN),
                )
                .blocks(rows)
                .into_block(),
            ])
            .build()
    }
}

struct ConceptMergeConfirm {
    from: String,
    into: String,
}

impl RoomScreen for ConceptMergeConfirm {
    fn key(&self) -> String {
        format!("chat/concept/{}/merge/{}", self.from, self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_title = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &self.from),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| self.from.clone());
        let into_title = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &self.into),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| self.into.clone());
        let body = fill(
            &words::concept_merge_body(EN),
            &[("from", &from_title), ("into", &into_title)],
        );
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::concept_merge_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::concept_merge_confirm(EN),
                confirm: Handler::Tag("concept:merge".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::concept_merge_title(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "concept:merge" {
            return Outcome::default();
        }
        match e.door.act(&Act::new(
            "concept.merge",
            json!({ "from": self.from, "into": self.into }),
        )) {
            Ok(_) => Outcome::replace(CONCEPTS),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::room::door::{Done, Door, Refused};
    use centraid_domain::read::Reader;
    use std::sync::Mutex;

    struct FakeAssistDoor {
        requests: Mutex<Vec<wire::assist_request::Kind>>,
        plan: Mutex<wire::AssistPlan>,
        sent_answer: Mutex<Option<wire::AssistAnswer>>,
    }

    impl FakeAssistDoor {
        fn new(plan: wire::AssistPlan) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                plan: Mutex::new(plan),
                sent_answer: Mutex::new(None),
            }
        }
    }

    impl Door for FakeAssistDoor {
        fn undo_generation(&self) -> u64 {
            0
        }
        fn act(&self, _: &Act) -> Result<Done, Refused> {
            Err(Refused("unused".to_owned()))
        }
        fn undo(&self) -> Result<Done, Refused> {
            Err(Refused("unused".to_owned()))
        }
        fn now_ms(&self) -> i64 {
            0
        }
        fn reader(&self) -> Result<Reader, Refused> {
            Err(Refused("unused".to_owned()))
        }
        fn vault_id(&self) -> String {
            "v1".to_owned()
        }
        fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
            let Some(wire::request::Kind::Assist(req)) = &request.kind else {
                return Err(Refused("unexpected".to_owned()));
            };
            let kind = req.kind.clone().expect("assist kind");
            self.requests.lock().unwrap().push(kind.clone());
            let resp = match kind {
                wire::assist_request::Kind::Plan(_) => {
                    wire::assist_response::Kind::Plan(self.plan.lock().unwrap().clone())
                }
                wire::assist_request::Kind::Finished(_) => {
                    wire::assist_response::Kind::Plan(self.plan.lock().unwrap().clone())
                }
                wire::assist_request::Kind::Load(_) => {
                    wire::assist_response::Kind::Status(wire::AssistStatus {
                        state: wire::AssistModelState::Ready as i32,
                        ..wire::AssistStatus::default()
                    })
                }
                wire::assist_request::Kind::Start(_) => {
                    wire::assist_response::Kind::Started(wire::AssistStarted {
                        session_id: 7,
                        ..wire::AssistStarted::default()
                    })
                }
                wire::assist_request::Kind::Send(s) => {
                    let answer = self.sent_answer.lock().unwrap().clone().unwrap_or_default();
                    wire::assist_response::Kind::Sent(wire::AssistSent {
                        session_id: s.session_id,
                        turn_id: s.turn_id,
                        outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(answer))),
                        ..wire::AssistSent::default()
                    })
                }
                wire::assist_request::Kind::ChipTap(tap) => {
                    wire::assist_response::Kind::Sent(wire::AssistSent {
                        session_id: tap.session_id,
                        turn_id: tap.turn_id,
                        outcome: Some(wire::assist_sent::Outcome::Answered(Box::new(
                            wire::AssistAnswer {
                                text: format!("Resolved {}", tap.chip_id),
                                ..wire::AssistAnswer::default()
                            },
                        ))),
                        ..wire::AssistSent::default()
                    })
                }
                _ => return Err(Refused("unsupported".to_owned())),
            };
            Ok(wire::Response {
                kind: Some(wire::response::Kind::Assist(wire::AssistResponse {
                    kind: Some(resp),
                })),
            })
        }
    }

    #[test]
    fn a_scope_reads_as_the_app_name() {
        assert_eq!(super::scope_words("money"), "Money");
        assert_eq!(super::scope_words("health"), "Health");
    }

    #[test]
    fn assist_routes_map_to_room_keys() {
        assert_eq!(
            assist_route_to_room_key("@screen.locker"),
            Some("locker".into())
        );
        assert_eq!(
            assist_route_to_room_key("@screen.tasks"),
            Some("reminders".into())
        );
        assert_eq!(
            assist_route_to_room_key("@screen.agenda"),
            Some("calendar".into())
        );
        assert_eq!(
            assist_route_to_room_key("@screen.money/new"),
            Some("money/new".into())
        );
        assert_eq!(assist_route_to_room_key("@screen.unknown"), None);
    }

    #[test]
    fn single_step_bundle_downloads_all_files_without_lazy_vision_split() {
        let bundle_plan = wire::AssistPlan {
            stand: wire::AssistStand::NeedsModel as i32,
            offer: wire::AssistOffer::Bundle as i32,
            offer_bytes: 792 * 1024 * 1024,
            fetch: vec![
                wire::AssistFile {
                    url: "https://example.test/base.gguf".into(),
                    file_name: "base.gguf".into(),
                    digest: "a".repeat(64),
                    bytes: 600 * 1024 * 1024,
                    ..wire::AssistFile::default()
                },
                wire::AssistFile {
                    url: "https://example.test/mmproj.gguf".into(),
                    file_name: "mmproj.gguf".into(),
                    digest: "b".repeat(64),
                    bytes: 176 * 1024 * 1024,
                    ..wire::AssistFile::default()
                },
                wire::AssistFile {
                    url: "https://example.test/adapter.gguf".into(),
                    file_name: "adapter.gguf".into(),
                    digest: "c".repeat(64),
                    bytes: 16 * 1024 * 1024,
                    ..wire::AssistFile::default()
                },
            ],
            load_path: "/models/base.gguf".into(),
            ..wire::AssistPlan::default()
        };
        let door = FakeAssistDoor::new(bundle_plan);
        let mut state = AssistChatState::default();

        // One setup tap starts base.gguf.
        let out1 = state
            .handle_event(&door, None, None, "chat:plan:download", &Input::Tap)
            .expect("handled");
        assert!(matches!(
            out1.effect,
            Some((_, wire::shell_effect::Kind::ModelDownload(ref d)))
                if d.transfer.as_ref().is_some_and(|t| t.file_name == "base.gguf" && !t.vision)
        ));

        let done = Input::Effect(wire::ShellEffectResult {
            outcome: Some(wire::shell_effect_result::Outcome::Done(wire::ShellDone {})),
            ..wire::ShellEffectResult::default()
        });

        // Finishing base immediately queues mmproj in the same unified step.
        let out2 = state
            .handle_event(&door, None, None, "chat:download:0", &done)
            .expect("handled");
        assert!(matches!(
            out2.effect,
            Some((_, wire::shell_effect::Kind::ModelDownload(ref d)))
                if d.transfer.as_ref().is_some_and(|t| t.file_name == "mmproj.gguf")
        ));

        // Finishing mmproj immediately queues adapter.
        let out3 = state
            .handle_event(&door, None, None, "chat:download:1", &done)
            .expect("handled");
        assert!(matches!(
            out3.effect,
            Some((_, wire::shell_effect::Kind::ModelDownload(ref d)))
                if d.transfer.as_ref().is_some_and(|t| t.file_name == "adapter.gguf")
        ));

        // Finishing adapter completes the bundle and triggers load.
        let out4 = state
            .handle_event(&door, None, None, "chat:download:2", &done)
            .expect("handled");
        assert!(out4.effect.is_none());
        assert!(
            door.requests
                .lock()
                .unwrap()
                .iter()
                .any(|k| matches!(k, wire::assist_request::Kind::Load(_)))
        );
    }

    #[test]
    fn chips_and_guide_surface_and_dispatch_chip_tap_and_routes() {
        let ready_plan = wire::AssistPlan {
            stand: wire::AssistStand::UseCurrent as i32,
            ..wire::AssistPlan::default()
        };
        let door = FakeAssistDoor::new(ready_plan);
        *door.sent_answer.lock().unwrap() = Some(wire::AssistAnswer {
            text: "Which account?".into(),
            chips: vec![
                wire::AssistChip {
                    id: "slot:checking".into(),
                    label: "Checking".into(),
                    kind: wire::AssistChipKind::ResolveSlot as i32,
                    payload: "acc_1".into(),
                },
                wire::AssistChip {
                    id: "more:1".into(),
                    label: "Show more".into(),
                    kind: wire::AssistChipKind::ShowMore as i32,
                    payload: String::new(),
                },
                wire::AssistChip {
                    id: "route:money".into(),
                    label: "Open Money".into(),
                    kind: wire::AssistChipKind::OpenRoute as i32,
                    payload: "@screen.money".into(),
                },
            ],
            guide: Some(wire::AssistGuide {
                id: "locker.view".into(),
                title: "Open Locker".into(),
                route: "@screen.locker".into(),
            }),
            ..wire::AssistAnswer::default()
        });

        let mut state = AssistChatState::default();
        let _ = state.handle_event(
            &door,
            None,
            None,
            "chat:send",
            &Input::Text("Show my accounts".into()),
        );

        let mut sel = Sel::new();
        let msgs = state.build_live_messages(&mut sel);
        assert_eq!(msgs.len(), 2);
        let assistant_items = &msgs[1].items;
        // Guide + 3 chips = 4 interactive items.
        assert_eq!(assistant_items.len(), 4);
        assert_eq!(assistant_items[0].title, "Open Locker");
        assert_eq!(assistant_items[0].app_key, "locker");
        assert_eq!(assistant_items[1].title, "Checking");
        assert_eq!(assistant_items[2].title, "Show more");
        assert_eq!(assistant_items[3].title, "Open Money");

        // Tapping a RESOLVE_SLOT chip sends AssistChipTapRequest.
        let _ = state.handle_event(&door, None, None, "chat:chip:slot:checking", &Input::Tap);
        assert!(door.requests.lock().unwrap().iter().any(|k| matches!(
            k,
            wire::assist_request::Kind::ChipTap(tap) if tap.chip_id == "slot:checking"
        )));
        assert_eq!(
            state.live_turns.last().unwrap().answer.text,
            "Resolved slot:checking"
        );
    }
}
