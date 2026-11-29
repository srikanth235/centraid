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
        .exact(CHAT, || Box::new(ChatRootRoom))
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
                }));
            }
            None
        }))
}

fn chat_band(sel: &mut Sel) -> wire::RoomBand {
    let tabs = vec![
        frame::tab(sel, "tab/home", &home_words::band_home(EN), "Home", false),
        frame::tab(sel, "tab/chat", &words::title(EN), "Sparkle", true),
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
        "tab:tab/backup" => Some(Outcome::replace(super::shell::BACKUP)),
        _ => None,
    }
}

fn entity_route(kind: &str, id: &str) -> Option<String> {
    let route = super::home::route_for_entity(kind, id);
    (route != super::shell::HOME).then_some(route)
}

struct ChatRootRoom;

impl RoomScreen for ChatRootRoom {
    fn key(&self) -> String {
        CHAT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let threads = match b.run(&reads::THREADS, &Args::new()) {
            Ok(ans) => ans.rows,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, CHAT)
                    .title(&words::title(EN))
                    .band(chat_band(&mut b.sel))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut blocks_out = Vec::new();
        let question = b.ui.search_term().trim();
        if !question.is_empty() {
            blocks_out.push(blocks::prose(&fill(
                &words::question_context(EN),
                &[("question", question)],
            )));
        }
        if threads.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("MessageCircle", ""),
                &words::empty_title(EN),
                &words::empty_body(EN),
                None,
            ));
        } else {
            blocks_out.push(blocks::empty(
                glyph("MessageCircle", ""),
                &words::assistant_unavailable(EN),
                &words::empty_body(EN),
                None,
            ));
            let rows: Vec<wire::RoomBlock> = threads
                .iter()
                .take(5)
                .map(|t| {
                    let day = super::said::day(EN, b.door, &t.at);
                    let meta = t.scope.as_deref().unwrap_or(&day);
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
            blocks_out.push(
                blocks::section(&mut b.sel, "section/threads", &words::threads_title(EN))
                    .trailing(blocks::action(
                        &mut b.sel,
                        "threads/all",
                        &shared::kit_show_more(EN),
                        "ChevronRight",
                        Handler::Open(THREADS.to_owned()),
                    ))
                    .blocks(rows)
                    .into_block(),
            );
        }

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

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(outcome) = handle_shell_band(tag) {
            return outcome;
        }
        match tag {
            "chat:send" => Outcome::refuse(&words::assistant_unavailable(EN)),
            _ => Outcome::default(),
        }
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
                    let meta = t.scope.as_deref().unwrap_or(&day);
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
            let mut section =
                blocks::section(&mut b.sel, "section/threads", &words::threads_title(EN))
                    .blocks(rows);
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

        let mut msg_blocks = Vec::new();
        self.reveal_targets.clear();
        for msg in &messages {
            let role_label = if msg.role == "user" {
                words::role_you(EN)
            } else {
                words::role_assistant(EN)
            };
            let outcome_chip = match msg.outcome.as_str() {
                "stopped" => Some((words::outcome_stopped(EN), wire::RoomTone::Neutral)),
                "refused" => Some((words::outcome_refused(EN), wire::RoomTone::Warning)),
                "proposed" => Some((words::outcome_proposed(EN), wire::RoomTone::Seam)),
                "applied" => Some((words::outcome_applied(EN), wire::RoomTone::Neutral)),
                "dismissed" => Some((words::outcome_dismissed(EN), wire::RoomTone::Neutral)),
                _ => None,
            };
            let mut row = blocks::still_row(&mut b.sel, &format!("msg/{}", msg.ordinal), &msg.text)
                .meta(&role_label);
            if let Some((chip_label, tone)) = outcome_chip {
                row = row.chip(blocks::chip(&chip_label, tone));
            }
            if msg.notice.as_deref() == Some("doc_truncated") {
                row = row.chip(blocks::chip(
                    &words::notice_truncated(EN),
                    wire::RoomTone::Seam,
                ));
            }
            msg_blocks.push(row.into_block());

            // S1b: live-resolved message attachments; NULL entity_id or deleted renders tombstone.
            for (idx, att) in attachments
                .iter()
                .filter(|a| a.ordinal == msg.ordinal)
                .enumerate()
            {
                let att_id = format!("msg/{}/att/{idx}", msg.ordinal);
                if att.form == "image" {
                    let label = att.label.as_deref().unwrap_or_default();
                    msg_blocks.push(
                        blocks::still_row(&mut b.sel, &att_id, label)
                            .meta(&att.form)
                            .into_block(),
                    );
                } else {
                    let live = att.entity_id.is_some() && att.entity_deleted_at.is_none();
                    if live {
                        let title = att
                            .entity_title
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&att.form);
                        let kind = att.entity_kind.as_deref().unwrap_or(&att.form);
                        let eid = att.entity_id.as_deref().unwrap_or_default();
                        if let Some(route) = entity_route(kind, eid) {
                            msg_blocks.push(
                                blocks::row(&mut b.sel, &att_id, title, Handler::Open(route))
                                    .meta(kind)
                                    .into_block(),
                            );
                        } else {
                            msg_blocks.push(
                                blocks::still_row(&mut b.sel, &att_id, title)
                                    .meta(kind)
                                    .into_block(),
                            );
                        }
                    } else {
                        let tombstone = if att.form == "photo" {
                            words::deleted_photo(EN)
                        } else {
                            words::deleted_item(EN)
                        };
                        msg_blocks.push(
                            blocks::still_row(&mut b.sel, &att_id, &tombstone)
                                .dimmed()
                                .into_block(),
                        );
                    }
                }
            }

            // S1, S2: live-resolved message cards; NULL entity_id or deleted renders tombstone.
            for (idx, card) in cards
                .iter()
                .filter(|c| c.ordinal == msg.ordinal)
                .enumerate()
            {
                let card_id = format!("msg/{}/card/{idx}", msg.ordinal);
                let live = card.entity_id.is_some() && card.entity_deleted_at.is_none();
                if live {
                    let title = card
                        .entity_title
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Untitled");
                    let kind = card.entity_kind.as_deref().unwrap_or_default();
                    let meta = match card.qualifier.as_deref() {
                        Some(q) if kind == "locker_item" && q.starts_with("reveal_") => {
                            crate::strings::locker::title(EN).to_owned()
                        }
                        Some(q) if !kind.is_empty() => format!("{kind} · {q}"),
                        Some(q) => q.to_owned(),
                        None => kind.to_owned(),
                    };
                    let eid = card.entity_id.as_deref().unwrap_or_default();
                    if let Some(route) = entity_route(kind, eid) {
                        msg_blocks.push(
                            blocks::row(&mut b.sel, &card_id, title, Handler::Open(route))
                                .meta(&meta)
                                .into_block(),
                        );
                    } else {
                        msg_blocks.push(
                            blocks::still_row(&mut b.sel, &card_id, title)
                                .meta(&meta)
                                .into_block(),
                        );
                    }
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
                            msg_blocks.push(blocks::facts(vec![fact]));
                        }
                    }
                } else {
                    msg_blocks.push(
                        blocks::still_row(&mut b.sel, &card_id, &words::deleted_card(EN))
                            .dimmed()
                            .into_block(),
                    );
                }
            }
        }

        self.revealed
            .retain(|key, _| self.reveal_targets.contains_key(key));

        let mut blocks_out = Vec::new();
        blocks_out.push(blocks::empty(
            glyph("MessageCircle", ""),
            &words::assistant_unavailable(EN),
            &words::empty_body(EN),
            None,
        ));
        if !msg_blocks.is_empty() {
            blocks_out.push(
                blocks::section(&mut b.sel, "section/messages", &words::messages_heading(EN))
                    .blocks(msg_blocks)
                    .into_block(),
            );
        }

        let mut trash_item = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] }))),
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
            frame = frame.subtitle(scope);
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
        match tag {
            "chat:send" => Outcome::refuse(&words::assistant_unavailable(EN)),
            _ => Outcome::default(),
        }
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
