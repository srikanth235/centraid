//! Shared FTS-backed search state and result rows for app places.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_search::{Answer, SearchRequest};

use super::blocks;
use super::door::Door;
use super::home;
use super::selector::{Handler, Sel};
use super::ui::Ui;
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
static SEARCH_CHANNEL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn load(ui: &mut Ui, door: &dyn Door, kinds: &[&str], term: &str) -> Result<(), String> {
    load_inner(ui, door, kinds, term, false)
}

pub fn load_home(ui: &mut Ui, door: &dyn Door, term: &str) -> Result<(), String> {
    load_inner(ui, door, &[], term, true)
}

fn load_inner(
    ui: &mut Ui,
    door: &dyn Door,
    kinds: &[&str],
    term: &str,
    home: bool,
) -> Result<(), String> {
    ui.begin_search(term);
    ui.search_private |= kinds == ["locker_item"]
        || (home
            && centraid_search::runner::home_scope(term).is_some_and(|(app, _)| app == "locker"));
    if ui.search_page_loaded() {
        return Ok(());
    }
    let mut request = SearchRequest::across(
        kinds.iter().map(|s| (*s).to_owned()),
        ui.search_applied(),
        if home { 3 } else { 10 },
    );
    if !ui.search_corrected().is_empty() {
        request.original_query = Some(ui.search_query().to_owned());
    }
    request.page.after = ui.search_after().cloned();
    if ui.search_channel == 0 {
        ui.search_channel = SEARCH_CHANNEL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    let job = centraid_search::runner::Job {
        channel: ui.search_channel,
        request,
        home,
    };
    if kinds == ["locker_item"] {
        ui.search_scope = "locker".to_owned();
    } else if home {
        ui.search_scope = centraid_search::runner::home_scope(term)
            .map_or_else(String::new, |(app, _)| app.to_owned());
    }
    let status = door.search_latest(&job).unwrap_or_else(|| {
        centraid_search::runner::Status::Ready(
            centraid_search::runner::load(&SyncDoor(door), &job, false).map_err(|e| e.to_string()),
        )
    });
    match status {
        centraid_search::runner::Status::Pending => ui.search_pending = true,
        centraid_search::runner::Status::Ready(Ok(mut batch)) => {
            if kinds == ["locker_item"] {
                batch.scope = "locker".to_owned();
            }
            ui.accept_search(batch);
        }
        centraid_search::runner::Status::Ready(Err(_)) => {
            ui.search_pending = false;
            return Err(unavailable());
        }
    }
    Ok(())
}

struct SyncDoor<'a>(&'a dyn Door);
impl centraid_search::Search for SyncDoor<'_> {
    fn query(
        &self,
        _: &centraid_search::Principal,
        r: &SearchRequest,
    ) -> Result<Answer, centraid_search::SearchError> {
        self.0
            .search_page(r)
            .map_err(|e| centraid_search::SearchError::Sqlite(e.0))
    }
    fn query_each(
        &self,
        _: &centraid_search::Principal,
        r: &centraid_search::EachRequest,
    ) -> Result<Vec<centraid_search::Target>, centraid_search::SearchError> {
        self.0
            .search(r)
            .map_err(|e| centraid_search::SearchError::Sqlite(e.0))
    }
    fn correct(
        &self,
        _: &centraid_search::Principal,
        k: &[&str],
        q: &str,
    ) -> Result<Option<String>, centraid_search::SearchError> {
        self.0
            .search_correction(
                &k.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                q,
                false,
            )
            .map_err(|e| centraid_search::SearchError::Sqlite(e.0))
    }
    fn correct_thin(
        &self,
        _: &centraid_search::Principal,
        k: &[&str],
        q: &str,
    ) -> Result<Option<String>, centraid_search::SearchError> {
        self.0
            .search_correction(
                &k.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                q,
                true,
            )
            .map_err(|e| centraid_search::SearchError::Sqlite(e.0))
    }
}

/// Build result sections with real item routes and a continuation selector.
pub fn rows(sel: &mut Sel, ui: &Ui, selecting: bool) -> Vec<wire::RoomBlock> {
    let mut by_kind = BTreeMap::new();
    for target in ui.search_hits().iter().cloned() {
        if is_container(&target.entity) {
            continue;
        }
        by_kind
            .entry(target.entity.clone())
            .or_insert_with(Vec::new)
            .push(target);
    }
    let sections = by_kind.len();
    if sections == 0 && ui.search_next().is_some() {
        return vec![
            blocks::section(sel, "search/section/containers", "")
                .next_page(sel, "search/more")
                .into_block(),
        ];
    }
    by_kind
        .into_iter()
        .enumerate()
        .map(|(index, (kind, targets))| {
            let heading = home::kind_label(&kind);
            let rows = targets
                .into_iter()
                .map(|target| {
                    let action = if selecting {
                        Handler::Pick(target.id.clone())
                    } else {
                        Handler::OpenSearchResult(target_route(&target))
                    };
                    let selected = selecting && ui.is_picked(&target.id);
                    let mut row =
                        result_row(sel, &target, &format!("search/hit/{}", target.id), action);
                    row.selected = selected;
                    blocks::block(wire::room_block::Kind::Row(row))
                })
                .collect::<Vec<_>>();
            let section =
                blocks::section(sel, &format!("search/section/{kind}"), &heading).blocks(rows);
            let section = if index + 1 == sections && ui.search_next().is_some() {
                section.next_page(sel, "search/more")
            } else {
                section
            };
            section.into_block()
        })
        .collect()
}

const APP_ORDER: [&str; 10] = [
    "photos",
    "docs",
    "calendar",
    "reminders",
    "notes",
    "people",
    "money",
    "health",
    "locker",
    "chat",
];

fn app_of(kind: &str) -> &'static str {
    match kind {
        "metric" => "health",
        _ => centraid_vault::model::Kind::parse(kind).map_or("", centraid_vault::index::app_of),
    }
}

fn app_label(app: &str) -> String {
    use crate::strings::{home as home_words, room as room_words};
    match app {
        "photos" => home_words::app_photos(EN),
        "docs" => home_words::app_docs(EN),
        "calendar" => home_words::app_calendar(EN),
        "reminders" => home_words::app_reminders(EN),
        "notes" => home_words::app_notes(EN),
        "people" => home_words::app_people(EN),
        "money" => room_words::home_money_tile(EN),
        "health" => home_words::app_health(EN),
        "locker" => room_words::home_locker_tile(EN),
        "chat" => home_words::band_chat(EN),
        _ => crate::strings::enum_words(app),
    }
}

fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "note" => "FileText",
        "document" => "FileEdit",
        "event" => "CalendarBlank",
        "task" => "CheckCircle",
        "person" => "User",
        "locker_item" => "Key",
        "txn" | "account" => "Coin",
        "workout" => "Gym",
        "thread" => "MessageCircle",
        _ => "Search",
    }
}

fn result_row(
    sel: &mut Sel,
    target: &centraid_search::Target,
    id: &str,
    action: Handler,
) -> wire::RoomRow {
    let summary: serde_json::Value = serde_json::from_str(&target.summary).unwrap_or_default();
    let mut meta = Vec::new();
    if target.in_earlier_version {
        meta.push(shared::search_in_earlier_version(EN));
    } else {
        if let Some(page) = summary
            .get("page")
            .and_then(serde_json::Value::as_u64)
            .filter(|p| *p > 0)
        {
            meta.push(fill(
                &shared::search_page(EN),
                &[("page", &page.to_string())],
            ));
        }
        for key in ["date", "account", "category", "people", "place"] {
            if let Some(text) = summary
                .get(key)
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
            {
                meta.push(text.to_owned());
            }
        }
        if !target.source.is_empty() {
            meta.push(fill(
                &shared::search_source(EN),
                &[("title", &target.source)],
            ));
        } else if let Some(context) = summary
            .get("context")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
        {
            meta.push(fill(
                &shared::search_source(EN),
                &[("title", context.lines().next().unwrap_or_default())],
            ));
        }
    }
    if meta.is_empty() {
        meta.push(home::kind_label(&target.entity));
    }
    let app = app_of(&target.entity);
    let mark = if target.entity == "photo" {
        blocks::thumb_mark(&target.id, &target.title, app)
    } else {
        blocks::glyph_mark(kind_icon(&target.entity), app)
    };
    let mut row = blocks::row(sel, id, &target.title, action)
        .meta(&meta.join(" · "))
        .snippet(&target.snippet)
        .mark(mark)
        .build();
    if target.entity == "txn"
        && let (Some(minor), Some(currency)) = (
            summary
                .get("amount_minor")
                .and_then(serde_json::Value::as_i64),
            summary.get("currency").and_then(serde_json::Value::as_str),
        )
    {
        row.trailing = super::money::fmt_minor(minor, currency);
        row.trailing_figure = true;
    }
    row.title_highlights = target
        .title_highlights
        .iter()
        .map(|r| wire::RoomHighlight {
            start: r.start,
            length: r.length,
        })
        .collect();
    row.snippet_highlights = target
        .snippet_highlights
        .iter()
        .map(|r| wire::RoomHighlight {
            start: r.start,
            length: r.length,
        })
        .collect();
    row
}

fn target_route(target: &centraid_search::Target) -> String {
    if target.entity == "metric"
        && let Ok(summary) = serde_json::from_str::<serde_json::Value>(&target.summary)
        && let Some(code) = summary.get("metric").and_then(serde_json::Value::as_str)
    {
        return format!("health/metric/{code}");
    }
    if target.in_earlier_version {
        home::route_for_versions(&target.entity, &target.id)
    } else {
        home::route_for_entity(&target.entity, &target.id)
    }
}

pub fn everywhere(sel: &mut Sel, ui: &Ui) -> Vec<wire::RoomBlock> {
    let mut out = Vec::new();
    let mut best = ui.search_hits().to_vec();
    best.sort_by_key(|t| std::cmp::Reverse(t.score));
    let top = best
        .iter()
        .take(3)
        .map(|t| {
            blocks::block(wire::room_block::Kind::Row(result_row(
                sel,
                t,
                &format!("search/top/{}", t.id),
                Handler::OpenSearchResult(target_route(t)),
            )))
        })
        .collect::<Vec<_>>();
    if !top.is_empty() {
        out.push(
            blocks::section(sel, "search/top", &shared::search_top_hit(EN))
                .blocks(top)
                .into_block(),
        );
    }
    for app in APP_ORDER {
        let mut hits = ui
            .search_hits()
            .iter()
            .filter(|t| app_of(&t.entity) == app)
            .collect::<Vec<_>>();
        hits.sort_by_key(|t| std::cmp::Reverse(t.score));
        hits.truncate(4);
        if hits.is_empty() {
            continue;
        }
        let mut rows = hits
            .into_iter()
            .map(|t| {
                blocks::block(wire::room_block::Kind::Row(result_row(
                    sel,
                    t,
                    &format!("search/hit/{}", t.id),
                    Handler::OpenSearchResult(target_route(t)),
                )))
            })
            .collect::<Vec<_>>();
        rows.push(
            blocks::row(
                sel,
                &format!("search/all/{app}"),
                &shared::search_see_all(EN),
                Handler::SearchApp(app.to_owned()),
            )
            .into_block(),
        );
        out.push(
            blocks::section(sel, &format!("search/section/{app}"), &app_label(app))
                .hue(app)
                .blocks(rows)
                .into_block(),
        );
    }
    out
}

const RECENTS: &str = "search.recent";
fn recent(door: &dyn Door) -> Vec<String> {
    door.device_get(RECENTS)
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("terms").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.chars().count() <= 256)
        .take(10)
        .collect()
}

pub fn remember(door: &dyn Door, ui: &Ui) -> Result<(), String> {
    let term = ui.search_term().trim();
    if term.is_empty() || term.chars().count() > 256 || ui.search_private || ui.search_pending {
        return Ok(());
    }
    let mut terms = recent(door);
    terms.retain(|s| s != term);
    terms.insert(0, term.to_owned());
    terms.truncate(10);
    door.device_put(
        RECENTS,
        &serde_json::json!({"v":1,"terms":terms}).to_string(),
    )
    .map_err(|e| e.0)
}

pub fn clear_recent(door: &dyn Door) -> Result<(), String> {
    door.device_delete(RECENTS).map_err(|e| e.0)
}

#[must_use]
pub fn ask_row(sel: &mut Sel, term: &str) -> Option<wire::RoomRow> {
    let term = term.trim();
    if term.is_empty() {
        return None;
    }
    Some(
        blocks::row(
            sel,
            "search/ask",
            &fill(&shared::search_ask_about(EN), &[("term", term)]),
            Handler::Ask(term.to_owned()),
        )
        .mark(blocks::glyph_mark("NewChat", ""))
        .build(),
    )
}

/// `[[Lisbon]]` as `Lisbon`; a `[[` with no `]]` after it is a word a member typed and stays.
#[must_use]
pub fn unlinked(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        let Some(close) = rest[open + 2..].find("]]") else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 2..open + 2 + close]);
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

/// Add the Ask row and any correction to the shared search field.
pub(super) fn decorate(
    sel: &mut Sel,
    search: &mut wire::RoomSearch,
    ui: &Ui,
    door: &dyn Door,
    room_key: &str,
) {
    search.containers = ui
        .search_hits()
        .iter()
        .filter(|target| room_key != super::shell::HOME && is_container(&target.entity))
        .map(|target| {
            let mut row = blocks::row(
                sel,
                &format!("search/container/{}", target.id),
                &target.title,
                Handler::OpenSearchResult(target_route(target)),
            )
            .meta(&home::kind_label(&target.entity))
            .build();
            row.title_highlights = target
                .title_highlights
                .iter()
                .map(|r| wire::RoomHighlight {
                    start: r.start,
                    length: r.length,
                })
                .collect();
            row
        })
        .collect();
    if !ui.search_corrected().is_empty() {
        search.corrected = fill(
            &shared::search_corrected(EN),
            &[("corrected", ui.search_corrected())],
        );
    }
    let private = ui.search_private || room_key == super::locker::LOCKER;
    search.ask = if private {
        None
    } else {
        ask_row(sel, ui.search_term())
    };
    search.feedback = if ui.search_pending {
        shared::search_searching(EN)
    } else if ui.search_indexing {
        shared::search_indexing(EN)
    } else {
        String::new()
    };
    search.scope_label = app_label(&ui.search_scope);
    if ui.search_scope.is_empty() {
        search.scope_label.clear();
    }
    if ui.search_term().trim().is_empty() && !private {
        search.recent = recent(door)
            .into_iter()
            .map(|term| {
                blocks::row(
                    sel,
                    &format!("search/recent/term/{term}"),
                    &term,
                    Handler::RecentSearch(term.to_owned()),
                )
                .build()
            })
            .collect();
        if !search.recent.is_empty() {
            search.recent.insert(
                0,
                blocks::row(
                    sel,
                    "search/recent/clear",
                    &shared::search_recent(EN),
                    Handler::Tag("search:clear-recent".to_owned()),
                )
                .trailing(&shared::search_clear_recent(EN), wire::RoomTone::Neutral)
                .build(),
            );
        }
    }
}

fn is_container(kind: &str) -> bool {
    matches!(
        kind,
        "notebook" | "folder" | "album" | "calendar" | "task_list" | "list" | "account"
    )
}

pub(super) fn unavailable() -> String {
    shared::search_unavailable(EN)
}

#[cfg(test)]
mod tests {
    use super::unlinked;

    #[test]
    fn an_excerpt_shows_words_not_markers() {
        assert_eq!(
            unlinked("Type [[ in a note to link to another one."),
            "Type [[ in a note to link to another one."
        );
        assert_eq!(unlinked("see [[A]] and [[B]]"), "see A and B");
    }
}
