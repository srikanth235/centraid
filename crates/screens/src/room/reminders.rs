use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, reminders as reads};
use centraid_domain::read::Args;
use centraid_vault::lookups::ListColor;
use serde_json::{Map, Value, json};

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::reminders_staged as staged;
use super::reminders_view as view;
use super::screen::{Build, Event, Input, LastPage, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, fill, home as home_words, reminders as words, shared};

pub const REMINDERS: &str = "reminders";
pub const NEW_LIST: &str = "reminders/lists/new";
pub(super) const NEW_TASK: &str = "reminders/new";
pub const TRASH: &str = "reminders/trash";
pub const CATCH_UP: &str = "reminders/catch-up";
const TODAY_VIEW: &str = view::TODAY;

const EN: Locale = Locale::En;
const MAX_TEXT: usize = 300;
const MAX_NOTES: usize = 4_000;
pub(super) const QUICK: &str = "quick";

pub(super) fn task_due_day(
    due: Option<&str>,
    timing: Option<&str>,
    zone_name: Option<&str>,
) -> Option<String> {
    let due = due?;
    if timing == Some("zoned") {
        let millis = centraid_vault::time::recurrence::parse_instant_ms(due)?;
        let zone_name = zone_name.unwrap_or("Etc/UTC");
        let zone = centraid_vault::time::FireZone::named(zone_name).ok()?;
        let local = centraid_vault::time::zone::wall_iso(zone.zoned_parts(millis), true);
        return local.get(..10).map(str::to_owned);
    }
    due.get(..10).map(str::to_owned)
}

/// Today's open reminders: overdue, due today, or scheduled for today. Home's Reminders widget
/// reads the same rows so its titles never name a different set.
pub(super) fn today_tasks(
    b: &mut Build<'_>,
    today: &str,
    loaded: usize,
) -> Result<(Vec<reads::TaskSummary>, bool), super::door::Refused> {
    let due = b.reload(&reads::OPEN_BY_DUE, &Args::new(), loaded)?;
    let more_due = due.next.is_some();
    let mut rows: Vec<reads::TaskSummary> = due
        .rows
        .into_iter()
        .filter(|t| {
            task_due_day(t.due.as_deref(), t.due_timing.as_deref(), t.zone.as_deref())
                .as_deref()
                .is_some_and(|d| d <= today)
                || t.scheduled_on.as_deref() == Some(today)
        })
        .collect();
    let undated = b.reload(&reads::OPEN_UNDATED, &Args::new(), loaded)?;
    for t in undated.rows {
        if t.scheduled_on.as_deref() == Some(today) && !rows.iter().any(|row| row.id == t.id) {
            rows.push(t);
        }
    }
    Ok((rows, more_due || undated.next.is_some()))
}

/// What was completed today, from the newest completions (one page): Today's "· N done".
fn done_today(b: &mut Build<'_>, today: &str) -> Vec<reads::TaskSummary> {
    let Ok(answer) = b.run(&reads::COMPLETED, &Args::new()) else {
        return Vec::new();
    };
    answer
        .rows
        .into_iter()
        .filter(|task| {
            task.done_at
                .as_deref()
                .and_then(|at| b.door.wall_time(at))
                .is_some_and(|wall| wall.get(..10) == Some(today))
        })
        .collect()
}

/// The due's local clock time as `HH:MM`, empty for a date-only due. Always 24-hour: rows group and
/// sort by it. What a member reads goes through `Door::time_at`.
pub(super) fn task_due_time(
    due: Option<&str>,
    timing: Option<&str>,
    zone_name: Option<&str>,
) -> String {
    let Some(due) = due else {
        return String::new();
    };
    let local = if timing == Some("zoned") {
        let Some(millis) = centraid_vault::time::recurrence::parse_instant_ms(due) else {
            return String::new();
        };
        let Ok(zone) = centraid_vault::time::FireZone::named(zone_name.unwrap_or("Etc/UTC")) else {
            return String::new();
        };
        centraid_vault::time::zone::wall_iso(zone.zoned_parts(millis), true)
    } else if timing == Some("floating") {
        due.to_owned()
    } else {
        return String::new();
    };
    local.get(11..16).map(str::to_owned).unwrap_or_default()
}

fn snooze_task(e: &mut Event<'_>, id: &str) -> Outcome {
    let until = centraid_vault::clock::format_iso_ms(e.door.now_ms().saturating_add(3_600_000));
    match e.door.act(&Act::new(
        "alert.snooze",
        json!({ "entity_id": id, "until": until }),
    )) {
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
                        from_calendar: false,
                    })
                })
        }))
        .exact(NEW_TASK, || Box::new(TaskForm::new_task()))
        .exact(NEW_LIST, || Box::new(ListStyleForm::default()))
        .exact(TRASH, || Box::new(RemindersTrash::default()))
        .exact(CATCH_UP, || Box::new(CatchUp::default()))
        .exact("reminders/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("reminders/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(rest) = key.strip_prefix("reminders/list/") {
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashListConfirm { id: id.to_owned() }));
                }
                if let Some(id) = rest.strip_suffix("/style") {
                    return Some(Box::new(ListStyleForm::edit(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/sections/new") {
                    return Some(Box::new(NewSectionForm {
                        list_id: id.to_owned(),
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
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(TaskForm::edit_task(id.to_owned())));
                }
                return Some(Box::new(TaskDetailRoom {
                    id: rest.to_owned(),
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

/// A funnel choice kept for `scope` on this phone; false when `tag` is not one.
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
    cycle: civil::HourCycle,
    task: &reads::TaskSummary,
    today: &str,
    prefix: &str,
    selecting: bool,
    selected: bool,
) -> wire::RoomBlock {
    task_row_in(
        sel,
        cycle,
        task,
        today,
        prefix,
        (selecting, selected),
        false,
    )
}

/// A task row. `in_day_group` is a row under a heading that already names its day or that it is
/// overdue (Today's groups): its meta says only the time or how long ago.
pub(super) fn task_row_in(
    sel: &mut Sel,
    cycle: civil::HourCycle,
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
        RowExtra::new(cycle),
    )
}

/// What a row's meta line adds beyond its due: the list it sits in (Today), what it is about and
/// tagged with, and how many subtasks it holds (a list page).
#[derive(Clone, Copy)]
pub(super) struct RowExtra<'a> {
    pub cycle: civil::HourCycle,
    pub list: Option<&'a str>,
    pub marks: &'a [reads::TaskMark],
    pub subtasks: usize,
    pub indent: bool,
    pub movable: bool,
    pub sections: &'a [reads::SectionRow],
}

impl RowExtra<'_> {
    /// A row with nothing beyond its due, worded in the phone's cycle.
    pub(super) fn new(cycle: civil::HourCycle) -> Self {
        Self {
            cycle,
            list: None,
            marks: &[],
            subtasks: 0,
            indent: false,
            movable: false,
            sections: &[],
        }
    }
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
    let is_done = task.status == "done";
    let starred = task.starred_at.is_some();
    let check_act = if is_done {
        Act::new("task.reopen", json!({ "id": id }))
    } else {
        Act::new("task.complete", json!({ "id": id }))
    };
    let star_act = if starred {
        Act::new(
            "flag.clear/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    } else {
        Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    };
    let mut trash = blocks::menu_item(
        sel,
        &format!("{prefix}/{id}/menu/trash"),
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
    );
    trash.destructive = true;
    let done_label = if is_done {
        words::action_reopen(EN)
    } else {
        words::action_done(EN)
    };
    let star_label = if starred {
        words::action_unstar(EN)
    } else {
        words::action_star(EN)
    };
    let mut menu_items = vec![
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/open"),
            &shared::kit_open(EN),
            Handler::Open(format!("reminders/task/{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/done"),
            &done_label,
            Handler::Act(check_act.clone()),
        ),
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/star"),
            &star_label,
            Handler::Act(star_act.clone()),
        ),
    ];
    if !is_done && task.due.is_some() {
        menu_items.push(blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/snooze"),
            &words::action_snooze(EN),
            Handler::Tag(format!("task:snooze:{id}")),
        ));
    }
    if !selecting {
        menu_items.push(blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/select"),
            &shared::menu_select(EN),
            Handler::SelectWith(id.to_owned()),
        ));
    }
    if !extra.sections.is_empty() {
        let mut moves: Vec<wire::RoomMenuItem> = extra
            .sections
            .iter()
            .map(|section| {
                let mut item = blocks::menu_item(
                    sel,
                    &format!("{prefix}/{id}/menu/section/{}", section.id),
                    &section.title,
                    Handler::Act(Act::new(
                        "task.edit",
                        json!({ "id": id, "section_id": section.id }),
                    )),
                );
                item.checked = task.section_id.as_deref() == Some(section.id.as_str());
                item
            })
            .collect();
        let mut none = blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/section/none"),
            &words::section_none(EN),
            Handler::Act(Act::new(
                "task.edit",
                json!({ "id": id, "section_id": null }),
            )),
        );
        none.checked = task.section_id.is_none();
        moves.push(none);
        menu_items.push(blocks::submenu(&words::move_to_section(EN), moves));
    }
    menu_items.push(trash);
    let menu = blocks::menu(
        &format!("{prefix}/{id}/menu"),
        vec![blocks::menu_section("", menu_items)],
        sel,
    );

    let due_day = task_due_day(
        task.due.as_deref(),
        task.due_timing.as_deref(),
        task.zone.as_deref(),
    )
    .or_else(|| task.scheduled_on.clone())
    .unwrap_or_default();
    let due_time = task_due_time(
        task.due.as_deref(),
        task.due_timing.as_deref(),
        task.zone.as_deref(),
    );
    let when = super::schedule_words::due_label(
        EN,
        &due_day,
        &civil::time_for(EN, &due_time, extra.cycle),
        today,
        in_day_group,
    );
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
        && task_due_day(
            task.due.as_deref(),
            task.due_timing.as_deref(),
            task.zone.as_deref(),
        )
        .as_deref()
        .is_some_and(|d| d < today);

    let mut row = blocks::row(
        sel,
        &format!("{prefix}/{id}"),
        &title,
        if selecting {
            Handler::Pick(id.clone())
        } else {
            Handler::Open(format!("reminders/task/{id}"))
        },
    )
    .meta(&meta)
    .selected(selected);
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
    if !selecting {
        row = row
            .mark(blocks::round_hued_check_mark(
                sel,
                &format!("{prefix}/{id}/check"),
                if is_done {
                    wire::RoomCheckState::On
                } else {
                    wire::RoomCheckState::Off
                },
                "app.reminders",
                Handler::Act(check_act),
            ))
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
                &star_label,
                "Star",
                Handler::Act(star_act),
            )
            .swipe(
                sel,
                &format!("{prefix}/{id}/swipe"),
                &shared::trash_move(EN),
                Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
            );
    }
    if overdue {
        row = row.meta_tone(wire::RoomTone::Alert);
    }
    if starred {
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
    if extra.movable {
        row = row.movable(
            sel,
            &format!("{prefix}/{}/move", task.id),
            &format!("move:{}", task.id),
        );
    }
    if is_done {
        row = row.dimmed();
    }
    row.into_block()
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

fn task_selection_actions(sel: &mut Sel, ids: &[String], unstar: bool) -> Vec<wire::RoomMenuItem> {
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
}

impl Default for RemindersRoot {
    fn default() -> Self {
        Self { lists_loaded: 50 }
    }
}

impl RoomScreen for RemindersRoot {
    fn key(&self) -> String {
        REMINDERS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let search_term = b.ui.search_term().trim().to_owned();
        if !search_term.is_empty() {
            if let Err(sentence) =
                search_view::load(b.ui, b.door, &["task", "task_list"], &search_term)
            {
                return room(wire::RoomKind::AppPlace, REMINDERS)
                    .title(&words::app_title(EN))
                    .band(reminders_band(b))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
            let mut content = search_view::rows(&mut b.sel, b.ui, false);
            if content.is_empty() {
                content.push(blocks::empty(
                    glyph("Search", ""),
                    &words::empty_search_title(EN),
                    &fill(&words::empty_search_body(EN), &[("term", &search_term)]),
                    None,
                ));
            }
            return room(wire::RoomKind::AppPlace, REMINDERS)
                .title(&words::app_title(EN))
                .band(reminders_band(b))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .ready(content)
                .build();
        }
        let counts = match b.run(&reads::SMART_COUNTS, &Args::new().text("today", &today)) {
            Ok(answer) => answer.rows.first().copied().unwrap_or_default(),
            Err(err) => {
                return room(wire::RoomKind::AppPlace, REMINDERS)
                    .title(&words::app_title(EN))
                    .band(reminders_band(b))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let lists_page = match b.reload(&reads::LISTS, &Args::new(), self.lists_loaded) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, REMINDERS)
                    .title(&words::app_title(EN))
                    .band(reminders_band(b))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let lists_more = lists_page.next.is_some();
        let lists = lists_page.rows;

        let holds = first::holds(b, "task");
        let mut content = vec![super::reminders_smart::smart_lists(&mut b.sel, EN, counts)];
        if !holds {
            let by_hand = !b.door.reminders_source()
                || (first::following(b.door, "reminders") && !first::refused(b.door, "reminders"));
            let refused = (!by_hand && first::refused(b.door, "reminders")).then(|| {
                (
                    home_words::refused_reminders_title(EN),
                    home_words::refused_reminders_body(EN),
                )
            });
            let card = if by_hand {
                first::FirstOpen {
                    app: "reminders",
                    icon: "ListChecks",
                    hue: "",
                    sentence: home_words::first_open_reminders_by_hand(EN),
                    action: None,
                    tail: first::Tail::Write,
                    refused: None,
                }
            } else {
                first::FirstOpen {
                    app: "reminders",
                    icon: "ListChecks",
                    hue: "",
                    sentence: home_words::first_open_reminders(EN),
                    action: Some((
                        first::import("reminders"),
                        home_words::first_open_import_reminders(EN),
                    )),
                    tail: first::Tail::OrWrite,
                    refused,
                }
            };
            let card = first::first_open(b, card);
            content.push(card);
        }

        let mut list_rows: Vec<wire::RoomBlock> = lists
            .iter()
            .map(|l| {
                let mut trash = blocks::menu_item(
                    &mut b.sel,
                    &format!("list/{}/trash", l.id),
                    &shared::trash_move(EN),
                    Handler::Open(format!("reminders/list/{}/trash-confirm", l.id)),
                );
                trash.destructive = true;
                let edit = blocks::menu_item(
                    &mut b.sel,
                    &format!("list/{}/edit", l.id),
                    &words::edit_list(EN),
                    Handler::Open(format!("reminders/list/{}/style", l.id)),
                );
                let menu = blocks::menu(
                    &format!("list/{}/menu", l.id),
                    vec![blocks::menu_section("", vec![edit, trash])],
                    &mut b.sel,
                );
                let open = b
                    .run(&reads::LIST_OPEN_COUNT, &Args::new().text("list_id", &l.id))
                    .ok()
                    .and_then(|answer| answer.rows.first().copied())
                    .unwrap_or_default();
                blocks::row(
                    &mut b.sel,
                    &format!("list/{}", l.id),
                    &l.title,
                    Handler::Open(format!("reminders/list/{}", l.id)),
                )
                .mark(blocks::round_glyph_mark(
                    l.icon.as_deref().unwrap_or("List"),
                    centraid_design::list_color_key(&l.id, l.color.as_deref()),
                ))
                .trailing(&open.to_string(), wire::RoomTone::Neutral)
                .chevron()
                .menu(menu)
                .swipe(
                    &mut b.sel,
                    &format!("list/{}/swipe", l.id),
                    &shared::trash_move(EN),
                    Handler::Open(format!("reminders/list/{}/trash-confirm", l.id)),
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
            .mark(blocks::round_glyph_mark("Inbox", "graphite"))
            .trailing(&counts.inbox.to_string(), wire::RoomTone::Neutral)
            .chevron()
            .into_block(),
        );
        if holds || !lists.is_empty() || counts.inbox > 0 {
            list_rows.push(
                blocks::row(
                    &mut b.sel,
                    "lists/add",
                    &words::add_list(EN),
                    Handler::Open(NEW_LIST.to_owned()),
                )
                .mark(blocks::round_glyph_mark("Plus", "app.reminders"))
                .add()
                .into_block(),
            );
        }
        let mut list_section =
            blocks::section(&mut b.sel, "section/my-lists", &words::section_my_lists(EN))
                .style(wire::RoomSectionStyle::Eyebrow)
                .blocks(list_rows);
        if lists_more {
            list_section = list_section.next_page(&mut b.sel, "lists/more");
        }
        if holds || !lists.is_empty() || counts.inbox > 0 {
            content.push(list_section.into_block());
        }
        content.push(super::reminders_smart::completed_row(&mut b.sel, EN));

        let every = view::load(b.door, view::EVERY_LIST, false);
        let funnel = view::funnel(&mut b.sel, every, true);
        let mut home = room(wire::RoomKind::AppPlace, REMINDERS)
            .title(&words::app_title(EN))
            .filter(&mut b.sel, funnel, Vec::new(), b.ui);
        home = view_chip(home, &mut b.sel, every, false);
        home.key(
            &mut b.sel,
            "key/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::add_task(EN),
            Handler::Open(INBOX_CAPTURE.to_owned()),
        )
        .band(reminders_band(b))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .ready(content)
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::follow::handle(e, tag) {
            return outcome;
        }
        if store_view(e.door, view::EVERY_LIST, false, tag) {
            return Outcome::default();
        }
        match tag {
            "next:section/my-lists" => {
                self.lists_loaded = self.lists_loaded.saturating_add(50);
                Outcome::default()
            }
            "nav:home" => Outcome::replace(super::shell::HOME),
            "tab:tab/reminders" => Outcome::default(),
            "more:export" => super::export::ask(
                "task.export_ics",
                json!({}),
                &shared::owner_reason_export(EN),
            ),
            _ => Outcome::default(),
        }
    }
}

/// One smart list as its own page (`Today.dc.html`): Today in its groups, the others as one list.
struct SmartListPage {
    smart: String,
    loaded: usize,
    capturing: bool,
    from_calendar: bool,
}

/// Today as Calendar opens it (`CalendarReminders.dc.html`): the same groups, a back key to
/// Calendar, no capture row, and the footnote.
pub(super) const CALENDAR_TODAY: &str = "calendar/reminders";

pub(super) fn calendar_today() -> Box<dyn RoomScreen> {
    Box::new(SmartListPage {
        smart: "today".to_owned(),
        loaded: 50,
        capturing: false,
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
        let search_term = String::new();
        let tasks_result: Result<(Vec<reads::TaskSummary>, bool), super::door::Refused> =
            match smart.as_str() {
                "completed" => b
                    .reload(&reads::COMPLETED, &Args::new(), self.loaded)
                    .map(|a| (a.rows, a.next.is_some())),
                "starred" => b
                    .reload(&reads::STARRED, &Args::new(), self.loaded)
                    .map(|a| (a.rows, a.next.is_some())),
                "scheduled" => b
                    .reload(&reads::OPEN_BY_DUE, &Args::new(), self.loaded)
                    .map(|a| (a.rows, a.next.is_some())),
                "all" => b
                    .reload(&reads::OPEN_BY_DUE, &Args::new(), self.loaded)
                    .and_then(|a| {
                        let more_due = a.next.is_some();
                        let mut rows = a.rows;
                        let undated = b.reload(&reads::OPEN_UNDATED, &Args::new(), self.loaded)?;
                        rows.extend(undated.rows);
                        Ok((rows, more_due || undated.next.is_some()))
                    }),
                _ => today_tasks(b, &today, self.loaded),
            };

        let (tasks, tasks_more) = match tasks_result {
            Ok(rows) => rows,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::app_title(EN))
                    .back(
                        &mut b.sel,
                        &if self.from_calendar {
                            crate::strings::calendar::app_title(EN)
                        } else {
                            words::app_title(EN)
                        },
                    )
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let filtered: Vec<&reads::TaskSummary> =
            tasks.iter().filter(|_| search_term.is_empty()).collect();
        b.ui.list(filtered.iter().map(|task| task.id.clone()));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && filtered
                .iter()
                .filter(|task| picked.contains(&task.id))
                .all(|task| task.starred_at.is_some());

        let mut content = Vec::new();
        let mut subtitle = String::new();
        let mut funnel = None;
        let mut today_shown = None;
        let done_today = if smart == "today" {
            done_today(b, &today)
        } else {
            Vec::new()
        };
        if filtered.is_empty() && !tasks_more && done_today.is_empty() && !self.capturing {
            let body = match smart.as_str() {
                "completed" => words::empty_completed_body(EN),
                "starred" => words::empty_starred_body(EN),
                _ => words::empty_body(EN),
            };
            content.push(blocks::empty(
                glyph("Check", ""),
                &words::empty_title(EN),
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
        } else if smart == "today" {
            let today_view = view::load(b.door, TODAY_VIEW, true);
            let lists: std::collections::BTreeMap<String, String> = b
                .all(&reads::LISTS, &Args::new())
                .map(|lists| {
                    lists
                        .into_iter()
                        .map(|list| (list.id, list.title))
                        .collect()
                })
                .unwrap_or_default();
            let mut open: Vec<&reads::TaskSummary> = filtered.clone();
            view::sort(&mut open, today_view.sort);
            let mut drawn: Vec<&reads::TaskSummary> = open.clone();
            if today_view.completed {
                drawn.extend(done_today.iter());
            }
            drawn.retain(|task| !today_view.starred || task.starred_at.is_some());
            let mut groups: [Vec<wire::RoomBlock>; 5] = Default::default();
            for task in drawn {
                let day = task_due_day(
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                )
                .or_else(|| task.scheduled_on.clone())
                .unwrap_or_default();
                let time = task_due_time(
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                );
                let group = if !day.is_empty() && day < today && task.status != "done" {
                    4
                } else {
                    super::reminders_smart::part_of(&time)
                };
                let marks = b
                    .run(&reads::TASK_MARKS, &Args::new().text("id", &task.id))
                    .map(|answer| answer.rows)
                    .unwrap_or_default();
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
                        marks: &marks,
                        ..RowExtra::new(b.door.hour_cycle())
                    },
                );
                groups[group].push(row);
            }
            subtitle = format!(
                "{} · {}",
                crate::kit::civil::long_day(EN, &today),
                words::to_do(EN, filtered.len() as u64)
            );
            if !done_today.is_empty() {
                subtitle = format!(
                    "{subtitle} · {}",
                    words::done_count(EN, done_today.len() as u64)
                );
            }
            let [head, morning, afternoon, tonight, overdue] = groups;
            if !overdue.is_empty() {
                let count = overdue.len().to_string();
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
                let count = rows.len().to_string();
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
                content.push(
                    blocks::row(
                        &mut b.sel,
                        "today/new",
                        &words::add_task(EN),
                        Handler::Tag(CAPTURE_OPEN.to_owned()),
                    )
                    .mark(blocks::glyph_mark("Plus", ""))
                    .into_block(),
                );
            }
            funnel = Some(view::funnel(&mut b.sel, today_view, false));
            today_shown = Some(today_view);
        } else {
            let rows: Vec<wire::RoomBlock> = filtered
                .iter()
                .map(|t| {
                    task_row(
                        &mut b.sel,
                        b.door.hour_cycle(),
                        t,
                        &today,
                        "task",
                        selecting,
                        b.ui.is_picked(&t.id),
                    )
                })
                .collect();
            let mut section = blocks::section(&mut b.sel, "section/tasks", "").blocks(rows);
            if tasks_more {
                section = section.next_page(&mut b.sel, "tasks/more");
            }
            content.push(section.into_block());
        }

        if self.from_calendar {
            content.push(blocks::footer(&words::calendar_today_note(EN)));
        }
        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let back = if self.from_calendar {
            crate::strings::calendar::app_title(EN)
        } else {
            words::app_title(EN)
        };
        let mut page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&subtitle)
            .back(&mut b.sel, &back);
        if self.from_calendar {
            return page.ready(content).build();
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
        if self.capturing {
            let [row, keys] = capture_row(b, "");
            place_capture(b, &mut content, row);
            content.push(keys);
        }
        if self.landing().is_some() {
            page = capture_key(page, &mut b.sel, self.capturing);
        }
        page.selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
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
        }
        Outcome::default()
    }
}

/// Root's + opens the Inbox with its inline row already open.
const INBOX_CAPTURE: &str = "reminders/inbox/new";

struct InboxList {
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
        }
    }
}

impl RoomScreen for InboxList {
    fn key(&self) -> String {
        if self.opened_capturing {
            INBOX_CAPTURE.to_owned()
        } else {
            "reminders/inbox".to_owned()
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.reload(&reads::INBOX, &Args::new(), self.loaded) {
            Ok(answer) => answer,
            Err(_) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::inbox_title(EN))
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        let today = b.door.today();
        b.ui.list(answer.rows.iter().map(|task| task.id.clone()));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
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
                    b.door.hour_cycle(),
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
                &words::empty_title(EN),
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
            if answer.next.is_some() {
                section = section.next_page(&mut b.sel, "inbox/more");
            }
            content.push(section.into_block());
        }
        if self.capturing {
            let [row, keys] = capture_row(b, "");
            place_capture(b, &mut content, row);
            content.push(keys);
        }
        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let mut page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::inbox_title(EN))
            .back(&mut b.sel, &words::app_title(EN));
        if !answer.rows.is_empty() && !self.capturing {
            let only = view::select_only(&mut b.sel);
            page = page.filter_select(&mut b.sel, only, Vec::new(), b.ui);
        }
        let page = capture_key(page, &mut b.sel, self.capturing);
        page.selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if let Some(outcome) = capture_on(&mut self.capturing, e, tag, input, Landing::Inbox) {
            return outcome;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct TaskListDetail {
    id: String,
    loaded: usize,
    done_ids: Vec<String>,
    /// The open rows as last drawn, so a drag knows its neighbours.
    order: Vec<(String, f64)>,
    capturing: bool,
}

impl TaskListDetail {
    fn new(id: String) -> Self {
        Self {
            id,
            loaded: 50,
            done_ids: Vec::new(),
            order: Vec::new(),
            capturing: false,
        }
    }
}

const CAPTURE_OPEN: &str = "capture:open";
const CAPTURE_DONE: &str = "capture:done";
const CAPTURE_ADD: &str = "capture:add";
const CAPTURE_INFO: &str = "capture:info";

/// Where a reminder written in the inline row lands.
#[derive(Clone, Copy)]
enum Landing<'a> {
    Inbox,
    Under(&'a str),
    Today,
    Starred,
}

/// The row + opens at the end of a list (owner, 2026-12-04): Return adds it and opens the next,
/// (i) opens it in full, and a trailing "tomorrow" or date is previewed before it is added.
/// `home` is the list the row files into ("" for the Inbox and the smart lists).
fn capture_row(b: &mut Build<'_>, home: &str) -> [wire::RoomBlock; 2] {
    let today = b.door.today();
    let tomorrow = b.door.shift_day(&today, 1);
    b.ui.fields.takes_mentions(QUICK);
    let typed = b.ui.fields.value(QUICK).unwrap_or("").to_owned();
    let hash = staged::hash_query(&typed)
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
    let (title, _) = staged::split_tags(&typed);
    let read = extract_typed_date(&title, &today, &tomorrow);
    let understood_line = read.as_ref().map(|(clean, _, iso)| {
        let day = civil::relative_day(EN, &iso[..10], &today);
        match iso.get(11..) {
            Some(time) => fill(
                &words::quick_add_understood(EN),
                &[
                    (
                        "when",
                        &format!("{day}, {}", civil::time_for(EN, time, b.door.hour_cycle())),
                    ),
                    (
                        "typed",
                        title
                            .trim()
                            .strip_prefix(clean.as_str())
                            .unwrap_or("")
                            .trim(),
                    ),
                ],
            ),
            None => fill(&words::quick_add_preview(EN), &[("date", &day)]),
        }
    });
    if let Some(line) = staged::preview(b, understood_line) {
        field = field.note(&line);
    }
    let mut fields = vec![field.build()];
    fields.extend(staged::fields(b));
    let row = form::form(fields, Vec::new(), Save::None);
    [row, staged::keys(b, read.is_some(), home)]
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

/// The row joins the list's own card as its last row when the page ends in one; else it stands in a
/// card of its own.
fn place_capture(b: &mut Build<'_>, content: &mut Vec<wire::RoomBlock>, row: wire::RoomBlock) {
    use wire::room_block::Kind;
    drop_select(content);
    if let Some(Kind::Section(section)) = content.last_mut().and_then(|block| block.kind.as_mut())
        && !section.blocks.is_empty()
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
fn capture_key(page: frame::Frame, sel: &mut Sel, open: bool) -> frame::Frame {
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
fn capture_on(
    open: &mut bool,
    e: &mut Event<'_>,
    tag: &str,
    input: &Input,
    landing: Landing<'_>,
) -> Option<Outcome> {
    if tag == CAPTURE_OPEN {
        staged::restore(e);
    }
    let answered = capture_answer(open, e, tag, input, landing);
    if answered.is_some() || staged::writes(tag) {
        staged::keep(e);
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
    if let Some(outcome) = staged::on(e, tag)
        .or_else(|| staged::pick_hash(e, tag))
        .or_else(|| staged::photo_picked(e, tag, input))
    {
        return Some(outcome);
    }
    if super::mention::pick(&mut e.ui.fields, QUICK, tag).is_some() {
        staged::link_picked(e, tag);
        return Some(Outcome::default());
    }
    let added = |e: &mut Event<'_>| match capture_add(e, landing) {
        Ok(Some((id, undo))) => (
            Some(id),
            Outcome::done(&words::status_task_created(EN), undo),
        ),
        Ok(None) => (None, Outcome::default()),
        Err(refused) => (None, Outcome::refuse(&refused)),
    };
    match tag {
        CAPTURE_OPEN => {
            *open = true;
            Some(Outcome::default())
        }
        CAPTURE_DONE => {
            let outcome = added(e).1;
            *open = outcome.status.as_ref().is_some_and(|status| status.refused);
            Some(outcome)
        }
        CAPTURE_ADD => {
            let (id, outcome) = added(e);
            if id.is_none() && outcome.status.is_none() {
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

/// Adds what the row holds where `landing` says; `None` when it is empty.
fn capture_add(e: &mut Event<'_>, landing: Landing<'_>) -> Result<Option<(String, bool)>, String> {
    let raw = e.ui.fields.value(QUICK).unwrap_or("").to_owned();
    let (typed, tags) = staged::split_tags(&raw);
    let typed = typed.replace("[[", "").replace("]]", "");
    if typed.is_empty() {
        return Ok(None);
    }
    let today = e.door.today();
    let tomorrow = e.door.shift_day(&today, 1);
    let mut input = json!({ "title": typed });
    if let Some((clean, _, iso)) = extract_typed_date(&typed, &today, &tomorrow) {
        input = json!({ "title": clean, "due": iso });
    }
    if let Landing::Under(parent) = landing {
        input["parent_id"] = json!(parent);
    }
    staged::into_add(e, &mut input);
    if matches!(landing, Landing::Today) && input.get("due").is_none() {
        input["due"] = json!(today);
    }
    if input.get("due").is_some() {
        e.door.want_alerts();
    }
    let done = e.door.act(&Act::new("task.add", input)).map_err(|r| r.0)?;
    let id = done
        .output
        .as_ref()
        .and_then(|out| out["id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let mut undo = done.undo;
    if matches!(landing, Landing::Starred) && !id.is_empty() {
        let starred = e
            .door
            .act(&Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [id] }),
            ))
            .map_err(|r| r.0)?;
        undo = starred.undo;
    }
    if !id.is_empty() {
        staged::after_add(e, &id, &tags)?;
    }
    if let Some(field) = e.ui.fields.get_mut(QUICK) {
        field.set("");
    }
    e.ui.fields.clear_pins(QUICK);
    Ok(Some((id, undo)))
}

impl RoomScreen for TaskListDetail {
    fn key(&self) -> String {
        format!("reminders/list/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let list = match b.run(&reads::LIST_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(l) => l,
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
        let list_args = Args::new().text("list_id", &self.id);
        let limit = self.loaded.max(50);
        let read = (|| {
            let page = b.reload(&reads::IN_LIST, &list_args, limit)?;
            let sections = b.all(&reads::SECTIONS, &list_args)?;
            let subtasks = b.run(&reads::LIST_SUBTASKS, &list_args)?.rows;
            let done_count = b
                .run(&reads::LIST_DONE_COUNT, &list_args)?
                .rows
                .first()
                .copied()
                .unwrap_or_default();
            let done = if done_count > 0 {
                b.reload(&reads::IN_LIST_DONE, &list_args, limit)?.rows
            } else {
                Vec::new()
            };
            Ok::<_, super::door::Refused>((page, sections, subtasks, done_count, done))
        })();
        let (page, sections, subtasks, done_count, done) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&list.title)
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let more_tasks = page.next.is_some();
        let tasks = page.rows;
        let shown = view::load(b.door, &self.id, false);
        let starred_only = shown.starred;
        self.done_ids = done.iter().map(|task| task.id.clone()).collect();
        let today = b.door.today();
        let mut open: Vec<&reads::TaskSummary> = tasks
            .iter()
            .filter(|task| !starred_only || task.starred_at.is_some())
            .collect();
        view::sort(&mut open, shown.sort);
        self.order = open
            .iter()
            .map(|task| (task.id.clone(), task.position))
            .collect();
        let mut children: std::collections::BTreeMap<&str, Vec<&reads::TaskSummary>> =
            std::collections::BTreeMap::new();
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
        b.ui.list(
            open.iter()
                .map(|task| task.id.clone())
                .chain(drawn_done.iter().map(|task| task.id.clone())),
        );
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && tasks
                .iter()
                .filter(|task| picked.contains(&task.id))
                .all(|task| task.starred_at.is_some());

        let cycle = b.door.hour_cycle();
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
                    ..RowExtra::new(cycle)
                },
            )];
            for sub in subs.into_iter().flatten() {
                if sub.status == "done" && !shown.completed {
                    continue;
                }
                rows.push(task_row_full(
                    sel,
                    sub,
                    &today,
                    "list-sub",
                    (selecting, ui.is_picked(&sub.id)),
                    false,
                    RowExtra {
                        indent: true,
                        ..RowExtra::new(cycle)
                    },
                ));
            }
            rows
        };

        let known: std::collections::BTreeSet<&str> =
            sections.iter().map(|section| section.id.as_str()).collect();
        let mut content = Vec::new();
        let loose: Vec<wire::RoomBlock> = open
            .iter()
            .filter(|task| {
                task.section_id
                    .as_deref()
                    .is_none_or(|id| !known.contains(id))
            })
            .flat_map(|task| draw(&mut b.sel, b.ui, task))
            .collect();
        if open.is_empty() && sections.is_empty() && done_count == 0 {
            content.push(blocks::empty(
                glyph("List", ""),
                &words::empty_title(EN),
                &words::empty_body(EN),
                None,
            ));
        }
        if !loose.is_empty() || more_tasks {
            let mut section = blocks::section(&mut b.sel, "section/list-tasks", "").blocks(loose);
            if more_tasks {
                section = section.next_page(&mut b.sel, "list-tasks/more");
            }
            content.push(section.into_block());
        }
        for heading in &sections {
            let rows: Vec<wire::RoomBlock> = open
                .iter()
                .filter(|task| task.section_id.as_deref() == Some(heading.id.as_str()))
                .flat_map(|task| draw(&mut b.sel, b.ui, task))
                .collect();
            content.push(
                blocks::section(
                    &mut b.sel,
                    &format!("section/s/{}", heading.id),
                    &heading.title,
                )
                .blocks(rows)
                .into_block(),
            );
        }
        if self.capturing {
            let [row, keys] = capture_row(b, &self.id);
            place_capture(b, &mut content, row);
            content.push(keys);
        } else {
            content.push(
                blocks::row(
                    &mut b.sel,
                    "list/new",
                    &words::add_task(EN),
                    Handler::Tag(CAPTURE_OPEN.to_owned()),
                )
                .mark(blocks::glyph_mark("Plus", ""))
                .into_block(),
            );
        }
        if done_count > 0 {
            let toggle = blocks::action(
                &mut b.sel,
                "completed/toggle",
                &if shown.completed {
                    words::completed_hide(EN)
                } else {
                    words::completed_show(EN)
                },
                "",
                Handler::Tag("view:completed".to_owned()),
            );
            let rows: Vec<wire::RoomBlock> = drawn_done
                .iter()
                .map(|task| {
                    task_row(
                        &mut b.sel,
                        b.door.hour_cycle(),
                        task,
                        &today,
                        "list-done",
                        selecting,
                        b.ui.is_picked(&task.id),
                    )
                })
                .collect();
            let mut completed = blocks::section(
                &mut b.sel,
                "section/completed",
                &words::completed_count(EN, done_count.unsigned_abs()),
            )
            .trailing(toggle)
            .blocks(rows);
            if !self.done_ids.is_empty() {
                completed = completed.trailing_after(blocks::action(
                    &mut b.sel,
                    "completed/clear-key",
                    &words::completed_clear_short(EN),
                    "",
                    Handler::Tag("completed:clear".to_owned()),
                ));
            }
            content.push(completed.into_block());
        }

        let mut new_section = super::more::row(
            &mut b.sel,
            "menu/new-section",
            &words::menu_new_section(EN),
            &words::menu_new_section_meta(EN),
            "Rows",
            Handler::Open(format!("reminders/list/{}/sections/new", self.id)),
        );
        new_section.chevron = false;
        let mut items = vec![new_section];
        let mut show_item = super::more::row(
            &mut b.sel,
            "menu/show-completed",
            &if shown.completed {
                words::menu_hide_completed(EN)
            } else {
                words::menu_show_completed(EN)
            },
            &words::completed_count(EN, done_count.unsigned_abs()),
            "Check",
            Handler::Tag("view:completed".to_owned()),
        );
        show_item.chevron = false;
        items.push(show_item);
        let mut edit = super::more::row(
            &mut b.sel,
            "menu/edit-list",
            &words::edit_list(EN),
            &words::edit_list_meta(EN),
            "Pencil",
            Handler::Open(format!("reminders/list/{}/style", self.id)),
        );
        edit.chevron = false;
        items.push(edit);
        if !self.done_ids.is_empty() {
            let mut clear = super::more::row(
                &mut b.sel,
                "completed/clear",
                &words::completed_clear(EN),
                "",
                "XCircle",
                Handler::Tag("completed:clear".to_owned()),
            );
            clear.chevron = false;
            items.push(clear);
        }
        let mut trash = super::more::row(
            &mut b.sel,
            "menu/trash-list",
            &shared::trash_move(EN),
            "",
            "Trash",
            Handler::Open(format!("reminders/list/{}/trash-confirm", self.id)),
        );
        trash.destructive = true;
        trash.chevron = false;
        items.push(trash);
        let mut menu = blocks::menu(
            "list/menu",
            vec![blocks::menu_section("", items)],
            &mut b.sel,
        );
        menu.title.clone_from(&list.title);
        menu.sheet = true;
        let funnel = view::funnel(&mut b.sel, shown, false);

        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let mut page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&list.title)
            .back(&mut b.sel, &words::app_title(EN));
        page = funnel_key(page, b, funnel, self.capturing);
        page = view_chip(page, &mut b.sel, shown, false);
        page = if self.capturing {
            capture_key(page, &mut b.sel, true)
        } else {
            page.menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
        };
        page.selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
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
        if let Some(outcome) = capture_on(&mut self.capturing, e, tag, input, Landing::Under(&id)) {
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
            _ => {
                if tag.starts_with("next:") {
                    self.loaded = self.loaded.saturating_add(50);
                }
                Outcome::default()
            }
        }
    }
}

/// "Catch up" from Today's Overdue heading: the overdue reminders and one verb, Complete all.
#[derive(Default)]
struct CatchUp {
    ids: Vec<String>,
}

impl RoomScreen for CatchUp {
    fn key(&self) -> String {
        CATCH_UP.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let tasks = match today_tasks(b, &today, 0) {
            Ok((tasks, _)) => tasks,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, CATCH_UP)
                    .title(&words::catch_up(EN))
                    .back(&mut b.sel, &words::list_today(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let overdue: Vec<&reads::TaskSummary> = tasks
            .iter()
            .filter(|task| {
                task_due_day(
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                )
                .is_some_and(|day| day < today)
            })
            .collect();
        self.ids = overdue.iter().map(|task| task.id.clone()).collect();
        let content = if overdue.is_empty() {
            vec![blocks::empty(
                glyph("Check", ""),
                &words::empty_title(EN),
                &words::empty_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = overdue
                .iter()
                .map(|task| {
                    task_row_in(
                        &mut b.sel,
                        b.door.hour_cycle(),
                        task,
                        &today,
                        "task",
                        (false, false),
                        true,
                    )
                })
                .collect();
            let all = blocks::action(
                &mut b.sel,
                "catch-up/complete-all",
                &words::complete_all(EN),
                "Check",
                Handler::Tag("catch-up:all".to_owned()),
            );
            vec![
                blocks::section(&mut b.sel, "section/overdue", &words::section_overdue(EN))
                    .count_label(&overdue.len().to_string())
                    .trailing(all)
                    .blocks(rows)
                    .into_block(),
            ]
        };
        room(wire::RoomKind::PushedPage, CATCH_UP)
            .title(&words::catch_up(EN))
            .back(&mut b.sel, &words::list_today(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if tag != "catch-up:all" {
            return Outcome::default();
        }
        let acts: Vec<Act> = self
            .ids
            .iter()
            .map(|id| Act::new("task.complete", json!({ "id": id })))
            .collect();
        let undo = match e.door.act_together(&acts) {
            Ok(undo) => undo,
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        let completed = u64::try_from(acts.len()).unwrap_or(u64::MAX);
        let mut outcome = Outcome::done(&words::status_caught_up(EN, completed), undo);
        outcome.nav = super::screen::Nav::Pop;
        outcome
    }
}

/// A list's New section (`ListMenu.dc.html`): one heading, added last.
#[derive(Default)]
struct NewSectionForm {
    list_id: String,
    error: Option<String>,
}

impl RoomScreen for NewSectionForm {
    fn key(&self) -> String {
        format!("reminders/list/{}/sections/new", self.list_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_section_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .hint(&words::field_section_hint(EN))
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
                    .is_some_and(|text| !text.trim().is_empty()),
                drafted: false,
            },
        );
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::menu_new_section(EN))
            .ready(vec![form::form(
                vec![title.build()],
                Vec::new(),
                Save::Explicit(save),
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
        match e.door.act(&Act::new(
            "task_list.section_add",
            json!({ "id": self.list_id, "title": heading }),
        )) {
            Ok(done) => {
                let mut outcome = Outcome::done(&words::status_section_added(EN), done.undo);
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
            || NEW_LIST.to_owned(),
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
        .hint(&words::field_list_name_hint(EN))
        .preview(blocks::glyph(&self.mark, &self.color))
        .required();
        if let Some(err) = &self.error {
            title = title.error(err);
        }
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
                save_enabled: b
                    .ui
                    .fields
                    .value("title")
                    .is_some_and(|title| !title.trim().is_empty()),
                dirty: self.dirty(&b.ui.fields),
                drafted: self.drafted,
            },
        );
        let form_block = form::form(
            vec![title.build(), color.build(), icon.build()],
            Vec::new(),
            Save::Explicit(save_spec),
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
                for act in &acts {
                    match e.door.act(act) {
                        Ok(done) => last = Some(done),
                        Err(refused) => return Outcome::refuse(&refused.0),
                    }
                }
                self.clear_draft(e.door);
                let Some(done) = last else {
                    return Outcome::pop();
                };
                Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: if self.editing.is_some() {
                            done.sentence
                        } else {
                            words::status_list_created(EN)
                        },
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

struct TrashListConfirm {
    id: String,
}

impl RoomScreen for TrashListConfirm {
    fn key(&self) -> String {
        format!("reminders/list/{}/trash-confirm", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let held = b
            .run(
                &entity_reads::HELD_COUNTS,
                &Args::new().text("home", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let tasks: i64 = held
            .iter()
            .filter(|h| h.kind == "task")
            .map(|h| h.count)
            .sum();
        let body = if tasks > 0 {
            words::trash_list_body(EN, u64::try_from(tasks).unwrap_or(0))
        } else {
            words::trash_list_empty_body(EN)
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::trash_list_title(EN),
                body: &body,
                warning: "",
                confirm_label: &shared::trash_move(EN),
                confirm: Handler::Tag("confirm:trash".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::trash_list_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "confirm:trash" {
            let act = Act::new("entity.trash", json!({ "ids": [self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Leave(self.id.clone()),
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct TaskDetailRoom {
    id: String,
}

impl RoomScreen for TaskDetailRoom {
    fn leaves_for_app_page(&self) -> bool {
        true
    }

    fn key(&self) -> String {
        format!("reminders/task/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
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
            b.run(&reads::SUBTASKS, &Args::new().text("task_id", &self.id))
                .map(|a| a.rows)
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
            .run(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let rev_head = b
            .run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next());

        let today = b.door.today();
        let is_done = task.status == "done";
        let starred = task.starred_at.is_some();

        let done_act = if is_done {
            Act::new("task.reopen", json!({ "id": self.id }))
        } else {
            Act::new("task.complete", json!({ "id": self.id }))
        };
        let star_act = if starred {
            Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        } else {
            Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        };

        let star_label = if starred {
            words::action_unstar(EN)
        } else {
            words::action_star(EN)
        };
        let mut menu_items = vec![
            blocks::iconed_item(
                blocks::menu_item(
                    &mut b.sel,
                    "menu/share",
                    &shared::kit_share(EN),
                    Handler::Tag("task:share".to_owned()),
                ),
                "Share",
            ),
            blocks::iconed_item(
                blocks::menu_item(&mut b.sel, "menu/star", &star_label, Handler::Act(star_act)),
                "Star",
            ),
        ];
        if !is_done && task.due.is_some() {
            menu_items.push(blocks::menu_item(
                &mut b.sel,
                "menu/snooze",
                &words::action_snooze(EN),
                Handler::Tag("task:snooze".to_owned()),
            ));
        }
        let mut trash = blocks::iconed_item(
            blocks::menu_item(
                &mut b.sel,
                "menu/trash",
                &shared::trash_move(EN),
                Handler::Tag("task:trash".to_owned()),
            ),
            "Trash",
        );
        trash.destructive = true;
        menu_items.push(trash);
        let page_menu = blocks::menu(
            "task/menu",
            vec![blocks::menu_section("", menu_items)],
            &mut b.sel,
        );

        let check = blocks::check_mark(
            &mut b.sel,
            "task/done",
            if is_done {
                wire::RoomCheckState::On
            } else {
                wire::RoomCheckState::Off
            },
            Handler::Act(done_act),
        );
        let mut hero = blocks::hero(&task.title).leading().mark(check);
        if starred {
            hero = hero.starred(&words::row_star(EN));
        }
        if let Some(desc) = task.description.as_deref().filter(|s| !s.is_empty()) {
            hero = hero.line(desc);
        }
        let mut content = vec![hero.block()];

        let time = task_due_time(
            task.due.as_deref(),
            task.due_timing.as_deref(),
            task.zone.as_deref(),
        );
        let due_day = task_due_day(
            task.due.as_deref(),
            task.due_timing.as_deref(),
            task.zone.as_deref(),
        );
        let text = wire::RoomFactKind::Text;
        let mut facts = Vec::new();
        let due = match due_day.as_deref() {
            None => words::date_none(EN),
            Some(day) => {
                let date = civil::long_day(EN, day);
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
        facts.push(due);
        let repeat = task.rule.as_deref().map_or_else(
            || words::repeat_none(EN),
            |rule| super::schedule_words::repeat(EN, rule),
        );
        facts.push(blocks::fact(&words::field_repeat(EN), &repeat, text));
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
        if let Some(pm) = &parent_meta
            && pm.kind == "task_list"
        {
            facts.push(blocks::fact(&words::field_list(EN), &pm.title, text));
        }
        facts.push(blocks::fact(
            &words::field_priority(EN),
            &priority_label(task.priority),
            text,
        ));
        let tags = b
            .run(
                &centraid_domain::apps::notes::NOTE_TAGS,
                &Args::new().text("id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        if !tags.is_empty() {
            let titles = tags
                .iter()
                .map(|tag| tag.title.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            facts.push(blocks::fact(&words::row_tags(EN), &titles, text));
        }
        if let Some(sched) = &task.scheduled_on {
            facts.push(blocks::fact(
                &words::fact_scheduled(EN),
                &civil::long_day(EN, sched),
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
        content.push(blocks::inline_facts(facts));

        if !is_subtask && !subtasks.is_empty() {
            let rows: Vec<wire::RoomBlock> = subtasks
                .iter()
                .map(|sub| {
                    task_row(
                        &mut b.sel,
                        b.door.hour_cycle(),
                        sub,
                        &today,
                        "sub",
                        false,
                        false,
                    )
                })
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
            if let Some(mut linked) = connected.linked {
                if let Some(wire::room_block::Kind::Linked(held)) = linked.kind.as_mut() {
                    held.heading = words::section_linked(EN);
                }
                content.push(linked);
            }
            content.extend(connected.mentioned);
            content.extend(connected.unlinked);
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

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if tag == "task:share" {
            let Ok(reader) = e.door.reader() else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            let Some(task) = reader
                .run(&reads::BY_ID, &Args::new().text("id", &self.id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
            else {
                return Outcome::refuse(&shared::share_failed(EN));
            };
            return super::export::share(
                &task.title,
                "task",
                task.description.as_deref(),
                &words::task_shared(EN),
            );
        }
        if tag == "task:snooze" {
            return snooze_task(e, &self.id);
        }
        let id = self.id.clone();
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&id), tag) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle_unlink(e, tag, &self.id) {
            return outcome;
        }
        if tag == "task:trash" {
            let act = Act::new("entity.trash", json!({ "ids": [self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

fn valid_due(value: &str) -> bool {
    civil::epoch_day_of(value).is_some()
        || (value.len() == 16 && centraid_vault::time::zone::parse_wall_iso(value).is_some())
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

/// The trailing date and time the shared quick-add parser reads: `today`, `tomorrow`, a full date and
/// a clock time. `words` is the input without them.
pub(super) struct TypedWhen {
    pub words: String,
    /// The date as the member is told it, and its day.
    pub date: Option<(String, String)>,
    pub time: Option<String>,
}

pub(super) fn read_when(title: &str, today: &str, tomorrow: &str) -> TypedWhen {
    let mut tokens: Vec<&str> = title.split_whitespace().collect();
    let spaced = match tokens.as_slice() {
        [.., clock, half] if half.eq_ignore_ascii_case("am") || half.eq_ignore_ascii_case("pm") => {
            typed_time(&format!("{clock}{half}"))
        }
        _ => None,
    };
    let taken = if spaced.is_some() { 2 } else { 1 };
    let time = spaced.or_else(|| tokens.last().and_then(|last| typed_time(last)));
    if time.is_some() {
        tokens.truncate(tokens.len() - taken);
        if tokens.last().is_some_and(|w| w.eq_ignore_ascii_case("at")) {
            tokens.pop();
        }
    }
    let date = tokens.last().and_then(|last| {
        let lower = last.to_ascii_lowercase();
        if lower == "today" {
            Some((shared::today(EN), today.to_owned()))
        } else if lower == "tomorrow" {
            Some((shared::tomorrow(EN), tomorrow.to_owned()))
        } else if last.len() == 10
            && last.as_bytes()[4] == b'-'
            && last.as_bytes()[7] == b'-'
            && last
                .bytes()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
            && centraid_domain::civil::shift_day(last, 0).is_some()
        {
            Some(((*last).to_owned(), (*last).to_owned()))
        } else {
            coming_weekday(&tokens, today)
        }
    });
    if date.is_some() {
        tokens.pop();
        if tokens.last().is_some_and(|w| w.eq_ignore_ascii_case("on")) {
            tokens.pop();
        }
    }
    TypedWhen {
        words: tokens.join(" "),
        date,
        time,
    }
}

/// The ISO number of a word naming a day. "Sat", "Sun" and "Wed" are English words too, so they name
/// one only with their capital.
fn weekday_of(word: &str) -> Option<u32> {
    Some(match word.to_ascii_lowercase().as_str() {
        "monday" | "mon" => 1,
        "tuesday" | "tue" | "tues" => 2,
        "wednesday" => 3,
        "wed" if word.starts_with('W') => 3,
        "thursday" | "thu" | "thur" | "thurs" => 4,
        "friday" | "fri" => 5,
        "saturday" => 6,
        "sat" if word.starts_with('S') => 6,
        "sunday" => 7,
        "sun" if word.starts_with('S') => 7,
        _ => return None,
    })
}

/// A bare weekday at the end is the next such day, today excluded. It stays unread after a word that
/// says which one ("next Friday") or offers another ("tomorrow or Friday").
fn coming_weekday(tokens: &[&str], today: &str) -> Option<(String, String)> {
    const QUALIFIERS: &[&str] = &[
        "next", "last", "this", "every", "each", "or", "and", "to", "until", "till", "before",
        "after", "since", "from", "by",
    ];
    let (last, before) = tokens.split_last()?;
    let wanted = weekday_of(last)?;
    let before = match before.split_last() {
        Some((on, rest)) if on.eq_ignore_ascii_case("on") => rest,
        _ => before,
    };
    let qualified = before
        .last()
        .is_some_and(|word| QUALIFIERS.iter().any(|q| word.eq_ignore_ascii_case(q)));
    let another = before.iter().any(|word| {
        weekday_of(word).is_some()
            || word.eq_ignore_ascii_case("today")
            || word.eq_ignore_ascii_case("tomorrow")
    });
    if qualified || another {
        return None;
    }
    let now = crate::kit::civil::iso_weekday_of(today)?;
    let ahead = (wanted + 6 - now) % 7 + 1;
    let day = centraid_domain::civil::shift_day(today, i64::from(ahead))?;
    Some((crate::kit::civil::weekday_full(EN, &day), day))
}

/// The live title editor lifts a date out as it is typed, so a last word that may still be growing
/// ("Fri" on the way to "Fridge") waits for a space after it.
fn still_typing_weekday(text: &str) -> bool {
    !text.ends_with(char::is_whitespace)
        && text
            .split_whitespace()
            .last()
            .and_then(weekday_of)
            .is_some()
}

fn extract_typed_date(
    title: &str,
    today: &str,
    tomorrow: &str,
) -> Option<(String, String, String)> {
    let TypedWhen { words, date, time } = read_when(title, today, tomorrow);
    if words.is_empty() {
        return None;
    }
    match (date, time) {
        (Some((label, day)), None) => Some((words, label, day)),
        (date, Some(time)) => {
            let (label, day) = date.unwrap_or_else(|| (shared::today(EN), today.to_owned()));
            Some((words, format!("{label}, {time}"), format!("{day}T{time}")))
        }
        (None, None) => None,
    }
}

/// "10am", "6:30pm" or "18:00" as `HH:MM`. A bare number is not a time.
fn typed_time(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let (digits, half) = if let Some(rest) = lower.strip_suffix("am") {
        (rest, Some(0))
    } else if let Some(rest) = lower.strip_suffix("pm") {
        (rest, Some(12))
    } else {
        (lower.as_str(), None)
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute.parse::<u32>().ok()?),
        Some(_) => return None,
        None if half.is_some() => (digits, 0),
        None => return None,
    };
    let mut hour = hour.parse::<u32>().ok()?;
    if let Some(add) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + add;
    }
    (hour < 24 && minute < 60).then(|| format!("{hour:02}:{minute:02}"))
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
    let explicit_iso = tokens.iter().any(|token| {
        token.len() == 10
            && token.as_bytes().get(4) == Some(&b'-')
            && token.as_bytes().get(7) == Some(&b'-')
            && token
                .bytes()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    });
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
        token.len() == 10
            && token.as_bytes().get(4) == Some(&b'-')
            && token.as_bytes().get(7) == Some(&b'-')
            && token
                .bytes()
                .enumerate()
                .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
            && crate::kit::civil::epoch_day_of(token).is_none()
    })
}

fn valid_quick_date(text: &str) -> bool {
    centraid_domain::civil::shift_day(text, 0).is_some()
}

#[cfg(test)]
mod quick_add_tests {
    use super::{contains_date_word, contains_invalid_explicit_date, extract_typed_date};

    #[test]
    fn quick_add_reads_a_trailing_time_and_never_a_bare_number() {
        let read = |text| extract_typed_date(text, "2026-11-27", "2026-11-28");
        assert_eq!(
            read("Get passport photos tomorrow 10am"),
            Some((
                "Get passport photos".to_owned(),
                "Tomorrow, 10:00".to_owned(),
                "2026-11-28T10:00".to_owned(),
            ))
        );
        assert_eq!(
            read("Call the bank at 18:30").map(|(_, _, due)| due),
            Some("2026-11-27T18:30".to_owned())
        );
        assert_eq!(read("Buy eggs 12"), None);
        assert_eq!(
            read("Meet at 1 pm").map(|(_, _, due)| due),
            Some("2026-11-27T13:00".to_owned())
        );
        assert_eq!(
            read("Meet 1:30 pm").map(|(_, _, due)| due),
            Some("2026-11-27T13:30".to_owned())
        );
        assert_eq!(
            read("Page 3 1pm").map(|(title, _, _)| title),
            Some("Page 3".to_owned())
        );
        assert_eq!(read("Meet at 13pm"), None);
    }

    #[test]
    fn quick_add_parses_only_a_clear_trailing_date_and_validates_it() {
        assert_eq!(
            extract_typed_date("Pick up library books tomorrow", "2026-11-27", "2026-11-28"),
            Some((
                "Pick up library books".to_owned(),
                "Tomorrow".to_owned(),
                "2026-11-28".to_owned(),
            ))
        );
        assert_eq!(
            extract_typed_date("Renew permit on 2026-12-02", "2026-11-27", "2026-11-28"),
            Some((
                "Renew permit".to_owned(),
                "2026-12-02".to_owned(),
                "2026-12-02".to_owned(),
            ))
        );
        assert_eq!(
            extract_typed_date(
                "Pick up books tomorrow or Friday",
                "2026-11-27",
                "2026-11-28"
            ),
            None,
            "ambiguous input stays as entered for review and does not set a due date"
        );
        assert!(contains_date_word("Pick up books tomorrow or Friday"));
        assert!(!contains_date_word("Pick up library books"));
        assert!(!contains_date_word("Call May"));
        assert!(!contains_date_word("Plan next sprint"));
        assert!(!contains_date_word("Send it Monday"));
        assert!(contains_date_word("Choose Monday or Tuesday"));
        assert!(contains_date_word("Plan next May"));
        assert!(contains_date_word("Review next week"));
        assert!(contains_date_word("Pay rent May 5"));
        assert_eq!(
            extract_typed_date("Pick up books 2026-99-99", "2026-11-27", "2026-11-28"),
            None,
            "invalid dates never become due dates"
        );
        assert!(contains_date_word("Pick up books 2026-99-99"));
    }

    #[test]
    fn a_trailing_bare_weekday_is_the_next_such_day() {
        let read = |text| extract_typed_date(text, "2026-11-27", "2026-11-28");
        assert_eq!(
            read("Lunch with Maya Friday 1pm"),
            Some((
                "Lunch with Maya".to_owned(),
                "Friday, 13:00".to_owned(),
                "2026-12-04T13:00".to_owned(),
            )),
            "today is a Friday, so Friday is a week on"
        );
        assert_eq!(
            read("Call the bank on Mon").map(|(title, _, due)| (title, due)),
            Some(("Call the bank".to_owned(), "2026-11-30".to_owned()))
        );
        assert_eq!(
            read("Water plants Sat").map(|(_, _, due)| due),
            Some("2026-11-28".to_owned())
        );
        for unread in [
            "Lunch next Friday",
            "Gym every Monday",
            "Finish before Fri",
            "Pick up books today or on Friday",
            "Sit in the sun",
            "Buy a fridge",
        ] {
            assert_eq!(read(unread), None, "{unread}");
        }
        assert!(super::still_typing_weekday("Buy a Fri"));
        assert!(!super::still_typing_weekday("Call Friday "));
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

fn repeat_choice(rule: Option<&str>) -> String {
    match rule {
        None => "none".to_owned(),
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
        60 => words::alert_1_hour(EN),
        1440 => words::alert_1_day(EN),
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

struct TaskForm {
    /// Empty for a new reminder.
    editing_id: String,
    drafted: bool,
    expected_rev: Option<i64>,
    parent_id: Option<String>,
    loaded_parent: Option<String>,
    is_subtask: bool,
    loaded: bool,
    priority: String,
    starred: bool,
    loaded_starred: bool,
    stale_rev: bool,
    capturing: bool,
    date_chip: Option<(String, String)>,
    title_error: Option<String>,
    date_error: Option<String>,
    loaded_values: Vec<String>,
    date_needs_review: bool,
    preview_confirm: bool,
    original_due: Option<String>,
    due_timing: Option<String>,
    due_zone: Option<String>,
    all_day: bool,
    repeat: String,
    loaded_rule: Option<String>,
    alert: String,
    alert2: String,
    loaded_alerts: Vec<String>,
    more: bool,
    location_proximity: String,
    loaded_location: (String, String, String, String, String),
    location_error: Option<String>,
}

impl TaskForm {
    fn edit_task(id: String) -> Self {
        Self {
            editing_id: id,
            drafted: false,
            expected_rev: None,
            parent_id: None,
            loaded_parent: None,
            is_subtask: false,
            loaded: false,
            priority: "0".to_owned(),
            starred: false,
            loaded_starred: false,
            stale_rev: false,
            capturing: false,
            date_chip: None,
            title_error: None,
            date_error: None,
            loaded_values: Vec::new(),
            date_needs_review: false,
            preview_confirm: false,
            original_due: None,
            due_timing: None,
            due_zone: None,
            all_day: false,
            repeat: "none".to_owned(),
            loaded_rule: None,
            alert: "none".to_owned(),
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

    fn keep_draft(&mut self, e: &Event<'_>) {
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
        self.all_day = held.get("all_day").and_then(Value::as_bool).unwrap_or(true);
        self.drafted = true;
    }

    fn add(&mut self, e: &mut Event<'_>) -> Outcome {
        let Some(mut payload) = self.payload(e) else {
            return Outcome::default();
        };
        payload.insert("parent_id".to_owned(), json!(self.parent_id));
        if !e.ui.fields.value("due").unwrap_or("").is_empty() {
            e.door.want_alerts();
        }
        match e.door.act(&Act::new("task.add", Value::Object(payload))) {
            Ok(done) => {
                super::draft::clear(e.door, TASK_DRAFT);
                Outcome {
                    nav: super::screen::Nav::Pop,
                    ..Outcome::done(&words::status_task_created(EN), done.undo)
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
            self.repeat.clone(),
            self.alert.clone(),
            self.alert2.clone(),
            self.location_proximity.clone(),
        ]);
        values
    }

    fn is_dirty(&self, fields: &super::field::Fields) -> bool {
        self.values(fields) != self.loaded_values
    }

    /// The leads the two alert menus name, each once, smallest first.
    fn chosen_alerts(&self) -> Vec<i64> {
        let mut leads: Vec<i64> = [&self.alert, &self.alert2]
            .iter()
            .filter_map(|code| code.parse::<i64>().ok())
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
        let due = match (task.due.as_deref(), task.due_timing.as_deref()) {
            (Some(due), Some(timing @ ("zoned" | "floating"))) => {
                civil::editor_wall(due, timing, task.zone.as_deref(), b.door.time_zone())
                    .unwrap_or_default()
            }
            _ => task_due_day(
                task.due.as_deref(),
                task.due_timing.as_deref(),
                task.zone.as_deref(),
            )
            .unwrap_or_default(),
        };
        self.all_day = !matches!(task.due_timing.as_deref(), Some("zoned" | "floating"));
        self.original_due = Some(due.clone());
        self.due_timing.clone_from(&task.due_timing);
        self.due_zone.clone_from(&task.zone);
        b.ui.fields.get_or("due", &due);
        b.ui.fields.get_or("url", task.url.as_deref().unwrap_or(""));
        b.ui.fields
            .get_or("notes", task.description.as_deref().unwrap_or(""));
        self.priority = task.priority.to_string();
        self.starred = task.starred_at.is_some();
        self.loaded_starred = self.starred;
        self.repeat = repeat_choice(task.rule.as_deref());
        self.loaded_rule.clone_from(&task.rule);
        let mut leads = alerts.iter().map(|alert| alert.offset_min.to_string());
        self.alert = leads.next().unwrap_or_else(|| "none".to_owned());
        self.alert2 = leads.next().unwrap_or_else(|| "none".to_owned());
        self.loaded_alerts = alerts.iter().map(|a| a.offset_min.to_string()).collect();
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

    fn due_field(&self, b: &mut Build<'_>) -> wire::RoomField {
        let due_value = b.ui.fields.value("due").unwrap_or("").to_owned();
        let day = due_value.get(..10);
        let display = match day {
            None => words::date_none(EN),
            Some(day) => {
                let date = civil::short_day(EN, day);
                match due_value.get(11..16).filter(|_| !self.all_day) {
                    Some(time) => format!("{date} · {}", b.door.time_at(time)),
                    None => date,
                }
            }
        };
        let mut due = form::moment(
            &mut b.sel,
            b.door.hour_cycle(),
            "due",
            &words::field_due(EN),
            wire::RoomMoment {
                kind: if self.all_day {
                    wire::RoomMomentKind::Day as i32
                } else {
                    wire::RoomMomentKind::DayTime as i32
                },
                value: if self.all_day {
                    day.unwrap_or("").to_owned()
                } else {
                    due_value.clone()
                },
                display,
                chips: true,
                day_label: day.map(|day| civil::long_day(EN, day)).unwrap_or_default(),
                time_label: due_value
                    .get(11..16)
                    .filter(|_| !self.all_day)
                    .map(|time| b.door.time_at(time))
                    .unwrap_or_default(),
                ..wire::RoomMoment::default()
            },
        );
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
        if let Some(rule) = self.loaded_rule.as_deref()
            && repeat_choice(Some(rule)) == "custom"
        {
            options.push(blocks::option(
                "custom",
                &super::schedule_words::repeat(EN, rule),
                self.repeat == "custom",
            ));
        }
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
        let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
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
        if self.original_due.as_deref() != Some(due.as_str()) {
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
                let Some(instant) =
                    civil::editor_instant(&due, zone.as_deref(), e.door.time_zone())
                else {
                    self.date_error = Some(words::date_invalid(EN));
                    return None;
                };
                payload.insert("due".to_owned(), Value::String(instant));
                payload.insert("zone".to_owned(), json!(zone));
            } else {
                payload.insert("due".to_owned(), Value::String(due.clone()));
            }
        }
        let rule = repeat_rule(&self.repeat);
        if self.repeat != "custom" && rule != self.loaded_rule.as_deref() {
            payload.insert("rule".to_owned(), rule.map_or(Value::Null, |r| json!(r)));
        }
        // The vault refuses an alert on a reminder with no due, and clearing the due takes the
        // alerts with it, so alerts are stated only beside a due.
        if !due.is_empty() {
            let leads = self.chosen_alerts();
            let loaded: Vec<i64> = self
                .loaded_alerts
                .iter()
                .filter_map(|lead| lead.parse().ok())
                .collect();
            if leads != loaded {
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
            } else if let Some(v) = loc_lat_s.parse::<f64>().ok().filter(|v| v.is_finite()) {
                Some(v)
            } else {
                self.location_error = Some(words::location_invalid_number(EN));
                return None;
            };
            let lon = if loc_lon_s.is_empty() {
                None
            } else if let Some(v) = loc_lon_s.parse::<f64>().ok().filter(|v| v.is_finite()) {
                Some(v)
            } else {
                self.location_error = Some(words::location_invalid_number(EN));
                return None;
            };
            let radius = if loc_radius_s.is_empty() {
                None
            } else if let Some(v) = loc_radius_s.parse::<f64>().ok().filter(|v| v.is_finite()) {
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
    fn priority_field(&self, b: &mut Build<'_>) -> wire::RoomField {
        form::choice(
            &mut b.sel,
            "priority",
            &words::field_priority(EN),
            wire::RoomChoiceStyle::Menu,
            vec![
                blocks::option("0", &words::priority_none(EN), self.priority == "0"),
                blocks::option("7", &words::priority_low(EN), self.priority == "7"),
                blocks::option("5", &words::priority_medium(EN), self.priority == "5"),
                blocks::option("1", &words::priority_high(EN), self.priority == "1"),
            ],
        )
        .build()
    }

    /// Tags, subtasks and attachments, which act at once rather than on Save.
    fn more_blocks(&mut self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let id = self.editing_id.clone();
        let mut content = vec![super::organize::tag_row(b, &id, &words::row_tags(EN))?];
        if !self.is_subtask {
            let subtasks = b
                .run(&reads::SUBTASKS, &Args::new().text("task_id", &id))
                .map_err(|error| error.0)?
                .rows;
            let today = b.door.today();
            let mut rows: Vec<wire::RoomBlock> = subtasks
                .iter()
                .map(|sub| {
                    task_row(
                        &mut b.sel,
                        b.door.hour_cycle(),
                        sub,
                        &today,
                        "sub",
                        false,
                        false,
                    )
                })
                .collect();
            let mut pinned = None;
            if self.capturing {
                let [row, keys] = capture_row(b, &id);
                rows.push(row);
                pinned = Some(keys);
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
            .run(&entity_reads::ATTACHMENTS, &Args::new().text("id", &id))
            .map_err(|error| error.0)?
            .rows;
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
        if self.is_new() {
            NEW_TASK.to_owned()
        } else {
            format!("reminders/task/{}/edit", self.editing_id)
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if self.is_new() {
                self.loaded_values = self.values(&b.ui.fields);
                self.restore_draft(b);
            } else {
                let id = self.editing_id.clone();
                if let Err(sentence) = self.load_task(b, &id) {
                    return self.failed(b, &sentence);
                }
                self.loaded_values = self.values(&b.ui.fields);
            }
            self.loaded = true;
        }
        if std::mem::take(&mut self.stale_rev) {
            let id = self.editing_id.clone();
            if let Ok(answer) = b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", &id))
                && let Some(head) = answer.rows.first()
            {
                self.expected_rev = Some(head.seq);
            }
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
        .hint(&words::field_title_hint(EN))
        .required()
        .title();
        if let Some((label, _)) = &self.date_chip {
            title = title.chip(blocks::removable_chip(
                &mut b.sel,
                "field/title/date-chip",
                label,
                Handler::Tag("chip:remove-date".to_owned()),
            ));
        }
        if self.preview_confirm
            && let Some(date) = b.ui.fields.value("due")
        {
            title = title.note(&fill(&words::quick_add_preview(EN), &[("date", date)]));
        }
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
            .hint(&words::field_notes_hint(EN))
            .mentions(notes_sheet)
            .build(),
            form::toggle(
                &mut b.sel,
                "all_day",
                &words::field_all_day(EN),
                self.all_day,
            )
            .build(),
            self.due_field(b),
            self.repeat_field(b),
        ];
        if !b.ui.fields.value("due").unwrap_or("").is_empty() {
            let mut alert = form::choice(
                &mut b.sel,
                "alert",
                &words::field_alert(EN),
                wire::RoomChoiceStyle::Menu,
                alert_options(&self.alert, self.all_day, b.door.hour_cycle()),
            );
            if self.all_day && self.alert != "none" {
                alert = alert.hint(&fill(
                    &words::day_alert_hint(EN),
                    &[(
                        "time",
                        &b.door.time_at(centraid_vault::alerts::DAY_ALERT_TIME),
                    )],
                ));
            }
            if self.alert != "none"
                && let Some((line, open)) = super::notify_words::alert_note(b)
            {
                alert = alert.note(&line).accessory(open);
            }
            fields.push(alert.build());
            if self.alert != "none" {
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
        form::cards(&mut fields, &["all_day", organise, "more"]);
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

    fn take_words(&mut self, e: &mut Event<'_>, words: &str) {
        e.ui.fields.reset("title", super::home_add::one_line(words));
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
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if super::mention::pick(&mut e.ui.fields, "notes", tag).is_some() {
            return Outcome::default();
        }
        let id = self.editing_id.clone();
        if !self.is_new()
            && let Some(outcome) = super::attachments::on(e, tag, input, &id)
                .or_else(|| super::organize::tag_on(e, std::slice::from_ref(&id), tag))
                .or_else(|| capture_on(&mut self.capturing, e, tag, input, Landing::Under(&id)))
        {
            self.stale_rev = true;
            return outcome;
        }
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        match tag {
            "title" if self.is_new() => Outcome::default(),
            "title" => {
                if let Input::Text(text) = input {
                    let read = extract_typed_date(
                        text,
                        &e.door.today(),
                        &e.door.shift_day(&e.door.today(), 1),
                    );
                    if let Some((clean, label, iso)) = read.filter(|_| !still_typing_weekday(text))
                    {
                        if let Some(f) = e.ui.fields.get_mut("title") {
                            f.set(&clean);
                        }
                        e.ui.fields.get_or("due", "");
                        if let Some(f) = e.ui.fields.get_mut("due") {
                            f.set(&iso);
                        }
                        self.all_day = iso.len() <= 10;
                        self.date_chip = Some((label, iso));
                        self.date_needs_review = false;
                        self.preview_confirm = false;
                    } else {
                        let retained_explicit_choice = self.preview_confirm;
                        if !retained_explicit_choice
                            && self.date_chip.is_some()
                            && let Some(due) = e.ui.fields.get_mut("due")
                        {
                            // A previously inferred date must not survive after the member
                            // replaces its title with a conflicting or date-free phrase.
                            due.set("");
                        }
                        self.date_needs_review =
                            contains_date_word(text) && !retained_explicit_choice;
                        if !retained_explicit_choice {
                            self.preview_confirm = false;
                            self.date_chip = None;
                        }
                    }
                }
                Outcome::default()
            }
            "chip:remove-date" => {
                self.date_chip = None;
                self.date_needs_review = false;
                if let Some(f) = e.ui.fields.get_mut("due") {
                    f.set("");
                }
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
            "parent_id" | "priority" | "repeat" | "alert" | "alert2" | "location_proximity" => {
                if let Input::Option(opt) = input {
                    match tag {
                        "parent_id" => self.parent_id = (!opt.is_empty()).then(|| opt.clone()),
                        "priority" => opt.clone_into(&mut self.priority),
                        "repeat" => opt.clone_into(&mut self.repeat),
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
                if contains_date_word(&title) {
                    self.preview_confirm = valid_quick_date(text);
                    self.date_needs_review = !self.preview_confirm;
                    if self.preview_confirm {
                        self.date_chip = Some((text.to_owned(), text.to_owned()));
                    }
                } else {
                    self.date_needs_review = contains_invalid_explicit_date(&title);
                }
                Outcome::default()
            }
            "form:cancel" => {
                if self.is_new() {
                    super::draft::clear(e.door, TASK_DRAFT);
                }
                Outcome::pop()
            }
            "form:save" if self.is_new() => self.add(e),
            "form:save" => {
                if self.date_needs_review {
                    return Outcome::refuse(&words::ambiguous_date_review(EN));
                }
                let Some(mut payload) = self.payload(e) else {
                    return Outcome::default();
                };
                let id = self.editing_id.clone();
                payload.insert("id".to_owned(), Value::String(id.clone()));
                let Some(expected_rev) = self.expected_rev else {
                    return Outcome::refuse(&words::error_not_found(EN));
                };
                payload.insert("expected_rev".to_owned(), json!(expected_rev));
                if self.alert != "none" && !e.ui.fields.value("due").unwrap_or("").is_empty() {
                    e.door.want_alerts();
                }
                let mut done = match e.door.act(&Act::new("task.edit", Value::Object(payload))) {
                    Ok(done) => done,
                    Err(refused) => return Outcome::refuse(&refused.0),
                };
                if !self.is_subtask && self.parent_id != self.loaded_parent {
                    match e.door.act(&Act::new(
                        "entity.move",
                        json!({ "id": id, "parent": self.parent_id }),
                    )) {
                        Ok(moved) => done = moved,
                        Err(refused) => return Outcome::refuse(&refused.0),
                    }
                }
                if self.starred != self.loaded_starred {
                    let command = if self.starred {
                        "flag.set/starred"
                    } else {
                        "flag.clear/starred"
                    };
                    match e.door.act(&Act::new(
                        command,
                        json!({ "flag": "starred", "ids": [id] }),
                    )) {
                        Ok(flagged) => done = flagged,
                        Err(refused) => return Outcome::refuse(&refused.0),
                    }
                }
                Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: words::status_task_saved(EN),
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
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

#[derive(Default)]
struct RemindersTrash {
    loaded: usize,
}

impl RoomScreen for RemindersTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let limit = self.loaded.max(50);
        let ans = match b.reload(&reads::TRASH, &Args::new(), limit) {
            Ok(ans) => ans,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let block = if ans.rows.is_empty() {
            blocks::empty(
                glyph("Trash", ""),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            )
        } else {
            let rows: Vec<wire::RoomTrashRow> = ans
                .rows
                .iter()
                .map(|row| {
                    let meta = super::said::trash_line(EN, b.door, &row.purge_at);
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &row.title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [row.id] }))),
                        Handler::Open(format!("reminders/trash/purge/{}", row.id)),
                    )
                })
                .collect();
            let empty_action = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("reminders/trash/empty".to_owned()),
            );
            let mut trash = blocks::trash(
                blocks::glyph("CheckCircle", "reminders"),
                rows,
                Some(empty_action),
            );
            if ans.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/more", "trash");
            }
            blocks::trash_block(trash)
        };
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back(&mut b.sel, &words::app_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.max(50).saturating_add(50);
        }
        Outcome::default()
    }
}

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "reminders/trash/empty".to_owned()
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
                confirm: Handler::Tag("confirm:empty".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_empty_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "confirm:empty" {
            let act = Act::new(
                "entity.empty_trash",
                json!({ "kind": "task", "with_kind": "task_list" }),
            );
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: false,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct PurgeConfirm {
    id: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("reminders/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::purge_title(EN),
                body: &words::purge_body(EN),
                warning: "",
                confirm_label: &shared::kit_delete(EN),
                confirm: Handler::Tag("confirm:purge".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::purge_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "confirm:purge" {
            let act = Act::new("entity.purge", json!({ "id": self.id }));
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: false,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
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
