use centraid_api_proto::core_v1 as wire;
use centraid_domain::action::MAX_TARGETS;
use centraid_domain::apps::{chat as reads, entity as entity_reads, locker as locker_reads};
use centraid_domain::read::Args;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use zeroize::Zeroizing;

use super::blocks::{self, Confirm, glyph};
use super::chat_live::AssistChatState;
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, chat as words, fill, home as home_words, shared};

pub const CHAT: &str = "chat";
pub const THREADS: &str = "chat/threads";
const THREADS_FROM: &str = "chat/threads/from/";
const ARCHIVED: &str = "chat/threads/archived";
pub(super) const FORK: &str = "chat/fork";
const DELETE_ALL: &str = "chat/threads/delete-all";
pub const CONCEPTS: &str = "chat/concepts";

const EN: Locale = Locale::En;
const THREAD_TITLE_MAX_CHARS: usize = 60;

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(CHAT, || Box::new(ChatRootRoom::default()))
        .exact(FORK, || {
            Box::new(ChatRootRoom {
                fork: true,
                ..Default::default()
            })
        })
        .exact(ARCHIVED, || {
            Box::new(ThreadsListRoom {
                archived: true,
                ..Default::default()
            })
        })
        .exact(THREADS, || Box::new(ThreadsListRoom::default()))
        .exact(CONCEPTS, || Box::new(ConceptsRoom))
        .exact(DELETE_ALL, || Box::new(DeleteAllConfirm::default()))
        .with(Box::new(|key| {
            if let Some(id) = key
                .strip_prefix(THREADS_FROM)
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                return Some(Box::new(ThreadsListRoom {
                    loaded: 0,
                    current: Some(id.to_owned()),
                    archived: false,
                }));
            }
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
            if let Some(id) = key
                .strip_prefix("chat/")
                .and_then(|rest| rest.strip_suffix("/rename"))
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                return Some(Box::new(ThreadRenameForm {
                    id: id.to_owned(),
                    loaded: false,
                    original: String::new(),
                }));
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
                    vault_shown: None,
                    stored: 0,
                    pages: 1,
                    history: ChatHistory::default(),
                    last_question: None,
                }));
            }
            None
        }))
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
    if !centraid_vault::roster::is_app(head)
        && !matches!(head, "backup" | "settings" | "home" | "chat")
    {
        return None;
    }
    Some(match tail {
        Some(t) if !t.is_empty() => format!("{head}/{t}"),
        _ => head.to_owned(),
    })
}

pub(super) fn app_from_route(route: &str) -> (&'static str, String) {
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

pub(super) fn format_bytes(bytes: u64) -> String {
    crate::kit::quantity::Quantity::bytes(i64::try_from(bytes).unwrap_or(i64::MAX))
        .words(EN, crate::kit::quantity::UnitsPref::Metric)
}

pub(super) fn finished_which_for_file(file: &wire::AssistFile) -> wire::AssistFinishedWhich {
    let lower = file.file_name.to_ascii_lowercase();
    if lower.contains("mmproj") || lower.contains("vision") {
        wire::AssistFinishedWhich::Vision
    } else if lower.contains("adapter") || lower.contains("lora") {
        wire::AssistFinishedWhich::Adapter
    } else {
        wire::AssistFinishedWhich::Model
    }
}

/// An app key as the app's name: `money` reads `Money`.
pub(super) fn app_words(app: &str) -> String {
    use crate::strings::room as apps;
    match app {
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

/// A vault item an answer named, as a card in its app's colour.
pub(super) fn chat_item(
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

#[derive(Default)]
struct ChatRootRoom {
    fork: bool,
    assist: AssistChatState,
}

impl RoomScreen for ChatRootRoom {
    fn invalidate_reads(&mut self) {
        self.assist.thread_title = None;
    }

    fn key(&self) -> String {
        if self.fork {
            return FORK.to_owned();
        }
        CHAT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut blocks_out = Vec::new();
        let question = b.ui.search_term().trim().to_owned();
        let live = self.assist.has_live();
        b.ui.search_private = live;
        if !live && !question.is_empty() {
            blocks_out.push(blocks::prose(&fill(
                &words::question_context(EN),
                &[("question", &question)],
            )));
        }
        let thread = thread_block(&mut self.assist, b, Vec::new(), None);
        let setting_up = matches!(
            &thread.kind,
            Some(wire::room_block::Kind::ChatThread(chat)) if chat.setup.is_some()
        );
        blocks_out.push(thread);

        // Saved supplies the title. A rename from the Chats list invalidates it.
        if let Some(id) = &self.assist.thread_id {
            b.read(&reads::THREAD_BY_ID.decl);
            if self.assist.thread_title.is_none()
                && let Ok(page) = b.run(&reads::THREAD_BY_ID, &Args::new().text("id", id))
            {
                self.assist.thread_title = page.rows.into_iter().next().map(|thread| thread.title);
            }
        }
        let title = self
            .assist
            .thread_title
            .clone()
            .unwrap_or_else(|| words::new_chat(EN));
        let mut frame = room(wire::RoomKind::PushedPage, &self.key())
            .plain_page()
            .title(&title)
            .back_to(
                &mut b.sel,
                &if self.fork {
                    words::title(EN)
                } else {
                    home_words::band_home(EN)
                },
                Handler::Tag("chat:home".to_owned()),
            )
            .key(
                &mut b.sel,
                "key/threads",
                wire::RoomKeyRole::Tool,
                "Clock",
                &words::threads_title(EN),
                Handler::Open(
                    self.assist
                        .thread_id
                        .as_ref()
                        .map_or_else(|| THREADS.to_owned(), |id| format!("{THREADS_FROM}{id}")),
                ),
            );
        if live {
            frame = frame.search(&mut b.sel, b.ui, &words::search_loaded(EN));
        }
        if !setting_up {
            frame = frame.key(
                &mut b.sel,
                "key/new",
                wire::RoomKeyRole::Tool,
                "NewChat",
                &words::new_chat(EN),
                Handler::Tag("chat:new".to_owned()),
            );
        }
        frame.ready(blocks_out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "chat:previous-match" => {
                self.assist.find_offset = self.assist.find_offset.saturating_add(1);
                return Outcome::default();
            }
            "chat:next-match" => {
                self.assist.find_offset = self.assist.find_offset.saturating_sub(1);
                return Outcome::default();
            }
            "chat:send" => e.ui.close_search(),
            "chat:home" if self.fork => {
                return Outcome::pop();
            }
            "chat:home" => return Outcome::replace(super::shell::HOME),
            "chat:new" => return Outcome::replace(CHAT),
            _ => {}
        }
        let thread = self.assist.thread_id.clone();
        self.assist
            .handle_event(e, thread.as_deref(), None, tag, input)
            .unwrap_or_default()
    }

    fn on_assist(&mut self, e: &mut Event<'_>, event: &wire::AssistEvent) -> Option<Outcome> {
        self.assist.on_assist(e, event)
    }

    fn on_device(&mut self, e: &mut Event<'_>) -> Option<Outcome> {
        self.assist.on_device(e.door)
    }
}

// A cancelled question can stand alone. A page can also start mid-exchange.
fn exchanges(messages: &[wire::RoomChatMessage]) -> impl Iterator<Item = &[wire::RoomChatMessage]> {
    messages.chunk_by(|_, next| !next.mine)
}

/// The conversation: stored `messages` first, then the live turns, the lifecycle while the model
/// is not ready, and the composer once it is.
fn thread_block(
    assist: &mut AssistChatState,
    b: &mut Build<'_>,
    mut messages: Vec<wire::RoomChatMessage>,
    history: Option<(&str, &mut ChatHistory)>,
) -> wire::RoomBlock {
    let earlier = history.as_ref().is_some_and(|(_, history)| history.earlier);
    assist.prepare(b.door);
    messages.extend(assist.messages(&mut b.sel));
    assist.decorate(&mut b.sel, &mut messages);
    let empty = messages.is_empty();
    let needle = if b.ui.search_private && b.ui.search_open() {
        b.ui.search_term().trim().to_lowercase()
    } else {
        String::new()
    };
    if assist.find_text != needle {
        assist.find_text = needle;
        assist.find_offset = 0;
    }
    let mut intro = String::new();
    let mut more_to_search = false;
    if !assist.find_text.is_empty() {
        let hits: Vec<_> = exchanges(&messages)
            .filter(|pair| {
                pair.iter()
                    .any(|m| m.text.to_lowercase().contains(&assist.find_text))
            })
            .collect();
        let loaded = hits.len();
        let mut older_count = 0;
        let mut older_pair = Vec::new();
        if let Some((id, history)) = history
            && earlier
        {
            match history.search_older(
                b,
                id,
                &assist.find_text,
                assist.find_offset.checked_sub(loaded),
            ) {
                Ok((count, pair)) => {
                    older_count = count;
                    older_pair = pair;
                }
                Err(_) => {
                    intro = shared::read_failed(EN);
                }
            }
            more_to_search = history.search.as_ref().is_some_and(|s| s.more);
        }
        let total = loaded + older_count;
        assist.find_offset = assist.find_offset.min(total.saturating_sub(1));
        let n = total - assist.find_offset;
        messages = hits
            .into_iter()
            .rev()
            .nth(assist.find_offset)
            .map_or(older_pair, <[_]>::to_vec);
        for message in &mut messages {
            if message.text.to_lowercase().contains(&assist.find_text) {
                message.highlight = assist.find_text.clone();
            }
        }
        if let Some(reply) = messages.last_mut() {
            if intro.is_empty() {
                intro = fill(
                    &if more_to_search {
                        words::partial_match_position(EN)
                    } else {
                        words::match_position(EN)
                    },
                    &[("n", &n.to_string()), ("total", &total.to_string())],
                );
            }
            if n > 1 {
                reply.reply_chips.push(message_action(
                    &mut b.sel,
                    "chat/previous-match",
                    &words::previous_match(EN),
                    "",
                    "chat:previous-match".to_owned(),
                ));
            }
            if n < total {
                reply.reply_chips.push(message_action(
                    &mut b.sel,
                    "chat/next-match",
                    &words::next_match(EN),
                    "",
                    "chat:next-match".to_owned(),
                ));
            }
        } else if intro.is_empty() {
            intro = if more_to_search {
                words::no_matches_yet(EN)
            } else {
                words::no_loaded(EN)
            };
        }
    }
    let setup = assist.setup(&mut b.sel, b.door);
    let banner = assist.banner(&mut b.sel);
    let composer = assist.composer(&mut b.sel, &mut b.ui.fields, b.door, empty);
    blocks::block(wire::room_block::Kind::ChatThread(Box::new(
        wire::RoomChatThread {
            intro: if intro.is_empty() && empty && setup.is_none() && assist.examples_open {
                words::intro(EN)
            } else {
                intro
            },
            messages,
            composer,
            setup,
            banner,
            searching: !assist.find_text.is_empty(),
            latest_label: words::latest(EN),
            earlier: if more_to_search {
                Some(message_action(
                    &mut b.sel,
                    "chat/search-earlier",
                    &words::search_earlier(EN),
                    "Search",
                    "chat:search-earlier".to_owned(),
                ))
            } else {
                (earlier && assist.find_text.is_empty()).then(|| {
                    message_action(
                        &mut b.sel,
                        "chat/earlier",
                        &words::earlier(EN),
                        "History",
                        "chat:earlier".to_owned(),
                    )
                })
            },
        },
    )))
}

/// The chats a search found, as the chats list draws them: the title and when it last moved.
fn thread_hits(b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
    let hits: Vec<_> = b.ui.search_hits().to_vec();
    let mut rows = Vec::new();
    for hit in hits.iter().filter(|hit| hit.entity == "thread") {
        let Ok(found) = b.run(&reads::THREAD_BY_ID, &Args::new().text("id", &hit.id)) else {
            continue;
        };
        let Some(thread) = found.rows.into_iter().next() else {
            continue;
        };
        let meta = ago(b.door, &thread.updated_at);
        let mut row = blocks::row(
            &mut b.sel,
            &format!("search/hit/{}", hit.id),
            &thread.title,
            Handler::OpenSearchResult(format!("chat/{}", hit.id)),
        )
        .meta(&meta)
        .build();
        row.title_highlights = hit
            .title_highlights
            .iter()
            .map(|r| wire::RoomHighlight {
                start: r.start,
                length: r.length,
            })
            .collect();
        rows.push(blocks::block(wire::room_block::Kind::Row(Box::new(row))));
    }
    if rows.is_empty() {
        return Vec::new();
    }
    let mut section = blocks::section(&mut b.sel, "search/section/rows", "").blocks(rows);
    if b.ui.search_next().is_some() {
        section = section.next_page(&mut b.sel, "search/more");
    }
    vec![section.into_block()]
}

#[derive(Default)]
struct ThreadsListRoom {
    archived: bool,
    loaded: usize,
    current: Option<String>,
}

impl ThreadsListRoom {
    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

impl RoomScreen for ThreadsListRoom {
    fn key(&self) -> String {
        if self.archived {
            return ARCHIVED.to_owned();
        }
        match &self.current {
            Some(id) => format!("{THREADS_FROM}{id}"),
            None => THREADS.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            if let Err(sentence) = search_view::load(b.ui, b.door, &["thread"], &query) {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::threads_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
            let mut content = thread_hits(b);
            if content.is_empty() {
                content.push(blocks::empty(
                    glyph("History", ""),
                    &fill(&words::threads_no_match(EN), &[("term", &query)]),
                    "",
                    None,
                ));
            }
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::threads_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .ready(content)
                .build();
        }
        let groups = if self.archived {
            vec![(&reads::ARCHIVED, "archived", String::new())]
        } else {
            vec![
                (&reads::PINNED, "pinned", words::pinned(EN)),
                (&reads::RECENT, "threads", words::recent(EN)),
            ]
        };
        let mut blocks_out = Vec::new();
        let mut listed = Vec::new();
        let selecting = b.ui.selecting();
        for (read, group, title) in groups {
            let Ok(page) = b.reload(read, &Args::new(), self.page_size()) else {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::threads_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            if page.rows.is_empty() {
                continue;
            }
            listed.extend(page.rows.iter().map(|row| row.id.clone()));
            let filtered = &page.rows;
            let rows: Vec<wire::RoomBlock> = filtered
                .iter()
                .map(|t| {
                    let ago = ago(b.door, &t.at);
                    if selecting {
                        return blocks::row(
                            &mut b.sel,
                            &format!("thread/{}", t.id),
                            &t.title,
                            Handler::Pick(t.id.clone()),
                        )
                        .selected(b.ui.is_picked(&t.id))
                        .meta(&ago)
                        .into_block();
                    }
                    blocks::row(
                        &mut b.sel,
                        &format!("thread/{}", t.id),
                        &t.title,
                        Handler::Open(format!("chat/{}", t.id)),
                    )
                    .current(self.current.as_deref() == Some(t.id.as_str()))
                    .meta(&ago)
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
                blocks::section(&mut b.sel, &format!("section/{group}"), &title).blocks(rows);
            if page.next.is_some() {
                section = section.next_page(&mut b.sel, &format!("section/{group}/next"));
            }
            blocks_out.push(section.into_block());
        }
        let empty = blocks_out.is_empty();
        if empty {
            let title = if self.archived {
                words::no_archived(EN)
            } else {
                words::threads_empty_title(EN)
            };
            blocks_out.push(blocks::empty(glyph("History", ""), &title, "", None));
        }
        b.ui.list(listed);
        let picked: Vec<_> = b.ui.picked().map(str::to_owned).collect();
        let mut actions = Vec::new();
        if !picked.is_empty() {
            let mut trash = blocks::menu_item(
                &mut b.sel,
                "selection/trash",
                &shared::trash_move(EN),
                Handler::Act(Act::new("entity.trash", json!({"ids":picked}))),
            );
            trash.destructive = true;
            actions.push(blocks::menu_item(
                &mut b.sel,
                "selection/archive",
                &if self.archived {
                    words::unarchive(EN)
                } else {
                    words::archive(EN)
                },
                Handler::Tag("chat:archive-selection".to_owned()),
            ));
            actions.push(trash);
        }
        let mut frame = room(wire::RoomKind::PushedPage, &self.key())
            .title(&if self.archived {
                words::archived(EN)
            } else {
                words::threads_title(EN)
            })
            .back(
                &mut b.sel,
                &if self.archived {
                    words::threads_title(EN)
                } else {
                    words::title(EN)
                },
            )
            .selection(
                &mut b.sel,
                b.ui,
                &shared::selected_count(EN, picked.len() as u64),
                actions,
            );
        if !empty && !selecting {
            frame = frame.key(
                &mut b.sel,
                "threads/select",
                wire::RoomKeyRole::Tool,
                "CheckCircle",
                &shared::menu_select(EN),
                Handler::SelectMode(true),
            );
        }
        if self.archived || selecting {
            return frame.ready(blocks_out).build();
        }
        blocks_out.insert(
            0,
            blocks::action_stack(vec![blocks::action(
                &mut b.sel,
                "threads/archive",
                &words::archived(EN),
                "",
                Handler::Open(ARCHIVED.to_owned()),
            )]),
        );
        if !empty
            || b.run(&reads::ARCHIVED, &Args::new())
                .is_ok_and(|page| !page.rows.is_empty())
        {
            let mut delete = blocks::action(
                &mut b.sel,
                "threads/delete-all",
                &words::clear_action(EN),
                "",
                Handler::Open(DELETE_ALL.to_owned()),
            );
            delete.destructive = true;
            blocks_out.push(blocks::action_stack(vec![delete]));
        }
        frame
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "chat:archive-selection" {
            let ids: Vec<_> = e.ui.picked().collect();
            let verb = if self.archived {
                "flag.clear/archived"
            } else {
                "flag.set/archived"
            };
            if let Err(refused) = e
                .door
                .act(&Act::new(verb, json!({"ids":ids,"flag":"archived"})))
            {
                return Outcome::refuse(&refused.0);
            }
            e.ui.select_mode(false);
        }
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

fn ago(door: &dyn Door, at: &str) -> String {
    let local = door.wall_time(at).unwrap_or_else(|| at.to_owned());
    let now = door.now_local();
    let minute_of = |text: &str| -> Option<i64> {
        let hour: i64 = text.get(11..13)?.parse().ok()?;
        let minute: i64 = text.get(14..16)?.parse().ok()?;
        Some(hour * 60 + minute)
    };
    let day = local.get(..10).and_then(civil::epoch_day_of);
    let today = now.get(..10).and_then(civil::epoch_day_of);
    let days = today.zip(day).map(|(today, day)| today - day);
    match (days, minute_of(&now).zip(minute_of(&local))) {
        (Some(0), Some((now, then))) if now - then < 1 => words::just_now(EN),
        (Some(0), Some((now, then))) if now - then < 60 => {
            fill(&words::minutes_ago(EN), &[("n", &(now - then).to_string())])
        }
        (Some(0), Some((now, then))) => fill(
            &words::hours_ago(EN),
            &[("n", &((now - then) / 60).to_string())],
        ),
        (Some(days @ 2..=6), _) => fill(&words::days_ago(EN), &[("n", &days.to_string())]),
        _ => super::said::day(EN, door, at),
    }
}

#[derive(Default)]
struct DeleteAllConfirm {
    ids: Vec<String>,
}

impl RoomScreen for DeleteAllConfirm {
    fn key(&self) -> String {
        DELETE_ALL.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let Ok(ids) = all_thread_ids(b) else {
            self.ids.clear();
            return room(wire::RoomKind::Sheet, DELETE_ALL)
                .title(&words::delete_all_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        self.ids = ids;
        let title = words::delete_all_title(EN);
        let warning = if self.ids.len() > MAX_TARGETS {
            fill(
                &words::trash_batches(EN),
                &[("n", &MAX_TARGETS.to_string())],
            )
        } else {
            String::new()
        };
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Filled,
                title: &title,
                body: &words::delete_all_body(EN),
                warning: &warning,
                confirm_label: &words::clear_action(EN),
                confirm: Handler::Tag("delete".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, DELETE_ALL)
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "delete" {
            return Outcome::default();
        }
        let mut undo = false;
        for (index, ids) in self.ids.chunks(MAX_TARGETS).enumerate() {
            match e.door.act(&Act::new("entity.trash", json!({"ids": ids}))) {
                Ok(done) => undo = done.undo,
                Err(refused) if index == 0 => return Outcome::refuse(&refused.0),
                Err(_) => return Outcome::done(&words::partial_delete(EN), undo),
            }
        }
        let sentence = if self.ids.len() > MAX_TARGETS {
            words::trashed_groups(EN)
        } else {
            words::trashed_all(EN)
        };
        Outcome {
            nav: super::screen::Nav::Pop,
            ..Outcome::done(&sentence, undo)
        }
    }
}

fn message_children<R: 'static>(
    b: &mut Build<'_>,
    read: &centraid_domain::read::Read<R>,
    args: &Args,
) -> Result<Vec<R>, super::door::Refused> {
    let mut rows = Vec::new();
    let mut next = args.clone();
    loop {
        let page = b.run(read, &next)?;
        rows.extend(page.rows);
        let Some(cursor) = page.next else { break };
        next = args.clone().after(cursor);
    }
    rows.reverse();
    Ok(rows)
}

#[derive(Default)]
struct ChatHistory {
    messages: VecDeque<reads::MessageRow>,
    cards: BTreeMap<i64, Vec<reads::MessageCardRow>>,
    attachments: BTreeMap<i64, Vec<reads::MessageAttachmentRow>>,
    pages: usize,
    earlier: bool,
    search: Option<OlderMatches>,
}

#[derive(Default)]
struct OlderMatches {
    query: String,
    before: i64,
    end: i64,
    hit: bool,
    more: bool,
    advance: bool,
    ranges: Vec<(i64, i64)>,
    selected: Vec<reads::MessageRow>,
}

impl ChatHistory {
    // Keep only exchange boundaries for matches beyond the visible pages.
    fn search_older(
        &mut self,
        b: &mut Build<'_>,
        id: &str,
        query: &str,
        selected: Option<usize>,
    ) -> Result<(usize, Vec<wire::RoomChatMessage>), super::door::Refused> {
        let Some(oldest) = self.messages.front() else {
            return Ok((0, Vec::new()));
        };
        let args = |before| Args::new().text("thread_id", id).int("before", before);
        if self.search.as_ref().is_none_or(|s| s.query != query) {
            self.search = Some(OlderMatches {
                query: query.into(),
                before: oldest.ordinal,
                end: oldest.ordinal,
                more: true,
                advance: true,
                ..Default::default()
            });
        }
        let search = self.search.as_mut().expect("search populated");
        if search.advance && search.more {
            // Commit one bounded batch at a time. Carry a split exchange across batches.
            const PAGES_PER_SEARCH: usize = 3;
            let (mut before, mut end, mut hit) = (search.before, search.end, search.hit);
            let mut ranges = Vec::new();
            let mut more = true;
            for _ in 0..PAGES_PER_SEARCH {
                let page = b.run(&reads::MESSAGES, &args(before))?;
                more = page.next.is_some() && !page.rows.is_empty();
                for row in page.rows {
                    hit |= row.outcome != "proposed" && row.text.to_lowercase().contains(query);
                    if row.role == "user" {
                        if hit {
                            ranges.push((row.ordinal, end));
                        }
                        end = row.ordinal;
                        hit = false;
                    }
                    before = row.ordinal;
                }
                if !more {
                    if hit {
                        ranges.push((before, end));
                    }
                    break;
                }
            }
            search.ranges.extend(ranges);
            search.before = before;
            search.end = end;
            search.hit = hit;
            search.more = more;
            search.advance = false;
        }
        let count = search.ranges.len();
        let Some(&(start, end)) =
            selected.and_then(|i| search.ranges.get(i.min(count.saturating_sub(1))))
        else {
            return Ok((count, Vec::new()));
        };
        if search
            .selected
            .first()
            .is_none_or(|row| row.ordinal != start)
        {
            let page = b.run(&reads::MESSAGES, &args(end))?;
            let mut rows: Vec<_> = page
                .rows
                .into_iter()
                .take_while(|row| row.ordinal >= start)
                .collect();
            rows.reverse();
            search.selected = rows;
        }
        let messages = search
            .selected
            .iter()
            .map(|row| {
                let key = format!("msg/{}", row.ordinal);
                let mut actions = vec![message_action(
                    &mut b.sel,
                    &format!("{key}/copy"),
                    &words::copy(EN),
                    "Copy",
                    format!("chat:copy:vault:{}", row.ordinal),
                )];
                if row.role == "assistant" && row.outcome != "proposed" {
                    actions.push(super::chat_live::branch_action(
                        &mut b.sel,
                        &key,
                        row.ordinal,
                    ));
                }
                wire::RoomChatMessage {
                    key,
                    text: if row.outcome == "proposed" {
                        String::new()
                    } else {
                        row.text.clone()
                    },
                    mine: row.role == "user",
                    actions,
                    ..Default::default()
                }
            })
            .collect();
        Ok((count, messages))
    }

    fn load(
        &mut self,
        b: &mut Build<'_>,
        id: &str,
        before: i64,
        wanted: usize,
    ) -> Result<(), super::door::Refused> {
        // Retain the read dependencies on redraws that don't touch the vault.
        b.read(&reads::MESSAGES.decl);
        b.read(&reads::MESSAGE_CARDS.decl);
        b.read(&reads::MESSAGE_ATTACHMENTS.decl);
        if self.messages.back().is_some_and(|m| m.ordinal >= before) {
            // Editing or retrying a stored turn hides it behind the live turn.
            *self = Self::default();
        }
        while self.pages < wanted && (self.pages == 0 || self.earlier) {
            let end = self.messages.front().map_or(before, |m| m.ordinal);
            let args = Args::new().text("thread_id", id).int("before", end);
            let mut page = b.run(&reads::MESSAGES, &args)?;
            // A lone question can shift a page boundary into the middle of an exchange.
            if page.next.is_some()
                && let Some(oldest) = page.rows.last()
                && oldest.role == "assistant"
            {
                let prior = b.run(
                    &reads::MESSAGES,
                    &Args::new()
                        .text("thread_id", id)
                        .int("before", oldest.ordinal),
                )?;
                if prior.rows.first().is_some_and(|m| m.role == "user") {
                    if prior.rows.len() == 1 && prior.next.is_none() {
                        page.next = None;
                    }
                    page.rows.extend(prior.rows.into_iter().take(1));
                }
            }
            if let Some(oldest) = page.rows.last() {
                let range = args.int("first", oldest.ordinal);
                // Publish a page only after all of its parts have loaded, so Retry is safe.
                let cards = message_children(b, &reads::MESSAGE_CARDS, &range)?;
                let attachments = message_children(b, &reads::MESSAGE_ATTACHMENTS, &range)?;
                for row in cards {
                    self.cards.entry(row.ordinal).or_default().push(row);
                }
                for row in attachments {
                    self.attachments.entry(row.ordinal).or_default().push(row);
                }
            }
            for row in page.rows {
                self.messages.push_front(row);
            }
            self.search = None;
            self.earlier = page.next.is_some();
            self.pages += 1;
        }
        Ok(())
    }
}

struct ThreadDetailRoom {
    id: String,
    revealed: BTreeMap<String, Zeroizing<String>>,
    reveal_targets: BTreeMap<String, (String, String, bool)>,
    assist: AssistChatState,
    /// Stored messages drawn when this session's first live turn began; the live turns stand
    /// for what was saved after them.
    vault_shown: Option<i64>,
    stored: i64,
    pages: usize,
    history: ChatHistory,
    last_question: Option<String>,
}

impl ThreadDetailRoom {
    fn card_key(ordinal: i64, position: f64, field_id: &str) -> String {
        format!("{ordinal}:{}:{field_id}", position.to_bits())
    }
}

impl RoomScreen for ThreadDetailRoom {
    fn invalidate_reads(&mut self) {
        self.history = ChatHistory::default();
    }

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

        self.assist.thread_id.get_or_insert_with(|| self.id.clone());
        let before = self
            .vault_shown
            .unwrap_or(i64::MAX)
            .saturating_sub(i64::try_from(self.assist.hidden_vault).unwrap_or(i64::MAX));
        if self.history.load(b, &self.id, before, self.pages).is_err() {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::title(EN))
                .back(&mut b.sel, &words::threads_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        }
        let ChatHistory {
            messages,
            cards,
            attachments,
            ..
        } = &self.history;
        self.stored = messages.back().map_or(0, |m| m.ordinal.saturating_add(1));
        self.last_question = messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .map(|m| m.text.clone());
        let last_user = messages.iter().rposition(|m| m.role == "user");
        let last_answer = messages.iter().rposition(|m| m.role != "user");
        let live = self.assist.has_live();
        let mut can_replace = !live
            && last_user.is_some_and(|i| last_answer == Some(i + 1))
            && last_answer.is_some_and(|i| {
                !matches!(
                    messages[i].outcome.as_str(),
                    "applied" | "proposed" | "dismissed"
                )
            });
        self.assist.saved_attachments.clear();
        self.assist.saved_image_missing = false;
        for source in last_user
            .and_then(|i| attachments.get(&messages[i].ordinal))
            .into_iter()
            .flatten()
        {
            if source.form == "image" {
                self.assist.saved_image_missing = true;
                continue;
            }
            let Some(id) = source
                .entity_id
                .clone()
                .filter(|_| source.entity_deleted_at.is_none())
            else {
                can_replace = false;
                continue;
            };
            let kind = match source.form.as_str() {
                "photo" => wire::assist_attachment::Kind::VaultPhoto(wire::AssistVaultPhoto {
                    asset_id: id,
                }),
                "document" => {
                    wire::assist_attachment::Kind::VaultDoc(wire::AssistVaultDoc { doc_id: id })
                }
                _ => {
                    can_replace = false;
                    continue;
                }
            };
            self.assist.saved_attachments.push(wire::AssistAttachment {
                label: source.entity_title.clone().unwrap_or_default(),
                kind: Some(kind),
                ocr_lines: Vec::new(),
            });
        }
        let mut thread_messages = Vec::new();
        self.reveal_targets.clear();
        for (index, msg) in messages.iter().enumerate() {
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
                .get(&msg.ordinal)
                .into_iter()
                .flatten()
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

            for (idx, card) in cards.get(&msg.ordinal).into_iter().flatten().enumerate() {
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
                                Handler::Tag(format!("chat:secret-copy:{card_key}")),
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

            let mut actions = Vec::new();
            if !msg.text.is_empty() {
                actions.push(message_action(
                    &mut b.sel,
                    &format!("msg/{}/copy", msg.ordinal),
                    &words::copy(EN),
                    "Copy",
                    format!("chat:copy:vault:{}", msg.ordinal),
                ));
            }
            if can_replace && Some(index) == last_user {
                actions.push(message_action(
                    &mut b.sel,
                    &format!("msg/{}/edit", msg.ordinal),
                    &words::edit(EN),
                    "Pencil",
                    "chat:edit:vault".to_owned(),
                ));
            }
            if can_replace && Some(index) == last_answer {
                actions.push(message_action(
                    &mut b.sel,
                    &format!("msg/{}/retry", msg.ordinal),
                    &words::try_again(EN),
                    "Refresh",
                    "chat:retry:vault".to_owned(),
                ));
            }
            if msg.role == "assistant" && msg.outcome != "proposed" {
                actions.push(super::chat_live::branch_action(
                    &mut b.sel,
                    &format!("msg/{}", msg.ordinal),
                    msg.ordinal,
                ));
            }
            thread_messages.push(wire::RoomChatMessage {
                key: format!("msg/{}", msg.ordinal),
                mine: msg.role == "user",
                text: if msg.outcome == "proposed" {
                    String::new()
                } else {
                    msg.text.clone()
                },
                chips,
                items,
                actions,
                ..wire::RoomChatMessage::default()
            });
        }

        self.revealed
            .retain(|key, _| self.reveal_targets.contains_key(key));

        b.ui.search_private = true;
        let blocks_out = vec![thread_block(
            &mut self.assist,
            b,
            thread_messages,
            Some((&self.id, &mut self.history)),
        )];

        let rename_item = blocks::menu_item(
            &mut b.sel,
            "menu/rename",
            &words::rename_action(EN),
            Handler::Open(format!("chat/{}/rename", self.id)),
        );
        let pin_item = blocks::menu_item(
            &mut b.sel,
            "menu/pin",
            &if thread.pinned {
                words::unpin(EN)
            } else {
                words::pin(EN)
            },
            Handler::Act(Act::new(
                if thread.pinned {
                    "flag.clear/starred"
                } else {
                    "flag.set/starred"
                },
                json!({"ids":[self.id],"flag":"starred"}),
            )),
        );
        let archive_item = blocks::menu_item(
            &mut b.sel,
            "menu/archive",
            &if thread.archived {
                words::unarchive(EN)
            } else {
                words::archive(EN)
            },
            Handler::Act(
                Act::new(
                    if thread.archived {
                        "flag.clear/archived"
                    } else {
                        "flag.set/archived"
                    },
                    json!({"ids":[self.id],"flag":"archived"}),
                )
                .then_back(),
            ),
        );
        let mut trash_item = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] })).then_back()),
        );
        trash_item.destructive = true;
        let menu = blocks::menu(
            "thread/menu",
            vec![blocks::menu_section(
                "",
                vec![rename_item, pin_item, archive_item, trash_item],
            )],
            &mut b.sel,
        );

        let mut frame = room(wire::RoomKind::PushedPage, &self.key())
            .plain_page()
            .title(&thread.title)
            .back(&mut b.sel, &words::threads_title(EN))
            .menu_key(&mut b.sel, "key/menu", &words::title(EN), menu)
            .search(&mut b.sel, b.ui, &words::search_loaded(EN))
            .ready(blocks_out);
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
        match tag {
            "chat:previous-match" => {
                self.assist.find_offset = self.assist.find_offset.saturating_add(1);
                return Outcome::default();
            }
            "chat:next-match" => {
                self.assist.find_offset = self.assist.find_offset.saturating_sub(1);
                return Outcome::default();
            }
            "chat:send" | "chat:retry:vault" => e.ui.close_search(),
            _ => {}
        }
        if tag == "chat:search-earlier" {
            if let Some(search) = &mut self.history.search {
                search.advance = true;
            }
            return Outcome::default();
        }
        if tag == "chat:earlier" {
            self.pages = self.pages.saturating_add(1);
            return Outcome::default();
        }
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
        if let Some(card_key) = tag.strip_prefix("chat:secret-copy:") {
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
        if let Some(ordinal) = tag.strip_prefix("chat:copy:vault:") {
            let text = ordinal
                .parse::<i64>()
                .ok()
                .and_then(|o| {
                    self.history
                        .messages
                        .iter()
                        .chain(self.history.search.iter().flat_map(|s| s.selected.iter()))
                        .find(|m| m.ordinal == o)
                        .map(|m| m.text.clone())
                })
                .unwrap_or_default();
            return super::chat_live::copy(&text);
        }
        if !self.assist.has_live() && self.vault_shown.is_none() {
            self.vault_shown = Some(self.stored);
        }
        let id = self.id.clone();
        let last = self.last_question.clone();
        let outcome = self
            .assist
            .handle_event(e, Some(&id), last.as_deref(), tag, input)
            .unwrap_or_default();
        if !self.assist.has_live() && self.assist.hidden_vault == 0 && !self.assist.editing_vault()
        {
            self.vault_shown = None;
        }
        outcome
    }

    fn on_assist(&mut self, e: &mut Event<'_>, event: &wire::AssistEvent) -> Option<Outcome> {
        let outcome = self.assist.on_assist(e, event);
        if outcome.is_some()
            && let Some(id) = &self.assist.thread_id
            && *id != self.id
        {
            self.id.clone_from(id);
            self.invalidate_reads();
        }
        outcome
    }

    fn on_device(&mut self, e: &mut Event<'_>) -> Option<Outcome> {
        self.assist.on_device(e.door)
    }
}

fn message_action(
    sel: &mut Sel,
    id: &str,
    label: &str,
    icon: &str,
    tag: String,
) -> wire::RoomAction {
    wire::RoomAction {
        selector_id: sel.on(id.to_owned(), Handler::Tag(tag)),
        label: label.to_owned(),
        icon: icon.to_owned(),
        enabled: true,
        ..wire::RoomAction::default()
    }
}

/// "Rename chat": the member's own title for a thread (owner ruling 2026-12-01). The model never
/// writes one.
struct ThreadRenameForm {
    id: String,
    loaded: bool,
    original: String,
}

impl RoomScreen for ThreadRenameForm {
    fn key(&self) -> String {
        format!("chat/{}/rename", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(ans) = b.run(&reads::THREAD_BY_ID, &Args::new().text("id", &self.id))
                && let Some(thread) = ans.rows.into_iter().next()
            {
                self.original = thread.title.clone();
                b.ui.fields.reset("title", thread.title);
            }
            self.loaded = true;
        }
        let field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::rename_label(EN),
            wire::RoomTextKind::Line,
            "",
            THREAD_TITLE_MAX_CHARS,
        )
        .focused()
        .build();
        let dirty = b.ui.fields.value("title").unwrap_or("") != self.original;
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("chat:rename".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty,
                drafted: false,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::rename_title(EN))
            .ready(vec![form::form(
                vec![field],
                Vec::new(),
                Save::Explicit(save),
            )])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "chat:rename" {
            return Outcome::default();
        }
        let title =
            e.ui.fields
                .value("title")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if title.is_empty() {
            return Outcome::refuse(&shared::write_refused(EN));
        }
        match e.door.act(&Act::new(
            "thread.rename",
            json!({ "id": self.id, "title": title }),
        )) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn all_thread_ids(b: &mut Build<'_>) -> Result<Vec<String>, super::door::Refused> {
    let mut ids = Vec::new();
    let mut args = Args::new();
    loop {
        let page = b.run(&reads::THREADS, &args)?;
        ids.extend(page.rows.into_iter().map(|t| t.id));
        let Some(cursor) = page.next else {
            return Ok(ids);
        };
        args = Args::new().after(cursor);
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
    original: String,
}

impl ConceptRenameForm {
    fn new(id: String) -> Self {
        Self {
            id,
            loaded: false,
            original: String::new(),
        }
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
                self.original = meta.title;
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
        let dirty = b.ui.fields.value("name").unwrap_or("") != self.original;
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("concept:rename".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty,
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

    struct NoReader;

    impl Door for NoReader {
        fn undo_generation(&self) -> u64 {
            0
        }
        fn now_ms(&self) -> i64 {
            0
        }
        fn act(&self, _: &Act) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!()
        }
        fn undo(&self) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!()
        }
    }

    #[test]
    fn redraw_reuses_history_and_a_failed_earlier_page_remains_retryable() {
        let mut history = ChatHistory {
            pages: 1,
            earlier: true,
            ..Default::default()
        };
        let mut ui = super::super::ui::Ui::default();
        let mut build = Build::new(&mut ui, &NoReader, 1);
        history.load(&mut build, "thread", i64::MAX, 1).unwrap();
        let (_, reads, _, failed) = build.into_parts();
        assert!(!failed);
        for table in ["message", "message_part", "entity"] {
            assert!(reads.intersects([table]));
        }
        let mut build = Build::new(&mut ui, &NoReader, 1);
        assert!(history.load(&mut build, "thread", i64::MAX, 2).is_err());
        assert_eq!(history.pages, 1);
        assert!(history.earlier);
        assert!(message_children(&mut build, &reads::MESSAGE_CARDS, &Args::new()).is_err());
    }

    #[test]
    fn search_keeps_lone_questions_and_page_boundaries_out_of_later_exchanges() {
        let messages =
            [false, true, true, false, true, false, true].map(|mine| wire::RoomChatMessage {
                mine,
                ..Default::default()
            });
        let groups: Vec<_> = exchanges(&messages).collect();
        assert_eq!(
            groups,
            [
                &messages[..1],
                &messages[1..2],
                &messages[2..4],
                &messages[4..6],
                &messages[6..]
            ]
        );
    }

    #[test]
    fn assist_routes_map_to_room_keys() {
        assert_eq!(
            assist_route_to_room_key("@screen.locker"),
            Some("locker".into())
        );
        assert_eq!(
            assist_route_to_room_key("@screen.reminders"),
            Some("reminders".into())
        );
        assert_eq!(
            assist_route_to_room_key("@screen.calendar"),
            Some("calendar".into())
        );
        assert_eq!(
            assist_route_to_room_key("@screen.money/new"),
            Some("money/new".into())
        );
        assert_eq!(assist_route_to_room_key("@screen.unknown"), None);
    }
}
