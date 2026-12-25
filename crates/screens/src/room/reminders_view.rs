//! How a Reminders list is drawn on this phone (O-20): its Sort and Show completed, kept in the
//! device store per list like the Calendar lens, and the funnel menu that sets them.

use std::cmp::Ordering;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminders as reads;
use serde_json::{Value, json};

use super::blocks;
use super::door::Door;
use super::selector::{Handler, Sel};
use crate::strings::{Locale, reminders as words};

const EN: Locale = Locale::En;
const KEY_PREFIX: &str = "view.reminders.";
/// The Reminders home's funnel: what every list shows until it has a choice of its own.
pub(super) const EVERY_LIST: &str = "all";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    Manual,
    Due,
    Priority,
    Title,
}

impl Sort {
    const ALL: [Self; 4] = [Self::Manual, Self::Due, Self::Priority, Self::Title];

    fn code(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Due => "due",
            Self::Priority => "priority",
            Self::Title => "title",
        }
    }

    fn of(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sort| sort.code() == code)
    }

    fn label(self) -> String {
        match self {
            Self::Manual => words::sort_manual(EN),
            Self::Due => words::sort_due(EN),
            Self::Priority => words::sort_priority(EN),
            Self::Title => words::sort_title(EN),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub sort: Sort,
    pub completed: bool,
    pub starred: bool,
}

fn key(scope: &str) -> String {
    format!("{KEY_PREFIX}{scope}")
}

fn stored(door: &dyn Door, scope: &str) -> Option<View> {
    let raw = door.device_get(&key(scope))?;
    let value = serde_json::from_str::<Value>(&raw).ok()?;
    if value.get("v").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    Some(View {
        sort: value
            .get("sort")
            .and_then(Value::as_str)
            .and_then(Sort::of)
            .unwrap_or(Sort::Manual),
        completed: value
            .get("completed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        starred: value
            .get("starred")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Today keeps its own view; the home's choice is only the lists' default.
pub(super) const TODAY: &str = "today";

/// Today draws from every list, so no hand order can be dragged there: its hours are the order.
fn sorts(scope: &str) -> &'static [Sort] {
    if scope == TODAY {
        &Sort::ALL[1..]
    } else {
        &Sort::ALL
    }
}

/// A list's view: its own choice, else the home's, else its first order with completed hidden.
pub(super) fn load(door: &dyn Door, scope: &str, completed_by_default: bool) -> View {
    let inherits = scope != EVERY_LIST && scope != TODAY;
    let mut view = stored(door, scope)
        .or_else(|| inherits.then(|| stored(door, EVERY_LIST)).flatten())
        .unwrap_or(View {
            sort: Sort::Manual,
            completed: completed_by_default,
            starred: false,
        });
    let offered = sorts(scope);
    if !offered.contains(&view.sort) {
        view.sort = offered[0];
    }
    view
}

pub(super) fn save(door: &dyn Door, scope: &str, view: View) {
    let payload = json!({
        "v": 1,
        "sort": view.sort.code(),
        "completed": view.completed,
        "starred": view.starred,
    });
    let _ = door.device_put(&key(scope), &payload.to_string());
}

/// A funnel tag (`view:sort:<code>`, `view:completed`, `view:starred`) applied to `view`; false
/// when it is not one.
pub(super) fn apply(tag: &str, view: &mut View) -> bool {
    if tag == "view:completed" {
        view.completed = !view.completed;
        return true;
    }
    if tag == "view:starred" {
        view.starred = !view.starred;
        return true;
    }
    if tag == "view:clear" {
        view.starred = false;
        return true;
    }
    if let Some(sort) = tag.strip_prefix("view:sort:").and_then(Sort::of) {
        view.sort = sort;
        return true;
    }
    false
}

/// The funnel: Show (Starred only, Completed), then Sort.
pub(super) fn funnel(sel: &mut Sel, view: View, scope: &str) -> wire::RoomMenu {
    let mut starred = blocks::menu_item(
        sel,
        "reminders-filter-show-starred",
        &words::filter_starred_only(EN),
        Handler::Tag("view:starred".to_owned()),
    );
    starred.checked = view.starred;
    let mut show = vec![starred];
    let mut completed = blocks::menu_item(
        sel,
        "reminders-filter-show-completed",
        &words::filter_completed(EN),
        Handler::Tag("view:completed".to_owned()),
    );
    completed.checked = view.completed;
    show.push(completed);
    let sorts = sorts(scope)
        .iter()
        .copied()
        .map(|sort| {
            let mut item = blocks::menu_item(
                sel,
                &format!("reminders-filter-sort-{}", sort.code()),
                &sort.label(),
                Handler::Tag(format!("view:sort:{}", sort.code())),
            );
            item.checked = view.sort == sort;
            item
        })
        .collect();
    let (show_heading, sort_heading) = if scope == EVERY_LIST {
        (words::filter_show_every(EN), words::filter_sort_every(EN))
    } else {
        (words::filter_show(EN), words::filter_sort(EN))
    };
    let mut menu = blocks::menu(
        "reminders-filter-menu",
        vec![
            blocks::menu_section(&show_heading, show),
            blocks::menu_section(&sort_heading, sorts),
        ],
        sel,
    );
    menu.title = words::filter_label(EN);
    menu
}

pub(super) fn select_only(sel: &mut Sel) -> wire::RoomMenu {
    let mut menu = blocks::menu("reminders-filter-menu", Vec::new(), sel);
    menu.title = words::filter_label(EN);
    menu
}

fn due_key(task: &reads::TaskSummary) -> Option<String> {
    let due = task.due.as_deref()?;
    let day = super::reminders::task_due_day(
        Some(due),
        task.due_timing.as_deref(),
        task.zone.as_deref(),
    )?;
    let time = super::reminders::task_due_time(
        Some(due),
        task.due_timing.as_deref(),
        task.zone.as_deref(),
    );
    Some(format!("{day} {time}"))
}

fn by(sort: Sort, a: &reads::TaskSummary, b: &reads::TaskSummary) -> Ordering {
    match sort {
        Sort::Manual => a
            .position
            .total_cmp(&b.position)
            .then_with(|| a.id.cmp(&b.id)),
        Sort::Due => match (due_key(a), due_key(b)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        },
        Sort::Priority => {
            let rank = |p: i64| if p == 0 { 10 } else { p };
            rank(a.priority).cmp(&rank(b.priority))
        }
        Sort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
    }
}

/// The page's rows in the chosen order; Manual is the member's own, oldest first until they drag.
pub(super) fn sort(tasks: &mut [&reads::TaskSummary], sort: Sort) {
    tasks.sort_by(|a, b| by(sort, a, b));
}

/// "!!" before a title: one, two or three marks for low, medium and high.
pub(super) fn priority_mark(priority: i64) -> String {
    match priority {
        1..=3 => words::priority_mark_high(EN),
        4..=6 => words::priority_mark_medium(EN),
        7..=9 => words::priority_mark_low(EN),
        _ => String::new(),
    }
}

/// The meta line: list · when · repeat · #tag · @ person, each part only when it says something.
pub(super) fn meta(
    list: Option<&str>,
    when: &str,
    rule: Option<&str>,
    marks: &[reads::TaskMark],
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(list) = list.filter(|list| !list.is_empty()) {
        parts.push(list.to_owned());
    }
    if !when.is_empty() {
        parts.push(when.to_owned());
    }
    if let Some(rule) = rule.filter(|rule| !rule.is_empty()) {
        let repeat = super::schedule_words::repeat(EN, rule);
        if !repeat.is_empty() {
            parts.push(repeat);
        }
    }
    for mark in marks.iter().filter(|mark| mark.kind == "tag") {
        parts.push(format!("#{}", mark.title));
    }
    for mark in marks.iter().filter(|mark| mark.kind == "person") {
        parts.push(format!("@ {}", mark.title));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(title: &str, priority: i64, due: Option<&str>) -> reads::TaskSummary {
        reads::TaskSummary {
            id: title.to_owned(),
            title: title.to_owned(),
            parent_id: None,
            status: "open".to_owned(),
            priority,
            due: due.map(str::to_owned),
            due_timing: due.map(|_| "all-day".to_owned()),
            zone: None,
            scheduled_on: None,
            done_at: None,
            cancelled_at: None,
            rule: None,
            anchor: "scheduled".into(),
            series_id: None,
            section_id: None,
            starred_at: None,
            position: 0.0,
            at: String::new(),
        }
    }

    #[test]
    fn sorts_put_the_undated_and_unprioritised_last() {
        let a = task("b", 0, None);
        let b = task("A", 9, Some("2026-06-20"));
        let c = task("c", 1, Some("2026-06-16"));
        let mut rows = vec![&a, &b, &c];
        sort(&mut rows, Sort::Due);
        assert_eq!(
            rows.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["c", "A", "b"]
        );
        sort(&mut rows, Sort::Priority);
        assert_eq!(
            rows.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["c", "A", "b"]
        );
        sort(&mut rows, Sort::Title);
        assert_eq!(
            rows.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["A", "b", "c"]
        );
    }

    #[test]
    fn reminders_that_share_a_place_keep_their_age_order_whichever_was_edited_last() {
        let (first, second) = (task("1", 0, None), task("2", 0, None));
        for mut rows in [vec![&first, &second], vec![&second, &first]] {
            sort(&mut rows, Sort::Manual);
            assert_eq!(rows[0].id, "1");
        }
    }

    #[test]
    fn the_meta_line_skips_what_is_missing() {
        let marks = [
            reads::TaskMark {
                task: String::new(),
                kind: "person".to_owned(),
                title: "Ana".to_owned(),
            },
            reads::TaskMark {
                task: String::new(),
                kind: "tag".to_owned(),
                title: "errand".to_owned(),
            },
        ];
        assert_eq!(
            meta(Some("Home"), "11:00", None, &marks),
            "Home · 11:00 · #errand · @ Ana"
        );
        assert_eq!(meta(None, "", None, &[]), "");
        assert_eq!(priority_mark(5), "!!");
        assert_eq!(priority_mark(0), "");
    }
}
