//! SAVED FILTERS. A filter keeps what to look for and holds no reminder: its page is a list page
//! over whatever answers it now, and one form makes a filter or changes it.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminder_filters::{
    self as filters, Due, FilterRow, SLOTS, Sort, Wanted,
};
use centraid_domain::apps::{cards, notes, reminders as reads};
use centraid_domain::read::Args;
use centraid_vault::time::FireZone;
use serde_json::{Value, json};

use super::blocks::{self, glyph};
use super::door::{Door, Refused};
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::item_menu::{self, ItemMenu};
use super::reminders::{self as page, Landing};
use super::reminders_staged as staged;
use super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, reminder_filters as words, reminders, shared};

pub(super) const NEW_FILTER: &str = "reminders/filters/new";
const PREFIX: &str = "reminders/filter/";
const DRAFT: &str = "task_filter";
const EN: Locale = Locale::En;
const MAX_NAME: usize = 200;
const PREVIEW: usize = 3;
const ANY: &str = "any";
const INBOX: &str = "inbox";

pub(super) fn route(id: &str) -> String {
    format!("{PREFIX}{id}")
}

pub(super) fn resolve(key: &str) -> Option<Box<dyn RoomScreen>> {
    if key == NEW_FILTER {
        return Some(Box::new(FilterForm::default()));
    }
    let rest = key.strip_prefix(PREFIX)?;
    Some(match rest.strip_suffix("/edit") {
        Some(id) => Box::new(FilterForm {
            editing: Some(id.to_owned()),
            ..FilterForm::default()
        }),
        None => Box::new(FilterPage {
            id: rest.to_owned(),
            loaded: 50,
            capturing: false,
            picked_list: None,
            fits: Fits::default(),
        }),
    })
}

/// A list or a tag by its id, with its name.
type Named = (String, String);

/// A filter with the lists and tags it names that are not in the trash.
struct Held {
    row: FilterRow,
    lists: Vec<Named>,
    tags: Vec<Named>,
}

impl Held {
    fn wanted(&self) -> Wanted {
        let ids = |named: &[Named]| named.iter().map(|(id, _)| id.clone()).collect();
        Wanted {
            inbox: self.row.inbox,
            lists: ids(&self.lists),
            due: self.row.due,
            tags: ids(&self.tags),
            starred: self.row.starred,
            placed: self.row.placed,
        }
    }

    fn gone(chosen: i64, live: &[Named]) -> u64 {
        u64::try_from(chosen)
            .unwrap_or_default()
            .saturating_sub(live.len() as u64)
    }

    /// What the filter no longer asks, since a list or a tag it named went.
    fn dropped(&self) -> Vec<String> {
        let mut said = Vec::new();
        let lists = Self::gone(self.row.lists, &self.lists);
        if lists > 0 {
            said.push(if self.lists.is_empty() && !self.row.inbox {
                words::list_gone_any(EN, lists)
            } else {
                words::list_gone_some(EN, lists)
            });
        }
        let tags = Self::gone(self.row.tags, &self.tags);
        if tags > 0 {
            said.push(if self.tags.is_empty() {
                words::tag_gone_any(EN, tags)
            } else {
                words::tag_gone_some(EN, tags)
            });
        }
        said
    }

    /// "Home · due in 7 days", "#call · any list".
    fn says(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.tags.is_empty() {
            let tags: Vec<String> = self.tags.iter().map(|(_, tag)| format!("#{tag}")).collect();
            parts.push(tags.join(", "));
        }
        if self.row.starred {
            parts.push(words::says_starred(EN));
        }
        let places = places(self.row.inbox, &self.lists);
        if !places.is_empty() {
            parts.push(places);
        }
        match self.row.due {
            Due::Any => {}
            Due::Overdue => parts.push(words::says_overdue(EN)),
            Due::Today => parts.push(words::says_today(EN)),
            Due::Week => parts.push(words::says_week(EN)),
            Due::Month => parts.push(words::says_month(EN)),
            Due::None => parts.push(words::says_undated(EN)),
        }
        if self.row.placed {
            parts.push(words::says_place(EN));
        }
        if parts.len() < 2 && self.lists.is_empty() && !self.row.inbox {
            parts.push(words::says_any_list(EN));
        }
        super::people::capitalised(&parts.join(" · "))
    }
}

fn places(inbox: bool, lists: &[Named]) -> String {
    let inbox = inbox.then(|| reminders::inbox_title(EN));
    let names: Vec<String> = inbox
        .into_iter()
        .chain(lists.iter().map(|(_, title)| title.clone()))
        .collect();
    names.join(", ")
}

fn by_name(named: &mut [Named]) {
    named.sort_by_key(|(_, title)| title.to_lowercase());
}

fn with_picks(b: &mut Build<'_>, rows: Vec<FilterRow>) -> Result<Vec<Held>, Refused> {
    let mut held: Vec<Held> = rows
        .into_iter()
        .map(|row| Held {
            row,
            lists: Vec::new(),
            tags: Vec::new(),
        })
        .collect();
    for batch in held.chunks_mut(cards::BATCH) {
        let ids: Vec<String> = batch.iter().map(|held| held.row.id.clone()).collect();
        for pick in b.all(&filters::PICKS, &cards::args(&ids))? {
            let Some(held) = batch.iter_mut().find(|held| held.row.id == pick.filter) else {
                continue;
            };
            let named = if pick.tag {
                &mut held.tags
            } else {
                &mut held.lists
            };
            named.push((pick.id, pick.title));
        }
    }
    for one in &mut held {
        by_name(&mut one.lists);
        by_name(&mut one.tags);
    }
    Ok(held)
}

fn one(b: &mut Build<'_>, id: &str) -> Result<Held, Refused> {
    let rows = b.run(&filters::FILTER, &Args::new().text("id", id))?.rows;
    with_picks(b, rows)?
        .pop()
        .ok_or_else(|| Refused(words::gone(EN)))
}

fn zone(door: &dyn Door) -> Option<FireZone> {
    door.time_zone().or_else(|| FireZone::named("UTC").ok())
}

/// How many open reminders answer each of `wanted`, in one pass for every [`SLOTS`] of them.
fn counts(b: &mut Build<'_>, wanted: &[Wanted]) -> Result<Vec<i64>, Refused> {
    let (today, zone) = (b.door.today(), zone(b.door));
    let mut counts = Vec::with_capacity(wanted.len());
    for batch in wanted.chunks(SLOTS) {
        let asked: Vec<&Wanted> = batch.iter().collect();
        let args = zone
            .as_ref()
            .and_then(|zone| filters::count_args(zone, &today, &asked))
            .unwrap_or_default();
        let row = b.run(&filters::COUNTS, &args)?.rows.pop();
        counts.extend(row.unwrap_or_default().into_iter().take(batch.len()));
    }
    Ok(counts)
}

fn answers_args(door: &dyn Door, wanted: &Wanted) -> Args {
    zone(door)
        .and_then(|zone| filters::list_args(&zone, &door.today(), wanted))
        .unwrap_or_default()
}

fn menu<'a>(sel: &'a mut Sel, at: &str, id: &str) -> ItemMenu<'a> {
    ItemMenu::new(sel, at, id)
        .own(
            "edit",
            &words::edit_filter(EN),
            "Pencil",
            Handler::Open(format!("{}/edit", route(id))),
        )
        .widget()
}

/// The add row for a filter, under the filters or, while there are none, under the lists.
pub(super) fn new_row(sel: &mut Sel) -> wire::RoomBlock {
    blocks::row(
        sel,
        "filters/add",
        &words::new_filter(EN),
        Handler::Open(NEW_FILTER.to_owned()),
    )
    .mark(blocks::glyph_mark("Plus", "app.reminders"))
    .add()
    .into_block()
}

/// The filters on the Reminders page, or nothing while the member has none.
pub(super) fn section(
    b: &mut Build<'_>,
    loaded: usize,
) -> Result<Option<wire::RoomBlock>, Refused> {
    let page = b.reload(&filters::FILTERS, &Args::new(), loaded)?;
    if page.rows.is_empty() {
        return Ok(None);
    }
    let held = with_picks(b, page.rows)?;
    let wanted: Vec<Wanted> = held.iter().map(Held::wanted).collect();
    let counts = counts(b, &wanted)?;
    let mut rows: Vec<wire::RoomBlock> = held
        .iter()
        .zip(counts)
        .map(|(one, count)| {
            let id = &one.row.id;
            let at = format!("filter/{id}");
            let menu = menu(&mut b.sel, &format!("{at}/menu"), id)
                .trash(item_menu::to_trash(id, false))
                .build();
            blocks::row(&mut b.sel, &at, &one.row.title, Handler::Open(route(id)))
                .meta(&one.says())
                .mark(blocks::glyph_mark("SortFilter", ""))
                .trailing(&count.to_string(), wire::RoomTone::Neutral)
                .menu(menu)
                .swipe(
                    &mut b.sel,
                    &format!("{at}/swipe"),
                    &shared::trash_move(EN),
                    item_menu::to_trash(id, false),
                )
                .into_block()
        })
        .collect();
    rows.push(new_row(&mut b.sel));
    let mut section = blocks::section(&mut b.sel, "section/filters", &words::section(EN))
        .style(wire::RoomSectionStyle::Eyebrow)
        .blocks(rows);
    if page.next.is_some() {
        section = section.next_page(&mut b.sel, "filters/more");
    }
    Ok(Some(section.into_block()))
}

/// What a reminder written on a filter's page takes from it, where the filter leaves one answer.
#[derive(Debug, Clone, Default)]
pub(super) struct Fits {
    pub list: Option<String>,
    pub tag: Option<String>,
    pub starred: bool,
    pub today: bool,
}

impl Fits {
    fn of(held: &Held) -> Self {
        let only = |named: &[Named], at: fn(&Named) -> &String| match named {
            [one] => Some(at(one).clone()),
            _ => None,
        };
        Self {
            list: only(&held.lists, |(id, _)| id).filter(|_| !held.row.inbox),
            tag: only(&held.tags, |(_, title)| title),
            starred: held.row.starred,
            today: held.row.due == Due::Today,
        }
    }
}

struct FilterPage {
    id: String,
    loaded: usize,
    capturing: bool,
    picked_list: Option<String>,
    fits: Fits,
}

impl RoomScreen for FilterPage {
    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.picked_list = Some(answer.to_owned());
    }

    fn key(&self) -> String {
        route(&self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::PushedPage, &self.key())
            .back(&mut b.sel, &reminders::app_title(EN));
        let held = match one(b, &self.id) {
            Ok(held) => held,
            Err(refused) => {
                return frame
                    .title(&words::section(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        self.fits = Fits::of(&held);
        let frame = frame.title(&held.row.title);
        if page::searching(b) {
            return page::found(b, frame);
        }
        let today = b.door.today();
        let wanted = held.wanted();
        let args = answers_args(b.door, &wanted);
        let read = (|| {
            let answer = b.selectable(
                filters::in_order(held.row.sort),
                &args,
                self.loaded,
                page::task_pick,
            )?;
            let count = match answer.next {
                Some(_) => counts(b, std::slice::from_ref(&wanted))?
                    .first()
                    .map_or(0, |count| count.unsigned_abs()),
                None => answer.rows.len() as u64,
            };
            let lists: BTreeMap<String, String> = b
                .all(&reads::LISTS, &Args::new())?
                .into_iter()
                .map(|list| (list.id, list.title))
                .collect();
            Ok::<_, Refused>((answer, count, lists))
        })();
        let (answer, count, lists) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let more = answer.next.is_some();
        let tasks: Vec<&reads::TaskSummary> = answer.rows.iter().collect();
        let marks = page::marks_of(b, &tasks);
        b.list(tasks.iter().map(|task| task.id.clone()));
        b.know_alerts(tasks.iter().map(|task| task.id.clone()));
        let selecting = b.ui.selecting();
        let rows: Vec<wire::RoomBlock> = tasks
            .iter()
            .map(|task| {
                let list = task
                    .parent_id
                    .as_deref()
                    .and_then(|parent| lists.get(parent))
                    .map(String::as_str);
                page::task_row_full(
                    &mut b.sel,
                    task,
                    &today,
                    "filter-task",
                    (selecting, b.ui.is_picked(&task.id)),
                    false,
                    page::RowExtra {
                        list,
                        marks: marks.get(&task.id).map_or(&[], Vec::as_slice),
                        ..page::RowExtra::new(b.door)
                    },
                )
            })
            .collect();
        let mut content: Vec<wire::RoomBlock> = held
            .dropped()
            .iter()
            .map(|sentence| blocks::footnote(sentence))
            .collect();
        if rows.is_empty() && !self.capturing {
            let add = blocks::action(
                &mut b.sel,
                "filter/add-task",
                &reminders::add_task(EN),
                "Plus",
                Handler::Tag(page::CAPTURE_OPEN.to_owned()),
            );
            content.push(blocks::empty(
                glyph("SortFilter", ""),
                &words::empty(EN),
                Some(add),
            ));
        } else if !rows.is_empty() {
            let mut section = blocks::section(&mut b.sel, "section/tasks", "").blocks(rows);
            if more && !self.capturing {
                section = section.next_page(&mut b.sel, "tasks/more");
            } else if !self.capturing {
                section = section.block(page::new_row(&mut b.sel, "tasks/new", page::CAPTURE_OPEN));
            }
            content.push(section.into_block());
        }
        if self.capturing {
            let (row, keys) =
                page::capture_row(b, Landing::Filter(&self.fits), self.picked_list.take());
            page::place_capture(b, &mut content, row);
            content.extend(keys);
        }

        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && b.off_page_starred()
            && tasks
                .iter()
                .filter(|task| picked.contains(&task.id))
                .all(|task| task.starred_at.is_some());
        let selection = page::task_selection_actions(&mut b.sel, &picked, unstar);
        let selected = shared::selected_count(EN, picked.len() as u64);
        let mut frame = frame;
        if count > 0 {
            frame = frame.subtitle(&reminders::to_do(EN, count));
        }
        if !tasks.is_empty() && !self.capturing {
            let only = super::reminders_view::select_only(&mut b.sel);
            frame = frame.filter_select(&mut b.sel, only, Vec::new(), b.ui);
        }
        frame = page::capture_key(frame, &mut b.sel, self.capturing);
        if !self.capturing {
            let menu = menu(&mut b.sel, "filter/menu", &self.id)
                .trash(item_menu::to_trash(&self.id, true))
                .build();
            frame = frame.menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu);
            frame = page::barred(frame, b);
        }
        frame
            .selection(&mut b.sel, b.ui, &selected, selection)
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
        let landing = Landing::Filter(&self.fits);
        if let Some(outcome) = page::capture_on(&mut self.capturing, e, tag, input, landing) {
            return outcome;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        page::bar_on(tag).unwrap_or_default()
    }
}

/// What the form holds beside the typed name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choices {
    inbox: bool,
    lists: Vec<Named>,
    due: Due,
    tags: Vec<Named>,
    starred: bool,
    placed: bool,
    sort: Sort,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            inbox: false,
            lists: Vec::new(),
            due: Due::Any,
            tags: Vec::new(),
            starred: false,
            placed: false,
            sort: Sort::Date,
        }
    }
}

impl Choices {
    fn wanted(&self) -> Wanted {
        let ids = |named: &[Named]| named.iter().map(|(id, _)| id.clone()).collect();
        Wanted {
            inbox: self.inbox,
            lists: ids(&self.lists),
            due: self.due,
            tags: ids(&self.tags),
            starred: self.starred,
            placed: self.placed,
        }
    }
}

/// The lists or the tags being chosen, over the form.
struct Picking {
    tags: bool,
    inbox: bool,
    chosen: Vec<Named>,
    offered: Vec<Named>,
}

/// New filter and Edit filter (`RemindersFilterNew.dc.html`).
#[derive(Default)]
struct FilterForm {
    editing: Option<String>,
    choices: Choices,
    saved: Option<(String, Choices)>,
    /// Chosen again in this form. What was not is left as it is, so that a list waiting in the
    /// trash comes back to the filter with its restore.
    chose_lists: bool,
    chose_tags: bool,
    picking: Option<Picking>,
    error: Option<String>,
    loaded: bool,
    drafted: bool,
}

impl FilterForm {
    fn draft_key(door: &dyn Door) -> Option<String> {
        let vault = door.vault_id();
        (!vault.is_empty()).then(|| format!("draft.{vault}.{DRAFT}"))
    }

    fn save_draft(&self, e: &Event<'_>) {
        let (None, Some(key)) = (&self.editing, Self::draft_key(e.door)) else {
            return;
        };
        let choices = &self.choices;
        let draft = json!({
            "v": 1,
            "kind": DRAFT,
            "fields": {
                "title": e.ui.fields.value("title").unwrap_or_default(),
                "inbox": choices.inbox,
                "lists": choices.lists,
                "due": choices.due.as_str(),
                "tags": choices.tags,
                "starred": choices.starred,
                "placed": choices.placed,
                "sort": choices.sort.as_str(),
            },
            "saved_at": e.door.now_ms(),
        });
        let _ = e.door.device_put(&key, &draft.to_string());
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.editing.is_none()
            && let Some(key) = Self::draft_key(door)
        {
            let _ = door.device_delete(&key);
        }
    }

    fn restore(&mut self, b: &mut Build<'_>) -> Option<()> {
        let raw = b.door.device_get(&Self::draft_key(b.door)?)?;
        let draft: Value = serde_json::from_str(&raw).ok()?;
        if draft["v"] != json!(1) || draft["kind"] != json!(DRAFT) {
            return None;
        }
        let fields = &draft["fields"];
        let named = |name: &str| serde_json::from_value(fields[name].clone()).unwrap_or_default();
        let flag = |name: &str| fields[name].as_bool().unwrap_or_default();
        let code = |name: &str| fields[name].as_str().unwrap_or_default();
        b.ui.fields.get_or("title", code("title"));
        self.choices = Choices {
            inbox: flag("inbox"),
            lists: named("lists"),
            due: Due::parse(code("due")).unwrap_or(Due::Any),
            tags: named("tags"),
            starred: flag("starred"),
            placed: flag("placed"),
            sort: Sort::parse(code("sort")).unwrap_or(Sort::Date),
        };
        self.drafted = true;
        Some(())
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<(), Refused> {
        let Some(id) = &self.editing else {
            self.restore(b);
            return Ok(());
        };
        let held = one(b, id)?;
        b.ui.fields.get_or("title", &held.row.title);
        self.choices = Choices {
            inbox: held.row.inbox,
            lists: held.lists,
            due: held.row.due,
            tags: held.tags,
            starred: held.row.starred,
            placed: held.row.placed,
            sort: held.row.sort,
        };
        self.saved = Some((held.row.title, self.choices.clone()));
        Ok(())
    }

    fn title(&self) -> String {
        if self.editing.is_some() {
            words::edit_filter(EN)
        } else {
            words::new_filter(EN)
        }
    }

    fn dirty(&self, typed: &str) -> bool {
        match &self.saved {
            Some((title, choices)) => typed != title || self.choices != *choices,
            None => self.drafted || !typed.is_empty() || self.choices != Choices::default(),
        }
    }

    fn picker(&self, b: &mut Build<'_>, picking: &mut Picking) -> Result<wire::Room, Refused> {
        picking.offered = if picking.tags {
            let tags = b.all(&notes::TAGS, &Args::new())?.into_iter();
            tags.map(|tag| (tag.id, tag.title)).collect()
        } else {
            let lists = b.all(&reads::LISTS, &Args::new())?.into_iter();
            lists.map(|list| (list.id, list.title)).collect()
        };
        let is = |id: &str| picking.chosen.iter().any(|(chosen, _)| chosen == id);
        let none = picking.chosen.is_empty() && !picking.inbox;
        let (name, title, any) = if picking.tags {
            ("pick-tags", words::field_tags(EN), words::any_tag(EN))
        } else {
            ("pick-lists", words::field_in(EN), words::any_list(EN))
        };
        let mut options = vec![blocks::option(ANY, &any, none)];
        if !picking.tags {
            let inbox = reminders::inbox_title(EN);
            options.push(blocks::option(INBOX, &inbox, picking.inbox));
        }
        options.extend(picking.offered.iter().map(|(id, title)| {
            let label = if picking.tags {
                format!("#{title}")
            } else {
                title.clone()
            };
            blocks::option(id, &label, is(id))
        }));
        let nothing = picking.tags && picking.offered.is_empty();
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("pick:done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("pick:cancel".to_owned()),
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        );
        let choice = form::choice(
            &mut b.sel,
            name,
            &title,
            wire::RoomChoiceStyle::List,
            options,
        )
        .label_hidden()
        .several();
        let mut content = vec![form::form(
            if nothing {
                Vec::new()
            } else {
                vec![choice.build()]
            },
            Vec::new(),
            Save::Explicit(save),
        )];
        if picking.tags {
            content.push(blocks::footnote(&if nothing {
                words::no_tags(EN)
            } else {
                words::tags_note(EN)
            }));
        }
        Ok(room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(content)
            .build())
    }

    /// The count and the first few reminders that answer what the form says now.
    fn matches(&self, b: &mut Build<'_>) -> Result<wire::RoomBlock, Refused> {
        let wanted = self.choices.wanted();
        let args = answers_args(b.door, &wanted);
        let answer = b.run(filters::in_order(self.choices.sort), &args)?;
        let count = match answer.next {
            Some(_) => counts(b, std::slice::from_ref(&wanted))?
                .first()
                .map_or(0, |count| count.unsigned_abs()),
            None => answer.rows.len() as u64,
        };
        let heading = match count {
            0 => words::none_match(EN),
            count => words::match_now(EN, count),
        };
        let today = b.door.today();
        let rows: Vec<wire::RoomBlock> = answer
            .rows
            .iter()
            .take(PREVIEW)
            .map(|task| {
                blocks::still_row(&mut b.sel, &format!("match/{}", task.id), &task.title)
                    .mark(blocks::dot_mark("app.reminders"))
                    .trailing(
                        &page::due_words(task, &today, false, b.door),
                        wire::RoomTone::Neutral,
                    )
                    .into_block()
            })
            .collect();
        Ok(blocks::section(&mut b.sel, "section/matches", &heading)
            .blocks(rows)
            .into_block())
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
        if title.is_empty() {
            self.error = Some(words::name_required(EN));
            return Outcome::default();
        }
        self.error = None;
        let wanted = self.choices.wanted();
        let mut input = json!({
            "title": title,
            "inbox": wanted.inbox,
            "due": wanted.due.as_str(),
            "starred": wanted.starred,
            "placed": wanted.placed,
            "sort": self.choices.sort.as_str(),
        });
        if self.editing.is_none() || self.chose_lists {
            input["lists"] = json!(wanted.lists);
        }
        if self.editing.is_none() || self.chose_tags {
            input["tags"] = json!(wanted.tags);
        }
        let act = match &self.editing {
            Some(id) => {
                input["id"] = json!(id);
                Act::new("task_filter.edit", input)
            }
            None => Act::new("task_filter.create", input),
        };
        match e.door.act(&act) {
            Ok(done) => {
                self.clear_draft(e.door);
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(&done.sentence, done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn pick(&mut self, tag: &str, input: &Input) -> Option<Outcome> {
        match (tag, input) {
            ("lists" | "tags", _) => {
                let tags = tag == "tags";
                let choices = &self.choices;
                self.picking = Some(Picking {
                    tags,
                    inbox: choices.inbox && !tags,
                    chosen: if tags {
                        choices.tags.clone()
                    } else {
                        choices.lists.clone()
                    },
                    offered: Vec::new(),
                });
            }
            ("pick:cancel", _) => self.picking = None,
            ("pick:done", _) => {
                let mut picking = self.picking.take()?;
                by_name(&mut picking.chosen);
                if picking.tags {
                    self.choices.tags = picking.chosen;
                    self.chose_tags = true;
                } else {
                    self.choices.inbox = picking.inbox;
                    self.choices.lists = picking.chosen;
                    self.chose_lists = true;
                }
            }
            ("pick-lists" | "pick-tags", Input::Option(id)) => {
                let picking = self.picking.as_mut()?;
                match id.as_str() {
                    ANY => {
                        picking.inbox = false;
                        picking.chosen.clear();
                    }
                    INBOX => picking.inbox = !picking.inbox,
                    id => {
                        let was = picking.chosen.len();
                        picking.chosen.retain(|(chosen, _)| chosen != id);
                        if picking.chosen.len() == was {
                            let offered = picking.offered.iter().find(|(offered, _)| offered == id);
                            picking.chosen.extend(offered.cloned());
                        }
                    }
                }
            }
            _ => return None,
        }
        Some(Outcome::default())
    }
}

impl RoomScreen for FilterForm {
    fn key(&self) -> String {
        self.editing
            .as_ref()
            .map_or_else(|| NEW_FILTER.to_owned(), |id| format!("{}/edit", route(id)))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let failed = |b: &mut Build<'_>, screen: &Self, refused: &Refused| {
            room(wire::RoomKind::Sheet, &screen.key())
                .title(&screen.title())
                .back(&mut b.sel, &shared::kit_dismiss(EN))
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build()
        };
        if !self.loaded {
            if let Err(refused) = self.load(b) {
                return failed(b, self, &refused);
            }
            self.loaded = true;
        }
        if let Some(mut picking) = self.picking.take() {
            let drawn = self.picker(b, &mut picking);
            self.picking = Some(picking);
            return drawn.unwrap_or_else(|refused| failed(b, self, &refused));
        }
        let new = self.editing.is_none();
        let mut name = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME,
        )
        .required();
        if let Some(error) = &self.error {
            name = name.error(error);
        }
        let typed = b.ui.fields.value("title").unwrap_or("").trim().to_owned();
        let (name, free) =
            super::naming::judged(b, "task_filter", &typed, self.editing.as_deref(), name);
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("form:cancel".to_owned()),
                save_enabled: free && !typed.is_empty(),
                dirty: self.dirty(&typed),
                drafted: self.drafted,
            },
        );
        let choices = &self.choices;
        let places = places(choices.inbox, &choices.lists);
        let lists = if places.is_empty() {
            words::any_list(EN)
        } else {
            places
        };
        let tags = if choices.tags.is_empty() {
            words::any_tag(EN)
        } else {
            let tags: Vec<String> = choices
                .tags
                .iter()
                .map(|(_, tag)| format!("#{tag}"))
                .collect();
            tags.join(", ")
        };
        let due = Due::ALL
            .into_iter()
            .map(|due| blocks::option(due.as_str(), &due_label(due), due == choices.due))
            .collect();
        let sorts = Sort::ALL
            .into_iter()
            .map(|sort| blocks::option(sort.as_str(), &sort_label(sort), sort == choices.sort))
            .collect();
        let sel = &mut b.sel;
        let show = vec![
            form::item_pick(sel, "lists", &words::field_in(EN), &lists, "").build(),
            form::choice(
                sel,
                "due",
                &words::field_due(EN),
                wire::RoomChoiceStyle::Menu,
                due,
            )
            .build(),
            form::item_pick(sel, "tags", &words::field_tags(EN), &tags, "").build(),
            form::toggle(sel, "starred", &words::starred_only(EN), choices.starred).build(),
            form::toggle(sel, "placed", &words::with_place(EN), choices.placed).build(),
        ];
        let sort = form::choice(
            sel,
            "sort",
            &words::sort_by(EN),
            wire::RoomChoiceStyle::Menu,
            sorts,
        );
        let content = vec![
            form::ready_to_type(
                form::form(vec![name.build()], Vec::new(), Save::Explicit(save)),
                new,
            ),
            blocks::section(sel, "section/show", &words::show(EN))
                .block(form::form(show, Vec::new(), Save::None))
                .into_block(),
            blocks::section(sel, "section/sort", &words::sort(EN))
                .block(form::form(vec![sort.build()], Vec::new(), Save::None))
                .into_block(),
        ];
        let matches = match self.matches(b) {
            Ok(matches) => matches,
            Err(refused) => return failed(b, self, &refused),
        };
        room(wire::RoomKind::Sheet, &self.key())
            .title(&self.title())
            .ready(content.into_iter().chain([matches]).collect())
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = self.pick(tag, input) {
            if tag == "pick:done" {
                self.save_draft(e);
            }
            return outcome;
        }
        match (tag, input) {
            ("title", _) => self.error = None,
            ("due", Input::Option(code)) => {
                self.choices.due = Due::parse(code).unwrap_or(Due::Any);
            }
            ("sort", Input::Option(code)) => {
                self.choices.sort = Sort::parse(code).unwrap_or(Sort::Date);
            }
            ("starred", Input::Flag(on)) => self.choices.starred = *on,
            ("placed", Input::Flag(on)) => self.choices.placed = *on,
            ("form:cancel", _) => {
                self.clear_draft(e.door);
                return Outcome::pop();
            }
            ("form:save", _) => return self.save(e),
            _ => {
                let Some(id) = tag.strip_prefix("use:") else {
                    return Outcome::default();
                };
                self.clear_draft(e.door);
                return Outcome::swap(&route(id));
            }
        }
        self.save_draft(e);
        Outcome::default()
    }
}

fn due_label(due: Due) -> String {
    match due {
        Due::Any => words::due_any(EN),
        Due::Overdue => words::due_overdue(EN),
        Due::Today => words::due_today(EN),
        Due::Week => words::due_week(EN),
        Due::Month => words::due_month(EN),
        Due::None => words::due_none(EN),
    }
}

fn sort_label(sort: Sort) -> String {
    match sort {
        Sort::Date => words::sort_date(EN),
        Sort::Priority => words::sort_priority(EN),
        Sort::Name => words::sort_name(EN),
    }
}
