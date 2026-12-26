//! Shared FTS-backed search state and result rows for app places.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_search::runner::HOME_ROWS_PER_APP;
pub use centraid_search::snippet::unlinked;
use centraid_search::{Answer, SearchRequest};

use super::blocks;
use super::door::{Door, Refused};
use super::frame::room;
use super::home;
use super::item_row::Cards;
use super::screen::Build;
use super::selector::{Handler, Sel};
use super::ui::Ui;
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const ROWS_PER_PAGE: usize = 10;
const PEOPLE_PER_PAGE: usize = 50;
/// What Home shows of one app before "See all".
const SHOWN_PER_APP: usize = 4;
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
    let page = if home {
        HOME_ROWS_PER_APP
    } else if kinds.contains(&"person") {
        PEOPLE_PER_PAGE
    } else {
        ROWS_PER_PAGE
    };
    while let Some(job) = ui.next_search(home, kinds, page) {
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
                keep_tagged(&mut batch.page.rows, term);
                if kinds.contains(&"person") {
                    let best = usize::from(ui.search_after().is_none());
                    in_name_order(&mut batch.page.rows, best);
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

/// "#lisbon" finds what wears a tag that starts so, not every text with the word.
fn keep_tagged(rows: &mut Vec<centraid_search::Target>, term: &str) {
    let Some(wanted) = term
        .trim()
        .strip_prefix('#')
        .map(centraid_vault::model::fold_label)
        .filter(|wanted| !wanted.is_empty())
    else {
        return;
    };
    let length = u32::try_from(wanted.encode_utf16().count()).unwrap_or_default();
    rows.retain_mut(|hit| {
        let summary: serde_json::Value = serde_json::from_str(&hit.summary).unwrap_or_default();
        let tag = summary["tags"].as_array().and_then(|tags| {
            tags.iter()
                .filter_map(serde_json::Value::as_str)
                .find(|tag| centraid_vault::model::fold_label(tag).starts_with(&wanted))
        });
        let Some(tag) = tag else {
            return false;
        };
        hit.snippet = tag.to_owned();
        hit.snippet_highlights = vec![centraid_search::Highlight { start: 0, length }];
        hit.matched_in = centraid_search::MatchedIn::Tag;
        hit.title_highlights.clear();
        true
    });
}

/// The best names stay first; the rest read as a list of names does.
fn in_name_order(rows: &mut [centraid_search::Target], best: usize) {
    if let Some(rest) = rows.get_mut(best..) {
        rest.sort_by_cached_key(|hit| centraid_ontology::text::fold_like_index(&hit.title));
    }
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
    pub hue: &'a str,
}

/// The page `key` while a term is typed: the results in its place, or that nothing matches.
pub fn page(
    b: &mut Build<'_>,
    key: &str,
    results: Results<'_>,
    band: fn(&mut Build<'_>, &str) -> wire::RoomBand,
    draw: impl FnOnce(&mut Build<'_>) -> Result<Vec<wire::RoomBlock>, Refused>,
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
    let mut content = match draw(b) {
        Ok(content) => content,
        Err(refused) => {
            return Some(
                frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build(),
            );
        }
    };
    if content.is_empty()
        && b.ui.search_hits().is_empty()
        && !b.ui.search_pending
        && !b.ui.search_indexing
    {
        content.push(blocks::no_match(results.hue, &term));
    }
    Some(frame.ready(content).build())
}

// Containers have navigation links above the results and no selection controls.
fn row_hits(ui: &Ui) -> impl Iterator<Item = &centraid_search::Target> {
    ui.search_hits()
        .iter()
        .filter(|hit| !is_container(&hit.entity))
}

pub(super) fn selectable_ids(ui: &Ui) -> Vec<String> {
    row_hits(ui).map(|hit| hit.id.clone()).collect()
}

/// An app's own results: each kind under its name, each row as the app's list draws it.
pub fn rows(b: &mut Build<'_>, selecting: bool) -> Vec<wire::RoomBlock> {
    let mut by_kind = BTreeMap::new();
    for target in row_hits(b.ui).cloned() {
        by_kind
            .entry(target.entity.clone())
            .or_insert_with(Vec::new)
            .push(target);
    }
    let more = b.ui.search_next().is_some();
    let sections = by_kind.len();
    if sections == 0 && more {
        return vec![
            blocks::section(&mut b.sel, "search/section/containers", "")
                .next_page(&mut b.sel, "search/section/containers/more")
                .into_block(),
        ];
    }
    let cards = match by_kind.get("locker_item") {
        Some(items) => {
            let ids: Vec<String> = items.iter().map(|target| target.id.clone()).collect();
            Cards::of_locker(b, &ids)
        }
        None => Cards::of(
            b,
            by_kind
                .values()
                .flatten()
                .map(|target| (target.entity.as_str(), target.id.as_str())),
        ),
    };
    by_kind
        .into_iter()
        .enumerate()
        .map(|(index, (kind, targets))| {
            let heading = if kind == "txn" && !more {
                shared::search_matches(EN, targets.len() as u64)
            } else {
                kind_heading(&kind)
            };
            let rows = targets
                .iter()
                .map(|target| {
                    let action = if selecting {
                        Handler::Pick(target.id.clone())
                    } else {
                        Handler::OpenSearchResult(target_route(target))
                    };
                    let mut row = hit_row(
                        b,
                        &cards,
                        target,
                        &format!("search/hit/{}", target.id),
                        action,
                    );
                    row.selected = selecting && b.ui.is_picked(&target.id);
                    blocks::block(wire::room_block::Kind::Row(Box::new(row)))
                })
                .collect::<Vec<_>>();
            let id = format!("search/section/{kind}");
            let section = blocks::section(&mut b.sel, &id, &heading).blocks(rows);
            let section = if index + 1 == sections && more {
                section.next_page(&mut b.sel, &format!("{id}/more"))
            } else {
                section
            };
            section.into_block()
        })
        .collect()
}

fn kind_heading(kind: &str) -> String {
    match kind {
        "event" => crate::strings::people::section_events(EN),
        "workout" => crate::strings::health::workouts_title(EN),
        "metric" => crate::strings::health::search_kind_metric(EN),
        "locker_item" => String::new(),
        _ => app_label(app_of(kind)),
    }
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

pub(super) fn app_place(app: &str) -> usize {
    APP_ORDER
        .iter()
        .position(|known| *known == app)
        .unwrap_or(APP_ORDER.len())
}

pub(super) fn app_label(app: &str) -> String {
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

/// The mark a thing wears outside its own list, the same one its list and page draw.
pub(crate) fn mark_of(kind: &str, id: &str, title: &str) -> wire::RoomMark {
    match kind {
        "person" => super::people::avatar(title, id),
        "locker_item" => super::locker::item_mark(title),
        "photo" => blocks::thumb_mark(id, title, app_of(kind)),
        _ => blocks::glyph_mark(kind_icon(kind), app_of(kind)),
    }
}

/// A result as its own list draws it, with the words found marked and the matching line under it.
fn hit_row(
    b: &mut Build<'_>,
    cards: &Cards,
    target: &centraid_search::Target,
    key: &str,
    action: Handler,
) -> wire::RoomRow {
    let row = match cards.row(b, &target.id, key, action.clone()) {
        Some(row) => row.build(),
        None => plain_row(&mut b.sel, target, key, action, &b.ui.search_today),
    };
    explained(row, target)
}

/// A result of a kind with no list row of its own: its picture or glyph, its day and its place.
pub(super) fn plain_row(
    sel: &mut Sel,
    target: &centraid_search::Target,
    key: &str,
    action: Handler,
    today: &str,
) -> wire::RoomRow {
    let summary: serde_json::Value = serde_json::from_str(&target.summary).unwrap_or_default();
    let said = |name: &str| {
        summary[name]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let day = said("date").map(|text| match text.get(..10) {
        Some(day) if crate::kit::civil::epoch_day_of(day).is_some() => {
            crate::kit::civil::short(EN, day, today)
        }
        _ => text,
    });
    let holder = matches!(target.entity.as_str(), "notebook" | "folder" | "album")
        .then(|| home::kind_label(&target.entity));
    let meta = [holder, day, said("people"), said("place")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let name = super::doc_kind::shown_name(&target.entity, &target.title);
    blocks::row(sel, key, name, action)
        .meta(&meta)
        .mark(mark_of(&target.entity, &target.id, &target.title))
        .build()
}

pub(super) fn explained(mut row: wire::RoomRow, target: &centraid_search::Target) -> wire::RoomRow {
    row.title_highlights = title_highlights(&row.title, target);
    if target.entity == "document"
        && !target.in_earlier_version
        && let Some(page) = serde_json::from_str::<serde_json::Value>(&target.summary)
            .ok()
            .and_then(|summary| summary["page"].as_u64())
            .filter(|page| *page > 0)
    {
        let page = fill(&shared::search_page(EN), &[("page", &page.to_string())]);
        row.meta = format!("{} · {page}", row.meta);
    }
    let Some((reason, highlights)) = reason_of(target) else {
        return row;
    };
    if target.entity == "note" {
        row.snippet = reason;
        row.snippet_highlights = highlights;
    } else {
        let lead = row.meta.clone();
        reasoned(&mut row, &lead, &reason, highlights);
    }
    row
}

/// The words found in the title, moved along when the row's own title starts with a mark.
fn title_highlights(shown: &str, target: &centraid_search::Target) -> Vec<wire::RoomHighlight> {
    let name = super::doc_kind::shown_name(&target.entity, &target.title);
    let Some(lead) = shown.strip_suffix(name) else {
        return Vec::new();
    };
    let units = |text: &str| u32::try_from(text.encode_utf16().count()).unwrap_or_default();
    let (lead, end) = (units(lead), units(name));
    target
        .title_highlights
        .iter()
        .filter(|found| found.start < end)
        .map(|found| wire::RoomHighlight {
            start: found.start + lead,
            length: found.length.min(end - found.start),
        })
        .collect()
}

fn reason_of(target: &centraid_search::Target) -> Option<(String, Vec<wire::RoomHighlight>)> {
    if target.in_earlier_version {
        return Some((shared::search_in_earlier_version(EN), Vec::new()));
    }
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

/// `row`'s line says `lead`, then why it was found.
pub(super) fn reasoned(
    row: &mut wire::RoomRow,
    lead: &str,
    reason: &str,
    highlights: Vec<wire::RoomHighlight>,
) {
    row.snippet = String::new();
    led(row, lead, reason, highlights);
}

fn led(row: &mut wire::RoomRow, lead: &str, reason: &str, highlights: Vec<wire::RoomHighlight>) {
    let head = if lead.is_empty() {
        String::new()
    } else {
        format!("{lead} · ")
    };
    let shift = u32::try_from(head.encode_utf16().count()).unwrap_or_default();
    row.meta = format!("{head}{reason}");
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

/// Home's results: the one best match, then each app's own under its name. The best match is not
/// said twice, and an app says "See all" only when it has more than it shows.
pub fn everywhere(b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
    let mut hits = b.ui.search_hits().to_vec();
    hits.sort_by_key(|target| std::cmp::Reverse(target.score));
    let mut out = Vec::new();
    let cards = Cards::of(
        b,
        hits.iter()
            .map(|target| (target.entity.as_str(), target.id.as_str())),
    );
    let ranked = centraid_search::one_letter(b.ui.search_term()).is_none();
    if ranked && !hits.is_empty() {
        let best = hits.remove(0);
        let mut row = hit_row(
            b,
            &cards,
            &best,
            &format!("search/top/{}", best.id),
            Handler::OpenSearchResult(target_route(&best)),
        );
        let kind = home::kind_label(&best.entity);
        let said = row.meta == kind || row.meta.starts_with(&format!("{kind} · "));
        if !said && !matches!(best.entity.as_str(), "document" | "txn") {
            let reason = std::mem::take(&mut row.meta);
            let highlights = std::mem::take(&mut row.meta_highlights);
            if reason.is_empty() {
                row.meta = kind;
            } else {
                led(&mut row, &kind, &reason, highlights);
            }
        }
        out.push(
            blocks::section(&mut b.sel, "search/top", &shared::search_top_hit(EN))
                .style(wire::RoomSectionStyle::Day)
                .hue("top")
                .block(blocks::block(wire::room_block::Kind::Row(Box::new(row))))
                .into_block(),
        );
    }
    for app in APP_ORDER {
        let mut own = hits
            .iter()
            .filter(|target| app_of(&target.entity) == app)
            .cloned()
            .collect::<Vec<_>>();
        if own.is_empty() {
            continue;
        }
        let more = own.len() > SHOWN_PER_APP;
        own.truncate(SHOWN_PER_APP);
        if app == "people" {
            in_name_order(&mut own, 1);
        }
        let rows = own
            .iter()
            .map(|target| {
                blocks::block(wire::room_block::Kind::Row(Box::new(hit_row(
                    b,
                    &cards,
                    target,
                    &format!("search/hit/{}", target.id),
                    Handler::OpenSearchResult(target_route(target)),
                ))))
            })
            .collect::<Vec<_>>();
        let mut section = blocks::section(
            &mut b.sel,
            &format!("search/section/{app}"),
            &app_label(app),
        )
        .hue(app)
        .blocks(rows);
        if more {
            let see_all = blocks::action(
                &mut b.sel,
                &format!("search/all/{app}"),
                &shared::search_see_all(EN),
                "",
                Handler::SearchApp(app.to_owned()),
            );
            section = section.trailing(see_all);
        }
        out.push(section.into_block());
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
        .filter(|target| {
            room_key != super::shell::HOME
                && app_of(&target.entity) != "photos"
                && is_container(&target.entity)
        })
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
    let private = ui.search_private || room_key == super::locker::LOCKER;
    search.ask = if private {
        None
    } else {
        ask_row(sel, ui.search_term())
    };
    if !ui.search_scope.is_empty() && room_key != super::locker::LOCKER {
        search.scope_label = app_label(&ui.search_scope);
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

/// What the open search is doing, as the line under the page's title.
pub(super) fn say_state(header: &mut wire::RoomHeader, ui: &Ui) {
    let state = if ui.search_pending && ui.search_hits().is_empty() {
        shared::search_searching(EN)
    } else if ui.search_indexing {
        shared::search_indexing(EN)
    } else if !ui.search_corrected().is_empty() {
        fill(
            &shared::search_corrected(EN),
            &[("corrected", ui.search_corrected())],
        )
    } else {
        return;
    };
    header.subtitle = state;
    header.subtitle_clear_selector_id.clear();
    header.crumbs.clear();
    header.crumbs_caption.clear();
    header.lead = None;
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
        let row = plain_row(
            &mut Sel::new(),
            &target,
            "result",
            Handler::OpenSearchResult("photos/photo/item".to_owned()),
            "2026-11-05",
        );
        explained(row, &target)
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
        assert_eq!(row.meta, "In Lisbon");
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
        assert_eq!(row.meta, "Tagged lisbon");
        assert_eq!(bold(&row), ["lisbon"]);
    }

    #[test]
    fn a_match_inside_a_note_shows_the_line_it_is_on() {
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
        assert_eq!(row.snippet, "…gate for Lisbon…");
        assert_eq!(row.snippet_highlights[0].start, 10);
        assert!(row.meta.is_empty());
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
        assert!(row.meta.is_empty());
        assert!(row.meta_highlights.is_empty() && row.snippet.is_empty());
    }

    #[test]
    fn a_match_in_an_earlier_version_says_so_after_the_rows_own_line() {
        let row = said(centraid_search::Target {
            entity: "photo".to_owned(),
            title: "Quick eats".to_owned(),
            in_earlier_version: true,
            summary: serde_json::json!({ "date": "2026-10-04" }).to_string(),
            ..Default::default()
        });
        assert_eq!(row.meta, "Sun 4 Oct · In an earlier version");
    }
}
