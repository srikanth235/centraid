use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, reminders as reads};
use centraid_domain::read::Args;
use serde_json::{Map, Value, json};

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, fill, home as home_words, reminders as words, shared};

pub const REMINDERS: &str = "reminders";
pub const NEW_TASK: &str = "reminders/new";
pub const NEW_LIST: &str = "reminders/lists/new";
pub const TRASH: &str = "reminders/trash";

const EN: Locale = Locale::En;
const MAX_TEXT: usize = 300;
const MAX_NOTES: usize = 4_000;

fn task_due_day(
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

fn task_due_display(
    due: Option<&str>,
    timing: Option<&str>,
    zone_name: Option<&str>,
) -> Option<String> {
    let due = due?;
    let day = task_due_day(Some(due), timing, zone_name)?;
    let date = crate::kit::civil::short_day(EN, &day);
    let time = if timing == Some("zoned") {
        let millis = centraid_vault::time::recurrence::parse_instant_ms(due)?;
        let zone_name = zone_name.unwrap_or("Etc/UTC");
        let zone = centraid_vault::time::FireZone::named(zone_name).ok()?;
        let local = centraid_vault::time::zone::wall_iso(zone.zoned_parts(millis), true);
        crate::kit::civil::clock_for(EN, &local, crate::kit::civil::HourCycle::H24)
    } else if timing == Some("floating") {
        due.get(11..16)
            .map(|time| crate::kit::civil::time_for(EN, time, crate::kit::civil::HourCycle::H24))
            .unwrap_or_default()
    } else {
        String::new()
    };
    Some(if time.is_empty() {
        date
    } else {
        format!("{date} · {time}")
    })
}

/// The due's local clock time ("09:30"), empty for a date-only due.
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
    local
        .get(11..16)
        .map(|time| crate::kit::civil::time_for(EN, time, crate::kit::civil::HourCycle::H24))
        .unwrap_or_default()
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
        .exact("reminders/inbox", || Box::new(InboxList::default()))
        .with(Box::new(|key| {
            let smart = key.strip_prefix(super::reminders_smart::SMART_PREFIX)?;
            super::reminders_smart::SMART_LISTS
                .contains(&smart)
                .then(|| -> Box<dyn RoomScreen> {
                    Box::new(SmartListPage {
                        smart: smart.to_owned(),
                        loaded: 50,
                    })
                })
        }))
        .exact(NEW_TASK, || Box::new(TaskForm::new_task(None, false)))
        .exact(NEW_LIST, || Box::new(NewListForm::default()))
        .exact(TRASH, || Box::new(RemindersTrash::default()))
        .exact("reminders/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("reminders/new/list/") {
                return Some(Box::new(TaskForm::new_task(Some(id.to_owned()), false)));
            }
            if let Some(id) = key.strip_prefix("reminders/new/subtask/") {
                return Some(Box::new(TaskForm::new_task(Some(id.to_owned()), true)));
            }
            if let Some(id) = key.strip_prefix("reminders/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(rest) = key.strip_prefix("reminders/list/") {
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashListConfirm { id: id.to_owned() }));
                }
                return Some(Box::new(TaskListDetail {
                    id: rest.to_owned(),
                    loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix("reminders/task/") {
                if let Some(id) = rest.strip_suffix("/link") {
                    return Some(Box::new(super::link_picker::LinkPicker::new(
                        id.to_owned(),
                        format!("reminders/task/{id}"),
                        words::app_title(EN),
                    )));
                }
                if let Some(id) = rest.strip_suffix("/versions") {
                    return Some(super::versions::page(
                        &format!("reminders/task/{id}/versions"),
                        id,
                        &words::app_title(EN),
                    ));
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

fn draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.task"))
}

fn list_draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.task_list"))
}

fn reminders_band(b: &mut Build<'_>) -> wire::RoomBand {
    let follow_rows = super::follow::items(b, "reminders");
    let sel = &mut b.sel;
    let tabs = vec![frame::tab(
        sel,
        "tab/reminders",
        &words::tab_reminders(EN),
        "Check",
        true,
    )];
    let mut more_trash = blocks::menu_item(
        sel,
        "more/trash",
        &shared::trash_entry(EN),
        Handler::Open(TRASH.to_owned()),
    );
    more_trash.secondary = shared::trash_entry_meta(EN);
    let mut more_items = vec![
        blocks::menu_item(
            sel,
            "more/export",
            &words::more_export(EN),
            Handler::Tag("more:export".to_owned()),
        ),
        more_trash,
    ];
    more_items.splice(0..0, follow_rows);
    let more_menu = blocks::menu(
        "band/more/menu",
        vec![blocks::menu_section("", more_items)],
        sel,
    );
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

fn task_row(
    sel: &mut Sel,
    task: &reads::TaskSummary,
    today: &str,
    prefix: &str,
    selecting: bool,
    selected: bool,
) -> wire::RoomBlock {
    task_row_in(sel, task, today, prefix, (selecting, selected), false)
}

/// A task row. `in_day_group` is a row under a heading that already names its day or that it is
/// overdue (Today's groups): its meta says only the time or how long ago.
pub(super) fn task_row_in(
    sel: &mut Sel,
    task: &reads::TaskSummary,
    today: &str,
    prefix: &str,
    (selecting, selected): (bool, bool),
    in_day_group: bool,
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
            Handler::Act(star_act),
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
            Handler::SelectMode(true),
        ));
        if super::organize::can_organize("task") {
            menu_items.push(blocks::menu_item(
                sel,
                &format!("{prefix}/{id}/menu/organize"),
                &shared::organize(EN),
                Handler::Open(super::organize::route(std::slice::from_ref(id))),
            ));
        }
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
    let meta = super::schedule_words::due_label(EN, &due_day, &due_time, today, in_day_group);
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
        &task.title,
        if selecting {
            Handler::Pick(id.clone())
        } else {
            Handler::Open(format!("reminders/task/{id}"))
        },
    )
    .meta(&meta)
    .selected(selected);
    if !selecting {
        row = row
            .mark(blocks::check_mark(
                sel,
                &format!("{prefix}/{id}/check"),
                if is_done {
                    wire::RoomCheckState::On
                } else {
                    wire::RoomCheckState::Off
                },
                Handler::Act(check_act),
            ))
            .menu(menu)
            .swipe(
                sel,
                &format!("{prefix}/{id}/swipe"),
                &shared::trash_move(EN),
                Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
            );
    }
    if overdue && !in_day_group {
        row = row.chip(blocks::chip(
            &words::chip_overdue(EN),
            wire::RoomTone::Warning,
        ));
    }
    if starred {
        row = row.chip(blocks::chip(
            &words::chip_starred(EN),
            wire::RoomTone::Accent,
        ));
    }
    if is_done {
        row = row.dimmed();
    }
    row.into_block()
}

fn task_selection_actions(sel: &mut Sel, ids: &[String], unstar: bool) -> Vec<wire::RoomMenuItem> {
    if ids.is_empty() {
        return Vec::new();
    }
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    vec![
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            Handler::Open(super::organize::route(ids)),
        ),
        blocks::menu_item(
            sel,
            "selection/star",
            &if unstar {
                words::action_unstar(EN)
            } else {
                words::action_star(EN)
            },
            Handler::Act(Act::new(
                if unstar {
                    "flag.clear/starred"
                } else {
                    "flag.set/starred"
                },
                json!({ "flag": "starred", "ids": ids }),
            )),
        ),
        trash,
    ]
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
            let mut built = room(wire::RoomKind::AppPlace, REMINDERS)
                .title(&words::app_title(EN))
                .band(reminders_band(b))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .ready(content)
                .build();
            if let Some(search) = built.search.as_mut() {
                search_view::decorate(&mut b.sel, search, b.ui);
            }
            return built;
        }
        let inbox_count = match b.run(&reads::INBOX_COUNT, &Args::new()) {
            Ok(answer) => answer.rows.first().copied().unwrap_or_default(),
            Err(_) => {
                return room(wire::RoomKind::AppPlace, REMINDERS)
                    .title(&words::app_title(EN))
                    .band(reminders_band(b))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };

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
            let by_hand = !b.door.reminders_source();
            let refused = (!by_hand && first::refused(b.door, "reminders")).then(|| {
                (
                    home_words::refused_reminders_title(EN),
                    home_words::refused_reminders_body(EN),
                )
            });
            let card = if by_hand {
                first::FirstOpen {
                    app: "reminders",
                    icon: "Check",
                    hue: "",
                    sentence: home_words::first_open_reminders_by_hand(EN),
                    action: None,
                    tail: first::Tail::Write,
                    refused: None,
                }
            } else {
                first::FirstOpen {
                    app: "reminders",
                    icon: "Check",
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
                let menu = blocks::menu(
                    &format!("list/{}/menu", l.id),
                    vec![blocks::menu_section("", vec![trash])],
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
            .mark(blocks::glyph_mark("Inbox", "graphite"))
            .trailing(&inbox_count.to_string(), wire::RoomTone::Neutral)
            .into_block(),
        );
        let add_list_btn = blocks::action(
            &mut b.sel,
            "lists/add",
            &words::add_list(EN),
            "Plus",
            Handler::Open(NEW_LIST.to_owned()),
        );
        let mut list_section =
            blocks::section(&mut b.sel, "section/my-lists", &words::section_my_lists(EN))
                .trailing(add_list_btn)
                .blocks(list_rows);
        if lists_more {
            list_section = list_section.next_page(&mut b.sel, "lists/more");
        }
        content.push(list_section.into_block());

        room(wire::RoomKind::AppPlace, REMINDERS)
            .title(&words::app_title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_task(EN),
                Handler::Open(NEW_TASK.to_owned()),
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
}

impl RoomScreen for SmartListPage {
    fn key(&self) -> String {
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
                _ => b
                    .reload(&reads::OPEN_BY_DUE, &Args::new(), self.loaded)
                    .and_then(|a| {
                        let more_due = a.next.is_some();
                        let mut rows: Vec<reads::TaskSummary> = a
                            .rows
                            .into_iter()
                            .filter(|t| {
                                task_due_day(
                                    t.due.as_deref(),
                                    t.due_timing.as_deref(),
                                    t.zone.as_deref(),
                                )
                                .as_deref()
                                .is_some_and(|d| d <= today.as_str())
                                    || t.scheduled_on.as_deref() == Some(today.as_str())
                            })
                            .collect();
                        let undated = b.reload(&reads::OPEN_UNDATED, &Args::new(), self.loaded)?;
                        for t in undated.rows {
                            if t.scheduled_on.as_deref() == Some(today.as_str())
                                && !rows.iter().any(|existing| existing.id == t.id)
                            {
                                rows.push(t);
                            }
                        }
                        Ok((rows, more_due || undated.next.is_some()))
                    }),
            };

        let (tasks, tasks_more) = match tasks_result {
            Ok(rows) => rows,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::app_title(EN))
                    .band(reminders_band(b))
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
        if filtered.is_empty() && !tasks_more {
            let body = match smart.as_str() {
                "completed" => words::empty_completed_body(EN),
                "starred" => words::empty_starred_body(EN),
                _ => words::empty_body(EN),
            };
            content.push(blocks::empty(
                glyph("Check", ""),
                &words::empty_title(EN),
                &body,
                Some(blocks::action(
                    &mut b.sel,
                    "empty/add-task",
                    &words::add_task(EN),
                    "Plus",
                    Handler::Open(NEW_TASK.to_owned()),
                )),
            ));
        } else if smart == "today" {
            let mut groups: [Vec<wire::RoomBlock>; 5] = Default::default();
            for task in &filtered {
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
                let group = if !day.is_empty() && day < today {
                    4
                } else {
                    super::reminders_smart::part_of(&time)
                };
                let row = task_row_in(
                    &mut b.sel,
                    task,
                    &today,
                    "task",
                    (selecting, b.ui.is_picked(&task.id)),
                    true,
                );
                groups[group].push(row);
            }
            subtitle = format!(
                "{} · {}",
                crate::kit::civil::long_day(EN, &today),
                words::to_do(EN, filtered.len() as u64)
            );
            let [head, morning, afternoon, tonight, overdue] = groups;
            if !overdue.is_empty() {
                let count = overdue.len().to_string();
                content.push(
                    blocks::section(&mut b.sel, "section/overdue", &words::section_overdue(EN))
                        .count_label(&count)
                        .blocks(overdue)
                        .into_block(),
                );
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
        } else {
            let rows: Vec<wire::RoomBlock> = filtered
                .iter()
                .map(|t| {
                    task_row(
                        &mut b.sel,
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

        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&subtitle)
            .back(&mut b.sel, &words::app_title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_task(EN),
                Handler::Open(NEW_TASK.to_owned()),
            )
            .selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if tag == "next:section/tasks" {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct InboxList {
    loaded: usize,
}

impl Default for InboxList {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for InboxList {
    fn key(&self) -> String {
        "reminders/inbox".to_owned()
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
                    task,
                    &today,
                    "inbox-task",
                    selecting,
                    b.ui.is_picked(&task.id),
                )
            })
            .collect();
        let content = if rows.is_empty() {
            vec![blocks::empty(
                glyph("Inbox", ""),
                &words::empty_title(EN),
                &words::empty_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "inbox/add-task",
                    &words::add_task(EN),
                    "Plus",
                    Handler::Open(NEW_TASK.to_owned()),
                )),
            )]
        } else {
            let mut section =
                blocks::section(&mut b.sel, "section/inbox", &words::inbox_title(EN)).blocks(rows);
            if answer.next.is_some() {
                section = section.next_page(&mut b.sel, "inbox/more");
            }
            vec![section.into_block()]
        };
        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::inbox_title(EN))
            .back(&mut b.sel, &words::app_title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_task(EN),
                Handler::Open(NEW_TASK.to_owned()),
            )
            .selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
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
        let limit = self.loaded.max(50);
        let page = match b.reload(
            &reads::IN_LIST,
            &Args::new().text("list_id", &self.id),
            limit,
        ) {
            Ok(answer) => answer,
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
        let today = b.door.today();
        b.ui.list(tasks.iter().map(|task| task.id.clone()));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && tasks
                .iter()
                .filter(|task| picked.contains(&task.id))
                .all(|task| task.starred_at.is_some());

        let mut trash = blocks::menu_item(
            &mut b.sel,
            "menu/trash-list",
            &shared::trash_move(EN),
            Handler::Open(format!("reminders/list/{}/trash-confirm", self.id)),
        );
        trash.destructive = true;
        let menu = blocks::menu(
            "list/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/add-task",
                        &words::add_task(EN),
                        Handler::Open(format!("reminders/new/list/{}", self.id)),
                    ),
                    trash,
                ],
            )],
            &mut b.sel,
        );

        let content = if tasks.is_empty() {
            vec![blocks::empty(
                glyph("List", ""),
                &words::empty_title(EN),
                &words::empty_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "empty/add-task",
                    &words::add_task(EN),
                    "Plus",
                    Handler::Open(format!("reminders/new/list/{}", self.id)),
                )),
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = tasks
                .iter()
                .map(|task| {
                    task_row(
                        &mut b.sel,
                        task,
                        &today,
                        "list-task",
                        selecting,
                        b.ui.is_picked(&task.id),
                    )
                })
                .collect();
            let mut section =
                blocks::section(&mut b.sel, "section/list-tasks", &list.title).blocks(rows);
            if more_tasks {
                section = section.next_page(&mut b.sel, "list-tasks/more");
            }
            vec![section.into_block()]
        };

        let selection = task_selection_actions(&mut b.sel, &picked, unstar);
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&list.title)
            .back(&mut b.sel, &words::app_title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::kit_details(EN), menu)
            .selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("task:snooze:") {
            return snooze_task(e, id);
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct NewListForm {
    error: Option<String>,
    loaded: bool,
    drafted: bool,
    dirty: bool,
    confirm_discard: bool,
}

impl NewListForm {
    fn save_draft(&self, e: &Event<'_>) {
        let Some(key) = list_draft_key(e.door) else {
            return;
        };
        let payload = json!({
            "v": 1,
            "kind": "task_list",
            "fields": { "title": e.ui.fields.value("title").unwrap_or_default() },
            "saved_at": e.door.now_ms(),
        });
        let _ = e.door.device_put(&key, &payload.to_string());
    }

    fn clear_draft(&self, door: &dyn Door) {
        if let Some(key) = list_draft_key(door) {
            let _ = door.device_delete(&key);
        }
    }
}

impl RoomScreen for NewListForm {
    fn key(&self) -> String {
        NEW_LIST.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.confirm_discard {
            let confirm = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &words::discard_title(EN),
                    body: &words::discard_body(EN),
                    warning: "",
                    confirm_label: &words::discard_confirm(EN),
                    confirm: Handler::Tag("discard:yes".to_owned()),
                    cancel_label: &words::discard_keep(EN),
                    cancel: Handler::Tag("discard:no".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, NEW_LIST)
                .title(&words::discard_title(EN))
                .ready(vec![confirm])
                .build();
        }
        if !self.loaded {
            if let Some(key) = list_draft_key(b.door)
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && parsed.get("v").and_then(Value::as_u64) == Some(1)
                && parsed.get("kind").and_then(Value::as_str) == Some("task_list")
                && let Some(title) = parsed
                    .get("fields")
                    .and_then(Value::as_object)
                    .and_then(|fields| fields.get("title"))
                    .and_then(Value::as_str)
            {
                b.ui.fields.get_or("title", title);
                self.drafted = true;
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
        .required()
        .focused();
        if let Some(err) = &self.error {
            title = title.error(err);
        }
        let dirty = !b.ui.fields.value("title").unwrap_or("").trim().is_empty();
        let save_spec = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("form:cancel".to_owned()),
                save_enabled: true,
                dirty,
                drafted: self.drafted,
            },
        );
        let form_block = form::form(vec![title.build()], Vec::new(), Save::Explicit(save_spec));
        room(wire::RoomKind::Editor, NEW_LIST)
            .title(&words::add_list(EN))
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match tag {
            "title" => {
                self.dirty = true;
                self.save_draft(e);
                Outcome::default()
            }
            "form:cancel" => {
                if self.dirty || self.drafted {
                    self.confirm_discard = true;
                    Outcome::default()
                } else {
                    self.clear_draft(e.door);
                    Outcome::pop()
                }
            }
            "discard:yes" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "discard:no" => {
                self.confirm_discard = false;
                Outcome::default()
            }
            "form:save" => {
                let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
                if title.is_empty() {
                    self.error = Some(words::error_title_required(EN));
                    return Outcome::default();
                }
                self.error = None;
                let act = Act::new(
                    "container.create",
                    json!({
                        "kind": "task_list",
                        "title": title,
                    }),
                );
                match e.door.act(&act) {
                    Ok(done) => {
                        self.clear_draft(e.door);
                        Outcome {
                            nav: super::screen::Nav::Pop,
                            status: Some(super::screen::Status {
                                sentence: words::status_list_created(EN),
                                undo: done.undo,
                                refused: false,
                            }),
                            ..Outcome::default()
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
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
            let act = Act::new("entity.trash", json!({ "ids": [self.id] }));
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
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
        let linked_ids = b
            .run(&entity_reads::LINKED, &Args::new().text("id", &self.id))
            .map(|a| a.rows)
            .unwrap_or_default();
        let mentioned = b
            .run(
                &entity_reads::MENTIONED_IN,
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
            blocks::menu_item(
                &mut b.sel,
                "menu/edit",
                &words::action_edit(EN),
                Handler::Open(format!("reminders/task/{}/edit", self.id)),
            ),
            blocks::menu_item(&mut b.sel, "menu/star", &star_label, Handler::Act(star_act)),
            blocks::menu_item(
                &mut b.sel,
                "menu/organize",
                &shared::organize(EN),
                Handler::Open(super::organize::route(std::slice::from_ref(&self.id))),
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
        let mut trash = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            Handler::Tag("task:trash".to_owned()),
        );
        trash.destructive = true;
        menu_items.push(trash);
        let page_menu = blocks::menu(
            "task/menu",
            vec![blocks::menu_section("", menu_items)],
            &mut b.sel,
        );

        let done_label = if is_done {
            words::action_reopen(EN)
        } else {
            words::action_done(EN)
        };
        let primary = blocks::action(
            &mut b.sel,
            "hero/done",
            &done_label,
            "Check",
            Handler::Act(done_act),
        );
        let mut hero = blocks::hero(&task.title)
            .noun(&words::task_noun(EN))
            .mark(blocks::glyph_mark("Check", ""))
            .primary(primary);
        if let Some(due) = &task.due {
            hero = hero.line(
                task_due_display(
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                )
                .as_deref()
                .unwrap_or(due),
            );
            if !is_done
                && task_due_day(
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                )
                .as_deref()
                .is_some_and(|d| d < today.as_str())
            {
                hero = hero.chip(blocks::chip(
                    &words::chip_overdue(EN),
                    wire::RoomTone::Warning,
                ));
            }
        }
        if starred {
            hero = hero.chip(blocks::chip(
                &words::chip_starred(EN),
                wire::RoomTone::Accent,
            ));
        }

        let status_label = match task.status.as_str() {
            "done" => words::status_done(EN),
            "cancelled" => words::status_cancelled(EN),
            _ => words::status_open(EN),
        };
        let mut facts = vec![blocks::fact(
            &words::fact_status(EN),
            &status_label,
            wire::RoomFactKind::Text,
        )];
        if let Some(due) = &task.due {
            facts.push(blocks::fact(
                &words::fact_due(EN),
                task_due_display(
                    task.due.as_deref(),
                    task.due_timing.as_deref(),
                    task.zone.as_deref(),
                )
                .as_deref()
                .unwrap_or(due),
                wire::RoomFactKind::Date,
            ));
        }
        if let Some(sched) = &task.scheduled_on {
            facts.push(blocks::fact(
                &words::fact_scheduled(EN),
                sched,
                wire::RoomFactKind::Date,
            ));
        }
        if task.priority > 0 {
            facts.push(blocks::fact(
                &words::fact_priority(EN),
                &priority_label(task.priority),
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(pm) = &parent_meta
            && pm.kind == "task_list"
        {
            facts.push(blocks::fact(
                &words::fact_list(EN),
                &pm.title,
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(rule) = &task.rule {
            facts.push(blocks::fact(
                &words::fact_repeat(EN),
                rule,
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(url) = task.url.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(
                &words::fact_url(EN),
                url,
                wire::RoomFactKind::Link,
            ));
        }
        if let Some(sn) = &snooze {
            facts.push(blocks::fact(
                &words::fact_snoozed(EN),
                &sn.until,
                wire::RoomFactKind::Date,
            ));
        }

        let mut content = vec![hero.block(), blocks::facts(facts)];

        if !is_subtask {
            let sub_blocks: Vec<wire::RoomBlock> = subtasks
                .iter()
                .map(|sub| task_row(&mut b.sel, sub, &today, "sub", false, false))
                .collect();
            let add_sub = blocks::action(
                &mut b.sel,
                "subtasks/add",
                &words::add_subtask(EN),
                "Plus",
                Handler::Open(format!("reminders/new/subtask/{}", self.id)),
            );
            content.push(
                blocks::section(&mut b.sel, "section/subtasks", &words::section_subtasks(EN))
                    .trailing(add_sub)
                    .blocks(sub_blocks)
                    .into_block(),
            );
        }

        if let Some(desc) = task.description.as_deref().filter(|s| !s.is_empty()) {
            content.push(
                blocks::section(&mut b.sel, "section/notes", &words::section_notes(EN))
                    .block(blocks::prose(desc))
                    .into_block(),
            );
        }

        if !alerts.is_empty() {
            let alert_rows: Vec<wire::RoomBlock> = alerts
                .iter()
                .map(|a| {
                    let label = if a.offset_min == 0 {
                        words::alert_at_due_time(EN)
                    } else {
                        words::alert_minutes_before(EN, a.offset_min as u64)
                    };
                    blocks::still_row(&mut b.sel, &format!("alert/{}", a.id), &label).into_block()
                })
                .collect();
            let snooze_btn = blocks::action(
                &mut b.sel,
                "alert/snooze",
                &words::action_snooze(EN),
                "Bell",
                Handler::Tag("task:snooze".to_owned()),
            );
            content.push(
                blocks::section(&mut b.sel, "section/alerts", &words::section_alerts(EN))
                    .trailing(snooze_btn)
                    .blocks(alert_rows)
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
                    .blocks(rows)
                    .into_block(),
            );
        }

        if !attachments.is_empty() {
            let rows: Vec<wire::RoomRow> = attachments
                .iter()
                .map(|att| {
                    blocks::still_row(&mut b.sel, &format!("att/{}", att.id), &att.title)
                        .meta(&att.kind)
                        .build()
                })
                .collect();
            content.push(blocks::attachments(
                &words::section_attachments(EN),
                rows,
                None,
            ));
        }

        {
            let mut rows = Vec::new();
            for lid in &linked_ids {
                if let Ok(ans) = b.run(&entity_reads::META_BY_ID, &Args::new().text("id", lid))
                    && let Some(meta) = ans.rows.into_iter().next()
                {
                    rows.push(
                        blocks::row(
                            &mut b.sel,
                            &format!("link/{}", meta.id),
                            &meta.title,
                            Handler::Tag(format!("open:{}:{}", meta.kind, meta.id)),
                        )
                        .meta(&meta.kind)
                        .menu(super::link_picker::unlink_menu(&mut b.sel, &meta.id))
                        .build(),
                    );
                }
            }
            let add = blocks::action(
                &mut b.sel,
                "footer/linked/add",
                &shared::link_add(EN),
                "",
                Handler::Tag("link:add".to_owned()),
            );
            content.push(blocks::linked(&words::section_linked(EN), rows, Some(add)));
        }

        if !mentioned.is_empty() {
            let rows: Vec<wire::RoomRow> = mentioned
                .iter()
                .map(|m| {
                    blocks::still_row(&mut b.sel, &format!("mention/{}", m.id), &m.title).build()
                })
                .collect();
            content.push(blocks::mentioned_in(&words::section_mentioned(EN), rows));
        }

        if let Some(head) = rev_head
            && head.count > 0
        {
            content.push(blocks::earlier_versions(
                &mut b.sel,
                &words::earlier_versions_label(EN),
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

        let back_label = parent_meta
            .as_ref()
            .map_or_else(|| words::app_title(EN), |m| m.title.clone());
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&task.title)
            .back(&mut b.sel, &back_label)
            .menu_key(&mut b.sel, "key/menu", &shared::kit_details(EN), page_menu)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "task:snooze" {
            return snooze_task(e, &self.id);
        }
        if let Some(outcome) = super::link_picker::handle_unlink(e, tag, &self.id) {
            return outcome;
        }
        if tag == "link:add" {
            return Outcome::push(&format!("reminders/task/{}/link", self.id));
        }
        if tag == "task:trash" {
            let act = Act::new("entity.trash", json!({ "ids": [self.id] }));
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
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

fn priority_label(p: i64) -> String {
    match p {
        1..=3 => words::priority_high(EN),
        4..=6 => words::priority_medium(EN),
        7..=9 => words::priority_low(EN),
        _ => words::priority_none(EN),
    }
}

fn extract_typed_date(
    title: &str,
    today: &str,
    tomorrow: &str,
) -> Option<(String, String, String)> {
    let tokens: Vec<&str> = title.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    let last = *tokens.last()?;
    let lower = last.to_ascii_lowercase();
    let (chip_label, iso) = if lower == "today" {
        (shared::today(EN), today.to_owned())
    } else if lower == "tomorrow" {
        (shared::tomorrow(EN), tomorrow.to_owned())
    } else if last.len() == 10
        && last.as_bytes()[4] == b'-'
        && last.as_bytes()[7] == b'-'
        && last
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        && centraid_domain::civil::shift_day(last, 0).is_some()
    {
        (last.to_owned(), last.to_owned())
    } else {
        return None;
    };
    let mut end = tokens.len() - 1;
    if end > 0 && tokens[end - 1].eq_ignore_ascii_case("on") {
        end -= 1;
    }
    let clean = tokens[..end].join(" ");
    if clean.is_empty() {
        return None;
    }
    Some((clean, chip_label, iso))
}

fn contains_date_word(text: &str) -> bool {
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

fn is_month_name(word: &str) -> bool {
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

struct TaskForm {
    editing_id: Option<String>,
    expected_rev: Option<i64>,
    parent_id: Option<String>,
    is_subtask: bool,
    loaded: bool,
    priority: String,
    date_chip: Option<(String, String)>,
    drafted: bool,
    title_error: Option<String>,
    date_error: Option<String>,
    confirm_discard: bool,
    loaded_values: Vec<String>,
    date_needs_review: bool,
    preview_confirm: bool,
    original_due: Option<String>,
    due_timing: Option<String>,
    due_zone: Option<String>,
    parent_lists_after: Option<String>,
    parent_lists_previous: Vec<Option<String>>,
    parent_lists_next: Option<String>,
}

impl TaskForm {
    fn new_task(parent_id: Option<String>, is_subtask: bool) -> Self {
        Self {
            editing_id: None,
            expected_rev: None,
            parent_id,
            is_subtask,
            loaded: false,
            priority: "0".to_owned(),
            date_chip: None,
            drafted: false,
            title_error: None,
            date_error: None,
            confirm_discard: false,
            loaded_values: Vec::new(),
            date_needs_review: false,
            preview_confirm: false,
            original_due: None,
            due_timing: None,
            due_zone: None,
            parent_lists_after: None,
            parent_lists_previous: Vec::new(),
            parent_lists_next: None,
        }
    }

    fn edit_task(id: String) -> Self {
        Self {
            editing_id: Some(id),
            expected_rev: None,
            parent_id: None,
            is_subtask: false,
            loaded: false,
            priority: "0".to_owned(),
            date_chip: None,
            drafted: false,
            title_error: None,
            date_error: None,
            confirm_discard: false,
            loaded_values: Vec::new(),
            date_needs_review: false,
            preview_confirm: false,
            original_due: None,
            due_timing: None,
            due_zone: None,
            parent_lists_after: None,
            parent_lists_previous: Vec::new(),
            parent_lists_next: None,
        }
    }

    fn save_draft(&self, e: &Event<'_>) {
        if self.editing_id.is_some() || self.is_subtask {
            return;
        }
        let Some(key) = draft_key(e.door) else {
            return;
        };
        let route = self.parent_id.as_deref().map_or_else(
            || NEW_TASK.to_owned(),
            |parent| format!("reminders/new/list/{parent}"),
        );
        let fields = json!({
            "route": route,
            "title": e.ui.fields.value("title").unwrap_or(""),
            "due": e.ui.fields.value("due").unwrap_or(""),
            "scheduled_on": e.ui.fields.value("scheduled_on").unwrap_or(""),
            "url": e.ui.fields.value("url").unwrap_or(""),
            "notes": e.ui.fields.value("notes").unwrap_or(""),
            "priority": self.priority,
            "parent_id": self.parent_id,
        });
        let payload = json!({
            "v": 1,
            "kind": "task",
            "fields": fields,
            "saved_at": e.door.now_ms(),
        });
        let _ = e.door.device_put(&key, &payload.to_string());
    }

    fn values(&self, fields: &super::field::Fields) -> Vec<String> {
        let mut values = fields.values(&["title", "due", "scheduled_on", "url", "notes"]);
        values.extend([
            self.priority.clone(),
            self.parent_id.clone().unwrap_or_default(),
        ]);
        values
    }

    fn is_dirty(&self, fields: &super::field::Fields) -> bool {
        self.drafted || self.values(fields) != self.loaded_values
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.editing_id.is_none()
            && !self.is_subtask
            && let Some(key) = draft_key(door)
        {
            let _ = door.device_delete(&key);
        }
    }
}

impl RoomScreen for TaskForm {
    fn key(&self) -> String {
        match &self.editing_id {
            Some(id) => format!("reminders/task/{id}/edit"),
            None => NEW_TASK.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.confirm_discard {
            let confirm = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &words::discard_title(EN),
                    body: &words::discard_body(EN),
                    warning: "",
                    confirm_label: &words::discard_confirm(EN),
                    confirm: Handler::Tag("discard:yes".to_owned()),
                    cancel_label: &words::discard_keep(EN),
                    cancel: Handler::Tag("discard:no".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::discard_title(EN))
                .ready(vec![confirm])
                .build();
        }
        let lists = if self.editing_id.is_none() && !self.is_subtask {
            let mut args = Args::new();
            if let Some(after) = &self.parent_lists_after {
                args = args.after(after.clone());
            }
            match b.run(&reads::LISTS, &args) {
                Ok(answer) => {
                    self.parent_lists_next = answer.next;
                    answer.rows
                }
                Err(err) => {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::add_task(EN))
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        } else {
            self.parent_lists_next = None;
            Vec::new()
        };

        if !self.loaded {
            if let Some(id) = &self.editing_id {
                let head = match b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(err) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::edit_task(EN))
                            .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(head) = head else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::edit_task(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                };
                self.expected_rev = Some(head.seq);
                let task = match b.run(&reads::BY_ID, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(err) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::edit_task(EN))
                            .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(task) = task else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::edit_task(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                };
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
                self.original_due = Some(due.clone());
                self.due_timing.clone_from(&task.due_timing);
                self.due_zone.clone_from(&task.zone);
                b.ui.fields.get_or("due", &due);
                b.ui.fields
                    .get_or("scheduled_on", task.scheduled_on.as_deref().unwrap_or(""));
                b.ui.fields.get_or("url", task.url.as_deref().unwrap_or(""));
                b.ui.fields
                    .get_or("notes", task.description.as_deref().unwrap_or(""));
                self.priority = task.priority.to_string();
                self.parent_id = task.parent_id;
            } else if !self.is_subtask
                && let Some(key) = draft_key(b.door)
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && let Some(fields) = parsed.get("fields").and_then(Value::as_object)
            {
                self.drafted = true;
                for name in ["title", "due", "scheduled_on", "url", "notes"] {
                    if let Some(v) = fields.get(name).and_then(Value::as_str) {
                        b.ui.fields.get_or(name, v);
                    }
                }
                let draft_title = fields
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let draft_due = fields
                    .get("due")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.preview_confirm =
                    contains_date_word(draft_title) && valid_quick_date(draft_due);
                self.date_needs_review = contains_date_word(draft_title) && !self.preview_confirm;
                if self.preview_confirm {
                    self.date_chip = Some((draft_due.to_owned(), draft_due.to_owned()));
                }
                if let Some(p) = fields.get("priority").and_then(Value::as_str) {
                    self.priority = p.to_owned();
                }
                if self.parent_id.is_none() {
                    self.parent_id = fields
                        .get("parent_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                }
            }
            self.loaded_values = self.values(&b.ui.fields);
            self.loaded = true;
        }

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
        .focused();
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
            title = title.hint(&fill(&words::quick_add_preview(EN), &[("date", date)]));
        }
        if let Some(err) = &self.title_error {
            title = title.error(err);
        }
        if self.date_needs_review {
            title = title.error(&words::ambiguous_date_review(EN));
        }

        let due_value = b.ui.fields.value("due").unwrap_or("");
        let timed = matches!(self.due_timing.as_deref(), Some("zoned" | "floating"));
        let due_display = match due_value.get(..10) {
            None => words::date_none(EN),
            Some(day) => {
                let date = civil::short_day(EN, day);
                match due_value.get(11..16) {
                    Some(time) => format!(
                        "{date} · {}",
                        civil::time_for(EN, time, civil::HourCycle::H24)
                    ),
                    None => date,
                }
            }
        };
        let mut due = form::moment(
            &mut b.sel,
            "due",
            &words::field_due(EN),
            wire::RoomMoment {
                kind: if timed {
                    wire::RoomMomentKind::DayTime as i32
                } else {
                    wire::RoomMomentKind::Day as i32
                },
                value: due_value.to_owned(),
                display: due_display,
                ..wire::RoomMoment::default()
            },
        )
        .hint(&words::field_due_hint(EN));
        if let Some(error) = &self.date_error {
            due = due.error(error);
        }
        let scheduled_value = b.ui.fields.value("scheduled_on").unwrap_or("");
        let scheduled = form::moment(
            &mut b.sel,
            "scheduled_on",
            &words::field_scheduled(EN),
            wire::RoomMoment {
                kind: wire::RoomMomentKind::Day as i32,
                value: scheduled_value.to_owned(),
                display: if scheduled_value.is_empty() {
                    words::date_none(EN)
                } else {
                    crate::kit::civil::short_day(EN, scheduled_value)
                },
                ..wire::RoomMoment::default()
            },
        );
        let mut fields = vec![title.build(), due.build(), scheduled.build()];

        if !self.is_subtask && self.editing_id.is_none() {
            let mut opts = vec![blocks::option(
                "",
                &words::field_list_none(EN),
                self.parent_id.is_none(),
            )];
            // Keep a previously selected parent visible while paging through other lists.
            if let Some(parent_id) = self.parent_id.as_deref()
                && !lists.iter().any(|list| list.id == parent_id)
                && let Ok(answer) = b.run(&reads::LIST_BY_ID, &Args::new().text("id", parent_id))
                && let Some(list) = answer.rows.into_iter().next()
            {
                opts.push(blocks::option(&list.id, &list.title, true));
            }
            for l in &lists {
                opts.push(blocks::option(
                    &l.id,
                    &l.title,
                    self.parent_id.as_deref() == Some(l.id.as_str()),
                ));
            }
            fields.push(
                form::choice(
                    &mut b.sel,
                    "parent_id",
                    &words::field_list(EN),
                    wire::RoomChoiceStyle::Menu,
                    opts,
                )
                .build(),
            );
        }

        fields.push(
            form::choice(
                &mut b.sel,
                "priority",
                &words::field_priority(EN),
                wire::RoomChoiceStyle::Segmented,
                vec![
                    blocks::option("0", &words::priority_none(EN), self.priority == "0"),
                    blocks::option("7", &words::priority_low(EN), self.priority == "7"),
                    blocks::option("5", &words::priority_medium(EN), self.priority == "5"),
                    blocks::option("1", &words::priority_high(EN), self.priority == "1"),
                ],
            )
            .build(),
        );
        fields.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "url",
                &words::field_url(EN),
                wire::RoomTextKind::Url,
                "",
                MAX_TEXT,
            )
            .build(),
        );
        fields.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "notes",
                &words::field_notes(EN),
                wire::RoomTextKind::Paragraph,
                "",
                MAX_NOTES,
            )
            .build(),
        );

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
        let form_block = form::form(fields, Vec::new(), Save::Explicit(save_spec));
        let mut room_blocks = vec![form_block];
        if !self.is_subtask && self.editing_id.is_none() {
            let mut paging =
                blocks::section(&mut b.sel, "parent-lists/paging", &words::field_list(EN));
            if self.parent_lists_next.is_some() {
                paging = paging.trailing(blocks::action(
                    &mut b.sel,
                    "parent-lists:next",
                    &shared::kit_show_more(EN),
                    "ChevronDown",
                    Handler::Tag("parent-lists:next".to_owned()),
                ));
            }
            room_blocks.push(paging.into_block());
            if !self.parent_lists_previous.is_empty() {
                room_blocks.push(
                    blocks::section(&mut b.sel, "parent-lists/previous", &words::field_list(EN))
                        .trailing(blocks::action(
                            &mut b.sel,
                            "parent-lists:previous",
                            &shared::back(EN),
                            "ChevronUp",
                            Handler::Tag("parent-lists:previous".to_owned()),
                        ))
                        .into_block(),
                );
            }
        }
        let page_title = if self.editing_id.is_some() {
            words::edit_task(EN)
        } else if self.is_subtask {
            words::add_subtask(EN)
        } else {
            words::add_task(EN)
        };
        room(wire::RoomKind::Editor, &self.key())
            .title(&page_title)
            .ready(room_blocks)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "parent-lists:next" => {
                if let Some(next) = self.parent_lists_next.take() {
                    self.parent_lists_previous
                        .push(self.parent_lists_after.replace(next));
                }
                Outcome::default()
            }
            "parent-lists:previous" => {
                self.parent_lists_after = self.parent_lists_previous.pop().flatten();
                Outcome::default()
            }
            "title" => {
                if let Input::Text(text) = input {
                    if let Some((clean, label, iso)) = extract_typed_date(
                        text,
                        &e.door.today(),
                        &e.door.shift_day(&e.door.today(), 1),
                    ) {
                        if let Some(f) = e.ui.fields.get_mut("title") {
                            f.set(&clean);
                        }
                        e.ui.fields.get_or("due", "");
                        if let Some(f) = e.ui.fields.get_mut("due") {
                            f.set(&iso);
                        }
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
                self.save_draft(e);
                Outcome::default()
            }
            "chip:remove-date" => {
                self.date_chip = None;
                self.date_needs_review = false;
                if let Some(f) = e.ui.fields.get_mut("due") {
                    f.set("");
                }
                self.save_draft(e);
                Outcome::default()
            }
            "parent_id" => {
                if let Input::Option(opt) = input {
                    self.parent_id = (!opt.is_empty()).then(|| opt.clone());
                }
                self.save_draft(e);
                Outcome::default()
            }
            "priority" => {
                if let Input::Option(opt) = input {
                    opt.clone_into(&mut self.priority);
                }
                self.save_draft(e);
                Outcome::default()
            }
            "due" | "scheduled_on" => {
                let text = match input {
                    Input::Moment(s) | Input::Text(s) => s.as_str(),
                    _ => "",
                };
                if !text.is_empty() {
                    if !valid_due(text) {
                        self.date_error = Some(words::date_invalid(EN));
                    } else {
                        self.date_error = None;
                        if let Some(field) = e.ui.fields.get_mut(tag) {
                            field.set(text);
                        }
                    }
                } else {
                    self.date_error = None;
                    if let Some(field) = e.ui.fields.get_mut(tag) {
                        field.set("");
                    }
                }
                if tag == "due" {
                    let title = e.ui.fields.value("title").unwrap_or("").to_owned();
                    if contains_date_word(&title) {
                        self.preview_confirm = valid_quick_date(text.trim());
                        self.date_needs_review = !self.preview_confirm;
                        if self.preview_confirm {
                            let date = text.trim().to_owned();
                            self.date_chip = Some((date.clone(), date));
                        }
                    } else {
                        self.date_needs_review = contains_invalid_explicit_date(&title);
                    }
                }
                self.save_draft(e);
                Outcome::default()
            }
            "url" | "notes" => {
                self.save_draft(e);
                Outcome::default()
            }
            "form:cancel" => {
                if self.is_dirty(&e.ui.fields) {
                    self.confirm_discard = true;
                    Outcome::default()
                } else {
                    self.clear_draft(e.door);
                    Outcome::pop()
                }
            }
            "discard:yes" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "discard:no" => {
                self.confirm_discard = false;
                Outcome::default()
            }
            "form:save" => {
                if self.date_needs_review {
                    return Outcome::refuse(&words::ambiguous_date_review(EN));
                }
                let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
                if title.is_empty() {
                    self.title_error = Some(words::error_title_required(EN));
                    return Outcome::default();
                }
                self.title_error = None;
                for name in ["due", "scheduled_on"] {
                    let value = e.ui.fields.value(name).unwrap_or("").trim();
                    let valid = if name == "due" {
                        valid_due(value)
                    } else {
                        civil::epoch_day_of(value).is_some()
                    };
                    if !value.is_empty() && !valid {
                        self.date_error = Some(words::date_invalid(EN));
                        return Outcome::default();
                    }
                }

                let mut payload = Map::new();
                payload.insert("title".to_owned(), Value::String(title));
                let due = e.ui.fields.value("due").unwrap_or("").trim();
                let due_changed =
                    self.editing_id.is_none() || self.original_due.as_deref() != Some(due);
                if due_changed {
                    if due.is_empty() {
                        payload.insert("due".to_owned(), Value::Null);
                    } else if due.len() > 10 && self.due_timing.as_deref() == Some("zoned") {
                        let zone = self
                            .due_zone
                            .clone()
                            .or_else(|| e.door.time_zone().map(|zone| zone.name().to_owned()));
                        let Some(instant) =
                            civil::editor_instant(due, zone.as_deref(), e.door.time_zone())
                        else {
                            self.date_error = Some(words::date_invalid(EN));
                            return Outcome::default();
                        };
                        payload.insert("due".to_owned(), Value::String(instant));
                        payload.insert("zone".to_owned(), json!(zone));
                    } else if due.len() > 10 {
                        payload.insert("due".to_owned(), Value::String(due.to_owned()));
                    } else {
                        payload.insert("due".to_owned(), Value::String(due.to_owned()));
                        // A selected calendar day is all-day. Clear any old zone so the Vault
                        // does not try to apply a day-only value to a moment zone.
                        if self.editing_id.is_some() {
                            payload.insert("zone".to_owned(), Value::Null);
                        }
                    }
                }
                let sched = e.ui.fields.value("scheduled_on").unwrap_or("").trim();
                if !sched.is_empty() {
                    payload.insert("scheduled_on".to_owned(), Value::String(sched.to_owned()));
                } else if self.editing_id.is_some() {
                    payload.insert("scheduled_on".to_owned(), Value::Null);
                }
                let prio: i64 = self.priority.parse().unwrap_or(0);
                payload.insert("priority".to_owned(), json!(prio));
                let url = e.ui.fields.value("url").unwrap_or("").trim();
                if !url.is_empty() {
                    payload.insert("url".to_owned(), Value::String(url.to_owned()));
                } else if self.editing_id.is_some() {
                    payload.insert("url".to_owned(), Value::Null);
                }
                let notes = e.ui.fields.value("notes").unwrap_or("").trim();
                if !notes.is_empty() {
                    payload.insert("description".to_owned(), Value::String(notes.to_owned()));
                } else if self.editing_id.is_some() {
                    payload.insert("description".to_owned(), Value::Null);
                }

                let (action_name, success_sentence) = if let Some(id) = &self.editing_id {
                    payload.insert("id".to_owned(), Value::String(id.clone()));
                    let Some(expected_rev) = self.expected_rev else {
                        return Outcome::refuse(&words::error_not_found(EN));
                    };
                    payload.insert("expected_rev".to_owned(), json!(expected_rev));
                    ("task.edit", words::status_task_saved(EN))
                } else {
                    if let Some(pid) = &self.parent_id {
                        payload.insert("parent_id".to_owned(), Value::String(pid.clone()));
                    }
                    ("task.add", words::status_task_created(EN))
                };

                match e.door.act(&Act::new(action_name, Value::Object(payload))) {
                    Ok(done) => {
                        self.clear_draft(e.door);
                        Outcome {
                            nav: super::screen::Nav::Pop,
                            status: Some(super::screen::Status {
                                sentence: success_sentence,
                                undo: done.undo,
                                refused: false,
                            }),
                            ..Outcome::default()
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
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
                    .title(&words::trash_title(EN))
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let total = match b.run(&reads::TRASH_COUNT, &Args::new()) {
            Ok(answer) => answer.rows.first().copied().unwrap_or_default(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&words::trash_title(EN))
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
            let heading = shared::trash_count(EN, u64::try_from(total).unwrap_or(0));
            let rows: Vec<wire::RoomTrashRow> = ans
                .rows
                .iter()
                .map(|row| {
                    let meta = format!(
                        "{} {} · {} {}",
                        shared::trash_deleted(EN),
                        crate::kit::civil::day_month(
                            EN,
                            row.deleted_at.get(..10).unwrap_or(&row.deleted_at)
                        ),
                        shared::trash_erased(EN),
                        crate::kit::civil::day_month(
                            EN,
                            row.purge_at.get(..10).unwrap_or(&row.purge_at)
                        ),
                    );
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
                &heading,
                &shared::trash_entry_meta(EN),
                rows,
                Some(empty_action),
            );
            if ans.next.is_some() {
                trash.next_page_selector_id = b
                    .sel
                    .on("trash/more", Handler::NextPage("trash".to_owned()));
            }
            blocks::trash_block(trash)
        };
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&words::trash_title(EN))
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
                warning: &shared::trash_cannot_undo(EN),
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
                warning: &shared::trash_cannot_undo(EN),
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
                    }),
                    ..Outcome::default()
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}
