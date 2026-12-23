//! Shared FTS-backed search state and result rows for app places.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
pub use centraid_search::snippet::unlinked;
use centraid_search::{Answer, SearchRequest};

use super::blocks;
use super::door::Door;
use super::frame::room;
use super::home;
use super::screen::Build;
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
    ui.search_today = door.today();
    ui.search_private |= kinds == ["locker_item"]
        || (home
            && centraid_search::runner::home_scope(term).is_some_and(|(app, _)| app == "locker"));
    if ui.search_channel == 0 {
        ui.search_channel = SEARCH_CHANNEL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    if kinds == ["locker_item"] {
        ui.search_scope = "locker".to_owned();
    }
    while let Some(job) = ui.next_search(home, kinds, if home { 4 } else { 10 }) {
        let status = door.search_latest(&job).unwrap_or_else(|| {
            centraid_search::runner::Status::Ready(
                centraid_search::runner::load(&SyncDoor(door), &job, false)
                    .map_err(|e| e.to_string()),
            )
        });
        match status {
            centraid_search::runner::Status::Pending => {
                ui.search_pending = !job.refresh;
                return Ok(());
            }
            centraid_search::runner::Status::Ready(Ok(mut batch)) => {
                if kinds == ["locker_item"] {
                    batch.scope = "locker".to_owned();
                }
                for hit in &mut batch.page.rows {
                    if hit.entity == "workout"
                        && let Some(name) = super::health::name_of(door, &hit.id)
                    {
                        hit.title = name;
                    }
                }
                ui.accept_search(batch);
            }
            centraid_search::runner::Status::Ready(Err(_)) => {
                if !ui.finish_search() && !ui.keep_after_failed_page() {
                    return Err(unavailable());
                }
            }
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

pub struct Results<'a> {
    pub title: &'a str,
    pub placeholder: &'a str,
    pub kinds: &'a [&'a str],
    pub mark: wire::RoomGlyph,
    pub nothing: &'a str,
    pub no_match: &'a str,
}

/// The page `key` while a term is typed: the results in its place, or that nothing matches.
pub fn page(
    b: &mut Build<'_>,
    key: &str,
    results: Results<'_>,
    band: fn(&mut Build<'_>, &str) -> wire::RoomBand,
    draw: fn(&mut Build<'_>, &str) -> Vec<wire::RoomBlock>,
) -> Option<wire::Room> {
    let term = b.ui.search_term().trim().to_owned();
    if term.is_empty() {
        return None;
    }
    let loaded = load(b.ui, b.door, results.kinds, &term);
    let frame = room(wire::RoomKind::AppPlace, key)
        .title(results.title)
        .band(band(b, key))
        .search(&mut b.sel, b.ui, results.placeholder);
    if let Err(sentence) = loaded {
        return Some(
            frame
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build(),
        );
    }
    let mut content = draw(b, &term);
    if content.is_empty()
        && b.ui.search_hits().is_empty()
        && !b.ui.search_pending
        && !b.ui.search_indexing
    {
        content.push(blocks::empty(
            results.mark,
            results.nothing,
            &fill(results.no_match, &[("term", &term)]),
            None,
        ));
    }
    Some(frame.ready(content).build())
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
            let heading = if kind == "txn" && ui.search_next().is_none() {
                shared::search_matches(EN, targets.len() as u64)
            } else {
                home::kind_label(&kind)
            };
            let rows = targets
                .into_iter()
                .map(|target| {
                    let action = if selecting {
                        Handler::Pick(target.id.clone())
                    } else {
                        Handler::OpenSearchResult(target_route(&target))
                    };
                    let selected = selecting && ui.is_picked(&target.id);
                    let mut row = result_row(
                        sel,
                        &target,
                        &format!("search/hit/{}", target.id),
                        action,
                        &ui.search_today,
                    );
                    row.selected = selected;
                    blocks::block(wire::room_block::Kind::Row(Box::new(row)))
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

pub(crate) fn app_of(kind: &str) -> &'static str {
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

pub(crate) fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "note" => "FileText",
        "document" => "FileEdit",
        "event" => "CalendarBlank",
        "task" => "CheckCircle",
        "person" | "touch" => "User",
        "place" => "MapPin",
        "photo" => "Image",
        "locker_item" => "Key",
        "txn" | "account" => "Coin",
        "workout" => "Gym",
        "folder" => "Folder",
        "album" => "Image",
        "notebook" => "FileText",
        "calendar" => "CalendarBlank",
        "task_list" | "list" => "CheckCircle",
        "thread" => "MessageCircle",
        _ => "Search",
    }
}

pub(super) fn result_row(
    sel: &mut Sel,
    target: &centraid_search::Target,
    id: &str,
    action: Handler,
    today: &str,
) -> wire::RoomRow {
    let summary: serde_json::Value = serde_json::from_str(&target.summary).unwrap_or_default();
    let mut meta = Vec::new();
    // A payment's row says what it is by its amount and category.
    if target.entity != "txn" {
        meta.push(home::kind_label(&target.entity));
    }
    if target.in_earlier_version {
        meta.push(shared::search_in_earlier_version(EN));
    }
    if !target.in_earlier_version || target.entity == "txn" {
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
                && (target.entity != "txn" || key != "category")
            {
                let day = text
                    .get(..10)
                    .filter(|day| key == "date" && crate::kit::civil::epoch_day_of(day).is_some());
                meta.push(day.map_or_else(
                    || text.to_owned(),
                    |day| crate::kit::civil::short(EN, day, today),
                ));
            }
        }
        if target.entity == "txn"
            && let Some(stated) = summary
                .get("stated_title")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
        {
            meta.push(stated.to_owned());
        }
    }
    let app = app_of(&target.entity);
    let mark = if target.entity == "photo" {
        blocks::thumb_mark(&target.id, &target.title, app)
    } else if target.entity == "txn" {
        blocks::initials_mark(&super::money::merchant_initial(&target.title), "", true)
    } else {
        blocks::glyph_mark(kind_icon(&target.entity), app)
    };
    let mut row = blocks::row(sel, id, &target.title, action)
        .meta(&meta.join(" · "))
        .mark(mark)
        .build();
    row.chevron = target.entity == "workout";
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
        let category = summary
            .get("category")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty());
        row.chips.push(blocks::chip(
            &category.map_or_else(
                || crate::strings::money::no_category_chip(EN),
                str::to_owned,
            ),
            if category.is_some() {
                wire::RoomTone::Neutral
            } else {
                wire::RoomTone::Warning
            },
        ));
    }
    row.title_highlights = target
        .title_highlights
        .iter()
        .map(|r| wire::RoomHighlight {
            start: r.start,
            length: r.length,
        })
        .collect();
    if let Some((reason, highlights)) = reason_of(target) {
        reasoned(&mut row, &meta.join(" · "), &reason, highlights);
    }
    row
}

fn reason_of(target: &centraid_search::Target) -> Option<(String, Vec<wire::RoomHighlight>)> {
    if !target.title_highlights.is_empty() {
        return None;
    }
    if target.snippet.is_empty() {
        return (!target.source.is_empty()).then(|| {
            (
                fill(&shared::search_source(EN), &[("title", &target.source)]),
                Vec::new(),
            )
        });
    }
    let said = match target.matched_in {
        centraid_search::MatchedIn::Text => target.snippet.clone(),
        centraid_search::MatchedIn::Tag => {
            fill(&shared::tagged_what(EN), &[("what", &target.snippet)])
        }
        centraid_search::MatchedIn::Context => {
            fill(&shared::search_source(EN), &[("title", &target.snippet)])
        }
    };
    let lead = said
        .find(&target.snippet)
        .map_or(0, |at| said[..at].encode_utf16().count());
    let lead = u32::try_from(lead).unwrap_or_default();
    let highlights = target
        .snippet_highlights
        .iter()
        .map(|r| wire::RoomHighlight {
            start: r.start + lead,
            length: r.length,
        })
        .collect();
    Some((said, highlights))
}

pub(super) fn reasoned(
    row: &mut wire::RoomRow,
    lead: &str,
    reason: &str,
    highlights: Vec<wire::RoomHighlight>,
) {
    let head = if lead.is_empty() {
        String::new()
    } else {
        format!("{lead} · ")
    };
    let shift = u32::try_from(head.encode_utf16().count()).unwrap_or_default();
    row.meta = format!("{head}{reason}");
    row.snippet = String::new();
    row.meta_highlights = highlights
        .into_iter()
        .map(|h| wire::RoomHighlight {
            start: h.start + shift,
            length: h.length,
        })
        .collect();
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
            let mut row = result_row(
                sel,
                t,
                &format!("search/top/{}", t.id),
                Handler::OpenSearchResult(target_route(t)),
                &ui.search_today,
            );
            row.mark = None;
            blocks::block(wire::room_block::Kind::Row(Box::new(row)))
        })
        .collect::<Vec<_>>();
    if !top.is_empty() {
        out.push(
            blocks::section(sel, "search/top", &shared::search_top_hit(EN))
                .style(wire::RoomSectionStyle::Day)
                .hue("top")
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
        let rows = hits
            .into_iter()
            .map(|t| {
                blocks::block(wire::room_block::Kind::Row(Box::new(result_row(
                    sel,
                    t,
                    &format!("search/hit/{}", t.id),
                    Handler::OpenSearchResult(target_route(t)),
                    &ui.search_today,
                ))))
            })
            .collect::<Vec<_>>();
        let see_all = blocks::action(
            sel,
            &format!("search/all/{app}"),
            &shared::search_see_all(EN),
            "",
            Handler::SearchApp(app.to_owned()),
        );
        out.push(
            blocks::section(sel, &format!("search/section/{app}"), &app_label(app))
                .hue(app)
                .trailing(see_all)
                .blocks(rows)
                .into_block(),
        );
    }
    out
}

fn recents_key(door: &dyn Door) -> String {
    format!("search.recent.{}", door.vault_id())
}
fn recent(door: &dyn Door) -> Vec<String> {
    door.device_get(&recents_key(door))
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
        &recents_key(door),
        &serde_json::json!({"v":1,"terms":terms}).to_string(),
    )
    .map_err(|e| e.0)
}

pub fn clear_recent(door: &dyn Door) -> Result<(), String> {
    door.device_delete(&recents_key(door)).map_err(|e| e.0)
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
            .mark(blocks::glyph_mark(
                kind_icon(&target.entity),
                app_of(&target.entity),
            ))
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
    search.feedback = if ui.search_pending && ui.search_after().is_none() {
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

pub(super) fn is_container(kind: &str) -> bool {
    kind == "account" || centraid_vault::lookups::CONTAINER_KIND.contains(&kind)
}

pub(super) fn unavailable() -> String {
    shared::search_unavailable(EN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(target: centraid_search::Target) -> wire::RoomRow {
        result_row(
            &mut Sel::new(),
            &target,
            "result",
            Handler::OpenSearchResult("photos/photo/item".to_owned()),
            "2026-10-05",
        )
    }

    fn bold(row: &wire::RoomRow) -> Vec<String> {
        let units: Vec<u16> = row.meta.encode_utf16().collect();
        row.meta_highlights
            .iter()
            .map(|h| {
                String::from_utf16_lossy(&units[h.start as usize..(h.start + h.length) as usize])
            })
            .collect()
    }

    #[test]
    fn an_album_match_says_in_the_album_with_the_word_bold() {
        let row = said(centraid_search::Target {
            entity: "photo".to_owned(),
            title: "Sunset".to_owned(),
            snippet: "Lisbon".to_owned(),
            snippet_highlights: vec![centraid_search::Highlight {
                start: 0,
                length: 6,
            }],
            matched_in: centraid_search::MatchedIn::Context,
            ..Default::default()
        });
        assert_eq!(row.meta, "Photo · In Lisbon");
        assert_eq!(bold(&row), ["Lisbon"]);
        assert!(row.snippet.is_empty() && row.snippet_highlights.is_empty());
    }

    #[test]
    fn a_tag_match_says_tagged_with_the_word_bold() {
        let row = said(centraid_search::Target {
            entity: "photo".to_owned(),
            title: "Dusk".to_owned(),
            snippet: "lisbon".to_owned(),
            snippet_highlights: vec![centraid_search::Highlight {
                start: 0,
                length: 6,
            }],
            matched_in: centraid_search::MatchedIn::Tag,
            ..Default::default()
        });
        assert_eq!(row.meta, "Photo · Tagged lisbon");
        assert_eq!(bold(&row), ["lisbon"]);
    }

    #[test]
    fn a_text_match_shows_its_snippet_after_the_kind() {
        let row = said(centraid_search::Target {
            entity: "note".to_owned(),
            title: "Packing".to_owned(),
            snippet: "…gate for Lisbon…".to_owned(),
            snippet_highlights: vec![centraid_search::Highlight {
                start: 10,
                length: 6,
            }],
            ..Default::default()
        });
        assert_eq!(row.meta, "Note · …gate for Lisbon…");
        assert_eq!(bold(&row), ["Lisbon"]);
    }

    #[test]
    fn a_title_only_match_shows_no_reason() {
        let row = said(centraid_search::Target {
            entity: "photo".to_owned(),
            title: "Lisbon tram".to_owned(),
            title_highlights: vec![centraid_search::Highlight {
                start: 0,
                length: 6,
            }],
            ..Default::default()
        });
        assert_eq!(row.meta, "Photo");
        assert!(row.meta_highlights.is_empty() && row.snippet.is_empty());
    }

    #[test]
    fn an_earlier_money_match_retains_its_date_account_and_category() {
        let target = centraid_search::Target {
            entity: "txn".to_owned(),
            title: "Quick eats".to_owned(),
            in_earlier_version: true,
            summary: serde_json::json!({"date":"2026-10-04", "account":"Amex Gold", "category":"Eating out", "amount_minor":-72000,"currency":"INR"}).to_string(),
            ..Default::default()
        };
        let row = result_row(
            &mut Sel::new(),
            &target,
            "result",
            Handler::OpenSearchResult("money/txn/item".to_owned()),
            "2026-11-05",
        );
        assert_eq!(row.meta, "In an earlier version · Sun 4 Oct · Amex Gold");
        assert_eq!(row.chips[0].label, "Eating out");
        assert!(row.trailing_figure);
    }
}
