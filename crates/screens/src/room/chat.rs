use centraid_api_proto::core_v1 as wire;
use centraid_domain::action::MAX_TARGETS;
use centraid_domain::apps::{chat as reads, entity as entity_reads, shared as shared_reads};
use centraid_domain::read::Args;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use zeroize::Zeroizing;

use super::blocks::{self, Confirm};
use super::chat_live::AssistChatState;
use super::chat_stored::{self, Parts};
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::{Frame, room};
use super::screen::{Build, Event, Input, LastPage, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, chat as words, fill, home as home_words, shared};

pub const CHAT: &str = "chat";
pub const THREADS: &str = "chat/threads";
const THREADS_FROM: &str = "chat/threads/from/";
const SETTINGS: &str = "chat/settings";
const DELETE_ALL: &str = "chat/threads/delete-all";
const REMOVE_MODEL: &str = "chat/settings/remove-model";
pub const CONCEPTS: &str = "chat/concepts";
pub const TRASH: &str = "chat/trash";
const TRASH_EMPTY: &str = "chat/trash/empty";
const TRASH_PURGE: &str = "chat/trash/purge/";

const EN: Locale = Locale::En;
const THREAD_TITLE_MAX_CHARS: usize = 60;

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(CHAT, || Box::new(ChatRootRoom::default()))
        .exact(THREADS, || Box::new(DrawerRoom::default()))
        .exact(SETTINGS, || Box::new(ChatSettingsRoom))
        .exact(REMOVE_MODEL, || Box::new(RemoveModelConfirm::default()))
        .exact(CONCEPTS, || {
            Box::new(ConceptsRoom {
                touches_loaded: 50,
                relations_loaded: 50,
            })
        })
        .exact(DELETE_ALL, || Box::new(DeleteAllConfirm::default()))
        .exact(TRASH, || Box::new(ChatTrash::default()))
        .exact(TRASH_EMPTY, || Box::new(EmptyChatTrashConfirm))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix(TRASH_PURGE) {
                return Some(Box::new(PurgeChatConfirm { id: id.to_owned() }));
            }
            if let Some(id) = key
                .strip_prefix(THREADS_FROM)
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                return Some(Box::new(DrawerRoom {
                    loaded: 0,
                    current: Some(id.to_owned()),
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
                    return Some(Box::new(ConceptMergePick {
                        id: id.to_owned(),
                        loaded: 50,
                    }));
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
                && !matches!(
                    thread_id,
                    "threads" | "clear" | "concepts" | "settings" | "trash"
                )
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

/// What the vault knows about a card's item that the title does not say: when a task is due, when
/// and where an event is. Empty for a kind with nothing to add or an item that is gone.
pub(super) fn card_detail(b: &mut Build<'_>, kind: &str, id: &str) -> String {
    use centraid_domain::apps::{calendar, reminders};
    let args = Args::new().text("id", id);
    match kind {
        "task" => b
            .run(&reminders::BY_ID, &args)
            .ok()
            .and_then(|page| page.rows.into_iter().next())
            .filter(|task| task.status == "open")
            .map(|task| {
                let (due, timing, zone) = (
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                );
                let day = super::reminders::task_due_day(due, timing, zone).unwrap_or_default();
                let time = super::reminders::task_due_time(due, timing, zone);
                day_and_time(b.door, &day, &clock(b.door, &time))
            })
            .unwrap_or_default(),
        "event" => b
            .run(&calendar::BY_ID, &args)
            .ok()
            .and_then(|page| page.rows.into_iter().next())
            .map(|event| {
                let when = event_when(b.door, &event);
                match event.location.filter(|place| !place.trim().is_empty()) {
                    Some(place) => format!("{when} · {place}"),
                    None => when,
                }
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn clock(door: &dyn Door, hhmm: &str) -> String {
    if hhmm.is_empty() {
        String::new()
    } else {
        door.time_at(hhmm)
    }
}

fn day_and_time(door: &dyn Door, day: &str, time: &str) -> String {
    if day.is_empty() {
        return String::new();
    }
    let day = crate::kit::civil::relative_day(EN, day, &door.today());
    if time.is_empty() {
        return day;
    }
    fill(
        &crate::strings::shared::version_when(EN),
        &[("day", &day), ("time", time)],
    )
}

fn event_when(door: &dyn Door, event: &centraid_domain::apps::calendar::EventDetail) -> String {
    let local = |value: &str| {
        super::calendar::local_wall(door, value, &event.timing).unwrap_or_else(|| value.to_owned())
    };
    let start = local(&event.starts);
    let day = start.get(..10).unwrap_or_default();
    if event.timing == "all-day" {
        return day_and_time(door, day, "");
    }
    let at = |wall: &str| clock(door, wall.get(11..16).unwrap_or_default());
    let mut time = at(&start);
    if let Some(end) = event.ends.as_deref().map(local)
        && end.get(..10) == Some(day)
        && !time.is_empty()
    {
        time = format!("{time}–{}", at(&end));
    }
    day_and_time(door, day, &time)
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

/// A saved chat the header's title menu works on.
struct Saved<'a> {
    id: &'a str,
    pinned: bool,
}

/// The conversation's header: the chats key at the leading edge, the title (empty on a new chat),
/// and the compose key; a saved chat's title opens Rename, Pin and Delete.
fn chat_frame(
    b: &mut Build<'_>,
    key: &str,
    title: &str,
    saved: Option<Saved<'_>>,
    from: Option<&str>,
) -> Frame {
    let band = super::home::shell_band(&mut b.sel, super::home::ShellTab::Chat);
    let mut frame = room(wire::RoomKind::Chat, key)
        .band(band)
        .title(title)
        .key(
            &mut b.sel,
            "key/threads",
            wire::RoomKeyRole::Leading,
            "Threads",
            &words::threads_title(EN),
            Handler::Open(
                from.map_or_else(|| THREADS.to_owned(), |id| format!("{THREADS_FROM}{id}")),
            ),
        )
        .key(
            &mut b.sel,
            "key/new",
            wire::RoomKeyRole::Tool,
            "Compose",
            &words::new_chat(EN),
            Handler::Tag("chat:new".to_owned()),
        );
    if let Some(saved) = saved {
        let menu = thread_menu(&mut b.sel, "thread/menu", saved.id, saved.pinned, true);
        frame = frame.title_menu(menu);
    }
    frame
}

/// Rename, Pin or Unpin, and Delete for one saved chat. Deleting the chat on screen leaves it for a new one.
fn thread_menu(
    sel: &mut Sel,
    id: &str,
    thread: &str,
    pinned: bool,
    leaves: bool,
) -> wire::RoomMenu {
    let mut rename = blocks::menu_item(
        sel,
        &format!("{id}/rename"),
        &words::rename_action(EN),
        Handler::Open(format!("chat/{thread}/rename")),
    );
    rename.icon = "Pencil".to_owned();
    let mut pin = blocks::menu_item(
        sel,
        &format!("{id}/pin"),
        &if pinned {
            words::unpin(EN)
        } else {
            words::pin(EN)
        },
        Handler::Act(Act::new(
            if pinned {
                "flag.clear/starred"
            } else {
                "flag.set/starred"
            },
            json!({"ids":[thread],"flag":"starred"}),
        )),
    );
    pin.icon = "Pin".to_owned();
    let mut trash = Act::new("entity.trash", json!({ "ids": [thread] }));
    if leaves {
        trash = trash.then_replace(CHAT);
    }
    let mut delete = blocks::menu_item(
        sel,
        &format!("{id}/delete"),
        &words::delete_chat(EN),
        Handler::Act(trash),
    );
    delete.destructive = true;
    delete.icon = "Trash".to_owned();
    blocks::menu(
        id,
        vec![blocks::menu_section("", vec![rename, pin, delete])],
        sel,
    )
}

#[derive(Default)]
struct ChatRootRoom {
    assist: AssistChatState,
}

impl RoomScreen for ChatRootRoom {
    fn invalidate_reads(&mut self) {
        self.assist.thread_title = None;
        self.assist.forget_starters();
    }

    fn key(&self) -> String {
        CHAT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut blocks_out = Vec::new();
        let question = b.ui.search_term().trim().to_owned();
        if !self.assist.has_live() && !question.is_empty() {
            blocks_out.push(blocks::prose(&fill(
                &words::question_context(EN),
                &[("question", &question)],
            )));
        }
        self.assist.stored_texts.clear();
        blocks_out.push(thread_block(&mut self.assist, b, Vec::new(), false, None));

        // Saved supplies the title and the pin. A rename from the chats list invalidates it.
        let mut pinned = false;
        if let Some(id) = &self.assist.thread_id {
            b.read(&reads::THREAD_BY_ID.decl);
            if let Ok(page) = b.run(&reads::THREAD_BY_ID, &Args::new().text("id", id))
                && let Some(thread) = page.rows.into_iter().next()
            {
                pinned = thread.pinned;
                self.assist.thread_title = Some(thread.title);
            }
        }
        let title = self
            .assist
            .thread_title
            .clone()
            .or_else(|| self.assist.first_question_title())
            .unwrap_or_default();
        let saved = self.assist.thread_id.clone();
        chat_frame(
            b,
            CHAT,
            &title,
            saved.as_deref().map(|id| Saved { id, pinned }),
            saved.as_deref(),
        )
        .ready(blocks_out)
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = shell_tab(tag) {
            return outcome;
        }
        if tag == "chat:new" {
            return Outcome::replace(CHAT);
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

/// The conversation: stored `messages` first, then the live turns, the greeting on an empty chat,
/// the lifecycle while the model is not ready, and the composer.
fn thread_block(
    assist: &mut AssistChatState,
    b: &mut Build<'_>,
    mut messages: Vec<wire::RoomChatMessage>,
    vault_replaceable: bool,
    history: Option<&ChatHistory>,
) -> wire::RoomBlock {
    let earlier = history.is_some_and(|history| history.earlier);
    assist.prepare(b.door);
    assist.restore_draft(b);
    messages.extend(assist.messages(b));
    assist.decorate(
        &mut b.sel,
        &mut b.ui.fields,
        &mut messages,
        vault_replaceable,
    );
    let empty = messages.is_empty();
    let setup = assist.setup(&mut b.sel, b.door);
    let banner = assist.banner(&mut b.sel);
    let composer = assist.composer(&mut b.sel, &mut b.ui.fields, b.door);
    let (greeting, starters) = if empty {
        assist.opening(&mut b.sel, &b.ui.fields, b.door)
    } else {
        (None, Vec::new())
    };
    blocks::block(wire::room_block::Kind::ChatThread(Box::new(
        wire::RoomChatThread {
            messages,
            composer,
            setup,
            banner,
            greeting,
            starters,
            latest_label: words::latest(EN),
            earlier: earlier.then(|| {
                message_action(
                    &mut b.sel,
                    "chat/earlier",
                    &words::earlier(EN),
                    "History",
                    "chat:earlier".to_owned(),
                )
            }),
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

/// CHAT'S LIST OF CHATS, drawn over the current conversation: search, New chat, then the chats by
/// when they last moved, and the settings at the foot.
#[derive(Default)]
struct DrawerRoom {
    loaded: usize,
    current: Option<String>,
}

impl DrawerRoom {
    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

/// Which section of the drawer a chat that last moved at `at` belongs to: 0 Today, 1 Yesterday,
/// 2 Previous 7 days, 3 Older, by the phone's calendar day.
fn day_section(door: &dyn Door, at: &str) -> usize {
    let local = door.wall_time(at).unwrap_or_else(|| at.to_owned());
    let day = local.get(..10).and_then(civil::epoch_day_of);
    let today = door.now_local().get(..10).and_then(civil::epoch_day_of);
    match today.zip(day).map(|(today, day)| today - day) {
        Some(..=0) => 0,
        Some(1) => 1,
        Some(2..=7) => 2,
        _ => 3,
    }
}

fn settings_foot(b: &mut Build<'_>) -> wire::RoomBlock {
    let mut action = blocks::action(
        &mut b.sel,
        "threads/settings",
        &words::settings_title(EN),
        "Sliders",
        Handler::Open(SETTINGS.to_owned()),
    );
    action.quiet = true;
    blocks::action_stack(vec![action])
}

struct Group {
    id: &'static str,
    title: String,
    pinned: bool,
    rows: Vec<reads::ThreadSummary>,
    more: bool,
}

impl RoomScreen for DrawerRoom {
    fn key(&self) -> String {
        match &self.current {
            Some(id) => format!("{THREADS_FROM}{id}"),
            None => THREADS.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            if let Err(sentence) = search_view::load(b.ui, b.door, &["thread"], &query) {
                return room(wire::RoomKind::Drawer, &self.key())
                    .title(&words::threads_title(EN))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
            let mut content = thread_hits(b);
            if content.is_empty() {
                content.push(blocks::quiet(&fill(
                    &words::threads_no_match(EN),
                    &[("term", &query)],
                )));
            }
            content.push(settings_foot(b));
            return room(wire::RoomKind::Drawer, &self.key())
                .title(&words::threads_title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .ready(content)
                .build();
        }
        let mut sections: Vec<Group> = Vec::new();
        for (read, id, title, pinned) in [
            (&reads::PINNED, "pinned", words::pinned(EN), true),
            (&reads::RECENT, "recent", String::new(), false),
        ] {
            let Ok(page) = b.reload(read, &Args::new(), self.page_size()) else {
                return room(wire::RoomKind::Drawer, &self.key())
                    .title(&words::threads_title(EN))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            if pinned {
                sections.push(Group {
                    id,
                    title,
                    pinned,
                    rows: page.rows,
                    more: page.next.is_some(),
                });
                continue;
            }
            let more = page.next.is_some();
            let mut dated: [Vec<reads::ThreadSummary>; 4] = Default::default();
            for row in page.rows {
                dated[day_section(b.door, &row.at)].push(row);
            }
            let last = dated.iter().rposition(|rows| !rows.is_empty());
            for (index, (rows, (id, title))) in dated
                .into_iter()
                .zip([
                    ("today", words::today(EN)),
                    ("yesterday", words::yesterday(EN)),
                    ("previous7", words::previous_seven_days(EN)),
                    ("older", words::older(EN)),
                ])
                .enumerate()
            {
                sections.push(Group {
                    id,
                    title,
                    pinned: false,
                    rows,
                    more: more && Some(index) == last,
                });
            }
        }
        let current = self.current.clone();
        let mut blocks_out = vec![blocks::action_stack(vec![blocks::action(
            &mut b.sel,
            "threads/new",
            &words::new_chat(EN),
            "Compose",
            Handler::Tag("chat:new".to_owned()),
        )])];
        let mut chats = Vec::new();
        for Group {
            id: group,
            title,
            pinned,
            rows,
            more,
        } in sections
        {
            if rows.is_empty() {
                continue;
            }
            chats.extend(rows.iter().map(|row| row.id.clone()));
            let rows: Vec<wire::RoomBlock> = rows
                .iter()
                .map(|t| {
                    let leaves = current.as_deref() == Some(t.id.as_str());
                    let menu = thread_menu(
                        &mut b.sel,
                        &format!("thread/{}/menu", t.id),
                        &t.id,
                        pinned,
                        leaves,
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("thread/{}", t.id),
                        &t.title,
                        Handler::Tag(format!("chat:open:{}", t.id)),
                    )
                    .current(leaves)
                    .menu(menu)
                    .into_block()
                })
                .collect();
            let mut section =
                blocks::section(&mut b.sel, &format!("section/{group}"), &title).blocks(rows);
            if more {
                section = section.next_page(&mut b.sel, &format!("section/{group}/next"));
            }
            blocks_out.push(section.into_block());
        }
        if chats.is_empty() {
            blocks_out.push(blocks::quiet(&words::threads_empty_title(EN)));
        }
        b.ui.list(chats);
        blocks_out.push(settings_foot(b));
        room(wire::RoomKind::Drawer, &self.key())
            .title(&words::threads_title(EN))
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "chat:new" {
            return Outcome::replace(CHAT);
        }
        if let Some(id) = tag.strip_prefix("chat:open:") {
            return Outcome::replace(&format!("chat/{id}"));
        }
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

/// Chat's settings: the model on this phone, and the chats.
struct ChatSettingsRoom;

impl RoomScreen for ChatSettingsRoom {
    fn key(&self) -> String {
        SETTINGS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut blocks_out = Vec::new();
        if let Some(model) = super::chat_live::installed_model(b.door) {
            let size = format_bytes(model.bytes);
            blocks_out.push(
                blocks::section(&mut b.sel, "settings/model", &words::model_section(EN))
                    .blocks([
                        blocks::still_row(
                            &mut b.sel,
                            "settings/model/size",
                            &words::model_on_phone(EN),
                        )
                        .trailing(&size, wire::RoomTone::Neutral)
                        .into_block(),
                        blocks::row(
                            &mut b.sel,
                            "settings/model/remove",
                            &words::model_remove(EN),
                            Handler::Open(REMOVE_MODEL.to_owned()),
                        )
                        .destructive()
                        .into_block(),
                    ])
                    .into_block(),
            );
            blocks_out.push(blocks::quiet(&words::model_note(EN)));
        }
        let trashed = match b.run(&reads::TRASH_COUNT, &Args::new()) {
            Ok(page) => page.rows.first().copied().unwrap_or_default(),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, SETTINGS)
                    .title(&words::settings_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut trash = blocks::row(
            &mut b.sel,
            "settings/trash",
            &shared::trash_entry(EN),
            Handler::Open(TRASH.to_owned()),
        );
        if trashed > 0 {
            trash = trash.trailing(&trashed.to_string(), wire::RoomTone::Neutral);
        }
        let mut chats = vec![trash.chevron().into_block()];
        let any_chat = b
            .run(&reads::THREADS, &Args::new())
            .is_ok_and(|page| !page.rows.is_empty());
        if any_chat {
            chats.push(
                blocks::row(
                    &mut b.sel,
                    "settings/delete-all",
                    &words::delete_all_chats(EN),
                    Handler::Open(DELETE_ALL.to_owned()),
                )
                .destructive()
                .into_block(),
            );
        }
        blocks_out.push(
            blocks::section(&mut b.sel, "settings/chats", &words::chats_section(EN))
                .blocks(chats)
                .into_block(),
        );
        blocks_out.push(blocks::quiet(&words::chats_note(EN)));
        room(wire::RoomKind::PushedPage, SETTINGS)
            .title(&words::settings_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }
}

struct ChatTrash {
    loaded: usize,
}

impl Default for ChatTrash {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for ChatTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.pages(
            &shared_reads::TRASH,
            &Args::new(),
            self.loaded,
            LastPage::Trim,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back_from(b, &words::settings_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            content.push(blocks::empty(
                blocks::glyph("Trash", ""),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let title = if row.title.is_empty() {
                        shared::trash_untitled(EN)
                    } else {
                        row.title.clone()
                    };
                    let meta = super::said::trash_line(EN, b.door, &row.purge_at);
                    let mut drawn = blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [&row.id] }))),
                        Handler::Open(format!("{TRASH_PURGE}{}", row.id)),
                    );
                    drawn.mark = Some(blocks::glyph_mark("MessageCircle", ""));
                    drawn
                })
                .collect();
            let empty_button = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open(TRASH_EMPTY.to_owned()),
            );
            let mut trash =
                blocks::trash(blocks::glyph("MessageCircle", ""), rows, Some(empty_button));
            if answer.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/more", "trash");
            }
            content.push(blocks::trash_block(trash));
        }
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back_from(b, &words::settings_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct PurgeChatConfirm {
    id: String,
}

impl RoomScreen for PurgeChatConfirm {
    fn key(&self) -> String {
        format!("{TRASH_PURGE}{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = fill(
            &shared::trash_purge_title(EN),
            &[("noun", &shared::trash_noun_chat(EN))],
        );
        let body = format!(
            "{} {}",
            shared::trash_purge_lead(EN),
            shared::trash_cannot_undo(EN)
        );
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "confirm" {
            return Outcome::default();
        }
        pop_after(e, &Act::new("entity.purge", json!({ "id": self.id })))
    }
}

struct EmptyChatTrashConfirm;

impl RoomScreen for EmptyChatTrashConfirm {
    fn key(&self) -> String {
        TRASH_EMPTY.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: "",
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, TRASH_EMPTY)
            .title(&shared::trash_empty_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "confirm" {
            return Outcome::default();
        }
        pop_after(
            e,
            &Act::new("entity.empty_trash", json!({ "kinds": ["thread"] })),
        )
    }
}

fn pop_after(e: &mut Event<'_>, act: &Act) -> Outcome {
    match e.door.act(act) {
        Ok(done) => {
            let mut out = Outcome::done(&done.sentence, false);
            out.nav = super::screen::Nav::Pop;
            out
        }
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// "Remove the model?": unloads the engine, deletes its files one by one through the shell, and
/// leaves Chat to find it has no model.
#[derive(Default)]
struct RemoveModelConfirm {
    models_dir: String,
    waiting: Vec<String>,
}

impl RoomScreen for RemoveModelConfirm {
    fn key(&self) -> String {
        REMOVE_MODEL.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let Some(model) = super::chat_live::installed_model(b.door) else {
            return room(wire::RoomKind::Sheet, REMOVE_MODEL)
                .title(&words::model_remove_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let title = words::model_remove_title(EN);
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Filled,
                title: &title,
                body: &fill(
                    &words::model_remove_body(EN),
                    &[("size", &format_bytes(model.bytes))],
                ),
                warning: "",
                confirm_label: &words::model_remove_confirm(EN),
                confirm: Handler::Tag("remove".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, REMOVE_MODEL)
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("remove", _) => {
                let Some(model) = super::chat_live::installed_model(e.door) else {
                    return Outcome::refuse(&shared::read_failed(EN));
                };
                if model.busy {
                    return Outcome::refuse(&words::model_busy(EN));
                }
                super::chat_live::unload_model(e.door);
                self.models_dir = model.models_dir;
                self.waiting = model.names;
                self.next_file()
            }
            ("model:deleted", Input::Effect(_)) => self.next_file(),
            _ => Outcome::default(),
        }
    }
}

impl RemoveModelConfirm {
    fn next_file(&mut self) -> Outcome {
        if self.waiting.is_empty() {
            return Outcome::replace(CHAT);
        }
        Outcome::effect(
            "model:deleted",
            wire::shell_effect::Kind::DeleteModelFile(wire::DeleteModelFile {
                models_dir: self.models_dir.clone(),
                file_name: self.waiting.remove(0),
            }),
        )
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
            nav: super::screen::Nav::Replace(CHAT.to_owned()),
            ..Outcome::done(&sentence, undo)
        }
    }
}

#[derive(Default)]
struct ChatHistory {
    /// The first version of each question, newest exchange last (see `chat.messages`).
    messages: VecDeque<reads::MessageRow>,
    parts: Parts,
    /// The exchanges a group of versions shows, by their question's ordinal.
    exchanges: BTreeMap<i64, chat_stored::Exchange>,
    pages: usize,
    earlier: bool,
}

impl ChatHistory {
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
        b.read(&reads::MESSAGE_APPS.decl);
        b.read(&reads::MESSAGE_STEPS.decl);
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
                // Publish a page only after all of its parts have loaded, so Retry is safe.
                self.parts.load(b, id, oldest.ordinal, end)?;
            }
            for row in page.rows {
                self.messages.push_front(row);
            }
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

impl RoomScreen for ThreadDetailRoom {
    fn invalidate_reads(&mut self) {
        self.history = ChatHistory::default();
        self.assist.forget_starters();
    }

    fn key(&self) -> String {
        format!("chat/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let thread = match b.run(&reads::THREAD_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(row) => row,
                None => return failed_chat(b, &self.key(), &shared::read_failed(EN)),
            },
            Err(refused) => return failed_chat(b, &self.key(), &refused.0),
        };

        self.assist.thread_id.get_or_insert_with(|| self.id.clone());
        let before = self.vault_shown.unwrap_or(i64::MAX);
        if self.history.load(b, &self.id, before, self.pages).is_err() {
            return failed_chat(b, &self.key(), &shared::read_failed(EN));
        }
        self.stored = self
            .history
            .messages
            .iter()
            .map(|m| m.ordinal.max(m.newest + i64::from(m.role == "user")))
            .max()
            .map_or(0, |last| last + 1);
        // The group an Edit or a Try again just replaced is the live turn's now.
        let visible = self
            .history
            .messages
            .len()
            .saturating_sub(2 * self.assist.hidden_vault);
        let mut shown: BTreeMap<i64, (i64, usize, usize)> = BTreeMap::new();
        let revised: Vec<_> = self
            .history
            .messages
            .iter()
            .take(visible)
            .filter(|m| m.role == "user" && m.revisions > 0)
            .map(|m| {
                (
                    m.ordinal,
                    m.newest,
                    usize::try_from(m.revisions + 1).unwrap_or(1),
                )
            })
            .collect();
        for (head, newest, count) in revised {
            let index = self.assist.step_of(head, count);
            let question = if index == count {
                newest
            } else {
                match chat_stored::version_ordinal(b, &self.id, head, index) {
                    Ok(found) => found.unwrap_or(head),
                    Err(_) => return failed_chat(b, &self.key(), &shared::read_failed(EN)),
                }
            };
            if !self.history.exchanges.contains_key(&question) {
                match chat_stored::load_exchange(b, &self.id, question) {
                    Ok(exchange) => {
                        self.history.exchanges.insert(question, exchange);
                    }
                    Err(_) => return failed_chat(b, &self.key(), &shared::read_failed(EN)),
                }
            }
            shown.insert(head, (question, index, count));
        }

        let live = self.assist.has_live();
        self.assist.stored_texts.clear();
        self.reveal_targets.clear();
        let mut thread_messages = Vec::new();
        let mut last_question: Option<(&reads::MessageRow, &chat_stored::Parts)> = None;
        let mut last_answer: Option<&reads::MessageRow> = None;
        let mut at_newest = true;
        let rows: Vec<&reads::MessageRow> = self.history.messages.iter().take(visible).collect();
        let mut i = 0;
        while i < rows.len() {
            let row = rows[i];
            if let Some(&(question, index, count)) = shown.get(&row.ordinal) {
                let exchange = &self.history.exchanges[&question];
                for (n, each) in exchange.rows.iter().enumerate() {
                    let mut message = chat_stored::message(
                        b,
                        Some(&mut chat_stored::Reveal {
                            shown: &self.revealed,
                            targets: &mut self.reveal_targets,
                        }),
                        &mut self.assist.stored_texts,
                        each,
                        &exchange.parts,
                    );
                    if n == 0 {
                        message.versions =
                            Some(chat_stored::control(&mut b.sel, row.ordinal, index, count));
                        last_question = Some((each, &exchange.parts));
                    } else {
                        last_answer = Some(each);
                    }
                    thread_messages.push(message);
                }
                at_newest = index == count;
                i += if rows.get(i + 1).is_some_and(|next| next.role != "user") {
                    2
                } else {
                    1
                };
                continue;
            }
            thread_messages.push(chat_stored::message(
                b,
                Some(&mut chat_stored::Reveal {
                    shown: &self.revealed,
                    targets: &mut self.reveal_targets,
                }),
                &mut self.assist.stored_texts,
                row,
                &self.history.parts,
            ));
            if row.role == "user" {
                last_question = Some((row, &self.history.parts));
            } else {
                last_answer = Some(row);
            }
            at_newest = true;
            i += 1;
        }
        self.last_question = last_question.map(|(question, _)| question.text.clone());
        let mut vault_replaceable = !live
            && at_newest
            && last_question
                .zip(last_answer)
                .is_some_and(|((question, _), answer)| {
                    answer.ordinal == question.ordinal + 1
                        && !matches!(
                            answer.outcome.as_str(),
                            "applied" | "proposed" | "dismissed"
                        )
                });
        self.assist.saved_attachments.clear();
        for source in last_question
            .and_then(|(question, parts)| parts.attachments.get(&question.ordinal))
            .into_iter()
            .flatten()
        {
            if source.form == "image" {
                vault_replaceable = false;
                continue;
            }
            let Some(id) = source
                .entity_id
                .clone()
                .filter(|_| source.entity_deleted_at.is_none())
            else {
                vault_replaceable = false;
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
                    vault_replaceable = false;
                    continue;
                }
            };
            self.assist.saved_attachments.push(wire::AssistAttachment {
                label: source.entity_title.clone().unwrap_or_default(),
                kind: Some(kind),
                ocr_lines: Vec::new(),
            });
        }

        self.revealed
            .retain(|key, _| self.reveal_targets.contains_key(key));

        let blocks_out = vec![thread_block(
            &mut self.assist,
            b,
            thread_messages,
            vault_replaceable,
            Some(&self.history),
        )];

        let key = self.key();
        let mut frame = chat_frame(
            b,
            &key,
            &thread.title,
            Some(Saved {
                id: &self.id,
                pinned: thread.pinned,
            }),
            Some(&self.id),
        )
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
        if let Some(outcome) = shell_tab(tag) {
            return outcome;
        }
        if tag == "chat:new" {
            return Outcome::replace(CHAT);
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

/// A tap on the shell's band: Home and Backup go where Home's own band goes, Chat stays.
fn shell_tab(tag: &str) -> Option<Outcome> {
    match tag {
        "tab:tab/home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/backup" => Some(super::shell::open_backup()),
        "tab:tab/chat" => Some(Outcome::default()),
        _ => None,
    }
}

fn failed_chat(b: &mut Build<'_>, key: &str, sentence: &str) -> wire::Room {
    chat_frame(b, key, "", None, None)
        .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
        .build()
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

struct ConceptsRoom {
    touches_loaded: usize,
    relations_loaded: usize,
}

impl RoomScreen for ConceptsRoom {
    fn key(&self) -> String {
        CONCEPTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = b
            .pages(
                &reads::CONCEPTS_BY_KIND,
                &Args::new().text("kind", "touch_kind"),
                self.touches_loaded,
                LastPage::Keep,
            )
            .and_then(|touch_kinds| {
                let relations = b.pages(
                    &reads::CONCEPTS_BY_KIND,
                    &Args::new().text("kind", "relation"),
                    self.relations_loaded,
                    LastPage::Keep,
                )?;
                Ok((touch_kinds, relations))
            });
        let (touch_kinds, relations) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, CONCEPTS)
                    .title(&words::concepts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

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

        let touch_rows = make_rows(&mut b.sel, &touch_kinds.rows);
        let rel_rows = make_rows(&mut b.sel, &relations.rows);
        let mut blocks_out = Vec::new();
        if !touch_rows.is_empty() {
            let mut sec = blocks::section(
                &mut b.sel,
                "section/touch_kinds",
                &words::touch_kinds_heading(EN),
            )
            .blocks(touch_rows);
            if touch_kinds.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/touch_kinds/more");
            }
            blocks_out.push(sec.into_block());
        }
        if !rel_rows.is_empty() {
            let mut sec = blocks::section(
                &mut b.sel,
                "section/relations",
                &words::relations_heading(EN),
            )
            .blocks(rel_rows);
            if relations.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/relations/more");
            }
            blocks_out.push(sec.into_block());
        }

        room(wire::RoomKind::PushedPage, CONCEPTS)
            .title(&words::concepts_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        let loaded = match tag {
            "next:section/touch_kinds" => &mut self.touches_loaded,
            "next:section/relations" => &mut self.relations_loaded,
            _ => return Outcome::default(),
        };
        *loaded = loaded.saturating_add(50);
        Outcome::default()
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
    loaded: usize,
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
        let siblings = match b.pages(
            &reads::CONCEPTS_BY_KIND,
            &Args::new().text("kind", &kind),
            self.loaded,
            LastPage::Keep,
        ) {
            Ok(siblings) => siblings,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::concept_merge_pick_title(EN))
                    .back(&mut b.sel, &words::concepts_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let rows: Vec<wire::RoomBlock> = siblings
            .rows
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
        let mut sec = blocks::section(
            &mut b.sel,
            "section/targets",
            &words::concept_merge_pick_title(EN),
        )
        .blocks(rows);
        if siblings.next.is_some() {
            sec = sec.next_page(&mut b.sel, "section/targets/more");
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::concept_merge_pick_title(EN))
            .back(&mut b.sel, &words::concepts_title(EN))
            .ready(vec![sec.into_block()])
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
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
        assert!(
            chat_stored::message_children(&mut build, &reads::MESSAGE_CARDS, &Args::new()).is_err()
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
