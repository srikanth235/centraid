//! Shared FTS-backed search state and result rows for app places.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use centraid_search::{Answer, SearchRequest};

use super::blocks;
use super::door::Door;
use super::home;
use super::screen::Build;
use super::selector::{Handler, Sel};
use super::ui::Ui;
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;

/// Load one FTS page for an app search. The UI retains the cursor and rows across builds.
pub fn load(ui: &mut Ui, door: &dyn Door, kinds: &[&str], term: &str) -> Result<(), String> {
    ui.begin_search(term);
    if ui.search_page_loaded() {
        return Ok(());
    }
    let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
    let run = |query: &str, after| {
        let mut request = SearchRequest::across(kinds.clone(), query.to_owned(), 10);
        request.page.after = after;
        door.search_page(&request)
    };
    match run(ui.search_applied(), ui.search_after().cloned()) {
        Ok(Answer::Data { page, .. }) => {
            if page.rows.is_empty()
                && ui.search_after().is_none()
                && ui.search_corrected().is_empty()
            {
                if let Some(corrected) = door
                    .search_correction(&kinds, term, false)
                    .map_err(|error| error.0)?
                {
                    ui.set_search_correction(&corrected);
                    match run(&corrected, None).map_err(|error| error.0)? {
                        Answer::Data { page, .. } => ui.append_search_page(page.rows, page.next),
                        Answer::Denied(_) => return Err(unavailable()),
                    }
                } else {
                    ui.append_search_page(page.rows, page.next);
                }
            } else {
                ui.append_search_page(page.rows, page.next);
            }
            Ok(())
        }
        Ok(Answer::Denied(_)) => Err(unavailable()),
        Err(error) => Err(error.0),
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
    let kinds: Vec<String> = by_kind.keys().cloned().collect();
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
                    } else if target.in_earlier_version {
                        Handler::Open(home::route_for_versions(&target.entity, &target.id))
                    } else {
                        Handler::Open(home::route_for_entity(&target.entity, &target.id))
                    };
                    let selected = selecting && ui.is_picked(&target.id);
                    blocks::row(
                        sel,
                        &format!("search/hit/{}", target.id),
                        &target.title,
                        action,
                    )
                    .selected(selected)
                    .snippet_marked(&target.snippet)
                    .meta(&if target.in_earlier_version {
                        shared::search_in_earlier_version(EN)
                    } else {
                        String::new()
                    })
                    .into_block()
                })
                .collect::<Vec<_>>();
            let section =
                blocks::section(sel, &format!("search/section/{kind}"), &heading).blocks(rows);
            let section = if index + 1 == kinds.len() && ui.search_next().is_some() {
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
        "thread" => "chat",
        _ => centraid_domain::KINDS
            .iter()
            .find(|decl| decl.id == kind)
            .map_or("", |decl| decl.app),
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
        "thread" => "MessageCircle",
        _ => "Search",
    }
}

pub fn everywhere(sel: &mut Sel, ui: &Ui) -> Vec<wire::RoomBlock> {
    let mut by_app: BTreeMap<usize, (&str, Vec<centraid_search::Target>)> = BTreeMap::new();
    for target in ui.search_hits().iter().cloned() {
        if is_container(&target.entity) {
            continue;
        }
        let app = app_of(&target.entity);
        let rank = APP_ORDER
            .iter()
            .position(|known| *known == app)
            .unwrap_or(APP_ORDER.len());
        by_app
            .entry(rank)
            .or_insert_with(|| (app, Vec::new()))
            .1
            .push(target);
    }
    let last = by_app.len();
    by_app
        .into_values()
        .enumerate()
        .map(|(index, (app, targets))| {
            let count = targets.len().to_string();
            let rows = targets
                .into_iter()
                .map(|target| {
                    let route = if target.in_earlier_version {
                        home::route_for_versions(&target.entity, &target.id)
                    } else {
                        home::route_for_entity(&target.entity, &target.id)
                    };
                    let kind = home::kind_label(&target.entity);
                    let meta = if target.in_earlier_version {
                        fill(&shared::search_kind_earlier(EN), &[("kind", &kind)])
                    } else {
                        kind
                    };
                    let mark = if target.entity == "photo" {
                        blocks::thumb_mark(&target.id, &target.title, app)
                    } else {
                        blocks::glyph_mark(kind_icon(&target.entity), app)
                    };
                    blocks::row(
                        sel,
                        &format!("search/hit/{}", target.id),
                        &target.title,
                        Handler::Open(route),
                    )
                    .meta(&meta)
                    .mark(mark)
                    .into_block()
                })
                .collect::<Vec<_>>();
            let section = blocks::section(sel, &format!("search/section/{app}"), &app_label(app))
                .count_label(&count)
                .hue(app)
                .blocks(rows);
            let section = if index + 1 == last && ui.search_next().is_some() {
                section.next_page(sel, "search/more")
            } else {
                section
            };
            section.into_block()
        })
        .collect()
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
pub fn decorate(sel: &mut Sel, search: &mut wire::RoomSearch, ui: &Ui) {
    search.containers = ui
        .search_hits()
        .iter()
        .filter(|target| is_container(&target.entity))
        .map(|target| {
            blocks::row(
                sel,
                &format!("search/container/{}", target.id),
                &target.title,
                Handler::Open(home::route_for_entity(&target.entity, &target.id)),
            )
            .meta(&home::kind_label(&target.entity))
            .build()
        })
        .collect();
    if !ui.search_corrected().is_empty() {
        search.corrected = fill(
            &shared::search_corrected(EN),
            &[("corrected", ui.search_corrected())],
        );
    }
    search.ask = ask_row(sel, ui.search_term());
}

/// Resolve matching titles for kinds intentionally left out of FTS. The registered query applies
/// the Unicode-folded substring predicate before its page limit, so a miss reads one page.
pub fn unindexed_title_rows(
    build: &mut Build<'_>,
    kinds: &[&str],
    term: &str,
) -> Result<Vec<wire::RoomRow>, String> {
    if centraid_domain::spelling::words(term).is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    for &kind in kinds {
        if centraid_vault::model::Kind::CONTAINERS
            .into_iter()
            .any(|container| container.as_str() == kind)
        {
            let mut after = None;
            loop {
                let mut args = Args::new().text("kind", kind);
                if let Some(cursor) = after {
                    args = args.after(cursor);
                }
                let answer = build
                    .run(
                        &entity::CONTAINER_MATCHES_BY_KIND_PAGE,
                        &args.text("query", term),
                    )
                    .map_err(|error| error.0)?;
                rows.extend(answer.rows.into_iter().map(|row| {
                    blocks::row(
                        &mut build.sel,
                        &format!("search/container/{}", row.id),
                        &row.title,
                        Handler::Open(home::route_for_entity(&row.kind, &row.id)),
                    )
                    .meta(&home::kind_label(&row.kind))
                    .build()
                }));
                if rows.len() >= 50 || answer.next.is_none() {
                    break;
                }
                after = answer.next;
            }
        } else {
            let mut after = None;
            loop {
                let mut args = Args::new().text("kind", kind);
                if let Some(cursor) = after {
                    args = args.after(cursor);
                }
                let answer = build
                    .run(
                        &entity::TITLE_MATCHES_BY_KIND_PAGE,
                        &args.text("query", term),
                    )
                    .map_err(|error| error.0)?;
                rows.extend(answer.rows.into_iter().map(|row| {
                    blocks::row(
                        &mut build.sel,
                        &format!("search/container/{}", row.id),
                        &row.title,
                        Handler::Open(home::route_for_entity(&row.kind, &row.id)),
                    )
                    .meta(&home::kind_label(&row.kind))
                    .build()
                }));
                if rows.len() >= 50 || answer.next.is_none() {
                    break;
                }
                after = answer.next;
            }
        }
    }
    Ok(rows)
}

fn is_container(kind: &str) -> bool {
    matches!(
        kind,
        "notebook" | "folder" | "album" | "calendar" | "task_list" | "list"
    )
}

fn unavailable() -> String {
    "Search is unavailable right now. Try again.".to_owned()
}

#[cfg(test)]
mod tests {
    use super::unlinked;
    use crate::room::blocks;
    use crate::room::selector::{Handler, Sel};

    #[test]
    fn an_excerpt_shows_words_not_markers_with_the_match_bold() {
        let row = |marked: &str| {
            let block = blocks::row(&mut Sel::new(), "r", "t", Handler::Back)
                .snippet_marked(marked)
                .into_block();
            let Some(centraid_api_proto::core_v1::room_block::Kind::Row(row)) = block.kind else {
                panic!("a row");
            };
            let bold: Vec<String> = row
                .snippet_spans
                .iter()
                .filter(|span| span.bold)
                .map(|span| span.text.clone())
                .collect();
            (row.snippet, bold)
        };
        assert_eq!(
            row("we drive to the ⟦cabin⟧ by the lake"),
            (
                "we drive to the cabin by the lake".to_owned(),
                vec!["cabin".to_owned()]
            )
        );
        assert_eq!(
            row("after ⟦[[Walks]]⟧ today"),
            ("after Walks today".to_owned(), vec!["Walks".to_owned()])
        );
        assert_eq!(
            unlinked("Type [[ in a note to link to another one."),
            "Type [[ in a note to link to another one."
        );
        assert_eq!(unlinked("see [[A]] and [[B]]"), "see A and B");
    }
}
