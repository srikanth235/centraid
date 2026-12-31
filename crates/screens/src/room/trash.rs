use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::shared::{self as trash_reads, TrashedState};
use centraid_domain::apps::{
    self, Held, Trashed, chat as chat_reads, entity as entity_reads, locker as locker_reads,
    money as money_reads, people as people_reads,
};
use centraid_domain::read::{Args, Read};
use serde_json::json;

use super::blocks::{self, Confirm, glyph};
use super::doc_kind::shown_name;
use super::door::{Door, Refused};
use super::frame::{Frame, room};
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler};
use super::{changes, docs, health, photos};
use crate::strings::{Locale, fill, shared as words};

const EN: Locale = Locale::En;
const PAGE: usize = 50;

struct App {
    key: &'static str,
    title: fn(Locale) -> String,
    read: &'static Read<Trashed>,
    kinds: &'static [&'static str],
}

static APPS: &[App] = &[
    App {
        key: "calendar",
        title: crate::strings::home::app_calendar,
        read: &apps::calendar::TRASH,
        kinds: &["event", "calendar"],
    },
    App {
        key: "chat",
        title: crate::strings::chat::settings_title,
        read: &trash_reads::TRASH,
        kinds: &["thread"],
    },
    App {
        key: "docs",
        title: crate::strings::docs::title,
        read: &apps::docs::TRASH,
        kinds: &["document", "folder"],
    },
    App {
        key: "health",
        title: crate::strings::health::title,
        read: &apps::health::TRASH,
        kinds: &["workout", "food_entry", "medicine", "cycle_day", "reading"],
    },
    App {
        key: "locker",
        title: crate::strings::locker::title,
        read: &locker_reads::TRASH,
        kinds: &["locker_item"],
    },
    App {
        key: "money",
        title: crate::strings::money::title,
        read: &money_reads::TRASH,
        kinds: &["transaction", "account", "goal"],
    },
    App {
        key: "notes",
        title: crate::strings::notes::title,
        read: &apps::notes::TRASH,
        kinds: &["note", "notebook"],
    },
    App {
        key: "people",
        title: crate::strings::people::title,
        read: &people_reads::TRASH,
        kinds: &["person", "touch", "list"],
    },
    App {
        key: "photos",
        title: crate::strings::photos::title,
        read: &apps::photos::TRASH,
        kinds: &["photo", "album", "place"],
    },
    App {
        key: "reminders",
        title: crate::strings::home::app_reminders,
        read: &apps::reminders::TRASH,
        kinds: &["task", "task_list", "task_filter"],
    },
];

#[must_use]
pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        let (name, tail) = key.split_once("/trash")?;
        let app = APPS.iter().find(|app| app.key == name)?;
        let page: Box<dyn RoomScreen> = match tail {
            "" => Box::new(List { app, loaded: PAGE }),
            "/empty" => Box::new(EmptyQuestion { app }),
            _ => {
                let (verb, id) = tail.strip_prefix('/')?.split_once('/')?;
                let id = id.to_owned();
                match verb {
                    "open" => Box::new(Opened {
                        app,
                        id,
                        loaded: PAGE,
                    }),
                    "purge" => Box::new(PurgeQuestion { app, id }),
                    "move" => Box::new(MoveQuestion { app, id }),
                    _ => return None,
                }
            }
        };
        Some(page)
    }))
}

/// The page of an item in its app's Trash, for a kind that is listed there.
#[must_use]
pub fn open_route(kind: &str, id: &str) -> Option<String> {
    let app = APPS.iter().find(|app| app.kinds.contains(&kind))?;
    Some(format!("{}/trash/open/{id}", app.key))
}

#[must_use]
pub fn move_question(app: &str, id: &str) -> Handler {
    Handler::Open(format!("{app}/trash/move/{id}"))
}

pub(super) fn count(b: &mut Build<'_>, app: &str) -> Result<u64, Refused> {
    let kinds = APPS
        .iter()
        .find(|known| known.key == app)
        .map_or(&[][..], |app| app.kinds);
    let kind = |at: usize| kinds.get(at).copied().unwrap_or_default();
    let args = Args::new()
        .text("first", kind(0))
        .text("second", kind(1))
        .text("third", kind(2));
    let counted = b.run(&trash_reads::TRASH_COUNT, &args)?;
    Ok(counted
        .rows
        .first()
        .and_then(|count| u64::try_from(*count).ok())
        .unwrap_or_default())
}

fn icon(kind: &str) -> &'static str {
    match kind {
        "notebook" => "Book",
        "album" => "Layers",
        "calendar" => "Calendar",
        "task_list" | "list" => "List",
        _ => super::search_view::kind_icon(kind),
    }
}

fn holder_name(kind: &str) -> Option<String> {
    Some(match kind {
        "notebook" => words::search_kind_notebook(EN),
        "folder" => words::search_kind_folder(EN),
        "album" => words::search_kind_album(EN),
        "calendar" => words::trash_kind_calendar(EN),
        "task_list" | "list" => words::trash_kind_list(EN),
        "task_filter" => words::trash_kind_filter(EN),
        "account" => words::link_kind_account(EN),
        "place" => words::trash_kind_place(EN),
        _ => return None,
    })
}

pub(super) fn noun(kind: &str) -> String {
    match kind {
        "account" => words::trash_noun_account(EN),
        "album" => words::trash_noun_album(EN),
        "calendar" => words::trash_noun_calendar(EN),
        "document" => words::trash_noun_document(EN),
        "event" => words::trash_noun_event(EN),
        "folder" => words::trash_noun_folder(EN),
        "goal" => words::trash_noun_goal(EN),
        "list" | "task_list" => words::trash_noun_list(EN),
        "task_filter" => words::trash_noun_filter(EN),
        "note" => words::trash_noun_note(EN),
        "notebook" => words::trash_noun_notebook(EN),
        "person" => words::trash_noun_person(EN),
        "photo" => words::trash_noun_photo(EN),
        "video" => words::trash_noun_video(EN),
        "place" => words::trash_noun_place(EN),
        "reading" => words::trash_noun_reading(EN),
        "rule" => words::trash_noun_rule(EN),
        "task" => words::trash_noun_reminder(EN),
        "thread" => words::trash_noun_chat(EN),
        "touch" => words::trash_noun_touch(EN),
        "transaction" => words::trash_noun_transaction(EN),
        "workout" => words::trash_noun_workout(EN),
        "food_entry" => words::trash_noun_food(EN),
        "medicine" => words::trash_noun_medicine(EN),
        "cycle_day" => words::trash_noun_cycle_day(EN),
        _ => words::trash_noun_item(EN),
    }
}

pub(super) fn counted(held: &Held) -> String {
    count_of(&held.kind, u64::try_from(held.count).unwrap_or_default())
}

/// How many items of `kind`, in the app's words.
pub(crate) fn count_of(kind: &str, n: u64) -> String {
    match kind {
        "account" => words::held_accounts(EN, n),
        "album" => words::held_albums(EN, n),
        "calendar" => words::held_calendars(EN, n),
        "document" => words::held_documents(EN, n),
        "event" => words::held_events(EN, n),
        "folder" => words::held_folders(EN, n),
        "goal" => words::held_goals(EN, n),
        "list" | "task_list" => words::held_lists(EN, n),
        "task_filter" => words::held_filters(EN, n),
        "note" => words::held_notes(EN, n),
        "notebook" => words::held_notebooks(EN, n),
        "person" => words::held_people(EN, n),
        "photo" => words::held_photos(EN, n),
        "video" => crate::strings::photos::videos_count(EN, n),
        "place" => words::held_places(EN, n),
        "reading" => words::held_readings(EN, n),
        "task" => words::held_reminders(EN, n),
        "thread" => words::held_chats(EN, n),
        "touch" => words::held_touches(EN, n),
        "transaction" => words::held_transactions(EN, n),
        "workout" => words::held_workouts(EN, n),
        "food_entry" => words::held_foods(EN, n),
        "medicine" => words::held_medicines(EN, n),
        "cycle_day" => words::held_cycle_days(EN, n),
        _ => words::held_items(EN, n),
    }
}

fn things(went: &[Held]) -> String {
    let counts: Vec<String> = went.iter().map(counted).collect();
    crate::strings::calendar::and_list(EN, &counts)
}

fn total(went: &[Held]) -> u64 {
    went.iter()
        .filter_map(|held| u64::try_from(held.count).ok())
        .sum()
}

fn bare_name(kind: &str) -> String {
    match kind {
        "video" => crate::strings::photos::kind_video(EN),
        "photo" => words::trash_bare_photo(EN),
        "reading" => words::trash_bare_reading(EN),
        "transaction" => words::trash_bare_transaction(EN),
        _ => words::trash_untitled(EN),
    }
}

struct Named {
    title: String,
    icon: &'static str,
}

fn named(
    b: &mut Build<'_>,
    app: &App,
    rows: &[Trashed],
    loaded: usize,
) -> Result<Vec<Named>, Refused> {
    let mut health = if app.key == "health" {
        health::trash_names(b, loaded)?
    } else {
        std::collections::BTreeMap::new()
    };
    Ok(rows
        .iter()
        .map(|row| {
            let (title, icon) = health.remove(&row.id).unwrap_or_else(|| {
                (
                    shown_name(&row.kind, &row.title).to_owned(),
                    icon(&row.kind),
                )
            });
            Named {
                title: if title.trim().is_empty() {
                    bare_name(if row.is_video { "video" } else { &row.kind })
                } else {
                    title
                },
                icon,
            }
        })
        .collect())
}

fn one(b: &mut Build<'_>, app: &App, id: &str) -> Result<Option<(Trashed, Named)>, Refused> {
    let found = b.run(&trash_reads::TRASHED, &Args::new().text("id", id))?;
    let Some(row) = found
        .rows
        .into_iter()
        .next()
        .filter(|row| app.kinds.contains(&row.kind.as_str()))
    else {
        return Ok(None);
    };
    let named = if app.key == "health" {
        health::trashed_name(b, id)?
    } else {
        None
    };
    let (title, icon) = named.unwrap_or_else(|| {
        (
            shown_name(&row.kind, &row.title).to_owned(),
            icon(&row.kind),
        )
    });
    let title = if title.trim().is_empty() {
        bare_name(if row.is_video { "video" } else { &row.kind })
    } else {
        title
    };
    Ok(Some((row, Named { title, icon })))
}

fn page(app: &App, kind: wire::RoomKind, key: &str) -> Frame {
    let page = room(kind, key);
    if app.key == "locker" {
        page.secure()
    } else {
        page
    }
}

struct List {
    app: &'static App,
    loaded: usize,
}

impl List {
    fn holder_line(row: &Trashed) -> String {
        let went = things(&row.went);
        match (
            holder_name(&row.kind),
            went.is_empty() || row.kind == "album",
        ) {
            (Some(name), true) => name,
            (Some(name), false) => fill(
                &words::trash_holder_line(EN),
                &[("kind", &name), ("things", &went)],
            ),
            (None, _) => String::new(),
        }
    }

    fn row(&self, b: &mut Build<'_>, row: &Trashed, named: Named) -> wire::RoomTrashRow {
        let (app, id) = (self.app.key, &row.id);
        let hue = if app == "chat" { "" } else { app };
        wire::RoomTrashRow {
            selector_id: b.sel.on(
                format!("trash/{id}"),
                Handler::Open(format!("{app}/trash/open/{id}")),
            ),
            title: named.title,
            detail: Self::holder_line(row),
            meta: if row.protected_account {
                words::trash_protected_account(EN)
            } else {
                super::said::trash_line(EN, b.door, &row.purge_at)
            },
            mark: Some(if row.kind == "locker_item" {
                super::locker::item_mark(&row.title)
            } else {
                blocks::glyph_mark(named.icon, hue)
            }),
            restore_selector_id: b.sel.on(
                format!("trash/{id}/restore"),
                Handler::Act(Act::new("entity.restore", json!({ "ids": [id] }))),
            ),
            purge_selector_id: if row.protected_account {
                String::new()
            } else {
                b.sel.on(
                    format!("trash/{id}/purge"),
                    Handler::Open(format!("{app}/trash/purge/{id}")),
                )
            },
        }
    }
}

impl RoomScreen for List {
    fn key(&self) -> String {
        format!("{}/trash", self.app.key)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let app = self.app;
        let frame = page(app, wire::RoomKind::PushedPage, &self.key())
            .title(&words::trash_title(EN))
            .back_from(b, &(app.title)(EN));
        let read = b
            .pages(app.read, &Args::new(), self.loaded, LastPage::Trim)
            .and_then(|page| {
                let names = named(b, app, &page.rows, self.loaded)?;
                Ok((page, names))
            });
        let (answer, names) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &words::kit_retry(EN))
                    .build();
            }
        };
        if answer.rows.is_empty() {
            return frame
                .ready(vec![blocks::explained(
                    glyph("Trash", ""),
                    &words::trash_empty_headline(EN),
                    &words::trash_empty_state_body(EN),
                    None,
                )])
                .build();
        }
        let mut content = Vec::new();
        let mut rows = Vec::new();
        let mut tiles = Vec::new();
        for (row, named) in answer.rows.iter().zip(names) {
            if row.kind == "photo" {
                tiles.push(photos::trash_tile(b, row, &named.title));
            } else {
                rows.push(self.row(b, row, named));
            }
        }
        if !tiles.is_empty() {
            content.push(photos::trash_grid(tiles));
        }
        let mut trash =
            if answer.next.is_none() && answer.rows.iter().all(|row| row.protected_account) {
                wire::RoomTrash {
                    rows,
                    ..Default::default()
                }
            } else {
                let empty = blocks::destructive(
                    &mut b.sel,
                    "trash/empty",
                    &words::trash_empty_action(EN),
                    "Trash",
                    Handler::Open(format!("{}/trash/empty", app.key)),
                );
                blocks::trash(rows, empty)
            };
        if answer.next.is_some() {
            trash.next_page_selector_id = b.sel.next_page("trash/more", "trash");
        }
        content.push(blocks::trash_block(trash));
        frame.ready(content).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(PAGE);
        }
        Outcome::default()
    }
}

struct Opened {
    app: &'static App,
    id: String,
    loaded: usize,
}

impl RoomScreen for Opened {
    fn key(&self) -> String {
        format!("{}/trash/open/{}", self.app.key, self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let app = self.app;
        let frame = page(app, wire::RoomKind::PushedPage, &self.key())
            .back_from(b, &words::trash_title(EN));
        let read = one(b, app, &self.id).and_then(|found| {
            let (row, named) = found.ok_or_else(|| Refused(words::read_failed(EN)))?;
            let content = content(b, &row, &named, self.loaded)?;
            Ok((row, named, content))
        });
        let (row, named, mut content) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .title(&words::trash_title(EN))
                    .failed(&mut b.sel, &refused.0, &words::kit_retry(EN))
                    .build();
            }
        };
        let mut restore = blocks::action(
            &mut b.sel,
            "trash/restore",
            &words::trash_restore(EN),
            "",
            Handler::Act(Act::new("entity.restore", json!({ "ids": [&self.id] })).then_back()),
        );
        restore.primary = true;
        let mut actions = vec![restore];
        if !row.protected_account {
            let mut purge = blocks::destructive(
                &mut b.sel,
                "trash/purge",
                &words::trash_purge(EN),
                "",
                Handler::Open(format!("{}/trash/purge/{}", app.key, self.id)),
            );
            purge.link = true;
            actions.push(purge);
        } else {
            content.push(blocks::prose(&words::trash_restore_account(EN)));
        }
        content.push(
            blocks::section(&mut b.sel, "section/trash-foot", "")
                .pinned()
                .block(blocks::action_stack(actions))
                .into_block(),
        );
        let line = if row.protected_account {
            words::trash_protected_account(EN)
        } else {
            fill(
                &words::trash_in(EN),
                &[("date", &super::said::day_in_line(EN, b.door, &row.purge_at))],
            )
        };
        frame
            .title(&named.title)
            .subtitle(&line)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(PAGE);
        }
        Outcome::default()
    }
}

fn first<R>(answer: centraid_domain::read::Answer<R>) -> Option<R> {
    answer.rows.into_iter().next()
}

fn content(
    b: &mut Build<'_>,
    row: &Trashed,
    named: &Named,
    loaded: usize,
) -> Result<Vec<wire::RoomBlock>, Refused> {
    let id = Args::new().text("id", &row.id);
    let mut content = match row.kind.as_str() {
        "locker_item" => return locker_fields(b, &row.id),
        "thread" => return transcript(b, &row.id, loaded),
        "photo" => vec![photos::still(b, row, &named.title)],
        "document" => first(b.run(&trash_reads::TRASHED_FILE, &id)?)
            .map(|file| docs::still(b, &row.id, &row.title, &file))
            .unwrap_or_default(),
        _ => {
            let state = first(b.run(&trash_reads::TRASHED_STATE, &id)?).unwrap_or_default();
            facts_and_body(b, &row.id, state)
        }
    };
    if !row.went.is_empty() {
        content.push(went_with(b, row, loaded)?);
    }
    Ok(content)
}

fn text_fact(label: &str, value: &str) -> wire::RoomFact {
    blocks::fact(label, value, wire::RoomFactKind::Text)
}

fn facts_and_body(b: &mut Build<'_>, id: &str, state: TrashedState) -> Vec<wire::RoomBlock> {
    let mut facts = Vec::new();
    if let Some(at) = state.done_at.as_deref().or(state.at.as_deref()) {
        facts.push(text_fact(
            &words::history_date(EN),
            &super::said::moment(EN, b.door, at),
        ));
    }
    if let Some(name) = state.account_id.as_deref().and_then(|account| {
        first(
            b.run(&entity_reads::META_BY_ID, &Args::new().text("id", account))
                .ok()?,
        )
    }) {
        facts.push(text_fact(&words::link_kind_account(EN), &name.title));
    }
    if let Some(address) = state.address.as_deref().filter(|line| !line.is_empty()) {
        facts.push(text_fact(&words::trash_fact_address(EN), address));
    }
    let currency = state.currency.clone().unwrap_or_default();
    let body = state.body.clone();
    if let Ok(live) = b.door.live_state(id) {
        facts.extend(
            changes::facts(b, &live, &currency)
                .iter()
                .map(|(label, value)| text_fact(label, value)),
        );
    }
    let mut content = Vec::new();
    if !facts.is_empty() {
        content.push(blocks::facts(facts));
    }
    if !body.trim().is_empty() {
        content.push(super::timeline::still_text(&body));
    }
    content
}

fn went_with(b: &mut Build<'_>, row: &Trashed, loaded: usize) -> Result<wire::RoomBlock, Refused> {
    let page = b.pages(
        &trash_reads::TRASHED_WITH,
        &Args::new().text("id", &row.id),
        loaded,
        LastPage::Trim,
    )?;
    let rows: Vec<wire::RoomBlock> = page
        .rows
        .iter()
        .map(|member| {
            let title = if member.title.trim().is_empty() {
                bare_name(&member.kind)
            } else {
                shown_name(&member.kind, &member.title).to_owned()
            };
            blocks::still_row(&mut b.sel, &format!("with/{}", member.n), &title)
                .mark(blocks::glyph_mark(icon(&member.kind), ""))
                .into_block()
        })
        .collect();
    let mut section = blocks::section(&mut b.sel, "section/with", &things(&row.went)).blocks(rows);
    if page.next.is_some() {
        section = section.next_page(&mut b.sel, "with/more");
    }
    Ok(section.into_block())
}

fn transcript(b: &mut Build<'_>, id: &str, loaded: usize) -> Result<Vec<wire::RoomBlock>, Refused> {
    let args = Args::new().text("thread_id", id).int("before", i64::MAX);
    let page = b.pages(&chat_reads::MESSAGES, &args, loaded, LastPage::Trim)?;
    let mut content: Vec<wire::RoomBlock> = page
        .rows
        .iter()
        .rev()
        .filter(|message| !message.text.trim().is_empty())
        .map(|message| {
            if message.role == "user" {
                blocks::strong(&message.text)
            } else {
                blocks::prose(&message.text)
            }
        })
        .collect();
    if page.next.is_some() {
        content.insert(
            0,
            blocks::section(&mut b.sel, "section/earlier", "")
                .next_page(&mut b.sel, "with/more")
                .into_block(),
        );
    }
    Ok(content)
}

fn locker_fields(b: &mut Build<'_>, id: &str) -> Result<Vec<wire::RoomBlock>, Refused> {
    let fields = b.run(
        &locker_reads::TRASHED_FIELDS,
        &Args::new().text("item_id", id),
    )?;
    let facts: Vec<wire::RoomFact> = fields
        .rows
        .iter()
        .map(|field| {
            let value = match field.value.as_deref() {
                Some(day) if field.kind == "date" => {
                    super::locker::stored_date(day, &b.door.today())
                }
                Some(value) => value.to_owned(),
                None => super::locker::MASK.to_owned(),
            };
            let mut fact = text_fact(&field.label, &value);
            fact.sealed = field.value.is_none();
            fact
        })
        .collect();
    Ok(if facts.is_empty() {
        Vec::new()
    } else {
        vec![blocks::facts(facts)]
    })
}

fn paired(door: &dyn Door) -> bool {
    super::shell::the_line(door)
        .is_ok_and(|(_, reading, _)| !reading.destinations.is_empty() || reading.record_damaged)
}

fn forever(door: &dyn Door, goes: Option<String>) -> String {
    let mut body: Vec<String> = goes.into_iter().collect();
    body.push(words::trash_cannot_undo(EN));
    if paired(door) {
        body.push(words::trash_older_backups(EN));
    }
    body.join(" ")
}

struct Question<'a> {
    app: &'a App,
    key: String,
    title: String,
    body: String,
    warning: String,
    label: String,
}

impl Question<'_> {
    fn room(self, b: &mut Build<'_>) -> wire::Room {
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &self.title,
                body: &self.body,
                warning: &self.warning,
                confirm_label: &self.label,
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &words::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        page(self.app, wire::RoomKind::Sheet, &self.key)
            .title(&self.title)
            .ready(vec![block])
            .build()
    }
}

fn unread_question(b: &mut Build<'_>, app: &App, key: &str, sentence: &str) -> wire::Room {
    page(app, wire::RoomKind::Sheet, key)
        .title(&words::trash_title(EN))
        .failed(&mut b.sel, sentence, &words::kit_retry(EN))
        .build()
}

fn confirmed(e: &mut Event<'_>, tag: &str, act: &Act, nav: Nav) -> Outcome {
    if tag != "confirm" {
        return Outcome::default();
    }
    match e.door.act(act) {
        Ok(done) => Outcome {
            nav,
            ..Outcome::done(&done.sentence, done.undo)
        },
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

fn goes_too(
    kind: &str,
    went: &[Held],
    own: fn(Locale, u64) -> String,
    bare: fn(Locale, u64) -> String,
) -> Option<String> {
    let n = total(went);
    let sentence = if kind == "person" { bare } else { own };
    (n > 0).then(|| fill(&sentence(EN, n), &[("things", &things(went))]))
}

struct PurgeQuestion {
    app: &'static App,
    id: String,
}

impl RoomScreen for PurgeQuestion {
    fn key(&self) -> String {
        format!("{}/trash/purge/{}", self.app.key, self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let found = one(b, self.app, &self.id).and_then(|found| {
            let (row, named) = found.ok_or_else(|| Refused(words::read_failed(EN)))?;
            let went = first(b.run(&trash_reads::PURGED_WITH, &Args::new().text("id", &self.id))?);
            Ok((row, named, went.unwrap_or_default()))
        });
        let (row, named, went) = match found {
            Ok(found) => found,
            Err(refused) => return unread_question(b, self.app, &self.key(), &refused.0),
        };
        if row.protected_account {
            return page(self.app, wire::RoomKind::Sheet, &self.key())
                .title(&named.title)
                .ready(vec![blocks::prose(&words::trash_restore_account(EN))])
                .build();
        }
        let bare = if row.is_video {
            row.title.trim().is_empty()
        } else {
            named.title == bare_name(&row.kind)
        };
        let title = if bare {
            let item = if row.is_video {
                words::trash_noun_video(EN)
            } else {
                noun(&row.kind)
            };
            fill(&words::trash_purge_title(EN), &[("noun", &item)])
        } else {
            fill(&words::trash_purge_named(EN), &[("title", &named.title)])
        };
        let warning = if row.kind == "photo" {
            photos::purge_warning(b, &self.id)
        } else {
            String::new()
        };
        let goes = goes_too(
            &row.kind,
            &went,
            words::trash_purge_goes,
            words::trash_purge_goes_bare,
        );
        Question {
            app: self.app,
            key: self.key(),
            title,
            body: forever(b.door, goes),
            warning,
            label: words::trash_purge(EN),
        }
        .room(b)
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        confirmed(
            e,
            tag,
            &Act::new("entity.purge", json!({ "id": self.id })),
            Nav::Leave(self.id.clone()),
        )
    }
}

struct EmptyQuestion {
    app: &'static App,
}

impl RoomScreen for EmptyQuestion {
    fn key(&self) -> String {
        format!("{}/trash/empty", self.app.key)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let counted = match count(b, self.app.key) {
            Ok(counted) => counted,
            Err(refused) => return unread_question(b, self.app, &self.key(), &refused.0),
        };
        let protected = if self.app.key == "money" {
            match b.run(&money_reads::PROTECTED_ACCOUNTS, &Args::new()) {
                Ok(rows) => first(rows)
                    .and_then(|n| u64::try_from(n.0).ok())
                    .unwrap_or_default(),
                Err(refused) => return unread_question(b, self.app, &self.key(), &refused.0),
            }
        } else {
            0
        };
        let counted = counted.saturating_sub(protected);
        if protected > 0 && counted == 0 {
            return page(self.app, wire::RoomKind::Sheet, &self.key())
                .title(&words::trash_title(EN))
                .ready(vec![blocks::prose(&words::trash_keep_accounts(EN))])
                .build();
        }
        let warning = if protected > 0 {
            words::trash_keep_accounts(EN)
        } else if self.app.key == "photos" {
            match photos::empty_trash_warning(b) {
                Ok(warning) => warning,
                Err(refused) => return unread_question(b, self.app, &self.key(), &refused.0),
            }
        } else {
            String::new()
        };
        Question {
            app: self.app,
            key: self.key(),
            title: words::trash_empty_title(EN),
            body: forever(b.door, Some(words::trash_empty_body(EN, counted))),
            warning,
            label: words::trash_empty_action(EN),
        }
        .room(b)
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let act = Act::new("entity.empty_trash", json!({ "kinds": self.app.kinds }));
        confirmed(e, tag, &act, Nav::Pop)
    }
}

fn would_go(b: &mut Build<'_>, kind: &str, id: &str) -> Result<Vec<Held>, Refused> {
    let mut held = match kind {
        "album" | "list" | "place" => return Ok(Vec::new()),
        "account" => b.run(
            &money_reads::ACCOUNT_LINES,
            &Args::new().text("account", id),
        )?,
        "person" => b.run(&people_reads::TOUCHES_HELD, &Args::new().text("person", id))?,
        _ => b.run(&entity_reads::HELD_COUNTS, &Args::new().text("home", id))?,
    }
    .rows;
    if kind == "person" {
        held.extend(
            b.run(&entity_reads::HELD_COUNTS, &Args::new().text("home", id))?
                .rows,
        );
    }
    held.retain(|held| held.count > 0);
    Ok(held)
}

struct MoveQuestion {
    app: &'static App,
    id: String,
}

impl RoomScreen for MoveQuestion {
    fn key(&self) -> String {
        format!("{}/trash/move/{}", self.app.key, self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
            .and_then(|meta| {
                let meta = first(meta).ok_or_else(|| Refused(words::read_failed(EN)))?;
                let went = would_go(b, &meta.kind, &self.id)?;
                Ok((meta, went))
            });
        let (meta, went) = match read {
            Ok(read) => read,
            Err(refused) => return unread_question(b, self.app, &self.key(), &refused.0),
        };
        let title = if meta.title.trim().is_empty() {
            fill(&words::trash_move_title(EN), &[("noun", &noun(&meta.kind))])
        } else {
            fill(
                &words::trash_move_question(EN),
                &[("title", shown_name(&meta.kind, &meta.title))],
            )
        };
        let goes = goes_too(
            &meta.kind,
            &went,
            words::trash_move_goes,
            words::trash_move_goes_bare,
        );
        let body = match goes {
            Some(goes) => format!("{goes} {}", words::trash_restore_them(EN)),
            None if meta.kind == "album" => format!(
                "{} {}",
                words::trash_album_photos_stay(EN),
                words::trash_restore_it(EN)
            ),
            None => words::trash_restore_it(EN),
        };
        Question {
            app: self.app,
            key: self.key(),
            title,
            body,
            warning: String::new(),
            label: words::trash_move(EN),
        }
        .room(b)
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        confirmed(
            e,
            tag,
            &Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back(),
            Nav::Leave(self.id.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Paired(bool);

    impl Door for Paired {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<super::super::door::Done, Refused> {
            unreachable!("wording a question does not act")
        }

        fn undo(&self) -> Result<super::super::door::Done, Refused> {
            unreachable!("wording a question does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn reader(&self) -> Result<centraid_domain::read::Reader, Refused> {
            Err(Refused(String::new()))
        }

        fn call(&self, _: &wire::Request) -> Result<wire::Response, Refused> {
            let destinations = if self.0 {
                vec![wire::Destination::default()]
            } else {
                Vec::new()
            };
            Ok(wire::Response {
                kind: Some(wire::response::Kind::BackupStatus(
                    wire::BackupStatusResponse {
                        destinations,
                        ..Default::default()
                    },
                )),
            })
        }
    }

    #[test]
    fn older_backups_are_named_only_when_a_device_keeps_them() {
        let alone = forever(&Paired(false), None);
        assert_eq!(alone, "This can’t be undone.");
        let kept = forever(
            &Paired(true),
            Some("Its 6 notes are deleted too.".to_owned()),
        );
        assert_eq!(
            kept,
            "Its 6 notes are deleted too. This can’t be undone. Older backups keep a copy for a while."
        );
    }
}
