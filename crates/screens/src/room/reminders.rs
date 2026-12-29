use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{cards, entity as entity_reads, reminders as reads};
use centraid_domain::read::Args;
use centraid_vault::lookups::ListColor;
use centraid_vault::time::recurrence::RecurrenceAnchor;
use serde_json::{Map, Value, json};

use super::blocks::{self, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::reminders_filter::{self as filter, Fits};
use super::reminders_staged as staged;
use super::reminders_typed as typed;
use super::reminders_view as view;
use super::repeat_sheet::{Heard, RepeatSheet};
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, Registry, RoomScreen, Sure};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use super::zone_sheet::{self, ZoneSheet};
use crate::kit::civil;
use crate::kit::zones;
use crate::strings::{Locale, fill, home as home_words, people, reminders as words, shared};

pub const REMINDERS: &str = "reminders";
pub const NEW_LIST: &str = "reminders/lists/new";
pub(super) const NEW_TASK: &str = "reminders/new";
const NEW_GIFT: &str = "reminders/new/gift/";
pub const TRASH: &str = "reminders/trash";
pub const CATCH_UP: &str = "reminders/catch-up";
const TODAY_VIEW: &str = view::TODAY;

const EN: Locale = Locale::En;
const MAX_TEXT: usize = 300;
const MAX_NOTES: usize = 4_000;
pub(super) const QUICK: &str = "quick";

pub(super) fn due_parts(
    door: &dyn Door,
    due: Option<&str>,
    timing: Option<&str>,
) -> (Option<String>, String) {
    let local = due
        .and_then(|at| super::calendar::local_wall(door, at, timing.unwrap_or("all-day")))
        .unwrap_or_default();
    (
        local.get(..10).map(str::to_owned),
        local.get(11..16).unwrap_or_default().to_owned(),
    )
}

pub(super) fn task_pick(task: &reads::TaskSummary) -> (&str, bool) {
    (&task.id, task.starred_at.is_some())
}

/// Today's open reminders: overdue, due today, or scheduled for today. Home's Reminders widget
/// reads the same rows so its titles never name a different set.
pub(super) fn today_tasks(
    b: &mut Build<'_>,
    today: &str,
    loaded: usize,
) -> Result<(Vec<reads::TaskSummary>, bool), super::door::Refused> {
    today_filtered(b, today, loaded, false)
}

fn today_filtered(
    b: &mut Build<'_>,
    today: &str,
    loaded: usize,
    starred: bool,
) -> Result<(Vec<reads::TaskSummary>, bool), super::door::Refused> {
    let matches = |task: &reads::TaskSummary| !starred || task.starred_at.is_some();
    let tomorrow = b.door.shift_day(today, 1);
    let window = Args::new()
        .text("day_end", b.door.day_start(&tomorrow))
        .day("tomorrow", tomorrow);
    let due = b.selectable_when(&reads::TODAY_OPEN_DUE, &window, loaded, task_pick, matches)?;
    let more_due = due.next.is_some();
    let mut rows = due.rows;
    let planned = b.selectable_when(
        &reads::TODAY_PLANNED,
        &window.day("day", today),
        loaded,
        task_pick,
        matches,
    )?;
    rows.extend(planned.rows);
    rows.sort_by_cached_key(|task| {
        (
            task.due.is_none(),
            super::calendar::task_local_due(task, b.door),
        )
    });
    Ok((rows, more_due || planned.next.is_some()))
}

/// The first open reminder by date, with its day in words, for a Home card on a day that owes nothing.
pub(super) fn next_due(
    b: &mut Build<'_>,
    today: &str,
) -> Result<Option<(String, String)>, super::door::Refused> {
    let answer = b.run(&reads::OPEN_BY_DUE, &Args::new())?;
    let Some(task) = answer.rows.into_iter().next() else {
        return Ok(None);
    };
    let (day, time) = due_parts(b.door, task.due.as_deref(), task.due_timing.as_deref());
    let when = super::schedule_words::due_label(
        EN,
        &day.unwrap_or_default(),
        &civil::time_for(EN, &time, b.door.hour_cycle()),
        today,
        false,
    );
    Ok(Some((task.title, when)))
}

pub(super) fn smart_day(door: &dyn Door, today: &str) -> Args {
    door.time_zone()
        .or_else(|| centraid_vault::time::FireZone::named("UTC").ok())
        .and_then(|zone| reads::day_args(&zone, today))
        .unwrap_or_default()
}

fn done_today(
    b: &mut Build<'_>,
    today: &str,
    loaded: usize,
    shown: view::View,
) -> Result<(Vec<reads::TaskSummary>, bool), super::door::Refused> {
    let door = b.door;
    let answer = if shown.completed {
        b.selectable_when(&reads::COMPLETED, &Args::new(), loaded, task_pick, |task| {
            (!shown.starred || task.starred_at.is_some())
                && task
                    .done_at
                    .as_deref()
                    .and_then(|at| door.wall_time(at))
                    .as_deref()
                    .and_then(|wall| wall.get(..10))
                    == Some(today)
        })?
    } else {
        b.reload(&reads::COMPLETED, &Args::new(), loaded)?
    };
    let mut more = answer.next.is_some();
    let rows = answer
        .rows
        .into_iter()
        .filter(|task| {
            let day = task.done_at.as_deref().and_then(|at| b.door.wall_time(at));
            let day = day.as_deref().and_then(|wall| wall.get(..10));
            if day.is_some_and(|date| date < today) {
                more = false;
            }
            day == Some(today)
        })
        .collect();
    Ok((rows, more))
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(REMINDERS, || Box::new(RemindersRoot::default()))
        .exact("reminders/inbox", || Box::new(InboxList::new(false)))
        .exact(INBOX_CAPTURE, || Box::new(InboxList::new(true)))
        .with(Box::new(|key| {
            let smart = key.strip_prefix(super::reminders_smart::SMART_PREFIX)?;
            super::reminders_smart::SMART_LISTS
                .contains(&smart)
                .then(|| -> Box<dyn RoomScreen> {
                    Box::new(SmartListPage {
                        smart: smart.to_owned(),
                        loaded: 50,
                        capturing: false,
                        picked_list: None,
                        from_calendar: false,
                    })
                })
        }))
        .exact(NEW_TASK, || Box::new(TaskForm::new_task()))
        .with(Box::new(|key| {
            let (person, date) = key.strip_prefix(NEW_GIFT)?.split_once('/')?;
            Some(Box::new(TaskForm {
                gift: Some((person.to_owned(), date.to_owned())),
                ..TaskForm::new_task()
            }))
        }))
        .exact(NEW_LIST, || Box::new(ListStyleForm::default()))
        .exact(PICK_NEW_LIST, || {
            Box::new(ListStyleForm {
                choosing: true,
                ..ListStyleForm::default()
            })
        })
        .with(Box::new(super::reminders_filter::resolve))
        .exact(CATCH_UP, || Box::new(CatchUp::default()))
        .with(Box::new(|key| {
            if let Some(rest) = key.strip_prefix("reminders/list/") {
                if let Some(id) = rest.strip_suffix("/style") {
                    return Some(Box::new(ListStyleForm::edit(id.to_owned())));
                }
                if let Some((list, section)) = rest.split_once("/sections/") {
                    return Some(Box::new(SectionForm {
                        list_id: list.to_owned(),
                        section_id: (section != "new").then(|| section.to_owned()),
                        error: None,
                    }));
                }
                return Some(Box::new(TaskListDetail::new(rest.to_owned())));
            }
            if let Some(rest) = key.strip_prefix("reminders/task/") {
                if let Some(page) =
                    super::versions::resolve("reminders/task", rest, &words::app_title(EN))
                {
                    return Some(page);
                }
                for (suffix, focus) in [
                    ("/edit", None),
                    ("/edit/due", Some("field/due")),
                    ("/edit/repeat", Some("field/repeat")),
                ] {
                    if let Some(id) = rest.strip_suffix(suffix) {
                        return Some(Box::new(TaskForm {
                            focus,
                            ..TaskForm::edit_task(id.to_owned())
                        }));
                    }
                }
                if let Some(sheet) = TaskChoiceSheet::resolve(rest) {
                    return Some(Box::new(sheet));
                }
                return Some(Box::new(TaskDetailRoom {
                    id: rest.to_owned(),
                    due: None,
                }));
            }
            None
        }))
}

fn list_draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.task_list"))
}

fn reminders_band(b: &mut Build<'_>) -> wire::RoomBand {
    let follow_rows = if b.door.reminders_source() {
        super::follow::items(b, "reminders")
    } else {
        Vec::new()
    };
    let sel = &mut b.sel;
    let tabs = vec![frame::tab(
        sel,
        "tab/reminders",
        &words::tab_reminders(EN),
        "Bullets",
        true,
    )];
    let more_items = vec![
        super::more::row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ),
        super::more::trash(sel, Handler::Open(TRASH.to_owned())),
    ];
    let more_menu = super::more::sheet(sel, &words::app_title(EN), follow_rows, more_items);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

/// The app's bar, its More and its search, the same on the root and on every list page.
pub(super) fn barred(page: frame::Frame, b: &mut Build<'_>) -> frame::Frame {
    let band = reminders_band(b);
    page.band(band)
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
}

pub(super) fn bar_on(tag: &str) -> Option<Outcome> {
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/reminders" => Some(Outcome::replace(REMINDERS)),
        "more:export" => Some(super::export::ask(
            "task.export_ics",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        _ => None,
    }
}

pub(super) fn searching(b: &Build<'_>) -> bool {
    !b.ui.search_term().trim().is_empty()
}

/// `page` holding what the bar's search found in place of its own rows.
pub(super) fn found(b: &mut Build<'_>, page: frame::Frame) -> wire::Room {
    let term = b.ui.search_term().trim().to_owned();
    if let Err(sentence) = search_view::load(b.ui, b.door, &["task", "task_list"], &term) {
        return barred(page, b)
            .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
            .build();
    }
    let mut content = search_view::rows(b, false);
    if content.is_empty() {
        content.push(blocks::no_match("", &term));
    }
    barred(page, b).ready(content).build()
}

/// "New reminder", the last row of the card a reminder written there joins.
pub(super) fn new_row(sel: &mut Sel, id: &str, tag: &str) -> wire::RoomBlock {
    blocks::row(sel, id, &words::add_task(EN), Handler::Tag(tag.to_owned()))
        .mark(blocks::glyph_mark("Plus", ""))
        .into_block()
}

/// What each of `tasks` is about and tagged with.
pub(super) fn marks_of(
    b: &mut Build<'_>,
    tasks: &[&reads::TaskSummary],
) -> BTreeMap<String, Vec<reads::TaskMark>> {
    let ids: Vec<String> = tasks.iter().map(|task| task.id.clone()).collect();
    let mut held: BTreeMap<String, Vec<reads::TaskMark>> = BTreeMap::new();
    for batch in ids.chunks(cards::BATCH) {
        if let Ok(marks) = b.all(&reads::TASK_MARKS, &cards::args(batch)) {
            for mark in marks {
                held.entry(mark.task.clone()).or_default().push(mark);
            }
        }
    }
    held
}

/// Places `id` before the row `before` names (the end when it names none).
fn move_task(e: &mut Event<'_>, order: &[(String, f64)], id: &str, before: &str) -> Outcome {
    let others: Vec<&(String, f64)> = order.iter().filter(|(other, _)| other != id).collect();
    let at = others
        .iter()
        .position(|(other, _)| before.contains(other.as_str()))
        .unwrap_or(others.len());
    let above = at.checked_sub(1).and_then(|above| others.get(above));
    let position = match (above, others.get(at)) {
        (Some((_, above)), Some((_, below))) => above.midpoint(*below),
        (Some((_, above)), None) => above + 1.0,
        (None, Some((_, below))) => below - 1.0,
        (None, None) => return Outcome::default(),
    };
    match e.door.act(&Act::new(
        "task.organize",
        json!({ "id": id, "position": position }),
    )) {
        Ok(_) => Outcome::default(),
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// The chip and "Clear filters" while the view hides or adds rows against its default.
fn view_chip(
    page: super::frame::Frame,
    sel: &mut Sel,
    shown: view::View,
    completed_by_default: bool,
) -> super::frame::Frame {
    let label = if shown.starred {
        words::filter_starred_only(EN)
    } else if shown.completed != completed_by_default {
        words::filter_completed(EN)
    } else {
        return page;
    };
    page.kept_filter(sel, &label, "view:clear")
}

fn store_view(door: &dyn Door, scope: &str, completed_by_default: bool, tag: &str) -> bool {
    let mut chosen = view::load(door, scope, completed_by_default);
    if !view::apply(tag, &mut chosen) {
        return false;
    }
    if tag == "view:clear" {
        chosen.completed = completed_by_default;
    }
    view::save(door, scope, chosen);
    true
}

fn task_row(
    sel: &mut Sel,
    door: &dyn Door,
    task: &reads::TaskSummary,
    today: &str,
    prefix: &str,
    selecting: bool,
    selected: bool,
) -> wire::RoomBlock {
    task_row_in(sel, door, task, today, prefix, (selecting, selected), false)
}

/// A task row. `in_day_group` is a row under a heading that already names its day or that it is
/// overdue (Today's groups): its meta says only the time or how long ago.
pub(super) fn task_row_in(
    sel: &mut Sel,
    door: &dyn Door,
    task: &reads::TaskSummary,
    today: &str,
    prefix: &str,
    picking: (bool, bool),
    in_day_group: bool,
) -> wire::RoomBlock {
    task_row_full(
        sel,
        task,
        today,
        prefix,
        picking,
        in_day_group,
        RowExtra::new(door),
    )
}

/// What a row's meta line adds beyond its due: the list it sits in (Today), what it is about and
/// tagged with, and how many subtasks it holds (a list page).
#[derive(Clone, Copy)]
pub(super) struct RowExtra<'a> {
    pub door: &'a dyn Door,
    pub list: Option<&'a str>,
    pub marks: &'a [reads::TaskMark],
    pub subtasks: usize,
    pub indent: bool,
    pub movable: bool,
    pub sections: &'a [reads::SectionRow],
}

impl<'a> RowExtra<'a> {
    pub(super) fn new(door: &'a dyn Door) -> Self {
        Self {
            door,
            list: None,
            marks: &[],
            subtasks: 0,
            indent: false,
            movable: false,
            sections: &[],
        }
    }
}

fn list_menu<'a>(sel: &'a mut Sel, at: &str, id: &str) -> ItemMenu<'a> {
    ItemMenu::new(sel, at, id)
        .own(
            "new-section",
            &words::menu_new_section(EN),
            "Rows",
            Handler::Open(format!("reminders/list/{id}/sections/new")),
        )
        .own(
            "edit",
            &words::edit_list(EN),
            "Pencil",
            Handler::Open(format!("reminders/list/{id}/style")),
        )
        .trash(super::trash::move_question("reminders", id))
}

pub(super) fn task_menu<'a>(
    sel: &'a mut Sel,
    at: &str,
    task: &reads::TaskSummary,
    sections: &[reads::SectionRow],
) -> ItemMenu<'a> {
    let state = TaskState {
        id: &task.id,
        done: task.status == "done",
        starred: task.starred_at.is_some(),
        section: task.section_id.as_deref(),
    };
    menu_of(sel, at, &state, sections)
}

/// What a reminder's menu depends on, read from its row or from its page.
struct TaskState<'a> {
    id: &'a str,
    done: bool,
    starred: bool,
    section: Option<&'a str>,
}

fn menu_of<'a>(
    sel: &'a mut Sel,
    at: &str,
    task: &TaskState<'_>,
    sections: &[reads::SectionRow],
) -> ItemMenu<'a> {
    let TaskState {
        id,
        done,
        starred,
        section,
    } = *task;
    let alerting = sel.has_alert(id);
    let mut moves: Vec<wire::RoomMenuItem> = Vec::new();
    if !sections.is_empty() {
        let places = sections
            .iter()
            .map(|section| (section.id.as_str(), section.title.clone()));
        for (place, title) in places.chain([("none", words::section_none(EN))]) {
            let to = (place != "none").then_some(place);
            let mut item = blocks::menu_item(
                sel,
                &format!("{at}/section/{place}"),
                &title,
                Handler::Act(Act::new("task.edit", json!({ "id": id, "section_id": to }))),
            );
            item.checked = section == to;
            moves.push(item);
        }
    }
    let (label, icon, act) = if done {
        (words::action_reopen(EN), "Reset", "task.reopen")
    } else {
        (words::action_done(EN), "Check", "task.complete")
    };
    let mut menu = ItemMenu::new(sel, at, id)
        .share()
        .star(starred)
        .tag()
        .link()
        .own(
            "done",
            &label,
            icon,
            Handler::Act(Act::new(act, json!({ "id": id }))),
        );
    if alerting {
        menu = menu.own(
            "snooze",
            &words::action_snooze(EN),
            "Clock",
            item_menu::snooze(id),
        );
    }
    menu = menu.moves();
    if !moves.is_empty() {
        menu = menu.own_items([blocks::iconed_item(
            blocks::submenu(&words::move_to_section(EN), moves),
            "Rows",
        )]);
    }
    menu.history(&format!("reminders/task/{id}"))
}

pub(super) fn task_row_full(
    sel: &mut Sel,
    task: &reads::TaskSummary,
    today: &str,
    prefix: &str,
    (selecting, selected): (bool, bool),
    in_day_group: bool,
    extra: RowExtra<'_>,
) -> wire::RoomBlock {
    let id = &task.id;
    let starred = task.starred_at.is_some();
    let mut menu = task_menu(sel, &format!("{prefix}/{id}/menu"), task, extra.sections);
    if !selecting {
        menu = menu.select(id);
    }
    let menu = menu.trash(item_menu::to_trash(id, false)).build();
    let tap = if selecting {
        Handler::Pick(id.clone())
    } else {
        Handler::Open(format!("reminders/task/{id}"))
    };
    let mut row = task_look(
        sel,
        task,
        today,
        &format!("{prefix}/{id}"),
        tap,
        in_day_group,
        &extra,
    )
    .selected(selected);
    if !selecting {
        row = row
            .mark(tick_mark(sel, &format!("{prefix}/{id}/check"), task))
            .menu(menu)
            .swipe_before(
                sel,
                &format!("{prefix}/{id}/swipe/details"),
                &shared::kit_details(EN),
                "Info",
                Handler::Open(format!("reminders/task/{id}")),
            )
            .swipe_before(
                sel,
                &format!("{prefix}/{id}/swipe/star"),
                &item_menu::star_label(starred),
                "Star",
                item_menu::star(id, starred),
            )
            .swipe(
                sel,
                &format!("{prefix}/{id}/swipe"),
                &shared::trash_move(EN),
                Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
            );
    }
    if extra.movable {
        row = row.movable(
            sel,
            &format!("{prefix}/{}/move", task.id),
            &format!("move:{}", task.id),
        );
    }
    row.into_block()
}

fn tick_act(task: &reads::TaskSummary) -> Act {
    let name = if task.status == "done" {
        "task.reopen"
    } else {
        "task.complete"
    };
    Act::new(name, json!({ "id": task.id }))
}

pub(super) fn tick_mark(sel: &mut Sel, key: &str, task: &reads::TaskSummary) -> wire::RoomMark {
    blocks::round_hued_check_mark(
        sel,
        key,
        if task.status == "done" {
            wire::RoomCheckState::On
        } else {
            wire::RoomCheckState::Off
        },
        "app.reminders",
        Handler::Act(tick_act(task)),
    )
}

/// What a reminder's row says, without its tick, menu and swipes.
pub(super) fn task_look(
    sel: &mut Sel,
    task: &reads::TaskSummary,
    today: &str,
    key: &str,
    tap: Handler,
    in_day_group: bool,
    extra: &RowExtra<'_>,
) -> blocks::Row {
    let is_done = task.status == "done";
    let done_on = task
        .done_at
        .as_deref()
        .filter(|_| is_done)
        .and_then(|at| extra.door.wall_time(at));
    let when = match done_on.as_deref().and_then(|wall| wall.get(..10)) {
        Some(day) => super::schedule_words::done_label(EN, day, today),
        None => due_words(task, today, in_day_group, extra.door),
    };
    let mut meta = view::meta(extra.list, &when, task.rule.as_deref(), extra.marks);
    if extra.subtasks > 0 {
        let count = words::subtask_count(EN, extra.subtasks as u64);
        meta = if meta.is_empty() {
            count
        } else {
            format!("{meta} · {count}")
        };
    }
    let mark = view::priority_mark(task.priority);
    let title = if mark.is_empty() {
        task.title.clone()
    } else {
        format!("{mark} {}", task.title)
    };
    let overdue = !is_done
        && super::calendar::task_local_due(task, extra.door)
            .as_deref()
            .and_then(|due| due.get(..10))
            .is_some_and(|day| day < today);

    let mut row = blocks::row(sel, key, &title, tap).meta(&meta);
    if !mark.is_empty() {
        let mut said = fill(
            &words::priority_spoken(EN),
            &[
                ("title", &task.title),
                ("priority", &priority_label(task.priority).to_lowercase()),
            ],
        );
        if !meta.is_empty() {
            said = format!("{said}, {meta}");
        }
        row = row.a11y(&said);
    }
    if overdue {
        row = row.meta_tone(wire::RoomTone::Alert);
    }
    if task.starred_at.is_some() {
        row = row.starred();
    }
    if task.rule.as_deref().is_some_and(|rule| !rule.is_empty()) {
        row = row.repeats();
    }
    if extra.indent {
        row = row.indent();
    }
    if !mark.is_empty() {
        row = row.title_alert(mark.chars().count());
    }
    if let Some(person) = extra.marks.iter().find(|held| held.kind == "person") {
        row = row.meta_person(&format!("@ {}", person.title));
    }
    if is_done {
        row = row.dimmed();
    }
    row
}

pub(super) fn due_words(
    task: &reads::TaskSummary,
    today: &str,
    in_day_group: bool,
    door: &dyn Door,
) -> String {
    let (day, time) = due_parts(door, task.due.as_deref(), task.due_timing.as_deref());
    let day = day
        .as_deref()
        .or(task.scheduled_on.as_deref())
        .unwrap_or_default();
    super::schedule_words::due_label(EN, day, &door.time_at(&time), today, in_day_group)
}

/// While a reminder is being typed the funnel offers no Select, which would take the typed words away.
fn funnel_key(
    page: frame::Frame,
    b: &mut Build<'_>,
    menu: wire::RoomMenu,
    capturing: bool,
) -> frame::Frame {
    if capturing {
        page.filter(&mut b.sel, menu, Vec::new(), b.ui)
    } else {
        page.filter_select(&mut b.sel, menu, Vec::new(), b.ui)
    }
}

pub(super) fn task_selection_actions(
    sel: &mut Sel,
    ids: &[String],
    unstar: bool,
) -> Vec<wire::RoomMenuItem> {
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        super::selecting::act(ids, Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    let mut actions = vec![
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            super::selecting::page(ids, super::organize::route),
        ),
        blocks::menu_item(
            sel,
            "selection/star",
            &if unstar {
                words::action_unstar(EN)
            } else {
                words::action_star(EN)
            },
            super::selecting::act(
                ids,
                Act::new(
                    if unstar {
                        "flag.clear/starred"
                    } else {
                        "flag.set/starred"
                    },
                    json!({ "flag": "starred", "ids": ids }),
                ),
            ),
        ),
        trash,
    ];
    if let Some(move_to) = super::organize::move_item(sel, "selection/move", "task", ids) {
        actions.insert(1, move_to);
    }
    actions
}

struct RemindersRoot {
    lists_loaded: usize,
    filters_loaded: usize,
}

impl Default for RemindersRoot {
    fn default() -> Self {
        Self {
            lists_loaded: 50,
            filters_loaded: 50,
        }
    }
}

impl RoomScreen for RemindersRoot {
    fn key(&self) -> String {
        REMINDERS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let page = room(wire::RoomKind::AppPlace, REMINDERS).title(&words::app_title(EN));
        if searching(b) {
            return found(b, page);
        }
        let counts = match b.run(&reads::SMART_COUNTS, &smart_day(b.door, &today)) {
            Ok(answer) => answer.rows.first().copied().unwrap_or_default(),
            Err(err) => {
                return barred(page, b)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let lists_page = match b.reload(&reads::LISTS_OPEN, &Args::new(), self.lists_loaded) {
            Ok(answer) => answer,
            Err(err) => {
                return barred(page, b)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let lists_more = lists_page.next.is_some();
        let lists = lists_page.rows;

        let holds = first::holds(b, "task");
        let mut content = Vec::new();
        content.push(super::reminders_smart::smart_lists(&mut b.sel, EN, counts));
        if !holds {
            let by_hand = !b.door.reminders_source()
                || (first::following(b.door, "reminders") && !first::refused(b.door, "reminders"));
            let card = if by_hand {
                first::FirstOpen {
                    app: "reminders",
                    icon: "Check",
                    hue: "",
                    sentence: home_words::first_open_reminders_by_hand(EN),
                    action: (
                        Handler::Open(INBOX_CAPTURE.to_owned()),
                        words::add_task(EN),
                        "Plus",
                    ),
                    also: None,
                }
            } else {
                first::FirstOpen {
                    app: "reminders",
                    icon: "Check",
                    hue: "",
                    sentence: home_words::first_open_reminders(EN),
                    action: (
                        first::import("reminders"),
                        home_words::first_open_import_reminders(EN),
                        "Download",
                    ),
                    also: Some((Handler::Open(INBOX_CAPTURE.to_owned()), words::add_task(EN))),
                }
            };
            let card = first::first_open_local(b, card);
            content.push(card);
        }
        content.extend(first::access_off(b, "reminders"));
        let filters = match filter::section(b, self.filters_loaded) {
            Ok(filters) => filters,
            Err(err) => {
                return barred(page, b)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let no_filters = filters.is_none();
        content.extend(filters);

        let mut list_rows: Vec<wire::RoomBlock> = lists
            .iter()
            .map(|reads::TaskListOpen { list: l, open }| {
                let menu = list_menu(&mut b.sel, &format!("list/{}/menu", l.id), &l.id).build();
                blocks::row(
                    &mut b.sel,
                    &format!("list/{}", l.id),
                    &l.title,
                    Handler::Open(format!("reminders/list/{}", l.id)),
                )
                .mark(blocks::glyph_mark(
                    l.icon.as_deref().unwrap_or("List"),
                    centraid_design::list_color_key(&l.id, l.color.as_deref()),
                ))
                .trailing(&open.to_string(), wire::RoomTone::Neutral)
                .menu(menu)
                .swipe(
                    &mut b.sel,
                    &format!("list/{}/swipe", l.id),
                    &shared::trash_move(EN),
                    super::trash::move_question("reminders", &l.id),
                )
                .into_block()
            })
            .collect();
        list_rows.insert(
            0,
            blocks::row(
                &mut b.sel,
                "list/inbox",
                &words::inbox_title(EN),
                Handler::Open("reminders/inbox".to_owned()),
            )
            .mark(blocks::glyph_mark("Inbox", "graphite"))
            .trailing(&counts.inbox.to_string(), wire::RoomTone::Neutral)
            .into_block(),
        );
        list_rows.push(
            blocks::row(
                &mut b.sel,
                "lists/add",
                &words::add_list(EN),
                Handler::Open(NEW_LIST.to_owned()),
            )
            .mark(blocks::glyph_mark("Plus", "app.reminders"))
            .add()
            .into_block(),
        );
        if no_filters {
            list_rows.push(filter::new_row(&mut b.sel));
        }
        let mut list_section =
            blocks::section(&mut b.sel, "section/my-lists", &words::section_my_lists(EN))
                .style(wire::RoomSectionStyle::Eyebrow)
                .blocks(list_rows);
        if lists_more {
            list_section = list_section.next_page(&mut b.sel, "lists/more");
        }
        content.push(list_section.into_block());
        if counts.done {
            content.push(super::reminders_smart::completed_row(&mut b.sel, EN));
        }

        let every = view::load(b.door, view::EVERY_LIST, false);
        let funnel = view::funnel(&mut b.sel, every, view::EVERY_LIST);
        let mut home = page.filter(&mut b.sel, funnel, Vec::new(), b.ui);
        home = view_chip(home, &mut b.sel, every, false).key(
            &mut b.sel,
            "key/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::add_task(EN),
            Handler::Open(INBOX_CAPTURE.to_owned()),
        );
        barred(home, b).ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "tab:tab/reminders" || store_view(e.door, view::EVERY_LIST, false, tag) {
            return Outcome::default();
        }
        if tag == "next:section/my-lists" {
            self.lists_loaded = self.lists_loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag == "next:section/filters" {
            self.filters_loaded = self.filters_loaded.saturating_add(50);
            return Outcome::default();
        }
        bar_on(tag).unwrap_or_default()
    }
}

/// One smart list as its own page (`Today.dc.html`): Today in its groups, the others as one list.
struct SmartListPage {
    picked_list: Option<String>,
    smart: String,
    loaded: usize,
    capturing: bool,
    from_calendar: bool,
}

/// Today as Calendar opens it (`CalendarReminders.dc.html`): the same groups, a back key to
/// Calendar and no capture row.
pub(super) const CALENDAR_TODAY: &str = "calendar/reminders";

pub(super) fn calendar_today() -> Box<dyn RoomScreen> {
    Box::new(SmartListPage {
        smart: "today".to_owned(),
        loaded: 50,
        capturing: false,
        picked_list: None,
        from_calendar: true,
    })
}

impl SmartListPage {
    /// Where a reminder added on this list lands; Completed adds none.
    fn landing(&self) -> Option<Landing<'static>> {
        if self.from_calendar {
            return None;
        }
        match self.smart.as_str() {
            "completed" => None,
            "starred" => Some(Landing::Starred),
            "all" => Some(Landing::Inbox),
            _ => Some(Landing::Today),
        }
    }
}

impl RoomScreen for SmartListPage {
    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.picked_list = Some(answer.to_owned());
    }

    fn key(&self) -> String {
        if self.from_calendar {
            return CALENDAR_TODAY.to_owned();
        }
        format!("{}{}", super::reminders_smart::SMART_PREFIX, self.smart)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let smart = self.smart.clone();
        let today = b.door.today();
        let title = super::reminders_smart::label(EN, &smart);
        let back = if self.from_calendar {
            crate::strings::calendar::app_title(EN)
        } else {
            words::app_title(EN)
        };
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .back(&mut b.sel, &back);
        if searching(b) {
            return found(b, page);
        }
        let today_view = (smart == "today").then(|| view::load(b.door, TODAY_VIEW, true));
        let tasks_result: Result<(Vec<reads::TaskSummary>, bool), super::door::Refused> =
            match smart.as_str() {
                "completed" => b
                    .selectable(&reads::COMPLETED, &Args::new(), self.loaded, task_pick)
                    .map(|a| (a.rows, a.next.is_some())),
                "starred" => b
                    .selectable(&reads::STARRED, &Args::new(), self.loaded, task_pick)
                    .map(|a| (a.rows, a.next.is_some())),
                "scheduled" => b
                    .selectable(&reads::OPEN_BY_DUE, &Args::new(), self.loaded, task_pick)
                    .map(|a| (a.rows, a.next.is_some())),
                "all" => b
                    .selectable(&reads::OPEN_BY_DUE, &Args::new(), self.loaded, task_pick)
                    .and_then(|a| {
                        let more_due = a.next.is_some();
                        let mut rows = a.rows;
                        let undated = b.selectable(
                            &reads::OPEN_UNDATED,
                            &Args::new(),
                            self.loaded,
                            task_pick,
                        )?;
                        rows.extend(undated.rows);
                        Ok((rows, more_due || undated.next.is_some()))
                    }),
                _ => today_filtered(
                    b,
                    &today,
                    self.loaded,
                    today_view.is_some_and(|view| view.starred),
                ),
            };

        let (tasks, tasks_more) = match tasks_result {
            Ok(rows) => rows,
            Err(err) => {
                return page
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut filtered: Vec<_> = tasks.iter().collect();
        let selecting = b.ui.selecting();
        let mut content = Vec::new();
        let mut subtitle = String::new();
        let mut funnel = None;
        let mut today_shown = None;
        let (done_today, more_done) = if let Some(view) = today_view {
            match done_today(b, &today, self.loaded, view) {
                Ok(done) => done,
                Err(err) => {
                    return page
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        } else {
            (Vec::new(), false)
        };
        if filtered.is_empty() && !tasks_more && done_today.is_empty() && !self.capturing {
            let body = match smart.as_str() {
                "completed" => words::empty_completed_body(EN),
                "starred" => words::empty_starred_body(EN),
                _ => words::empty_body(EN),
            };
            content.push(blocks::empty(
                glyph("Check", ""),
                &body,
                self.landing().map(|_| {
                    blocks::action(
                        &mut b.sel,
                        "empty/add-task",
                        &words::add_task(EN),
                        "Plus",
                        Handler::Tag(CAPTURE_OPEN.to_owned()),
                    )
                }),
            ));
        } else if let Some(today_view) = today_view {
            let lists: BTreeMap<String, String> = b
                .all(&reads::LISTS, &Args::new())
                .map(|lists| {
                    lists
                        .into_iter()
                        .map(|list| (list.id, list.title))
                        .collect()
                })
                .unwrap_or_default();
            let matches =
                |task: &&reads::TaskSummary| !today_view.starred || task.starred_at.is_some();
            filtered.retain(matches);
            let open_count = filtered.len() as u64;
            let done_count = done_today.iter().filter(matches).count() as u64;
            let more = tasks_more || (today_view.completed && more_done);
            view::sort(b.door, &mut filtered, today_view.sort);
            if today_view.completed {
                filtered.extend(done_today.iter().filter(matches));
            }
            let marks = marks_of(b, &filtered);
            b.know_alerts(filtered.iter().map(|task| task.id.clone()));
            let mut groups: [Vec<wire::RoomBlock>; 5] = Default::default();
            for task in &filtered {
                let (day, time) =
                    due_parts(b.door, task.due.as_deref(), task.due_timing.as_deref());
                let day = day
                    .or_else(|| task.scheduled_on.clone())
                    .unwrap_or_default();
                let group = if !day.is_empty() && day < today && task.status != "done" {
                    4
                } else {
                    super::reminders_smart::part_of(&time)
                };
                let list = task
                    .parent_id
                    .as_deref()
                    .and_then(|parent| lists.get(parent))
                    .map(String::as_str);
                let row = task_row_full(
                    &mut b.sel,
                    task,
                    &today,
                    "task",
                    (selecting, b.ui.is_picked(&task.id)),
                    true,
                    RowExtra {
                        list,
                        marks: marks.get(&task.id).map_or(&[], Vec::as_slice),
                        ..RowExtra::new(b.door)
                    },
                );
                groups[group].push(row);
            }
            let mut parts = vec![civil::long(EN, &today, &today)];
            if open_count > 0 || !more {
                parts.push(if tasks_more {
                    words::more_to_do(EN, open_count)
                } else {
                    words::to_do(EN, open_count)
                });
            }
            if done_count > 0 {
                parts.push(if more_done {
                    words::more_done(EN, done_count)
                } else {
                    words::done_count(EN, done_count)
                });
            }
            subtitle = parts.join(" · ");
            let [head, morning, afternoon, tonight, overdue] = groups;
            if !overdue.is_empty() {
                let count = super::link_picker::counted(overdue.len(), tasks_more);
                let mut section =
                    blocks::section(&mut b.sel, "section/overdue", &words::section_overdue(EN))
                        .count_label(&count)
                        .tone(wire::RoomTone::Alert);
                if !self.from_calendar {
                    let catch_up = blocks::action(
                        &mut b.sel,
                        "overdue/catch-up",
                        &words::catch_up(EN),
                        "",
                        Handler::Open(CATCH_UP.to_owned()),
                    );
                    section = section.trailing(catch_up);
                }
                content.push(section.blocks(overdue).into_block());
            }
            for (part, rows) in [(0, head), (1, morning), (2, afternoon), (3, tonight)] {
                if rows.is_empty() {
                    continue;
                }
                let count = super::link_picker::counted(rows.len(), more);
                content.push(
                    blocks::section(
                        &mut b.sel,
                        &format!("section/part-{part}"),
                        &super::reminders_smart::part_heading(EN, part),
                    )
                    .count_label(&count)
                    .blocks(rows)
                    .into_block(),
                );
            }
            if !self.capturing && !self.from_calendar {
                let row = new_row(&mut b.sel, "today/new", CAPTURE_OPEN);
                join(b, &mut content, row);
            }
            if more && !self.capturing {
                if let Some(wire::room_block::Kind::Section(section)) =
                    content.last_mut().and_then(|block| block.kind.as_mut())
                {
                    section.next_page_selector_id = b.sel.next_page("tasks/more", "section/tasks");
                } else {
                    content.push(
                        blocks::section(&mut b.sel, "section/tasks", "")
                            .next_page(&mut b.sel, "tasks/more")
                            .into_block(),
                    );
                }
            }
            funnel = Some(view::funnel(&mut b.sel, today_view, TODAY_VIEW));
            today_shown = Some(today_view);
        } else {
            b.know_alerts(filtered.iter().map(|task| task.id.clone()));
            let rows: Vec<wire::RoomBlock> = filtered
                .iter()
                .map(|t| {
                    task_row(
                        &mut b.sel,
                        b.door,
                        t,
                        &today,
                        "task",
                        selecting,
                        b.ui.is_picked(&t.id),
                    )
                })
                .collect();
            let mut section = blocks::section(&mut b.sel, "section/tasks", "").blocks(rows);
            if tasks_more && !self.capturing {
                section = section.next_page(&mut b.sel, "tasks/more");
            } else if self.landing().is_some() && !self.capturing {
                section = section.block(new_row(&mut b.sel, "tasks/new", CAPTURE_OPEN));
            }
            content.push(section.into_block());
        }

        b.list(filtered.iter().map(|task| task.id.clone()));
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && b.off_page_starred()
            && filtered
                .iter()
                .filter(|task| picked.contains(&task.id))
                .all(|task| task.starred_at.is_some());

        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let mut page = page.subtitle(&subtitle);
        if self.from_calendar {
            return page
                .selection(&mut b.sel, b.ui, &selected_count, selection)
                .ready(content)
                .build();
        }
        if let Some(funnel) = funnel {
            page = funnel_key(page, b, funnel, self.capturing);
            if let Some(shown) = today_shown {
                page = view_chip(page, &mut b.sel, shown, true);
            }
        } else if !filtered.is_empty() && !self.capturing {
            let only = view::select_only(&mut b.sel);
            page = page.filter_select(&mut b.sel, only, Vec::new(), b.ui);
        }
        if self.capturing
            && let Some(landing) = self.landing()
        {
            let (row, keys) = capture_row(b, landing, self.picked_list.take());
            place_capture(b, &mut content, row);
            content.extend(keys);
        }
        if self.landing().is_some() {
            page = capture_key(page, &mut b.sel, self.capturing);
        }
        if !self.capturing {
            page = barred(page, b);
        }
        page.selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn unsaved(&self, ui: &super::ui::Ui) -> bool {
        self.capturing && staged::has_words(ui)
    }

    fn discarded(&mut self, door: &dyn Door) {
        staged::discard(door);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if self.smart == "today" && store_view(e.door, TODAY_VIEW, true, tag) {
            return Outcome::default();
        }
        if let Some(landing) = self.landing()
            && let Some(outcome) = capture_on(&mut self.capturing, e, tag, input, landing)
        {
            return outcome;
        }
        if tag == "next:section/tasks" {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        bar_on(tag).unwrap_or_default()
    }
}

/// Root's + opens the Inbox with its inline row already open.
const INBOX_CAPTURE: &str = "reminders/inbox/new";
pub(super) const PICK_NEW_LIST: &str = "reminders/lists/pick-new";

struct InboxList {
    picked_list: Option<String>,
    loaded: usize,
    capturing: bool,
    opened_capturing: bool,
}

impl InboxList {
    fn new(capturing: bool) -> Self {
        Self {
            loaded: 50,
            capturing,
            opened_capturing: capturing,
            picked_list: None,
        }
    }
}

impl RoomScreen for InboxList {
    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.picked_list = Some(answer.to_owned());
    }

    fn key(&self) -> String {
        if self.opened_capturing {
            INBOX_CAPTURE.to_owned()
        } else {
            "reminders/inbox".to_owned()
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::inbox_title(EN))
            .back(&mut b.sel, &words::app_title(EN));
        if searching(b) {
            return found(b, page);
        }
        let answer = match b.selectable(&reads::INBOX, &Args::new(), self.loaded, task_pick) {
            Ok(answer) => answer,
            Err(_) => {
                return page
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        let today = b.door.today();
        b.list(answer.rows.iter().map(|task| task.id.clone()));
        b.know_alerts(answer.rows.iter().map(|task| task.id.clone()));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && b.off_page_starred()
            && answer
                .rows
                .iter()
                .filter(|task| picked.contains(&task.id))
                .all(|task| task.starred_at.is_some());
        let rows: Vec<wire::RoomBlock> = answer
            .rows
            .iter()
            .map(|task| {
                task_row(
                    &mut b.sel,
                    b.door,
                    task,
                    &today,
                    "inbox-task",
                    selecting,
                    b.ui.is_picked(&task.id),
                )
            })
            .collect();
        let mut content = Vec::new();
        if rows.is_empty() && !self.capturing {
            content.push(blocks::empty(
                glyph("Inbox", ""),
                &words::empty_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "inbox/add-task",
                    &words::add_task(EN),
                    "Plus",
                    Handler::Tag(CAPTURE_OPEN.to_owned()),
                )),
            ));
        } else if !rows.is_empty() {
            let mut section = blocks::section(&mut b.sel, "section/inbox", "").blocks(rows);
            if answer.next.is_some() && !self.capturing {
                section = section.next_page(&mut b.sel, "inbox/more");
            } else if !self.capturing {
                section = section.block(new_row(&mut b.sel, "inbox/new", CAPTURE_OPEN));
            }
            content.push(section.into_block());
        }
        if self.capturing {
            // The root + opens this row directly, without a capture:open event.
            if self.opened_capturing && b.ui.fields.get(QUICK).is_none() {
                staged::restore(b.door, b.ui);
            }
            let (row, keys) = capture_row(b, Landing::Inbox, self.picked_list.take());
            place_capture(b, &mut content, row);
            content.extend(keys);
        }
        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let mut page = page;
        if !answer.rows.is_empty() && !self.capturing {
            let only = view::select_only(&mut b.sel);
            page = page.filter_select(&mut b.sel, only, Vec::new(), b.ui);
        }
        page = capture_key(page, &mut b.sel, self.capturing);
        if !self.capturing {
            page = barred(page, b);
        }
        page.selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn unsaved(&self, ui: &super::ui::Ui) -> bool {
        self.capturing && staged::has_words(ui)
    }

    fn discarded(&mut self, door: &dyn Door) {
        staged::discard(door);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = capture_on(&mut self.capturing, e, tag, input, Landing::Inbox) {
            return outcome;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        bar_on(tag).unwrap_or_default()
    }
}

struct TaskListDetail {
    picked_list: Option<String>,
    id: String,
    loaded: usize,
    done_ids: Vec<String>,
    /// The open rows as last drawn, so a drag knows its neighbours.
    order: Vec<(String, f64)>,
    capturing: bool,
    /// The section the inline row adds to; the list itself when `None`.
    section: Option<String>,
}

impl TaskListDetail {
    fn new(id: String) -> Self {
        Self {
            id,
            loaded: 50,
            done_ids: Vec::new(),
            order: Vec::new(),
            capturing: false,
            picked_list: None,
            section: None,
        }
    }
}

pub(super) const CAPTURE_OPEN: &str = "capture:open";
const CAPTURE_SECTION: &str = "capture:section:";
const CAPTURE_DONE: &str = "capture:done";
const CAPTURE_ADD: &str = "capture:add";
const CAPTURE_INFO: &str = "capture:info";

/// Where a reminder written in the inline row lands.
#[derive(Clone, Copy)]
pub(super) enum Landing<'a> {
    Inbox,
    Under(&'a str),
    Subtask(&'a str),
    Section(&'a str, &'a str),
    Today,
    Starred,
    /// A filter's page: whatever the filter leaves one answer to.
    Filter(&'a Fits),
}

impl<'a> Landing<'a> {
    pub(super) fn starred(self) -> bool {
        matches!(
            self,
            Self::Starred | Self::Filter(Fits { starred: true, .. })
        )
    }

    pub(super) fn today(self) -> bool {
        matches!(self, Self::Today | Self::Filter(Fits { today: true, .. }))
    }

    /// The list or reminder it goes under when no other is picked.
    pub(super) fn parent(self) -> Option<&'a str> {
        match self {
            Self::Under(id) | Self::Subtask(id) | Self::Section(id, _) => Some(id),
            Self::Filter(fits) => fits.list.as_deref(),
            _ => None,
        }
    }
}

/// The row + opens at the end of a list (owner, 2026-12-04): Return adds it and opens the next,
/// (i) opens it in full, and a trailing day, time or repeat is shown before it is added. Answers the
/// row, then what stands under the page's cards.
pub(super) fn capture_row(
    b: &mut Build<'_>,
    landing: Landing<'_>,
    picked_list: Option<String>,
) -> (wire::RoomBlock, Vec<wire::RoomBlock>) {
    if let Some(id) = picked_list {
        staged::select_list(b, &id);
    }
    b.ui.fields.takes_mentions(QUICK);
    let line_typed = b.ui.fields.value(QUICK).unwrap_or("").to_owned();
    let hash = staged::hash_query(&line_typed)
        .map(|query| super::mention::tag_sheet(b, query, staged::HASH_PICK, &[], None));
    let sheet = super::mention::field_sheet(b, QUICK).or(hash);
    let mut field = form::text(
        &mut b.sel,
        &mut b.ui.fields,
        QUICK,
        "",
        wire::RoomTextKind::Line,
        "",
        MAX_TEXT,
    )
    .hint(&words::add_task(EN))
    .preview(blocks::glyph("CheckCircle", "slate"))
    .focused()
    .mentions(sheet)
    .on_return(
        &mut b.sel,
        "capture/return",
        Handler::Tag(CAPTURE_ADD.to_owned()),
    )
    .info_key(
        &mut b.sel,
        "capture/info",
        &words::capture_details(EN),
        Handler::Tag(CAPTURE_INFO.to_owned()),
    );
    let title = staged::without_marks(&line_typed);
    let read = typed::read_when(&title, &b.door.now_local(), &staged::kept(b.ui));
    let (keys, staged::Preview { due, line }) = staged::keys(b, &read, landing);
    if let Some(line) = line {
        field = field.note(&line);
    }
    let on_typed_day = due.as_deref().and_then(|due| due.get(..10)) == read.date.as_deref();
    let at_typed_time = due.as_deref().and_then(|due| due.get(11..16)) == read.time.as_deref();
    field = typed::mark(b, field, &line_typed, &read, |kind| match kind {
        typed::Kind::Day => on_typed_day,
        typed::Kind::Time => at_typed_time,
        typed::Kind::Repeat => true,
    });
    let mut fields = vec![field.build()];
    fields.extend(staged::fields(b));
    let row = form::form(fields, Vec::new(), Save::None);
    let hint = read.rule.is_some().then(typed::hint);
    (row, hint.into_iter().chain([keys]).collect())
}

/// Selecting would take the words being typed off the page.
fn drop_select(blocks: &mut [wire::RoomBlock]) {
    use wire::room_block::Kind;
    for block in blocks {
        match block.kind.as_mut() {
            Some(Kind::Section(section)) => drop_select(&mut section.blocks),
            Some(Kind::Row(row)) => {
                for section in row.menu.iter_mut().flat_map(|menu| &mut menu.sections) {
                    section
                        .items
                        .retain(|item| !item.selector_id.ends_with("/menu/select"));
                }
            }
            _ => {}
        }
    }
}

pub(super) fn place_capture(
    b: &mut Build<'_>,
    content: &mut Vec<wire::RoomBlock>,
    row: wire::RoomBlock,
) {
    drop_select(content);
    join(b, content, row);
}

/// The row joins the page's last card as its last row, unless that card is what is overdue; else it
/// stands in a card of its own.
fn join(b: &mut Build<'_>, content: &mut Vec<wire::RoomBlock>, row: wire::RoomBlock) {
    use wire::room_block::Kind;
    if let Some(Kind::Section(section)) = content.last_mut().and_then(|block| block.kind.as_mut())
        && !section.blocks.is_empty()
        && section.selector_id != "section/overdue"
        && section
            .blocks
            .iter()
            .all(|block| matches!(block.kind, Some(Kind::Row(_))))
    {
        section.blocks.push(row);
        return;
    }
    content.push(
        blocks::section(&mut b.sel, "section/capture", "")
            .block(row)
            .into_block(),
    );
}

/// The header's + while no row is open, and Done while one is.
pub(super) fn capture_key(page: frame::Frame, sel: &mut Sel, open: bool) -> frame::Frame {
    if open {
        page.key(
            sel,
            "key/done",
            wire::RoomKeyRole::Add,
            "Check",
            &words::quick_add_done(EN),
            Handler::Tag(CAPTURE_DONE.to_owned()),
        )
    } else {
        page.key(
            sel,
            "key/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::add_task(EN),
            Handler::Tag(CAPTURE_OPEN.to_owned()),
        )
    }
}

/// Answers the inline row's own tags, and keeps what is written in it until it is added.
pub(super) fn capture_on(
    open: &mut bool,
    e: &mut Event<'_>,
    tag: &str,
    input: &Input,
    landing: Landing<'_>,
) -> Option<Outcome> {
    if tag == CAPTURE_OPEN {
        staged::restore(e.door, e.ui);
    }
    let answered = capture_answer(open, e, tag, input, landing);
    if answered.is_some() || staged::writes(tag) {
        staged::keep(e.door, e.ui);
    }
    answered
}

/// Answers the inline row's own tags; `None` for any other tag.
fn capture_answer(
    open: &mut bool,
    e: &mut Event<'_>,
    tag: &str,
    input: &Input,
    landing: Landing<'_>,
) -> Option<Outcome> {
    if let Some(outcome) = staged::on(e, tag, input)
        .or_else(|| staged::pick_hash(e, tag))
        .or_else(|| staged::photo_picked(e, tag, input))
    {
        return Some(outcome);
    }
    if super::mention::pick(&mut e.ui.fields, QUICK, tag).is_some() {
        staged::link_picked(e, tag);
        return Some(Outcome::default());
    }
    let confirmed = tag.strip_prefix("capture:past:");
    let tag = confirmed.unwrap_or(tag);
    let added = |e: &mut Event<'_>| capture_add(e, landing, tag, confirmed.is_some());
    match tag {
        CAPTURE_OPEN => {
            *open = true;
            Some(Outcome::default())
        }
        CAPTURE_DONE => {
            let outcome = added(e).1;
            *open = matches!(outcome.nav, Nav::Sure(_))
                || outcome.status.as_ref().is_some_and(|status| status.refused);
            Some(outcome)
        }
        CAPTURE_ADD => {
            let (id, outcome) = added(e);
            if id.is_none() && outcome.status.is_none() && outcome.nav == Nav::Stay {
                *open = false;
            }
            Some(outcome)
        }
        CAPTURE_INFO => {
            let (id, outcome) = added(e);
            Some(match id {
                Some(id) => {
                    *open = false;
                    Outcome {
                        nav: super::screen::Nav::Push(format!("reminders/task/{id}")),
                        ..outcome
                    }
                }
                None => outcome,
            })
        }
        _ => None,
    }
}

fn added_message(title: &str) -> String {
    fill(&words::status_task_created(EN), &[("title", title)])
}

fn capture_add(
    e: &mut Event<'_>,
    landing: Landing<'_>,
    tag: &str,
    confirmed: bool,
) -> (Option<String>, Outcome) {
    let raw = e.ui.fields.value(QUICK).unwrap_or("").to_owned();
    let (typed, mut tags) = staged::split_tags(&raw);
    let typed = typed.replace("[[", "").replace("]]", "");
    if typed.is_empty() {
        return (None, Outcome::default());
    }
    if let Landing::Filter(Fits { tag: Some(tag), .. }) = landing
        && !tags.contains(tag)
    {
        tags.push(tag.clone());
    }
    let read = typed::read_when(&typed, &e.door.now_local(), &staged::kept(e.ui));
    let mut input = json!({ "title": read.words });
    if let Some(rule) = &read.rule {
        input["rule"] = json!(rule);
    }
    if let Some(parent) = landing.parent() {
        input["parent_id"] = json!(parent);
    }
    staged::into_add(e, &mut input, &read, &tags, landing);
    if let Landing::Section(parent, section) = landing
        && input["parent_id"] == json!(parent)
    {
        input["section_id"] = json!(section);
    }
    let alert = input["due"].as_str().filter(|due| due.len() > 10);
    if !confirmed
        && let Some(due) = alert
        && let Some(question) = past_alert(e.door, due, 0, || format!("capture:past:{tag}"))
    {
        return (None, question);
    }
    let has_alert = alert.is_some();
    let title = input["title"].as_str().unwrap_or(&typed).to_owned();
    let done = match e.door.act(&Act::new("task.add", input)) {
        Ok(done) => done,
        Err(error) => return (None, Outcome::refuse(&error.0)),
    };
    let id = done
        .output
        .as_ref()
        .and_then(|out| out["id"].as_str())
        .unwrap_or_default()
        .to_owned();
    staged::clear(e);
    if has_alert {
        e.door.want_alerts();
    }
    (Some(id), Outcome::done(&added_message(&title), done.undo))
}

impl RoomScreen for TaskListDetail {
    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.picked_list = Some(answer.to_owned());
    }

    fn key(&self) -> String {
        format!("reminders/list/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page =
            room(wire::RoomKind::PushedPage, &self.key()).back(&mut b.sel, &words::app_title(EN));
        let list = match b.run(&reads::LIST_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(l) => l,
                None => {
                    return page
                        .title(&words::app_title(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                }
            },
            Err(err) => {
                return page
                    .title(&words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let frame = page.title(&list.title);
        if searching(b) {
            return found(b, frame);
        }
        let list_args = Args::new().text("list_id", &self.id);
        let limit = self.loaded.max(50);
        let shown = view::load(b.door, &self.id, false);
        let read = (|| {
            let page =
                b.selectable_when(&reads::IN_LIST, &list_args, limit, task_pick, |task| {
                    !shown.starred || task.starred_at.is_some()
                })?;
            let sections = b.all(&reads::SECTIONS, &list_args)?;
            let parents: Vec<_> = page.rows.iter().map(|task| task.id.clone()).collect();
            let mut subtasks = Vec::new();
            for batch in parents.chunks(cards::BATCH) {
                subtasks.extend(b.all(&reads::LIST_SUBTASKS, &cards::args(batch))?);
            }
            let done_count = b
                .run(&reads::LIST_DONE_COUNT, &list_args)?
                .rows
                .first()
                .copied()
                .unwrap_or_default();
            let done = if done_count > 0 && shown.completed {
                b.selectable(&reads::IN_LIST_DONE, &list_args, limit, task_pick)?
                    .rows
            } else if done_count > 0 {
                b.reload(&reads::IN_LIST_DONE, &list_args, limit)?.rows
            } else {
                Vec::new()
            };
            Ok::<_, super::door::Refused>((page, sections, subtasks, done_count, done))
        })();
        let (page, sections, subtasks, done_count, done) = match read {
            Ok(read) => read,
            Err(err) => {
                return frame
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let more_tasks = page.next.is_some();
        let tasks = page.rows;
        let starred_only = shown.starred;
        self.done_ids = done.iter().map(|task| task.id.clone()).collect();
        let today = b.door.today();
        let mut open: Vec<&reads::TaskSummary> = tasks
            .iter()
            .filter(|task| !starred_only || task.starred_at.is_some())
            .collect();
        view::sort(b.door, &mut open, shown.sort);
        self.order = open
            .iter()
            .map(|task| (task.id.clone(), task.position))
            .collect();
        let mut children: BTreeMap<&str, Vec<&reads::TaskSummary>> = BTreeMap::new();
        for sub in &subtasks {
            if let Some(parent) = sub.parent_id.as_deref() {
                children.entry(parent).or_default().push(sub);
            }
        }
        for subs in children.values_mut() {
            subs.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        }
        let drawn_done: Vec<&reads::TaskSummary> = if shown.completed {
            done.iter().collect()
        } else {
            Vec::new()
        };
        let visible_child = |sub: &&reads::TaskSummary| sub.status != "done" || shown.completed;
        let listed: Vec<_> = open
            .iter()
            .copied()
            .flat_map(|task| {
                let subs = children
                    .get(task.id.as_str())
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(visible_child);
                std::iter::once(task).chain(subs)
            })
            .chain(drawn_done.iter().copied())
            .collect();
        b.list(listed.iter().map(|task| task.id.clone()));
        b.know_alerts(listed.iter().map(|task| task.id.clone()));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && b.off_page_starred()
            && listed
                .iter()
                .filter(|task| b.ui.is_picked(&task.id))
                .all(|task| task.starred_at.is_some());

        let door = b.door;
        let draw = |sel: &mut Sel, ui: &super::ui::Ui, task: &reads::TaskSummary| {
            let subs = children.get(task.id.as_str());
            let mut rows = vec![task_row_full(
                sel,
                task,
                &today,
                "list-task",
                (selecting, ui.is_picked(&task.id)),
                false,
                RowExtra {
                    subtasks: subs.map_or(0, Vec::len),
                    movable: shown.sort == view::Sort::Manual && !selecting,
                    sections: &sections,
                    ..RowExtra::new(door)
                },
            )];
            for sub in subs.into_iter().flatten().copied().filter(visible_child) {
                rows.push(task_row_full(
                    sel,
                    sub,
                    &today,
                    "list-sub",
                    (selecting, ui.is_picked(&sub.id)),
                    false,
                    RowExtra {
                        indent: true,
                        ..RowExtra::new(door)
                    },
                ));
            }
            rows
        };

        let known: std::collections::BTreeSet<&str> =
            sections.iter().map(|section| section.id.as_str()).collect();
        let mut content = Vec::new();
        let mut capture = self
            .capturing
            .then(|| capture_row(b, Landing::Under(&self.id), self.picked_list.take()));
        let into = self
            .section
            .as_deref()
            .filter(|section| known.contains(section));
        let mut loose: Vec<wire::RoomBlock> = open
            .iter()
            .filter(|task| {
                task.section_id
                    .as_deref()
                    .is_none_or(|id| !known.contains(id))
            })
            .flat_map(|task| draw(&mut b.sel, b.ui, task))
            .collect();
        if open.is_empty() && sections.is_empty() && done_count == 0 && !self.capturing {
            let add = blocks::action(
                &mut b.sel,
                "list/new",
                &words::add_task(EN),
                "Plus",
                Handler::Tag(CAPTURE_OPEN.to_owned()),
            );
            content.push(blocks::empty(
                glyph("List", ""),
                &words::empty_list(EN),
                Some(add),
            ));
        } else if let Some((row, _)) = capture.as_mut().filter(|_| into.is_none()) {
            loose.push(std::mem::take(row));
        } else if !self.capturing && !more_tasks {
            loose.push(new_row(&mut b.sel, "list/new", CAPTURE_OPEN));
        }
        if !loose.is_empty() || more_tasks {
            let mut section = blocks::section(&mut b.sel, "section/list-tasks", "").blocks(loose);
            if more_tasks && !self.capturing {
                section = section.next_page(&mut b.sel, "list-tasks/more");
            }
            content.push(section.into_block());
        }
        for heading in &sections {
            let mut rows: Vec<wire::RoomBlock> = open
                .iter()
                .filter(|task| task.section_id.as_deref() == Some(heading.id.as_str()))
                .flat_map(|task| draw(&mut b.sel, b.ui, task))
                .collect();
            if let Some((row, _)) = capture
                .as_mut()
                .filter(|_| into == Some(heading.id.as_str()))
            {
                rows.push(std::mem::take(row));
            } else if !self.capturing {
                rows.push(new_row(
                    &mut b.sel,
                    &format!("section/s/{}/new", heading.id),
                    &format!("{CAPTURE_SECTION}{}", heading.id),
                ));
            }
            let menu = section_menu(&mut b.sel, &self.id, heading);
            content.push(
                blocks::section(
                    &mut b.sel,
                    &format!("section/s/{}", heading.id),
                    &heading.title,
                )
                .menu(menu)
                .blocks(rows)
                .into_block(),
            );
        }
        if let Some((_, keys)) = capture {
            drop_select(&mut content);
            content.extend(keys);
        }
        if done_count > 0 {
            let rows: Vec<wire::RoomBlock> = drawn_done
                .iter()
                .map(|task| {
                    task_row(
                        &mut b.sel,
                        b.door,
                        task,
                        &today,
                        "list-done",
                        selecting,
                        b.ui.is_picked(&task.id),
                    )
                })
                .collect();
            let menu = completed_menu(&mut b.sel, shown.completed);
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/completed",
                    &words::completed_count(EN, done_count.unsigned_abs()),
                )
                .menu(menu)
                .blocks(rows)
                .into_block(),
            );
        }

        let menu = list_menu(&mut b.sel, "list/menu", &self.id).build();
        let funnel = view::funnel(&mut b.sel, shown, &self.id);

        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let open = b
            .run(
                &reads::LIST_OPEN_COUNT,
                &Args::new().text("list_id", &self.id),
            )
            .ok()
            .and_then(|count| u64::try_from(*count.rows.first()?).ok())
            .filter(|count| *count > 0)
            .map(|count| words::to_do(EN, count));
        let mut page = frame.subtitle(&open.unwrap_or_default());
        page = funnel_key(page, b, funnel, self.capturing);
        page = view_chip(page, &mut b.sel, shown, false);
        page = capture_key(page, &mut b.sel, self.capturing);
        if !self.capturing {
            page = page.menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu);
            page = barred(page, b);
        }
        page.selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn unsaved(&self, ui: &super::ui::Ui) -> bool {
        self.capturing && staged::has_words(ui)
    }

    fn discarded(&mut self, door: &dyn Door) {
        staged::discard(door);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if store_view(e.door, &self.id, false, tag) {
            return Outcome::default();
        }
        if let (Some(id), Input::Option(before)) = (tag.strip_prefix("move:"), input) {
            return move_task(e, &self.order, id, before);
        }
        let id = self.id.clone();
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&id), tag) {
            return outcome;
        }
        let tag = match tag.strip_prefix(CAPTURE_SECTION) {
            Some(section) => {
                self.section = Some(section.to_owned());
                CAPTURE_OPEN
            }
            None => {
                if tag == CAPTURE_OPEN {
                    self.section = None;
                }
                tag
            }
        };
        let landing = match self.section.as_deref() {
            Some(section) => Landing::Section(&id, section),
            None => Landing::Under(&id),
        };
        if let Some(outcome) = capture_on(&mut self.capturing, e, tag, input, landing) {
            return outcome;
        }
        match tag {
            "completed:clear" if !self.done_ids.is_empty() => {
                match e
                    .door
                    .act(&Act::new("entity.trash", json!({ "ids": self.done_ids })))
                {
                    Ok(done) => Outcome {
                        status: Some(super::screen::Status {
                            sentence: done.sentence,
                            undo: done.undo,
                            refused: false,
                            seq: 0,
                        }),
                        ..Outcome::default()
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ if tag.starts_with("next:") => {
                self.loaded = self.loaded.saturating_add(50);
                Outcome::default()
            }
            _ => bar_on(tag).unwrap_or_default(),
        }
    }
}

fn section_menu(sel: &mut Sel, list: &str, heading: &reads::SectionRow) -> wire::RoomMenu {
    let at = format!("section/s/{}", heading.id);
    let rename = blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{at}/rename"),
            &crate::strings::naming::rename(EN),
            Handler::Open(format!("reminders/list/{list}/sections/{}", heading.id)),
        ),
        "Pencil",
    );
    let mut remove = blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{at}/remove"),
            &words::section_remove(EN),
            Handler::Act(Act::new(
                "task_list.section_remove",
                json!({ "id": list, "section_id": heading.id }),
            )),
        ),
        "XCircle",
    );
    remove.destructive = true;
    blocks::menu(
        &format!("{at}/menu"),
        vec![blocks::menu_section("", vec![rename, remove])],
        sel,
    )
}

fn completed_menu(sel: &mut Sel, shown: bool) -> wire::RoomMenu {
    let show = blocks::iconed_item(
        blocks::menu_item(
            sel,
            "completed/show",
            &if shown {
                words::menu_hide_completed(EN)
            } else {
                words::menu_show_completed(EN)
            },
            Handler::Tag("view:completed".to_owned()),
        ),
        if shown { "EyeOff" } else { "Eye" },
    );
    let clear = blocks::iconed_item(
        blocks::menu_item(
            sel,
            "completed/clear",
            &words::completed_clear(EN),
            Handler::Tag("completed:clear".to_owned()),
        ),
        "XCircle",
    );
    blocks::menu(
        "completed/menu",
        vec![blocks::menu_section("", vec![show, clear])],
        sel,
    )
}

/// "Catch up" from Today's Overdue heading: the overdue reminders, and what to do with all of them.
#[derive(Default)]
struct CatchUp {
    ids: Vec<String>,
    moves: Vec<Act>,
}

const CATCH_UP_MOVE: &str = "catch-up:move";
const CATCH_UP_COMPLETE: &str = "catch-up:all";

/// `task` due today at the time it was due. A repeat that takes its day from its due keeps that day.
fn move_to_today(door: &dyn Door, task: &reads::TaskSummary, today: &str) -> Option<Act> {
    let (due, timing, zone) = (
        task.due.as_deref(),
        task.due_timing.as_deref(),
        task.zone.as_deref(),
    );
    let (_, time) = due_parts(door, due, timing);
    let mut moved = json!({ "id": task.id });
    if time.is_empty() {
        moved["due"] = json!(today);
    } else if timing == Some("zoned") {
        let wall = format!("{today}T{time}");
        moved["due"] = json!(civil::editor_instant(&wall, None, door.time_zone())?);
        moved["zone"] = json!(zone);
    } else {
        moved["due"] = json!(format!("{today}T{time}"));
    }
    if let Some(rule) = task.rule.as_deref().filter(|_| task.anchor != "completion")
        && let Some(kept) = civil::editor_wall(due?, timing?, zone, door.time_zone())
            .and_then(|wall| own_day(rule, wall.get(..10)?))
    {
        moved["rule"] = json!(kept);
    }
    Some(Act::new("task.edit", moved))
}

/// `rule` with the day it takes from its due written into it; `None` when it names its day itself.
fn own_day(rule: &str, due_day: &str) -> Option<String> {
    use centraid_vault::time::rrule::{DayRule, Freq, inspect};
    let mut rule = inspect(rule).ok()?;
    let named = !(rule.by_day.is_empty()
        && rule.by_month_day.is_empty()
        && rule.by_year_day.is_empty()
        && rule.by_week_no.is_empty());
    let (month, day) = (
        due_day.get(5..7)?.parse::<i64>().ok()?,
        due_day.get(8..10)?.parse::<i64>().ok()?,
    );
    match rule.freq {
        _ if named => return None,
        Freq::Weekly => {
            let weekday = civil::iso_weekday_of(due_day)? % 7;
            rule.by_day = vec![DayRule {
                ordinal: None,
                day: u8::try_from(weekday).ok()?,
            }];
        }
        Freq::Monthly => rule.by_month_day = vec![day],
        Freq::Yearly => {
            if rule.by_month.is_empty() {
                rule.by_month = vec![month];
            }
            rule.by_month_day = vec![day];
        }
        _ => return None,
    }
    Some(rule.to_canonical())
}

impl RoomScreen for CatchUp {
    fn key(&self) -> String {
        CATCH_UP.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, CATCH_UP)
            .title(&words::catch_up(EN))
            .back(&mut b.sel, &words::list_today(EN));
        if searching(b) {
            return found(b, page);
        }
        let today = b.door.today();
        let tasks = match today_tasks(b, &today, 0) {
            Ok((tasks, _)) => tasks,
            Err(err) => {
                return page
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let overdue: Vec<&reads::TaskSummary> = tasks
            .iter()
            .filter(|task| {
                super::calendar::task_local_due(task, b.door)
                    .as_deref()
                    .and_then(|due| due.get(..10))
                    .is_some_and(|day| day < today.as_str())
            })
            .collect();
        self.ids = overdue.iter().map(|task| task.id.clone()).collect();
        b.know_alerts(self.ids.iter().cloned());
        self.moves = overdue
            .iter()
            .filter_map(|task| move_to_today(b.door, task, &today))
            .collect();
        let content = if overdue.is_empty() {
            vec![blocks::empty(
                glyph("Check", ""),
                &words::empty_catch_up(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = overdue
                .iter()
                .map(|task| {
                    task_row_in(
                        &mut b.sel,
                        b.door,
                        task,
                        &today,
                        "task",
                        (false, false),
                        true,
                    )
                })
                .collect();
            let all = [
                (
                    "catch-up/move-today",
                    words::move_all_today(EN),
                    CATCH_UP_MOVE,
                ),
                (
                    "catch-up/complete-all",
                    words::complete_all(EN),
                    CATCH_UP_COMPLETE,
                ),
            ]
            .map(|(id, label, tag)| {
                blocks::action(&mut b.sel, id, &label, "", Handler::Tag(tag.to_owned()))
            });
            vec![
                blocks::action_pills(all.to_vec()),
                blocks::section(&mut b.sel, "section/overdue", &words::section_overdue(EN))
                    .count_label(&overdue.len().to_string())
                    .blocks(rows)
                    .into_block(),
            ]
        };
        barred(page, b).ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let (acts, said): (Vec<Act>, fn(Locale, u64) -> String) = match tag {
            CATCH_UP_MOVE => (self.moves.clone(), words::status_moved_today),
            CATCH_UP_COMPLETE => (
                self.ids
                    .iter()
                    .map(|id| Act::new("task.complete", json!({ "id": id })))
                    .collect(),
                words::status_caught_up,
            ),
            _ => return bar_on(tag).unwrap_or_default(),
        };
        let undo = match e.door.act_together(&acts) {
            Ok(undo) => undo,
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        let count = u64::try_from(acts.len()).unwrap_or(u64::MAX);
        let mut outcome = Outcome::done(&said(EN, count), undo);
        outcome.nav = super::screen::Nav::Pop;
        outcome
    }
}

/// A list's New section (`ListMenu.dc.html`), added last, or a section's new name.
struct SectionForm {
    list_id: String,
    section_id: Option<String>,
    error: Option<String>,
}

impl RoomScreen for SectionForm {
    fn key(&self) -> String {
        let section = self.section_id.as_deref().unwrap_or("new");
        format!("reminders/list/{}/sections/{section}", self.list_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let named = self
            .section_id
            .as_ref()
            .and_then(|id| {
                b.all(
                    &reads::SECTIONS,
                    &Args::new().text("list_id", &self.list_id),
                )
                .ok()?
                .into_iter()
                .find(|section| section.id == *id)
            })
            .map(|section| section.title)
            .unwrap_or_default();
        let mut title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_section_name(EN),
            wire::RoomTextKind::Line,
            &named,
            MAX_TEXT,
        )
        .required();
        if let Some(err) = &self.error {
            title = title.error(err);
        }
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: b
                    .ui
                    .fields
                    .value("title")
                    .is_some_and(|text| text.trim() != named),
                drafted: false,
            },
        );
        let heading = if self.section_id.is_some() {
            words::section_rename(EN)
        } else {
            words::menu_new_section(EN)
        };
        room(wire::RoomKind::Editor, &self.key())
            .title(&heading)
            .ready(vec![form::ready_to_type(
                form::form(vec![title.build()], Vec::new(), Save::Explicit(save)),
                true,
            )])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "form:save" {
            return Outcome::default();
        }
        let heading = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
        if heading.is_empty() {
            self.error = Some(words::error_heading_required(EN));
            return Outcome::default();
        }
        let act = match &self.section_id {
            Some(section) => Act::new(
                "task_list.section_edit",
                json!({ "id": self.list_id, "section_id": section, "title": heading }),
            ),
            None => Act::new(
                "task_list.section_add",
                json!({ "id": self.list_id, "title": heading }),
            ),
        };
        match e.door.act(&act) {
            Ok(done) => {
                let mut outcome = Outcome::done(&done.sentence, done.undo);
                outcome.nav = super::screen::Nav::Pop;
                outcome
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

/// A word the catalogue spells for a locale.
pub(super) type Word = fn(Locale) -> String;

pub(super) fn color_options(selected: &str) -> Vec<wire::RoomOption> {
    ListColor::ALL
        .into_iter()
        .map(|color| {
            let label = match color {
                ListColor::Blue => words::color_blue(EN),
                ListColor::Mustard => words::color_mustard(EN),
                ListColor::Violet => words::color_violet(EN),
                ListColor::Petrol => words::color_petrol(EN),
                ListColor::Indigo => words::color_indigo(EN),
                ListColor::Graphite => words::color_graphite(EN),
                ListColor::Raspberry => words::color_raspberry(EN),
                ListColor::Orchid => words::color_orchid(EN),
            };
            blocks::option(color.as_str(), &label, selected == color.as_str())
        })
        .collect()
}

/// The list icons the ListStyle board offers, in its order.
pub(super) const LIST_ICONS: [(&str, Word); 31] = [
    ("Beaker", words::icon_beaker),
    ("Bell", words::icon_bell),
    ("Bolt", words::icon_bolt),
    ("Book", words::icon_book),
    ("Bookmark", words::icon_bookmark),
    ("Calendar", words::icon_calendar),
    ("Card", words::icon_card),
    ("Camera", words::icon_camera),
    ("Cloud", words::icon_cloud),
    ("Coin", words::icon_coin),
    ("Compass", words::icon_compass),
    ("Flag", words::icon_flag),
    ("Folder", words::icon_folder),
    ("Gift", words::icon_gift),
    ("Globe", words::icon_globe),
    ("Gym", words::icon_gym),
    ("Heart", words::icon_heart),
    ("Home", words::icon_home),
    ("Inbox", words::icon_inbox),
    ("FileText", words::icon_filetext),
    ("List", words::icon_list),
    ("MapPin", words::icon_mappin),
    ("Moon", words::icon_moon),
    ("Mood", words::icon_mood),
    ("Music", words::icon_music),
    ("Pin", words::icon_pin),
    ("Plant", words::icon_plant),
    ("Receipt", words::icon_receipt),
    ("Star", words::icon_star),
    ("Sun", words::icon_sun),
    ("Users", words::icon_users),
];

/// New List and Edit List (the ListStyle boards): a name, a colour and an icon.
#[derive(Default)]
struct ListStyleForm {
    choosing: bool,
    /// The list being edited; a new list when `None`.
    editing: Option<String>,
    color: String,
    mark: String,
    saved: Option<(String, String, String)>,
    error: Option<String>,
    loaded: bool,
    drafted: bool,
}

impl ListStyleForm {
    fn edit(id: String) -> Self {
        Self {
            editing: Some(id),
            ..Self::default()
        }
    }

    fn save_draft(&self, e: &Event<'_>) {
        if self.editing.is_some() {
            return;
        }
        let Some(key) = list_draft_key(e.door) else {
            return;
        };
        let payload = json!({
            "v": 1,
            "kind": "task_list",
            "fields": {
                "title": e.ui.fields.value("title").unwrap_or_default(),
                "color": self.color,
                "glyph": self.mark,
            },
            "saved_at": e.door.now_ms(),
        });
        let _ = e.door.device_put(&key, &payload.to_string());
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.editing.is_none()
            && let Some(key) = list_draft_key(door)
        {
            let _ = door.device_delete(&key);
        }
    }

    fn dirty(&self, fields: &super::field::Fields) -> bool {
        let typed = fields.value("title").unwrap_or("").trim().to_owned();
        match &self.saved {
            Some((title, color, icon)) => {
                typed != *title || self.color != *color || self.mark != *icon
            }
            None => self.drafted || !typed.is_empty(),
        }
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        if let Some(id) = &self.editing {
            let list = b
                .run(&reads::LIST_BY_ID, &Args::new().text("id", id))
                .map_err(|err| err.0)?
                .rows
                .into_iter()
                .next()
                .ok_or_else(|| words::error_not_found(EN))?;
            b.ui.fields.get_or("title", &list.title);
            self.color =
                centraid_design::list_color_key(&list.id, list.color.as_deref()).to_owned();
            self.mark = list.icon.unwrap_or_default();
            self.saved = Some((list.title, self.color.clone(), self.mark.clone()));
        } else if let Some(key) = list_draft_key(b.door)
            && let Some(raw) = b.door.device_get(&key)
            && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
            && parsed.get("v").and_then(Value::as_u64) == Some(1)
            && parsed.get("kind").and_then(Value::as_str) == Some("task_list")
            && let Some(fields) = parsed.get("fields").and_then(Value::as_object)
        {
            let text = |name: &str| fields.get(name).and_then(Value::as_str).unwrap_or_default();
            b.ui.fields.get_or("title", text("title"));
            text("color").clone_into(&mut self.color);
            text("glyph").clone_into(&mut self.mark);
            self.drafted = true;
        }
        if ListColor::parse(&self.color).is_none() {
            "blue".clone_into(&mut self.color);
        }
        Ok(())
    }

    fn title(&self) -> String {
        if self.editing.is_some() {
            words::edit_list(EN)
        } else {
            words::add_list(EN)
        }
    }
}

impl RoomScreen for ListStyleForm {
    fn key(&self) -> String {
        self.editing.as_ref().map_or_else(
            || {
                if self.choosing {
                    PICK_NEW_LIST
                } else {
                    NEW_LIST
                }
                .to_owned()
            },
            |id| format!("reminders/list/{id}/style"),
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Err(sentence) = self.load(b) {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&self.title())
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
            self.loaded = true;
        }
        let mut title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_list_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .preview(blocks::glyph(&self.mark, &self.color))
        .required();
        if let Some(err) = &self.error {
            title = title.error(err);
        }
        let typed = b.ui.fields.value("title").unwrap_or("").to_owned();
        let (title, free) =
            super::naming::judged(b, "task_list", &typed, self.editing.as_deref(), title);
        let color = form::choice(
            &mut b.sel,
            "color",
            &words::field_color(EN),
            wire::RoomChoiceStyle::Swatches,
            color_options(&self.color),
        );
        let mut icons = vec![blocks::option(
            "",
            &words::icon_none(EN),
            self.mark.is_empty(),
        )];
        icons.extend(
            LIST_ICONS
                .iter()
                .map(|(key, label)| blocks::option(key, &label(EN), self.mark == *key)),
        );
        let icon = form::choice(
            &mut b.sel,
            "glyph",
            &words::field_icon(EN),
            wire::RoomChoiceStyle::Glyphs,
            icons,
        );
        let save_label = shared::kit_save(EN);
        let save_spec = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("form:cancel".to_owned()),
                save_enabled: free && !typed.trim().is_empty(),
                dirty: self.dirty(&b.ui.fields),
                drafted: self.drafted,
            },
        );
        let form_block = form::ready_to_type(
            form::form(
                vec![title.build(), color.build(), icon.build()],
                Vec::new(),
                Save::Explicit(save_spec),
            ),
            self.editing.is_none(),
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&self.title())
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "title" => {
                self.save_draft(e);
                Outcome::default()
            }
            "color" | "glyph" => {
                if let Input::Option(choice) = input {
                    if tag == "color" {
                        choice.clone_into(&mut self.color);
                    } else {
                        choice.clone_into(&mut self.mark);
                    }
                }
                self.save_draft(e);
                Outcome::default()
            }
            "form:cancel" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            _ if tag.starts_with("use:") => {
                self.clear_draft(e.door);
                let id = &tag["use:".len()..];
                if self.choosing {
                    Outcome::answer(id)
                } else {
                    Outcome::swap(&format!("reminders/list/{id}"))
                }
            }
            "form:save" => {
                let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
                if title.is_empty() {
                    self.error = Some(words::error_title_required(EN));
                    return Outcome::default();
                }
                self.error = None;
                let icon = (!self.mark.is_empty()).then(|| self.mark.clone());
                let acts = match (&self.editing, &self.saved) {
                    (Some(id), Some((was_title, was_color, was_mark))) => {
                        let mut acts = Vec::new();
                        if title != *was_title {
                            acts.push(Act::new(
                                "entity.retitle",
                                json!({ "id": id, "title": title }),
                            ));
                        }
                        if self.color != *was_color || self.mark != *was_mark {
                            let mut map = Map::new();
                            map.insert("id".to_owned(), json!(id));
                            map.insert("color".to_owned(), json!(self.color));
                            map.insert("icon".to_owned(), json!(icon));
                            acts.push(Act::new("container.style", Value::Object(map)));
                        }
                        acts
                    }
                    _ => {
                        let mut map = Map::new();
                        map.insert("kind".to_owned(), json!("task_list"));
                        map.insert("title".to_owned(), json!(title));
                        map.insert("color".to_owned(), json!(self.color));
                        map.insert("icon".to_owned(), json!(icon));
                        vec![Act::new("container.create", Value::Object(map))]
                    }
                };
                let mut last = None;
                let mut sentence = None;
                for act in &acts {
                    match e.door.act(act) {
                        Ok(done) => {
                            sentence.get_or_insert_with(|| done.sentence.clone());
                            last = Some(done);
                        }
                        Err(refused) => return Outcome::refuse(&refused.0),
                    }
                }
                self.clear_draft(e.door);
                let Some(done) = last else {
                    return Outcome::pop();
                };
                if self.choosing
                    && let Some(id) = done
                        .output
                        .as_ref()
                        .and_then(|output| output["id"].as_str())
                {
                    return Outcome::answer(id);
                }
                Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: sentence.unwrap_or(done.sentence),
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                }
            }
            _ => Outcome::default(),
        }
    }
}

fn due_wall(task: &reads::TaskDetail, door: &dyn Door) -> Option<String> {
    match (task.due.as_deref(), task.due_timing.as_deref()) {
        (Some(due), Some(timing)) => {
            civil::editor_wall(due, timing, task.zone.as_deref(), door.time_zone())
        }
        (None, _) => Some(String::new()),
        _ => None,
    }
}

fn past_alert(
    door: &dyn Door,
    due: &str,
    lead: i64,
    anyway: impl FnOnce() -> String,
) -> Option<Outcome> {
    use centraid_vault::time::{has_zone_designator, recurrence::parse_instant_ms, zone};
    let offset = lead.checked_mul(60_000)?;
    let wall = if has_zone_designator(due) {
        let fire = parse_instant_ms(due)?.checked_sub(offset)?;
        if fire > door.now_ms() {
            return None;
        }
        door.wall_time(&centraid_vault::clock::format_iso_ms(fire))?
    } else {
        let when = if due.len() == 10 {
            format!("{due}T{}", centraid_vault::alerts::DAY_ALERT_TIME)
        } else {
            due.to_owned()
        };
        let fire = zone::wall_epoch(zone::parse_wall_iso(&when)?).checked_sub(offset)?;
        if fire > zone::wall_epoch(zone::parse_wall_iso(&door.now_local())?) {
            return None;
        }
        zone::wall_iso(zone::wall_from_epoch(fire), true)
    };
    let when = super::said::with_time(
        EN,
        civil::long(EN, wall.get(..10)?, ""),
        door.clock_at(&wall),
    );
    Some(Outcome {
        nav: Nav::Sure(Sure {
            title: words::past_alert_title(EN),
            body: fill(&words::past_alert_body(EN), &[("when", &when)]),
            anyway: anyway(),
        }),
        ..Outcome::default()
    })
}

struct DueEdit {
    revision: i64,
    lead: Option<i64>,
    wall: String,
    zone: Option<String>,
    original: Option<String>,
}

impl DueEdit {
    fn moment(&self, door: &dyn Door) -> wire::RoomMoment {
        let when = if self.wall.len() == 16 {
            form::When::DayTime(&self.wall)
        } else {
            form::When::Day(&self.wall)
        };
        let mut moment = form::moment_value(door, when);
        moment.zone = self.zone.clone().unwrap_or_default();
        moment.clearable = !self.wall.is_empty();
        if self.wall.is_empty() {
            moment.display = words::date_none(EN);
        }
        moment
    }

    fn choose(&self, door: &dyn Door, id: &str, picked: &str, confirmed: bool) -> Outcome {
        if !picked.is_empty() && !valid_due(picked) {
            return Outcome::refuse(&words::date_invalid(EN));
        }
        let mut wall = picked.to_owned();
        if picked.len() == 10
            && let Some(time) = self.wall.get(10..)
        {
            wall.push_str(time);
        }
        if wall == self.wall {
            return Outcome::default();
        }
        let mut payload = json!({ "id": id, "expected_rev": self.revision });
        if wall.is_empty() {
            payload["due"] = Value::Null;
        } else if let Some(zone) = &self.zone {
            let Some(instant) = civil::edited_instant(
                &wall,
                Some(zone),
                door.time_zone(),
                self.original.as_deref(),
            ) else {
                return Outcome::refuse(&words::date_invalid(EN));
            };
            payload["due"] = json!(instant);
        } else {
            payload["due"] = json!(wall);
        }
        let lead = self
            .lead
            .or_else(|| (self.wall.len() <= 10 && wall.len() > 10).then_some(0));
        if !confirmed
            && let Some(lead) = lead
            && let Some(when) = payload["due"].as_str()
            && let Some(question) = past_alert(door, when, lead, || format!("due:past:{picked}"))
        {
            return question;
        }
        match door.act(&Act::new("task.edit", payload)) {
            Ok(done) => Outcome::done(&done.sentence, done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct TaskDetailRoom {
    id: String,
    due: Option<DueEdit>,
}

impl RoomScreen for TaskDetailRoom {
    fn leaves_for_app_page(&self) -> bool {
        true
    }

    fn key(&self) -> String {
        format!("reminders/task/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        self.due = None;
        let rev_head = b
            .run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next());
        let task = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(t) => t,
                None => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&words::app_title(EN))
                        .back(&mut b.sel, &words::app_title(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                }
            },
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::app_title(EN))
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let parent_meta = task.parent_id.as_deref().and_then(|pid| {
            b.run(&entity_reads::META_BY_ID, &Args::new().text("id", pid))
                .ok()
                .and_then(|a| a.rows.into_iter().next())
        });
        let is_subtask = parent_meta.as_ref().is_some_and(|meta| meta.kind == "task");

        let subtasks = if is_subtask {
            Vec::new()
        } else {
            b.all(&reads::SUBTASKS, &Args::new().text("task_id", &self.id))
                .unwrap_or_default()
        };
        let series_rows = task
            .series_id
            .as_deref()
            .and_then(|sid| {
                b.run(&reads::SERIES, &Args::new().text("series_id", sid))
                    .ok()
                    .map(|a| a.rows)
            })
            .unwrap_or_default();
        let alerts = match b.run(&reads::REMINDERS, &Args::new().text("task_id", &self.id)) {
            Ok(answer) => answer.rows,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::app_title(EN))
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let snooze = b
            .run(&reads::SNOOZE, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next());
        let attachments = b
            .all(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            )
            .unwrap_or_default();

        let today = b.door.today();
        let is_done = task.status == "done";
        let starred = task.starred_at.is_some();

        let done_act = if is_done {
            Act::new("task.reopen", json!({ "id": self.id }))
        } else {
            Act::new("task.complete", json!({ "id": self.id }))
        };
        let sections = task.parent_id.as_deref().map_or_else(Vec::new, |list| {
            b.all(&reads::SECTIONS, &Args::new().text("list_id", list))
                .unwrap_or_default()
        });
        b.know_alerts(
            std::iter::once(&self.id)
                .chain(subtasks.iter().map(|sub| &sub.id))
                .cloned(),
        );
        let page_menu = menu_of(
            &mut b.sel,
            "menu",
            &TaskState {
                id: &self.id,
                done: is_done,
                starred,
                section: task.section_id.as_deref(),
            },
            &sections,
        )
        .trash(item_menu::to_trash(&self.id, true))
        .build();

        let check = blocks::round_hued_check_mark(
            &mut b.sel,
            "task/done",
            if is_done {
                wire::RoomCheckState::On
            } else {
                wire::RoomCheckState::Off
            },
            "app.reminders",
            Handler::Act(done_act),
        );
        let mut hero = blocks::hero(&task.title).leading().mark(check);
        if starred {
            hero = hero.starred(&words::row_star(EN));
        }
        let mut add_notes = None;
        let notes = task.description.as_deref().unwrap_or_default();
        if let Some(head) = &rev_head {
            let edit = super::inline::Edit::new("task.edit", &self.id, head.seq);
            hero = hero.title_edit(edit.line(
                b,
                "title",
                &task.title,
                &words::field_title(EN),
                MAX_TEXT,
            ));
            (hero, add_notes) =
                edit.description(b, hero, notes, &words::field_notes(EN), MAX_NOTES);
        } else if !notes.is_empty() {
            hero = hero.line(notes);
        }
        let mut content = vec![hero.block()];

        let (due_day, time) = due_parts(b.door, task.due.as_deref(), task.due_timing.as_deref());
        let text = wire::RoomFactKind::Text;
        let mut facts = Vec::new();
        let due = match due_day.as_deref() {
            None => words::date_none(EN),
            Some(day) => {
                let date = civil::short(EN, day, &b.door.today());
                if time.is_empty() {
                    date
                } else {
                    format!("{date} · {}", b.door.time_at(&time))
                }
            }
        };
        let mut due = blocks::fact(&words::field_due(EN), &due, wire::RoomFactKind::Date);
        if !is_done && due_day.as_deref().is_some_and(|day| day < today.as_str()) {
            due.tone = wire::RoomTone::Alert as i32;
        }
        if let Some(head) = &rev_head
            && let Some(wall) = due_wall(&task, b.door)
        {
            let edit = DueEdit {
                revision: head.seq,
                lead: alerts.iter().map(|alert| alert.offset_min).max(),
                wall,
                zone: task.zone.clone(),
                original: task.due.clone(),
            };
            let mut moment = edit.moment(b.door);
            if let Some(zone) = edit.zone.as_deref()
                && b.door.time_zone().is_none_or(|phone| phone.name() != zone)
                && let Some(day) = edit.wall.get(..10)
            {
                // "Yesterday" on the phone can still be in the future in the reminder's zone.
                moment.day_label = civil::short(EN, day, "");
                moment.display = format!(
                    "{} · {} · {}",
                    moment.day_label,
                    moment.time_label,
                    zones::city(zone)
                );
                due.value.clone_from(&moment.display);
            }
            if task.rule.is_none() {
                due.open_selector_id = b.sel.on(
                    format!("fact/due/{}", head.seq),
                    Handler::Tag("fact:due".to_owned()),
                );
                due.moment = Some(moment);
            }
            self.due = Some(edit);
        }
        if task.rule.is_some() {
            due.open_selector_id = b.sel.on(
                "fact/due",
                Handler::Open(format!("reminders/task/{}/edit/due", self.id)),
            );
        }
        facts.push(due);
        let repeat = task.rule.as_deref().map_or_else(
            || words::repeat_none(EN),
            |rule| {
                super::schedule_words::repeat_from(
                    EN,
                    rule,
                    RecurrenceAnchor::from_stored(Some(&task.anchor)),
                )
            },
        );
        let mut repeat = blocks::fact(&words::field_repeat(EN), &repeat, text);
        repeat.open_selector_id = b.sel.on(
            "fact/repeat",
            Handler::Open(format!("reminders/task/{}/edit/repeat", self.id)),
        );
        facts.push(repeat);
        let lead = |minutes: i64| alert_label(minutes, time.is_empty(), b.door.hour_cycle());
        facts.push(blocks::fact(
            &words::field_alert(EN),
            &alerts
                .first()
                .map_or_else(|| words::alert_none(EN), |a| lead(a.offset_min)),
            text,
        ));
        if alerts.len() > 1 {
            let rest = alerts[1..]
                .iter()
                .map(|a| lead(a.offset_min))
                .collect::<Vec<_>>()
                .join(", ");
            facts.push(blocks::fact(&words::field_alert_second(EN), &rest, text));
        }
        let list = match (&task.parent_id, &parent_meta) {
            (None, _) => Some(words::inbox_title(EN)),
            (_, Some(parent)) if parent.kind == "task_list" => Some(parent.title.clone()),
            _ => None,
        };
        if let Some(title) = list {
            facts.push(TaskChoice::List.fact(&mut b.sel, &self.id, &title));
        }
        facts.push(TaskChoice::Priority.fact(&mut b.sel, &self.id, &priority_label(task.priority)));
        if let Some(sched) = &task.scheduled_on {
            facts.push(blocks::fact(
                &words::fact_scheduled(EN),
                &civil::short(EN, sched, &b.door.today()),
                wire::RoomFactKind::Date,
            ));
        }
        if let Some(sn) = &snooze {
            facts.push(blocks::fact(
                &words::fact_snoozed(EN),
                &super::said::moment(EN, b.door, &sn.until),
                text,
            ));
        }
        if let Some(place) = format_task_location(&task) {
            facts.push(blocks::fact(&words::fact_location(EN), &place, text));
        }
        if let Some(url) = task.url.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(&words::field_url(EN), url, text));
        }
        if !is_done && !alerts.is_empty() {
            content.extend(super::notify_words::alert_off(b));
        }
        facts.extend(add_notes);
        content.push(blocks::inline_facts(facts));
        if let Ok(block) = super::organize::tag_block(b, std::slice::from_ref(&self.id), false) {
            content.push(block);
        }

        if !is_subtask && !subtasks.is_empty() {
            let rows: Vec<wire::RoomBlock> = subtasks
                .iter()
                .map(|sub| task_row(&mut b.sel, b.door, sub, &today, "sub", false, false))
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/subtasks", &words::section_subtasks(EN))
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(rows)
                    .into_block(),
            );
        }

        if series_rows.len() > 1 {
            let rows: Vec<wire::RoomBlock> = series_rows
                .iter()
                .map(|s| {
                    blocks::row(
                        &mut b.sel,
                        &format!("series/{}", s.id),
                        &s.title,
                        Handler::Open(format!("reminders/task/{}", s.id)),
                    )
                    .meta(s.due.as_deref().unwrap_or(""))
                    .into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/series", &words::section_series(EN))
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(rows)
                    .into_block(),
            );
        }

        if !attachments.is_empty() {
            let rows: Vec<wire::RoomRow> = attachments
                .iter()
                .map(|att| {
                    super::attachments::item(
                        &mut b.sel,
                        att,
                        Handler::Open(super::home::route_for_entity(&att.kind, &att.id)),
                        "reminders",
                    )
                })
                .collect();
            content.push(blocks::attachments(rows, None));
        }

        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            content.extend(connected.linked);
            content.extend(connected.around);
        }

        if let Some(head) = rev_head
            && head.count > 0
        {
            content.push(blocks::earlier_versions(
                &mut b.sel,
                u32::try_from(head.count).unwrap_or(u32::MAX),
                Handler::Open(format!("reminders/task/{}/versions", self.id)),
            ));
        }

        if let Some(via) = task.arrived_via.as_deref() {
            let line = fill(
                &words::origin_labeled(EN),
                &[("label", task.arrived_label.as_deref().unwrap_or(via))],
            );
            content.push(blocks::origin(&mut b.sel, &line, None));
        }

        if let Ok(differences) = b.run(
            &entity_reads::PHONE_DIFFERENCES,
            &Args::new().text("id", &task.id),
        ) {
            for source in differences
                .rows
                .iter()
                .filter(|source| source.system == "phone_reminders")
            {
                let reminder_values = b
                    .run(&reads::REMINDERS, &Args::new().text("task_id", &task.id))
                    .ok()
                    .filter(|answer| answer.rows.len() < 20)
                    .map(|answer| {
                        if answer.rows.is_empty() {
                            Value::Null
                        } else {
                            json!(
                                answer
                                    .rows
                                    .iter()
                                    .map(|alert| alert.offset_min)
                                    .collect::<Vec<_>>()
                            )
                        }
                    });
                let mut current = vec![
                    (
                        "title",
                        words::field_title(EN),
                        Value::String(task.title.clone()),
                    ),
                    (
                        "due",
                        words::field_due(EN),
                        task.due.clone().map(Value::String).unwrap_or(Value::Null),
                    ),
                    (
                        "due_timing",
                        words::field_due_timing(EN),
                        task.due_timing
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "zone",
                        words::field_zone(EN),
                        task.zone.clone().map(Value::String).unwrap_or(Value::Null),
                    ),
                    ("priority", words::field_priority(EN), json!(task.priority)),
                    (
                        "description",
                        words::field_notes(EN),
                        task.description
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "url",
                        words::field_url(EN),
                        task.url.clone().map(Value::String).unwrap_or(Value::Null),
                    ),
                    (
                        "status",
                        words::field_status(EN),
                        Value::String(task.status.clone()),
                    ),
                    (
                        "rule",
                        words::field_repeat(EN),
                        task.rule.clone().map(Value::String).unwrap_or(Value::Null),
                    ),
                    (
                        "done_at",
                        words::field_done_at(EN),
                        task.done_at
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                ];
                if let Some(reminders) = reminder_values {
                    current.push(("reminders", words::field_alerts(EN), reminders));
                }
                if let Some(says) =
                    super::follow::phone_says(&mut b.sel, b.door, &task.id, source, &current)
                {
                    content.push(says);
                }
            }
        }

        room(wire::RoomKind::PushedPage, &self.key())
            .title("")
            .back(&mut b.sel, &words::app_title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), page_menu)
            .key(
                &mut b.sel,
                "key/edit",
                wire::RoomKeyRole::Word,
                "",
                &words::action_edit(EN),
                Handler::Open(format!("reminders/task/{}/edit", self.id)),
            )
            .ready(content)
            .build()
    }

    fn stale_moment(&self, selector: &str) -> bool {
        selector
            .strip_prefix("fact/due/")
            .and_then(|s| s.parse::<i64>().ok())
            .is_some_and(|rev| {
                self.due
                    .as_ref()
                    .is_some_and(|due| (0..due.revision).contains(&rev))
            })
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let ("fact:due", Input::Moment(picked), Some(due)) = (tag, input, &self.due) {
            return due.choose(e.door, &self.id, picked, false);
        }
        if let Some(picked) = tag.strip_prefix("due:past:")
            && let Some(due) = &self.due
        {
            return due.choose(e.door, &self.id, picked, true);
        }
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&self.id), tag) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        Outcome::default()
    }
}

pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    let found = e.door.reader().ok().and_then(|reader| {
        reader
            .run(&reads::BY_ID, &Args::new().text("id", id))
            .ok()?
            .rows
            .into_iter()
            .next()
    });
    match found {
        Some(task) => super::export::share(
            &task.title,
            "task",
            task.description.as_deref(),
            &words::task_shared(EN),
        ),
        None => Outcome::refuse(&shared::share_failed(EN)),
    }
}

fn valid_due(value: &str) -> bool {
    civil::epoch_day_of(value).is_some()
        || (value.len() == 16 && centraid_vault::time::zone::parse_wall_iso(value).is_some())
}

#[derive(Clone, Copy)]
enum TaskChoice {
    List,
    Priority,
}

impl TaskChoice {
    fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Priority => "priority",
        }
    }

    fn label(self) -> String {
        match self {
            Self::List => words::field_list(EN),
            Self::Priority => words::field_priority(EN),
        }
    }

    fn route(self, id: &str) -> String {
        format!("reminders/task/{id}/{}", self.name())
    }

    fn fact(self, sel: &mut Sel, id: &str, value: &str) -> wire::RoomFact {
        let mut fact = blocks::fact(&self.label(), value, wire::RoomFactKind::Text);
        fact.open_selector_id = sel.on(
            format!("fact/{}", self.name()),
            Handler::Open(self.route(id)),
        );
        fact
    }
}

struct TaskChoiceSheet {
    id: String,
    choice: TaskChoice,
    expected_rev: Option<i64>,
    loaded: usize,
}

impl TaskChoiceSheet {
    fn resolve(rest: &str) -> Option<Self> {
        let (id, field) = rest.split_once('/')?;
        let choice = match field {
            "list" => TaskChoice::List,
            "priority" => TaskChoice::Priority,
            _ => return None,
        };
        Some(Self {
            id: id.to_owned(),
            choice,
            expected_rev: None,
            loaded: reads::LISTS.decl.bound,
        })
    }

    fn row(
        &self,
        sel: &mut Sel,
        key: &str,
        label: &str,
        selected: bool,
        value: Value,
    ) -> blocks::Row {
        let handler = if selected {
            Handler::Back
        } else {
            let field = match self.choice {
                TaskChoice::List => "parent_id",
                TaskChoice::Priority => "priority",
            };
            let edit = json!({"id": self.id, "expected_rev": self.expected_rev, (field): value});
            Handler::Act(Act::new("task.edit", edit).then_back())
        };
        blocks::row(sel, &format!("pick/{key}"), label, handler).selected(selected)
    }

    fn options(&mut self, b: &mut Build<'_>) -> Result<wire::RoomBlock, super::door::Refused> {
        let missing = || super::door::Refused(words::error_not_found(EN));
        let item = Args::new().text("id", &self.id);
        if self.expected_rev.is_none() {
            let head = b.run(&entity_reads::REVISION_HEAD, &item)?;
            self.expected_rev = Some(head.rows.first().ok_or_else(missing)?.seq);
        }
        let task = b
            .run(&reads::BY_ID, &item)?
            .rows
            .pop()
            .ok_or_else(missing)?;
        let mut section = blocks::section(&mut b.sel, "section/choices", "");
        match self.choice {
            TaskChoice::Priority => {
                for (value, selected) in priority_choices(task.priority) {
                    section = section.block(
                        self.row(
                            &mut b.sel,
                            &value.to_string(),
                            &priority_label(value),
                            selected,
                            json!(value),
                        )
                        .into_block(),
                    );
                }
            }
            TaskChoice::List => {
                let current = match task.parent_id.as_deref() {
                    Some(id) => Some(
                        b.run(&reads::LIST_BY_ID, &Args::new().text("id", id))?
                            .rows
                            .pop()
                            .ok_or_else(missing)?,
                    ),
                    None => None,
                };
                let lists = b.reload(&reads::LISTS, &Args::new(), self.loaded)?;
                section = section.block(
                    self.row(
                        &mut b.sel,
                        "inbox",
                        &words::inbox_title(EN),
                        current.is_none(),
                        Value::Null,
                    )
                    .mark(blocks::glyph_mark("Inbox", "graphite"))
                    .into_block(),
                );
                let selected =
                    |list: &reads::TaskListRow| task.parent_id.as_ref() == Some(&list.id);
                for list in current
                    .iter()
                    .chain(lists.rows.iter().filter(|list| !selected(list)))
                {
                    section = section.block(
                        self.row(
                            &mut b.sel,
                            &list.id,
                            &list.title,
                            selected(list),
                            json!(list.id),
                        )
                        .mark(blocks::glyph_mark(
                            list.icon.as_deref().unwrap_or("List"),
                            centraid_design::list_color_key(&list.id, list.color.as_deref()),
                        ))
                        .into_block(),
                    );
                }
                if lists.next.is_some() {
                    section = section.next_page(&mut b.sel, "lists/more");
                }
            }
        }
        Ok(section.into_block())
    }
}

impl RoomScreen for TaskChoiceSheet {
    fn key(&self) -> String {
        self.choice.route(&self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::Sheet, &self.key())
            .title(&self.choice.label())
            .back_from(b, &words::app_title(EN));
        match self.options(b) {
            Ok(choices) => page.ready(vec![choices]).build(),
            Err(err) => page
                .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                .build(),
        }
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:section/choices" {
            self.loaded = self.loaded.saturating_add(reads::LISTS.decl.bound);
        }
        Outcome::default()
    }
}

fn priority_choices(current: i64) -> [(i64, bool); 4] {
    [
        (0, current == 0),
        (7, (7..=9).contains(&current)),
        (5, (4..=6).contains(&current)),
        (1, (1..=3).contains(&current)),
    ]
}

pub(super) fn priority_label(p: i64) -> String {
    match p {
        1..=3 => words::priority_high(EN),
        4..=6 => words::priority_medium(EN),
        7..=9 => words::priority_low(EN),
        _ => words::priority_none(EN),
    }
}

fn format_task_location(task: &centraid_domain::apps::reminders::TaskDetail) -> Option<String> {
    let name = task
        .location_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            let (lat, lon) = (task.location_lat?, task.location_lon?);
            Some(format!("{lat:.4}, {lon:.4}"))
        })?;
    let mut parts = vec![name];
    match task.location_proximity.as_deref() {
        Some("enter") => parts.push(words::proximity_enter(EN)),
        Some("leave") => parts.push(words::proximity_leave(EN)),
        _ => {}
    }
    if let Some(radius) = task.location_radius_m.filter(|r| *r > 0.0) {
        parts.push(format!("{} m", radius.round() as i64));
    }
    Some(parts.join(" · "))
}

pub(super) fn contains_date_word(text: &str) -> bool {
    const WEEKDAYS: &[&str] = &[
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let tokens: Vec<String> = text
        .split(|ch: char| !ch.is_alphanumeric() && ch != '-')
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let explicit_iso = tokens.iter().any(|token| typed::is_iso_day(token));
    let relative = tokens
        .iter()
        .any(|word| matches!(word.as_str(), "today" | "tomorrow" | "yesterday"));
    let weekday = tokens.iter().any(|word| WEEKDAYS.contains(&word.as_str()));
    let weekday_alternatives = tokens
        .iter()
        .filter(|word| WEEKDAYS.contains(&word.as_str()))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        > 1
        && tokens.iter().any(|word| word == "or");
    let modifier = tokens
        .iter()
        .any(|word| matches!(word.as_str(), "next" | "last"));
    let period = tokens
        .iter()
        .any(|word| matches!(word.as_str(), "week" | "month"));
    let month_with_day = tokens.iter().enumerate().any(|(index, token)| {
        is_month_name(token)
            && [index.checked_sub(1), Some(index + 1)]
                .into_iter()
                .flatten()
                .any(|adjacent| tokens.get(adjacent).is_some_and(|word| is_month_day(word)))
    });
    let relative_month = modifier && tokens.iter().any(|word| is_month_name(word));
    explicit_iso
        || month_with_day
        || relative_month
        || weekday_alternatives
        || (modifier && (weekday || period))
        || (relative && weekday)
}

pub(super) fn is_month_name(word: &str) -> bool {
    matches!(
        word,
        "jan"
            | "january"
            | "feb"
            | "february"
            | "mar"
            | "march"
            | "apr"
            | "april"
            | "may"
            | "jun"
            | "june"
            | "jul"
            | "july"
            | "aug"
            | "august"
            | "sep"
            | "september"
            | "oct"
            | "october"
            | "nov"
            | "november"
            | "dec"
            | "december"
    )
}

fn is_month_day(word: &str) -> bool {
    let digits = word.bytes().take_while(u8::is_ascii_digit).count();
    let Some(day) = word
        .get(..digits)
        .and_then(|digits| digits.parse::<u8>().ok())
    else {
        return false;
    };
    (1..=31).contains(&day) && matches!(&word[digits..], "" | "st" | "nd" | "rd" | "th")
}

fn contains_invalid_explicit_date(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        let token = word.trim_matches(|ch: char| ch.is_ascii_punctuation() && ch != '-');
        typed::is_iso_day(token) && crate::kit::civil::epoch_day_of(token).is_none()
    })
}

fn valid_quick_date(text: &str) -> bool {
    centraid_domain::civil::shift_day(text, 0).is_some()
}

#[cfg(test)]
mod quick_add_tests {
    use super::{contains_date_word, contains_invalid_explicit_date};

    #[test]
    fn unclear_date_words_are_told_from_plain_ones() {
        assert!(contains_date_word("Pick up books tomorrow or Friday"));
        assert!(!contains_date_word("Pick up library books"));
        assert!(!contains_date_word("Call May"));
        assert!(!contains_date_word("Plan next sprint"));
        assert!(!contains_date_word("Send it Monday"));
        assert!(contains_date_word("Choose Monday or Tuesday"));
        assert!(contains_date_word("Plan next May"));
        assert!(contains_date_word("Review next week"));
        assert!(contains_date_word("Pay rent May 5"));
        assert!(contains_date_word("Pick up books 2026-99-99"));
    }

    #[test]
    fn common_date_words_are_suggestions_but_invalid_explicit_date_blocks() {
        for title in [
            "Plan next sprint",
            "Call May",
            "Review next week",
            "Send it Monday",
        ] {
            assert!(!contains_invalid_explicit_date(title), "{title}");
        }
        assert!(contains_invalid_explicit_date("Plan for 2026-99-99"));
        assert!(contains_invalid_explicit_date("Plan for 2026-02-31."));
    }
}

/// The repeat presets the editor offers, as the rule each saves.
const REPEATS: [(&str, &str); 5] = [
    ("daily", "FREQ=DAILY"),
    ("weekly", "FREQ=WEEKLY"),
    ("biweekly", "FREQ=WEEKLY;INTERVAL=2"),
    ("monthly", "FREQ=MONTHLY"),
    ("yearly", "FREQ=YEARLY"),
];

/// Alert leads in minutes before the due.
const ALERTS: [i64; 6] = [0, 5, 15, 30, 60, 1440];

fn repeat_choice(rule: Option<&str>, anchor: RecurrenceAnchor) -> String {
    match rule {
        None => "none".to_owned(),
        Some(_) if anchor == RecurrenceAnchor::Completion => "custom".to_owned(),
        Some(rule) => REPEATS
            .iter()
            .find(|(_, preset)| *preset == rule)
            .map_or("custom", |(code, _)| code)
            .to_owned(),
    }
}

fn repeat_rule(choice: &str) -> Option<&'static str> {
    REPEATS
        .iter()
        .find(|(code, _)| *code == choice)
        .map(|(_, rule)| *rule)
}

fn repeat_label(code: &str) -> String {
    match code {
        "daily" => words::repeat_daily(EN),
        "weekly" => words::repeat_weekly(EN),
        "biweekly" => words::repeat_biweekly(EN),
        "monthly" => words::repeat_monthly(EN),
        "yearly" => words::repeat_yearly(EN),
        _ => words::repeat_none(EN),
    }
}

/// A lead as the member reads it. A reminder for a day with no time sounds at the vault's day alert
/// time, so its "at due time" is "On the day, 09:00".
pub(super) fn alert_label(minutes: i64, day_only: bool, cycle: civil::HourCycle) -> String {
    match minutes {
        0 if day_only => fill(
            &words::alert_on_the_day(EN),
            &[(
                "time",
                &civil::time_for(EN, centraid_vault::alerts::DAY_ALERT_TIME, cycle),
            )],
        ),
        0 => words::alert_at_due_time(EN),
        n if n > 0 && n % 10_080 == 0 => words::alert_weeks_before(EN, n.unsigned_abs() / 10_080),
        n if n > 0 && n % 1440 == 0 => words::alert_days_before(EN, n.unsigned_abs() / 1440),
        n if n > 0 && n % 60 == 0 => words::alert_hours_before(EN, n.unsigned_abs() / 60),
        n => words::alert_minutes_before(EN, u64::try_from(n).unwrap_or(0)),
    }
}

/// An alert menu: None, the presets, and the loaded lead when it is none of them.
fn alert_options(selected: &str, day_only: bool, cycle: civil::HourCycle) -> Vec<wire::RoomOption> {
    let mut options = vec![blocks::option(
        "none",
        &words::alert_none(EN),
        selected == "none",
    )];
    let mut leads: Vec<i64> = ALERTS.to_vec();
    if let Ok(own) = selected.parse::<i64>()
        && !leads.contains(&own)
    {
        leads.push(own);
    }
    for lead in leads {
        let code = lead.to_string();
        options.push(blocks::option(
            &code,
            &alert_label(lead, day_only, cycle),
            selected == code,
        ));
    }
    options
}

/// The new reminder's text fields, as the form and its draft name them.
const TASK_TEXTS: [&str; 8] = [
    "title",
    "due",
    "url",
    "notes",
    "location_name",
    "location_lat",
    "location_lon",
    "location_radius_m",
];
const TASK_DRAFT: &str = "task";

#[derive(Clone, PartialEq, Eq)]
struct Schedule {
    due: String,
    all_day: bool,
    rule: Option<String>,
    anchor: RecurrenceAnchor,
}

/// What the title says of the schedule, what it made of the form's, and what that was before.
struct FromTitle {
    said: [Option<String>; 3],
    made: Schedule,
    before: Schedule,
}

pub(super) fn gift_route(person: &str, date: &str) -> String {
    format!("{NEW_GIFT}{person}/{date}")
}

struct TaskForm {
    /// Empty for a new reminder.
    editing_id: String,
    gift: Option<(String, String)>,
    focus: Option<&'static str>,
    drafted: bool,
    expected_rev: Option<i64>,
    parent_id: Option<String>,
    loaded_parent: Option<String>,
    is_subtask: bool,
    loaded: bool,
    priority: String,
    starred: bool,
    loaded_starred_at: Option<String>,
    capturing: bool,
    /// Phrases of the title that stay words, though they name a day, a time or a repeat.
    kept: Vec<String>,
    from_title: Option<FromTitle>,
    title_error: Option<String>,
    date_error: Option<String>,
    loaded_values: Vec<String>,
    date_needs_review: bool,
    preview_confirm: bool,
    original_due: Option<String>,
    original_instant: Option<String>,
    due_timing: Option<String>,
    due_zone: Option<String>,
    loaded_zone: Option<String>,
    zone_city: Option<&'static str>,
    zone_sheet: Option<ZoneSheet>,
    all_day: bool,
    repeat: String,
    /// The rule behind "custom": loaded, or built by the Repeat sheet.
    rule: Option<String>,
    anchor: RecurrenceAnchor,
    sheet: Option<RepeatSheet>,
    loaded_rule: Option<String>,
    loaded_anchor: RecurrenceAnchor,
    alert: String,
    alert2: String,
    loaded_alerts: Vec<i64>,
    more: bool,
    location_proximity: String,
    loaded_location: (String, String, String, String, String),
    location_error: Option<String>,
}

impl TaskForm {
    fn edit_task(id: String) -> Self {
        Self {
            editing_id: id,
            gift: None,
            focus: None,
            drafted: false,
            expected_rev: None,
            parent_id: None,
            loaded_parent: None,
            is_subtask: false,
            loaded: false,
            priority: "0".to_owned(),
            starred: false,
            loaded_starred_at: None,
            capturing: false,
            kept: Vec::new(),
            from_title: None,
            title_error: None,
            date_error: None,
            loaded_values: Vec::new(),
            date_needs_review: false,
            preview_confirm: false,
            original_due: None,
            original_instant: None,
            due_timing: None,
            due_zone: None,
            loaded_zone: None,
            zone_city: None,
            zone_sheet: None,
            all_day: false,
            repeat: "none".to_owned(),
            rule: None,
            anchor: RecurrenceAnchor::Scheduled,
            sheet: None,
            loaded_rule: None,
            loaded_anchor: RecurrenceAnchor::Scheduled,
            alert: "auto".to_owned(),
            alert2: "none".to_owned(),
            loaded_alerts: Vec::new(),
            more: false,
            location_proximity: String::new(),
            loaded_location: Default::default(),
            location_error: None,
        }
    }

    fn new_task() -> Self {
        Self {
            all_day: true,
            ..Self::edit_task(String::new())
        }
    }

    fn is_new(&self) -> bool {
        self.editing_id.is_empty()
    }

    fn heading(&self) -> String {
        if self.is_new() {
            words::new_task(EN)
        } else {
            words::edit_task(EN)
        }
    }

    fn load_gift(&mut self, b: &mut Build<'_>, person: &str, date: &str) -> Result<(), String> {
        let (name, due) = super::people_ways::gift(b, person, date)
            .map_err(|refused| refused.0)?
            .ok_or_else(|| people::not_found(EN))?;
        let title = fill(&people::gift_for(EN), &[("name", &name)]);
        self.kept = typed::phrases_in(&title, &b.door.now_local());
        self.all_day = false;
        b.ui.fields.reset("title", title);
        b.ui.fields.reset("due", due);
        b.ui.fields.takes_mentions("notes");
        b.ui.fields.reset("notes", "@");
        b.ui.fields.read_trigger("notes");
        b.ui.fields.pick_mention("notes", person, &name);
        Ok(())
    }

    fn forget_draft(&self, door: &dyn Door) {
        if self.gift.is_none() {
            super::draft::clear(door, TASK_DRAFT);
        }
    }

    fn keep_draft(&mut self, e: &Event<'_>) {
        if self.gift.is_some() {
            return;
        }
        let mut held = Map::new();
        for name in TASK_TEXTS {
            held.insert(
                name.to_owned(),
                json!(e.ui.fields.value(name).unwrap_or("")),
            );
        }
        for (name, value) in [
            ("priority", &self.priority),
            ("repeat", &self.repeat),
            ("alert", &self.alert),
            ("alert2", &self.alert2),
            ("location_proximity", &self.location_proximity),
        ] {
            held.insert(name.to_owned(), json!(value));
        }
        held.insert("parent_id".to_owned(), json!(self.parent_id));
        held.insert("all_day".to_owned(), json!(self.all_day));
        held.insert("rule".to_owned(), json!(self.rule));
        held.insert("anchor".to_owned(), json!(self.anchor.as_str()));
        held.insert("kept".to_owned(), json!(self.kept));
        self.drafted = super::draft::write(e.door, TASK_DRAFT, &Value::Object(held));
    }

    fn restore_draft(&mut self, b: &mut Build<'_>) {
        let Some(held) = super::draft::read(b.door, TASK_DRAFT) else {
            return;
        };
        let text = |name: &str| held.get(name).and_then(Value::as_str);
        for name in TASK_TEXTS {
            b.ui.fields.get_or(name, text(name).unwrap_or(""));
        }
        for (name, value) in [
            ("priority", &mut self.priority),
            ("repeat", &mut self.repeat),
            ("alert", &mut self.alert),
            ("alert2", &mut self.alert2),
            ("location_proximity", &mut self.location_proximity),
        ] {
            if let Some(held) = text(name) {
                held.clone_into(value);
            }
        }
        self.parent_id = text("parent_id").map(str::to_owned);
        self.rule = text("rule").map(str::to_owned);
        self.anchor = RecurrenceAnchor::from_stored(text("anchor"));
        self.all_day = held.get("all_day").and_then(Value::as_bool).unwrap_or(true);
        self.kept = held
            .get("kept")
            .and_then(|kept| serde_json::from_value(kept.clone()).ok())
            .unwrap_or_default();
        let read = self.read_title(b.door, &b.ui.fields);
        self.from_title = (!read.parts.is_empty()).then(|| FromTitle {
            said: [read.date, read.time, read.rule],
            made: self.schedule(&b.ui.fields),
            before: Schedule {
                due: String::new(),
                all_day: true,
                rule: None,
                anchor: RecurrenceAnchor::Scheduled,
            },
        });
        self.drafted = true;
    }

    fn read_title(&self, door: &dyn Door, fields: &super::field::Fields) -> typed::TypedWhen {
        let title = fields.value("title").unwrap_or_default();
        typed::read_when(title, &door.now_local(), &self.kept)
    }

    fn schedule(&self, fields: &super::field::Fields) -> Schedule {
        Schedule {
            due: fields.value("due").unwrap_or_default().to_owned(),
            all_day: self.all_day,
            rule: self.chosen_rule(),
            anchor: self.anchor,
        }
    }

    /// Follows the title as it is typed: what it says fills Due and Repeat, and goes again with the
    /// words. A choice the member made since stands.
    fn follow_title(&mut self, e: &mut Event<'_>) {
        if e.ui
            .fields
            .value("title")
            .is_none_or(|title| title.trim().is_empty())
        {
            self.kept.clear();
        }
        let read = self.read_title(e.door, &e.ui.fields);
        let said = [read.date.clone(), read.time.clone(), read.rule.clone()];
        if self
            .from_title
            .as_ref()
            .is_some_and(|last| last.said == said)
        {
            return;
        }
        let held = self.schedule(&e.ui.fields);
        let untouched = self
            .from_title
            .take()
            .filter(|last| last.made == held)
            .map(|last| last.before);
        if read.parts.is_empty() {
            if let Some(before) = untouched {
                self.set_schedule(e, before);
            }
            return;
        }
        let before = untouched.unwrap_or(held);
        let today = e.door.today();
        let mut due = read.due(before.due.get(..10), &today).unwrap_or_default();
        if due.len() == 10
            && !before.all_day
            && let Some(time) = before.due.get(10..)
        {
            due.push_str(time);
        }
        let made = Schedule {
            all_day: due.len() == 10,
            due,
            anchor: match read.rule {
                Some(_) => RecurrenceAnchor::Scheduled,
                None => before.anchor,
            },
            rule: read.rule.or_else(|| before.rule.clone()),
        };
        self.set_schedule(e, made.clone());
        self.from_title = Some(FromTitle { said, made, before });
    }

    fn set_schedule(&mut self, e: &mut Event<'_>, schedule: Schedule) {
        e.ui.fields.reset("due", schedule.due);
        self.all_day = schedule.all_day;
        self.anchor = schedule.anchor;
        self.repeat = repeat_choice(schedule.rule.as_deref(), self.anchor);
        self.rule = schedule.rule.filter(|_| self.repeat == "custom");
        self.date_error = None;
    }

    fn check_alert(
        &self,
        e: &Event<'_>,
        payload: &Map<String, Value>,
        confirmed: bool,
    ) -> Option<Outcome> {
        if !payload.contains_key("due") && !payload.contains_key("reminders") {
            return None;
        }
        let due = payload
            .get("due")
            .map_or(self.original_instant.as_deref(), Value::as_str)?;
        let lead = self.chosen_alerts().into_iter().max()?;
        if !confirmed
            && let Some(question) = past_alert(e.door, due, lead, || "form:past".to_owned())
        {
            return Some(question);
        }
        e.door.want_alerts();
        None
    }

    fn add(&mut self, e: &mut Event<'_>, confirmed: bool) -> Outcome {
        let Some(mut payload) = self.payload(e) else {
            return Outcome::default();
        };
        if let Some(question) = self.check_alert(e, &payload, confirmed) {
            return question;
        }
        payload.insert("parent_id".to_owned(), json!(self.parent_id));
        let message = added_message(
            payload
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        match e.door.act(&Act::new("task.add", Value::Object(payload))) {
            Ok(done) => {
                self.forget_draft(e.door);
                Outcome {
                    nav: super::screen::Nav::Pop,
                    ..Outcome::done(&message, done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn values(&self, fields: &super::field::Fields) -> Vec<String> {
        let mut values = fields.values(&TASK_TEXTS);
        values.extend([
            self.priority.clone(),
            self.starred.to_string(),
            self.parent_id.clone().unwrap_or_default(),
            self.all_day.to_string(),
            self.due_zone.clone().unwrap_or_default(),
            self.repeat.clone(),
            self.rule.clone().unwrap_or_default(),
            self.anchor.as_str().to_owned(),
            self.alert.clone(),
            self.alert2.clone(),
            self.location_proximity.clone(),
        ]);
        values
    }

    fn is_dirty(&self, fields: &super::field::Fields) -> bool {
        self.values(fields) != self.loaded_values
    }

    fn first_alert(&self) -> &str {
        match self.alert.as_str() {
            "auto" if self.all_day => "none",
            "auto" => "0",
            code => code,
        }
    }

    /// The menus show only the first two leads. Preserve the rest unless the
    /// member explicitly turns alerts off. A new choice can duplicate a later lead.
    fn chosen_alerts(&self) -> Vec<i64> {
        if self.first_alert() == "none" {
            return Vec::new();
        }
        let mut leads: Vec<i64> = [self.first_alert(), &self.alert2]
            .iter()
            .filter_map(|code| code.parse::<i64>().ok())
            .chain(self.loaded_alerts.iter().skip(2).copied())
            .collect();
        leads.sort_unstable();
        leads.dedup();
        leads
    }

    /// Loads an existing reminder into the form, or a refusal sentence.
    fn load_task(&mut self, b: &mut Build<'_>, id: &str) -> Result<(), String> {
        let head = b
            .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))
            .map_err(|err| err.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| words::error_not_found(EN))?;
        self.expected_rev = Some(head.seq);
        let task = b
            .run(&reads::BY_ID, &Args::new().text("id", id))
            .map_err(|err| err.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| words::error_not_found(EN))?;
        let alerts = b
            .run(&reads::REMINDERS, &Args::new().text("task_id", id))
            .map_err(|err| err.0)?
            .rows;
        b.ui.fields.get_or("title", &task.title);
        self.kept = typed::phrases_in(&task.title, &b.door.now_local());
        let due = due_wall(&task, b.door).unwrap_or_default();
        self.all_day = !matches!(task.due_timing.as_deref(), Some("zoned" | "floating"));
        self.original_due = Some(due.clone());
        self.original_instant.clone_from(&task.due);
        self.due_timing.clone_from(&task.due_timing);
        self.due_zone.clone_from(&task.zone);
        self.loaded_zone.clone_from(&task.zone);
        b.ui.fields.get_or("due", &due);
        b.ui.fields.get_or("url", task.url.as_deref().unwrap_or(""));
        b.ui.fields
            .get_or("notes", task.description.as_deref().unwrap_or(""));
        self.priority = task.priority.to_string();
        self.starred = task.starred_at.is_some();
        self.loaded_starred_at.clone_from(&task.starred_at);
        self.anchor = RecurrenceAnchor::from_stored(Some(&task.anchor));
        self.loaded_anchor = self.anchor;
        self.repeat = repeat_choice(task.rule.as_deref(), self.anchor);
        self.rule = task.rule.clone().filter(|_| self.repeat == "custom");
        self.loaded_rule.clone_from(&task.rule);
        let mut leads = alerts.iter().map(|alert| alert.offset_min.to_string());
        self.alert = leads
            .next()
            .unwrap_or_else(|| if self.all_day { "auto" } else { "none" }.to_owned());
        self.alert2 = leads.next().unwrap_or_else(|| "none".to_owned());
        self.loaded_alerts = alerts.iter().map(|a| a.offset_min).collect();
        let loc_name = task.location_name.as_deref().unwrap_or("");
        let loc_lat = task.location_lat.map(|v| v.to_string()).unwrap_or_default();
        let loc_lon = task.location_lon.map(|v| v.to_string()).unwrap_or_default();
        let loc_radius = task
            .location_radius_m
            .map(|v| v.to_string())
            .unwrap_or_default();
        b.ui.fields.get_or("location_name", loc_name);
        b.ui.fields.get_or("location_lat", &loc_lat);
        b.ui.fields.get_or("location_lon", &loc_lon);
        b.ui.fields.get_or("location_radius_m", &loc_radius);
        self.location_proximity = task.location_proximity.clone().unwrap_or_default();
        self.loaded_location = (
            loc_name.to_owned(),
            loc_lat,
            loc_lon,
            loc_radius,
            self.location_proximity.clone(),
        );
        let in_list = match &task.parent_id {
            Some(pid) => b
                .run(&entity_reads::META_BY_ID, &Args::new().text("id", pid))
                .ok()
                .and_then(|a| a.rows.into_iter().next())
                .is_some_and(|meta| meta.kind == "task_list"),
            None => true,
        };
        // A subtask lives under its parent task, not a list: it has no List row to move it.
        self.is_subtask = !in_list;
        self.parent_id.clone_from(&task.parent_id);
        self.loaded_parent.clone_from(&task.parent_id);
        Ok(())
    }

    fn failed(&self, b: &mut Build<'_>, sentence: &str) -> wire::Room {
        room(wire::RoomKind::Editor, &self.key())
            .title(&self.heading())
            .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
            .build()
    }

    fn list_field(&self, b: &mut Build<'_>, lists: &[reads::TaskListRow]) -> wire::RoomField {
        let mut opts = vec![blocks::option(
            "",
            &words::inbox_title(EN),
            self.parent_id.is_none(),
        )];
        opts.push(blocks::option(PICK_NEW_LIST, &words::add_list(EN), false));
        for l in lists {
            opts.push(blocks::option(
                &l.id,
                &l.title,
                self.parent_id.as_deref() == Some(l.id.as_str()),
            ));
        }
        form::choice(
            &mut b.sel,
            "parent_id",
            &words::field_list(EN),
            wire::RoomChoiceStyle::Menu,
            opts,
        )
        .build()
    }

    /// The zone the time is read in: only a reminder that came with one has it.
    fn wall_zone(&self) -> Option<&str> {
        self.due_zone
            .as_deref()
            .filter(|_| !self.all_day && self.due_timing.as_deref() == Some("zoned"))
    }

    fn zone_city(&self, zone: &str) -> String {
        self.zone_city
            .map_or_else(|| zones::city(zone), str::to_owned)
    }

    fn due_field(&self, b: &mut Build<'_>) -> wire::RoomField {
        let due_value = b.ui.fields.value("due").unwrap_or("").to_owned();
        let away = self
            .wall_zone()
            .filter(|zone| b.door.time_zone().is_none_or(|phone| phone.name() != *zone))
            .map(|zone| self.zone_city(zone));
        let label = away.as_deref().map_or_else(
            || words::field_date(EN),
            |city| {
                fill(
                    &crate::strings::calendar::time_in_zone(EN),
                    &[("field", &words::field_date(EN)), ("zone", city)],
                )
            },
        );
        let mut due = form::moment(
            &mut b.sel,
            b.door,
            "due",
            &label,
            if self.all_day {
                form::When::Day(&due_value)
            } else if away.is_some() {
                form::When::DatedTime(&due_value)
            } else {
                form::When::DayTime(&due_value)
            },
        )
        .when_empty(&words::date_none(EN));
        if let Some(error) = &self.date_error {
            due = due.error(error);
        }
        due.build()
    }

    fn repeat_field(&self, b: &mut Build<'_>) -> wire::RoomField {
        let mut options = vec![blocks::option(
            "none",
            &words::repeat_none(EN),
            self.repeat == "none",
        )];
        for (code, _) in REPEATS {
            options.push(blocks::option(
                code,
                &repeat_label(code),
                self.repeat == code,
            ));
        }
        let custom = match self.rule.as_deref().filter(|_| self.repeat == "custom") {
            Some(rule) => super::schedule_words::repeat_from(EN, rule, self.anchor),
            None => crate::strings::calendar::repeat_custom(EN),
        };
        options.push(blocks::option("custom", &custom, self.repeat == "custom"));
        form::choice(
            &mut b.sel,
            "repeat",
            &words::field_repeat(EN),
            wire::RoomChoiceStyle::Menu,
            options,
        )
        .build()
    }

    /// The Save payload, or `None` with the form's error set.
    fn payload(&mut self, e: &mut Event<'_>) -> Option<Map<String, Value>> {
        let title = self.read_title(e.door, &e.ui.fields).words;
        if title.is_empty() {
            self.title_error = Some(words::error_title_required(EN));
            return None;
        }
        self.title_error = None;
        let mut due = e.ui.fields.value("due").unwrap_or("").trim().to_owned();
        if self.all_day {
            due.truncate(10);
        } else if due.len() == 10 {
            due.push_str("T09:00");
        }
        if !due.is_empty() && !valid_due(&due) {
            self.date_error = Some(words::date_invalid(EN));
            return None;
        }
        let mut payload = Map::new();
        payload.insert("title".to_owned(), Value::String(title));
        if self.original_due.as_deref() != Some(due.as_str())
            || (self.due_zone != self.loaded_zone && !due.is_empty())
        {
            if due.is_empty() {
                payload.insert("due".to_owned(), Value::Null);
            } else if self.all_day {
                payload.insert("due".to_owned(), Value::String(due.clone()));
                // A calendar day is all-day: an old zone must not be applied to it.
                payload.insert("zone".to_owned(), Value::Null);
            } else if self.due_timing.as_deref() == Some("zoned") {
                let zone = self
                    .due_zone
                    .clone()
                    .or_else(|| e.door.time_zone().map(|zone| zone.name().to_owned()));
                let Some(instant) = civil::edited_instant(
                    &due,
                    zone.as_deref(),
                    e.door.time_zone(),
                    self.original_instant.as_deref(),
                ) else {
                    self.date_error = Some(words::date_invalid(EN));
                    return None;
                };
                payload.insert("due".to_owned(), Value::String(instant));
                payload.insert("zone".to_owned(), json!(zone));
            } else {
                payload.insert("due".to_owned(), Value::String(due.clone()));
            }
        }
        let rule = self.chosen_rule();
        if rule != self.loaded_rule {
            payload.insert("rule".to_owned(), json!(rule));
        }
        if self.anchor != self.loaded_anchor {
            payload.insert("anchor".to_owned(), json!(self.anchor.as_str()));
        }
        // The vault refuses an alert on a reminder with no due, and clearing the due takes the
        // alerts with it, so alerts are stated only beside a due.
        if !due.is_empty() {
            let leads = self.chosen_alerts();
            if leads != self.loaded_alerts
                || (!self.all_day && self.original_due.as_ref().is_none_or(|day| day.len() <= 10))
            {
                payload.insert("reminders".to_owned(), json!(leads));
            }
        }
        let prio: i64 = self.priority.parse().unwrap_or(0);
        payload.insert("priority".to_owned(), json!(prio));
        payload.insert("mentions".to_owned(), e.ui.fields.pins("notes"));
        for (field, key) in [("url", "url"), ("notes", "description")] {
            let value = e.ui.fields.value(field).unwrap_or("").trim();
            if !value.is_empty() {
                payload.insert(key.to_owned(), Value::String(value.to_owned()));
            } else {
                payload.insert(key.to_owned(), Value::Null);
            }
        }
        let loc_name =
            e.ui.fields
                .value("location_name")
                .unwrap_or("")
                .trim()
                .to_owned();
        let loc_lat_s =
            e.ui.fields
                .value("location_lat")
                .unwrap_or("")
                .trim()
                .to_owned();
        let loc_lon_s =
            e.ui.fields
                .value("location_lon")
                .unwrap_or("")
                .trim()
                .to_owned();
        let loc_radius_s =
            e.ui.fields
                .value("location_radius_m")
                .unwrap_or("")
                .trim()
                .to_owned();
        let loc_state = (
            loc_name.clone(),
            loc_lat_s.clone(),
            loc_lon_s.clone(),
            loc_radius_s.clone(),
            self.location_proximity.clone(),
        );
        if loc_state != self.loaded_location {
            if loc_lat_s.is_empty() != loc_lon_s.is_empty() {
                self.location_error = Some(words::location_coords_pair(EN));
                return None;
            }
            let lat = if loc_lat_s.is_empty() {
                None
            } else if let Some(v) = crate::kit::typed::number(&loc_lat_s) {
                Some(v)
            } else {
                self.location_error = Some(words::location_invalid_number(EN));
                return None;
            };
            let lon = if loc_lon_s.is_empty() {
                None
            } else if let Some(v) = crate::kit::typed::number(&loc_lon_s) {
                Some(v)
            } else {
                self.location_error = Some(words::location_invalid_number(EN));
                return None;
            };
            let radius = if loc_radius_s.is_empty() {
                None
            } else if let Some(v) = crate::kit::typed::number(&loc_radius_s) {
                if v <= 0.0 {
                    self.location_error = Some(words::location_radius_positive(EN));
                    return None;
                }
                Some(v)
            } else {
                self.location_error = Some(words::location_invalid_number(EN));
                return None;
            };
            if (radius.is_some() || !self.location_proximity.is_empty()) && lat.is_none() {
                self.location_error = Some(words::location_coords_required(EN));
                return None;
            }
            self.location_error = None;
            payload.insert(
                "location_name".to_owned(),
                if loc_name.is_empty() {
                    Value::Null
                } else {
                    Value::String(loc_name)
                },
            );
            payload.insert(
                "location_lat".to_owned(),
                lat.map_or(Value::Null, |v| json!(v)),
            );
            payload.insert(
                "location_lon".to_owned(),
                lon.map_or(Value::Null, |v| json!(v)),
            );
            payload.insert(
                "location_radius_m".to_owned(),
                radius.map_or(Value::Null, |v| json!(v)),
            );
            payload.insert(
                "location_proximity".to_owned(),
                if self.location_proximity.is_empty() {
                    Value::Null
                } else {
                    Value::String(self.location_proximity.clone())
                },
            );
        }
        Some(payload)
    }
}

impl TaskForm {
    fn chosen_rule(&self) -> Option<String> {
        if self.repeat == "custom" {
            self.rule.clone()
        } else {
            repeat_rule(&self.repeat).map(str::to_owned)
        }
    }

    fn open_repeat(&mut self, e: &mut Event<'_>) {
        let due = match e.ui.fields.value("due").unwrap_or("") {
            "" => e.door.today(),
            due => due.to_owned(),
        };
        let rule = self.chosen_rule();
        self.sheet = Some(
            RepeatSheet::open(
                rule.as_deref(),
                due.get(..10).unwrap_or(&due),
                &mut e.ui.fields,
            )
            .asking_next(self.anchor, &due),
        );
    }

    /// Keep the chosen repeat. A repeat needs a date to start from, so a reminder with none takes
    /// the first day the repeat lands on.
    fn set_repeat(&mut self, e: &mut Event<'_>, code: &str, rule: Option<String>) {
        code.clone_into(&mut self.repeat);
        self.rule = rule;
        if e.ui.fields.value("due").unwrap_or("").is_empty()
            && let Some(rule) = self.chosen_rule()
            && let Some(first) = centraid_vault::time::recurrence::first_day(&rule, &e.door.today())
        {
            e.ui.fields.get_or("due", "");
            if let Some(due) = e.ui.fields.get_mut("due") {
                due.set(if self.all_day {
                    first
                } else {
                    format!("{first}T09:00")
                });
            }
        }
    }

    fn priority_field(&self, b: &mut Build<'_>) -> wire::RoomField {
        form::choice(
            &mut b.sel,
            "priority",
            &words::field_priority(EN),
            wire::RoomChoiceStyle::Menu,
            priority_choices(self.priority.parse().unwrap_or(0))
                .into_iter()
                .map(|(value, selected)| {
                    blocks::option(&value.to_string(), &priority_label(value), selected)
                })
                .collect(),
        )
        .build()
    }

    /// Tags, subtasks and attachments, which act at once rather than on Save.
    fn more_blocks(&mut self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let id = self.editing_id.clone();
        let mut content = vec![super::organize::tag_block(
            b,
            std::slice::from_ref(&id),
            false,
        )?];
        if !self.is_subtask {
            let subtasks = b
                .all(&reads::SUBTASKS, &Args::new().text("task_id", &id))
                .map_err(|error| error.0)?;
            b.know_alerts(subtasks.iter().map(|sub| sub.id.clone()));
            let today = b.door.today();
            let mut rows: Vec<wire::RoomBlock> = subtasks
                .iter()
                .map(|sub| task_row(&mut b.sel, b.door, sub, &today, "sub", false, false))
                .collect();
            let mut pinned = Vec::new();
            if self.capturing {
                let (row, keys) = capture_row(b, Landing::Subtask(&id), None);
                rows.push(row);
                pinned = keys;
            }
            let add = blocks::action(
                &mut b.sel,
                "subtasks/add",
                &words::add_subtask(EN),
                "Plus",
                Handler::Tag(CAPTURE_OPEN.to_owned()),
            );
            content.push(
                blocks::section(&mut b.sel, "section/subtasks", &words::section_subtasks(EN))
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .trailing(add)
                    .blocks(rows)
                    .into_block(),
            );
            content.extend(pinned);
        }
        let attachments = b
            .all(&entity_reads::ATTACHMENTS, &Args::new().text("id", &id))
            .map_err(|error| error.0)?;
        let rows: Vec<wire::RoomRow> = attachments
            .iter()
            .map(|att| {
                super::attachments::item(
                    &mut b.sel,
                    att,
                    Handler::Open(super::home::route_for_entity(&att.kind, &att.id)),
                    "reminders",
                )
            })
            .collect();
        let add = super::attachments::add_menu(b);
        content.push(blocks::attachments(rows, Some(add)));
        Ok(content)
    }

    fn more_fields(&self, b: &mut Build<'_>) -> Vec<wire::RoomField> {
        let hint = words::field_add_value(EN);
        let mut fields = Vec::new();
        let rows = [
            (
                "url",
                words::field_url(EN),
                wire::RoomTextKind::Url,
                MAX_TEXT,
            ),
            (
                "location_name",
                words::field_location_name(EN),
                wire::RoomTextKind::Line,
                MAX_TEXT,
            ),
            (
                "location_lat",
                words::field_location_lat(EN),
                wire::RoomTextKind::Line,
                32,
            ),
            (
                "location_lon",
                words::field_location_lon(EN),
                wire::RoomTextKind::Line,
                32,
            ),
            (
                "location_radius_m",
                words::field_location_radius(EN),
                wire::RoomTextKind::Line,
                32,
            ),
        ];
        for (name, label, kind, max) in rows {
            let mut field = form::text(&mut b.sel, &mut b.ui.fields, name, &label, kind, "", max);
            if name == "location_name"
                && let Some(err) = &self.location_error
            {
                field = field.error(err);
            }
            fields.push(field.row(&hint).build());
        }
        fields.push(
            form::choice(
                &mut b.sel,
                "location_proximity",
                &words::field_location_proximity(EN),
                wire::RoomChoiceStyle::Menu,
                vec![
                    blocks::option(
                        "",
                        &words::proximity_none(EN),
                        self.location_proximity.is_empty(),
                    ),
                    blocks::option(
                        "enter",
                        &words::proximity_enter(EN),
                        self.location_proximity == "enter",
                    ),
                    blocks::option(
                        "leave",
                        &words::proximity_leave(EN),
                        self.location_proximity == "leave",
                    ),
                ],
            )
            .build(),
        );
        fields
    }
}

impl RoomScreen for TaskForm {
    fn key(&self) -> String {
        if let Some((person, date)) = &self.gift {
            gift_route(person, date)
        } else if self.is_new() {
            NEW_TASK.to_owned()
        } else {
            format!("reminders/task/{}/edit", self.editing_id)
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if self.is_new() {
                self.loaded_values = self.values(&b.ui.fields);
                match self.gift.clone() {
                    Some((person, date)) => {
                        if let Err(sentence) = self.load_gift(b, &person, &date) {
                            return self.failed(b, &sentence);
                        }
                    }
                    None => self.restore_draft(b),
                }
            } else {
                let id = self.editing_id.clone();
                if let Err(sentence) = self.load_task(b, &id) {
                    return self.failed(b, &sentence);
                }
                self.loaded_values = self.values(&b.ui.fields);
            }
            self.loaded = true;
        }
        if let Some(sheet) = &self.sheet {
            return sheet.room(b, &self.key());
        }
        let key = self.key();
        if let Some(sheet) = &mut self.zone_sheet {
            return sheet.room(b, &key);
        }

        let lists = if self.is_subtask {
            Vec::new()
        } else {
            match b.pages(&reads::LISTS, &Args::new(), usize::MAX, LastPage::Keep) {
                Ok(answer) => answer.rows,
                Err(err) => return self.failed(b, &err.0),
            }
        };

        let mut title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_title(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required()
        .title();
        let read = self.read_title(b.door, &b.ui.fields);
        let line = b.ui.fields.value("title").unwrap_or_default().to_owned();
        let held = self.schedule(&b.ui.fields);
        title = typed::mark(b, title, &line, &read, |kind| match kind {
            typed::Kind::Day => held.due.get(..10) == read.date.as_deref(),
            typed::Kind::Time => held.due.get(11..16) == read.time.as_deref(),
            typed::Kind::Repeat => {
                held.rule == read.rule && held.anchor == RecurrenceAnchor::Scheduled
            }
        });
        if let Some(err) = &self.title_error {
            title = title.error(err);
        }
        if self.date_needs_review {
            title = title.error(&words::ambiguous_date_review(EN));
        }

        b.ui.fields.takes_mentions("notes");
        let notes_sheet = super::mention::field_sheet(b, "notes");
        let mut fields = vec![
            title.build(),
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "notes",
                &words::field_notes(EN),
                wire::RoomTextKind::Paragraph,
                "",
                MAX_NOTES,
            )
            .hint(&shared::field_notes_hint(EN))
            .mentions(notes_sheet)
            .build(),
            self.due_field(b),
            form::toggle(
                &mut b.sel,
                "all_day",
                &words::field_all_day(EN),
                self.all_day,
            )
            .build(),
        ];
        if let Some(zone) = self.wall_zone()
            && !b.ui.fields.value("due").unwrap_or("").is_empty()
        {
            let city = self.zone_city(zone);
            fields.push(
                form::item_pick(&mut b.sel, "zone", &words::field_zone(EN), &city, "")
                    .value_at_end()
                    .build(),
            );
        }
        fields.push(self.repeat_field(b));
        if !b.ui.fields.value("due").unwrap_or("").is_empty() {
            let mut alert = form::choice(
                &mut b.sel,
                "alert",
                &words::field_alert(EN),
                wire::RoomChoiceStyle::Menu,
                alert_options(self.first_alert(), self.all_day, b.door.hour_cycle()),
            );
            if self.all_day && self.first_alert() != "none" {
                alert = alert.hint(&fill(
                    &words::day_alert_hint(EN),
                    &[(
                        "time",
                        &b.door.time_at(centraid_vault::alerts::DAY_ALERT_TIME),
                    )],
                ));
            }
            if self.first_alert() != "none"
                && let Some((line, open)) = super::notify_words::alert_note(b)
            {
                alert = alert.note(&line).accessory(open);
            }
            fields.push(alert.build());
            if self.first_alert() != "none" {
                fields.push(
                    form::choice(
                        &mut b.sel,
                        "alert2",
                        &words::field_alert_second(EN),
                        wire::RoomChoiceStyle::Menu,
                        alert_options(&self.alert2, self.all_day, b.door.hour_cycle()),
                    )
                    .build(),
                );
            }
        }
        if !self.is_subtask {
            fields.push(self.list_field(b, &lists));
        }
        if !self.is_new() {
            fields
                .push(form::toggle(&mut b.sel, "star", &words::row_star(EN), self.starred).build());
        }
        fields.push(self.priority_field(b));
        fields
            .push(form::disclosure(&mut b.sel, "more", &words::field_more(EN), self.more).build());
        if self.more {
            fields.extend(self.more_fields(b));
        }

        let dirty = self.is_dirty(&b.ui.fields);
        let save_label = if self.preview_confirm {
            words::quick_add_confirm(EN)
        } else {
            shared::kit_save(EN)
        };
        let save_spec = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("form:cancel".to_owned()),
                save_enabled: !self.date_needs_review,
                dirty,
                drafted: self.drafted,
            },
        );
        let organise = if self.is_subtask { "star" } else { "parent_id" };
        if let Some(focus) = self.focus.take()
            && let Some(field) = fields.iter_mut().find(|field| field.selector_id == focus)
        {
            field.focused = true;
        }
        form::cards(&mut fields, &["due", organise, "more"]);
        let form_block = form::form(fields, Vec::new(), Save::Explicit(save_spec));
        let mut room_blocks = vec![form_block];
        if self.more && !self.is_new() {
            match self.more_blocks(b) {
                Ok(blocks) => room_blocks.extend(blocks),
                Err(sentence) => return self.failed(b, &sentence),
            }
        }
        room(wire::RoomKind::Editor, &self.key())
            .title(&self.heading())
            .ready(room_blocks)
            .build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        if !self.is_subtask {
            self.parent_id = Some(answer.to_owned());
        }
    }

    fn take_words(&mut self, e: &mut Event<'_>, words: &str) {
        let title = super::home_add::one_line(words);
        self.kept = typed::phrases_in(&title, &e.door.now_local());
        e.ui.fields.reset("title", title);
        self.keep_draft(e);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let outcome = self.handle(e, tag, input);
        if self.is_new() && outcome.nav == super::screen::Nav::Stay && tag != "form:save" {
            self.keep_draft(e);
        }
        outcome
    }
}

impl TaskForm {
    fn handle(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if super::mention::pick(&mut e.ui.fields, "notes", tag).is_some() {
            return Outcome::default();
        }
        let id = self.editing_id.clone();
        if !self.is_new()
            && let Some(outcome) = super::attachments::on(e, tag, input, &id)
                .or_else(|| super::organize::tag_on(e, std::slice::from_ref(&id), tag))
                .or_else(|| capture_on(&mut self.capturing, e, tag, input, Landing::Subtask(&id)))
        {
            return outcome;
        }
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        if let Some(heard) = RepeatSheet::on(&mut self.sheet, e, tag, input) {
            return match heard {
                Heard::Open(outcome) => *outcome,
                Heard::Closed | Heard::Payment(_) => Outcome::default(),
                Heard::Rule(rule, anchor) => {
                    self.anchor = anchor;
                    self.set_repeat(e, "custom", Some(rule));
                    Outcome::default()
                }
            };
        }
        if let Some(heard) = ZoneSheet::on(&mut self.zone_sheet, e, tag, input) {
            if let zone_sheet::Heard::Chosen(zone, city) = heard {
                self.due_zone = Some(zone);
                self.zone_city = Some(city);
            }
            return Outcome::default();
        }
        if let Some(phrase) = typed::kept_phrase(tag) {
            self.kept.push(phrase.to_owned());
            self.follow_title(e);
            return Outcome::default();
        }
        match tag {
            "title" => {
                self.follow_title(e);
                if self.is_new() {
                    return Outcome::default();
                }
                let title = e.ui.fields.value("title").unwrap_or_default();
                if self.from_title.is_some() {
                    self.preview_confirm = false;
                }
                self.date_needs_review = !self.preview_confirm
                    && self.from_title.is_none()
                    && self.kept.is_empty()
                    && contains_date_word(title);
                Outcome::default()
            }
            "star" => {
                if let Input::Flag(on) = input {
                    self.starred = *on;
                }
                Outcome::default()
            }
            "all_day" => {
                if let Input::Flag(on) = input
                    && self.all_day != *on
                {
                    self.all_day = *on;
                    let current = e.ui.fields.value("due").unwrap_or("").to_owned();
                    if let Some(field) = e.ui.fields.get_mut("due") {
                        if *on {
                            field.set(current.get(..10).unwrap_or(&current));
                        } else if current.len() == 10 {
                            field.set(format!("{current}T09:00"));
                        }
                    }
                }
                Outcome::default()
            }
            "more" => {
                if let Input::Flag(on) = input {
                    self.more = *on;
                }
                Outcome::default()
            }
            "zone" => {
                let due = e.ui.fields.value("due").unwrap_or("").to_owned();
                let zone = self.due_zone.clone().unwrap_or_default();
                let at = civil::editor_instant(&due, Some(&zone), e.door.time_zone());
                zone_sheet::show(
                    &mut self.zone_sheet,
                    e,
                    &zone,
                    self.zone_city,
                    at.as_deref(),
                )
            }
            "parent_id" | "priority" | "repeat" | "alert" | "alert2" | "location_proximity" => {
                if let Input::Option(opt) = input {
                    match tag {
                        "parent_id" if opt == PICK_NEW_LIST => return Outcome::push(PICK_NEW_LIST),
                        "parent_id" => self.parent_id = (!opt.is_empty()).then(|| opt.clone()),
                        "priority" => opt.clone_into(&mut self.priority),
                        "repeat" if opt == "custom" => self.open_repeat(e),
                        "repeat" => {
                            self.anchor = RecurrenceAnchor::Scheduled;
                            self.set_repeat(e, opt, None);
                        }
                        "location_proximity" => {
                            self.location_error = None;
                            opt.clone_into(&mut self.location_proximity);
                        }
                        "alert" => {
                            opt.clone_into(&mut self.alert);
                            if opt == "none" {
                                "none".clone_into(&mut self.alert2);
                            }
                        }
                        _ => opt.clone_into(&mut self.alert2),
                    }
                }
                Outcome::default()
            }
            "due" => {
                let text = match input {
                    Input::Moment(s) | Input::Text(s) => s.trim(),
                    _ => "",
                };
                e.ui.fields.get_or("due", "");
                if text.is_empty() {
                    self.date_error = None;
                    if let Some(field) = e.ui.fields.get_mut("due") {
                        field.set("");
                    }
                } else if valid_due(text) {
                    self.date_error = None;
                    if let Some(field) = e.ui.fields.get_mut("due") {
                        field.set(text);
                    }
                } else {
                    self.date_error = Some(words::date_invalid(EN));
                }
                if self.is_new() {
                    return Outcome::default();
                }
                let title = e.ui.fields.value("title").unwrap_or("").to_owned();
                if self.from_title.is_some() || !self.kept.is_empty() {
                    self.date_needs_review = false;
                } else if contains_date_word(&title) {
                    self.preview_confirm = valid_quick_date(text);
                    self.date_needs_review = !self.preview_confirm;
                } else {
                    self.date_needs_review = contains_invalid_explicit_date(&title);
                }
                Outcome::default()
            }
            "form:cancel" => {
                if self.is_new() {
                    self.forget_draft(e.door);
                }
                Outcome::pop()
            }
            "form:save" | "form:past" if self.is_new() => self.add(e, tag == "form:past"),
            "form:save" | "form:past" => {
                if self.date_needs_review {
                    return Outcome::refuse(&words::ambiguous_date_review(EN));
                }
                let Some(mut payload) = self.payload(e) else {
                    return Outcome::default();
                };
                payload.insert("id".to_owned(), Value::String(self.editing_id.clone()));
                let Some(expected_rev) = self.expected_rev else {
                    return Outcome::refuse(&words::error_not_found(EN));
                };
                payload.insert("expected_rev".to_owned(), json!(expected_rev));
                if let Some(question) = self.check_alert(e, &payload, tag == "form:past") {
                    return question;
                }
                if !self.is_subtask && self.parent_id != self.loaded_parent {
                    payload.insert("parent_id".to_owned(), json!(self.parent_id));
                }
                if self.starred != self.loaded_starred_at.is_some() {
                    payload.insert("starred".to_owned(), json!(self.starred));
                    if let Some(at) = &self.loaded_starred_at {
                        payload.insert("expected_starred_at".to_owned(), json!(at));
                    }
                }
                match e.door.act(&Act::new("task.edit", Value::Object(payload))) {
                    Ok(done) => Outcome {
                        nav: super::screen::Nav::Pop,
                        ..Outcome::done(&done.sentence, done.undo)
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => {
                if matches!(
                    tag,
                    "location_name" | "location_lat" | "location_lon" | "location_radius_m"
                ) {
                    self.location_error = None;
                }
                Outcome::default()
            }
        }
    }
}

#[cfg(test)]
mod day_alert_tests {
    use super::{alert_label, alert_options};
    use crate::kit::civil;

    #[test]
    fn a_reminder_with_no_time_sounds_on_the_day_at_nine() {
        let h24 = civil::HourCycle::H24;
        assert_eq!(alert_label(0, true, h24), "On the day, 09:00");
        assert_eq!(
            alert_label(0, true, civil::HourCycle::H12),
            "On the day, 9:00 AM"
        );
        assert_eq!(alert_label(0, false, h24), "At due time");
        assert_eq!(alert_label(60, true, h24), "1 hour before");
        assert_eq!(alert_label(90, false, h24), "90 min before");
        assert_eq!(alert_label(120, false, h24), "2 hours before");
        assert_eq!(alert_label(1440, true, h24), "1 day before");
        assert_eq!(alert_label(4320, true, h24), "3 days before");
        assert_eq!(alert_label(10_080, true, h24), "1 week before");
        assert_eq!(alert_label(20_160, true, h24), "2 weeks before");
        let labels: Vec<String> = alert_options("0", true, civil::HourCycle::H24)
            .into_iter()
            .filter(|option| option.selected)
            .map(|option| option.label)
            .collect();
        assert_eq!(labels, ["On the day, 09:00"]);
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use crate::room::door::{Done, Door, Refused};
    use crate::room::selector::Act;
    use crate::room::ui::Ui;

    struct Refusing;

    impl Door for Refusing {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            Err(Refused("not saved".to_owned()))
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!("a capture does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }
    }

    #[test]
    fn a_refused_save_from_the_check_keeps_the_row_open_with_what_was_typed() {
        let mut ui = Ui::default();
        ui.fields.reset(QUICK, "buy milk");
        let mut open = true;
        let mut event = Event {
            ui: &mut ui,
            door: &Refusing,
        };
        let outcome = capture_on(
            &mut open,
            &mut event,
            CAPTURE_DONE,
            &Input::Tap,
            Landing::Inbox,
        )
        .expect("the check is the row's own");
        assert!(outcome.status.expect("said").refused);
        assert!(open);
        assert_eq!(ui.fields.value(QUICK), Some("buy milk"));
    }
}
