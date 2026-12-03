//! An owner search for a link target. The picker excludes the source and existing links and
//! commits only when a target row is tapped; the normal core history supplies Undo.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use centraid_search::page::{PageCursor, PageRequest};
use centraid_search::{Answer as SearchAnswer, SearchRequest};
use serde_json::json;

use super::blocks::{self, glyph};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const SEARCH_LIMIT: usize = 30;

/// What a page is connected to: the links made by hand (each with a trailing ✕) and the notes that
/// name it in their words ("Mentioned in", each with a "Remove mention" ✕). The one builder every
/// app's detail page uses, so a link comes off the same way everywhere.
pub struct Connected {
    pub linked: wire::RoomBlock,
    pub mentioned: Option<wire::RoomBlock>,
    /// "Around this": what else is dated the same day, read-only.
    pub around: Option<wire::RoomBlock>,
}

/// How many items "Around this" shows.
const AROUND_SHOWN: usize = 8;

/// # Errors
/// The sentence of the read that failed.
pub fn connected(
    b: &mut super::screen::Build<'_>,
    id: &str,
    add: Handler,
) -> Result<Connected, String> {
    let links = b
        .run(&entity_reads::LINKED, &Args::new().text("id", id))
        .map_err(|refused| refused.0)?;
    let mut rows = Vec::new();
    for target_id in links.rows {
        let Some(target) = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &target_id),
            )
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
        else {
            continue;
        };
        let label = fill(&shared::link_remove_named(EN), &[("title", &target.title)]);
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("linked/{}", target.id),
                &target.title,
                Handler::Open(super::home::route_for_entity(&target.kind, &target.id)),
            )
            .meta(&kind_word(&target.kind))
            .remove_key(
                &mut b.sel,
                &format!("linked/{}/remove", target.id),
                &label,
                Handler::Tag(format!("link:remove:{}", target.id)),
            )
            .build(),
        );
    }
    let add = blocks::action(
        &mut b.sel,
        "footer/linked/add",
        &shared::link_add(EN),
        "",
        add,
    );
    let linked = blocks::linked(rows, Some(add));
    let mentions = b
        .run(&entity_reads::MENTIONED_IN, &Args::new().text("id", id))
        .map_err(|refused| refused.0)?;
    let mentioned = (!mentions.rows.is_empty()).then(|| {
        let rows = mentions
            .rows
            .iter()
            .map(|note| {
                let label = fill(&shared::mention_remove_named(EN), &[("title", &note.title)]);
                blocks::row(
                    &mut b.sel,
                    &format!("backlink/{}", note.id),
                    &note.title,
                    Handler::Open(format!("notes/note/{}", note.id)),
                )
                .remove_key(
                    &mut b.sel,
                    &format!("backlink/{}/remove", note.id),
                    &label,
                    Handler::Tag(format!("mention:remove:{}", note.id)),
                )
                .build()
            })
            .collect();
        blocks::mentioned_in(&shared::footer_mentioned(EN), rows)
    });
    let around = around(b, id)?;
    Ok(Connected {
        linked,
        mentioned,
        around,
    })
}

/// A civil day's start and end in the vault's zone, in milliseconds.
fn day_bounds(b: &Build<'_>, day: &str) -> Option<(i64, i64)> {
    use centraid_vault::time::zone::parse_wall_iso;
    let zone = b
        .door
        .time_zone()
        .or_else(|| centraid_vault::time::FireZone::named("UTC").ok())?;
    let start = |day: &str| -> Option<i64> {
        let wall = parse_wall_iso(&format!("{day}T00:00"))?;
        centraid_vault::time::recurrence::parse_instant_ms(
            &zone.resolve_wall_time_forward(wall).instant,
        )
    };
    let next = crate::kit::civil::plus_days(day, 1)?;
    Some((start(day)?, start(&next)?))
}

/// "Around this": what else is dated on the page's own day (the same day only), read-only: a tap
/// opens the item and nothing links by itself. Capped by the read's own bound and by [`AROUND_SHOWN`].
fn around(b: &mut Build<'_>, id: &str) -> Result<Option<wire::RoomBlock>, String> {
    let page = Args::new().text("id", id);
    let Some(meta) = b
        .run(&entity_reads::META_BY_ID, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    // A Locker item is never suggested and has no suggestions: what it holds stays where it is.
    if meta.kind == "locker_item" {
        return Ok(None);
    }
    let anchor = b
        .run(&entity_reads::AROUND_ANCHOR, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next();
    let local = |b: &Build<'_>, iso: &str| {
        let wall = b.door.wall_time(iso).unwrap_or_else(|| iso.to_owned());
        wall.get(..10).map(str::to_owned)
    };
    let day = match anchor {
        Some(entity_reads::AroundAnchor {
            text: Some(text), ..
        }) => text.get(..10).map(str::to_owned),
        Some(entity_reads::AroundAnchor { ms: Some(ms), .. }) => {
            local(b, &centraid_vault::clock::format_iso_ms(ms))
        }
        _ => local(b, &meta.created_at),
    };
    let Some(day) = day else {
        return Ok(None);
    };
    let (Some((from, to)), Some(prev), Some(next)) = (
        day_bounds(b, &day),
        crate::kit::civil::plus_days(&day, -1),
        crate::kit::civil::plus_days(&day, 1),
    ) else {
        return Ok(None);
    };
    let found = b
        .run(
            &entity_reads::AROUND_DAY,
            &Args::new()
                .text("id", id)
                .day("prev", &prev)
                .day("day", &day)
                .day("next", &next)
                .int("from_ms", from)
                .int("to_ms", to),
        )
        .map_err(|refused| refused.0)?
        .rows;
    let mut rows = Vec::new();
    for candidate in found.into_iter().take(AROUND_SHOWN) {
        let Some(target) = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &candidate.id),
            )
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
        else {
            continue;
        };
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("around/{}", target.id),
                &target.title,
                Handler::Open(super::home::route_for_entity(&target.kind, &target.id)),
            )
            .meta(&kind_word(&target.kind))
            .build(),
        );
    }
    Ok((!rows.is_empty()).then(|| blocks::mentioned_in(&shared::around_heading(EN), rows)))
}

fn kind_word(kind: &str) -> String {
    match kind {
        "document" => shared::link_kind_document(EN),
        "note" => shared::link_kind_note(EN),
        "person" => shared::link_kind_person(EN),
        "event" => shared::link_kind_event(EN),
        "photo" => shared::link_kind_photo(EN),
        "task" => shared::link_kind_task(EN),
        "transaction" | "txn" => shared::link_kind_transaction(EN),
        "workout" => shared::link_kind_workout(EN),
        "locker_item" => shared::link_kind_locker_item(EN),
        _ => shared::link_kind_item(EN),
    }
}

pub fn handle_unlink(e: &mut Event<'_>, tag: &str, source: &str) -> Option<Outcome> {
    let act = if let Some(target) = tag.strip_prefix("link:remove:") {
        Act::new("link.remove", json!({"a": source, "b": target}))
    } else {
        let note = tag.strip_prefix("mention:remove:")?;
        Act::new(
            "link.remove_mention",
            json!({"source": note, "target": source}),
        )
    };
    Some(match e.door.act(&act) {
        Ok(done) => Outcome::done(&done.sentence, done.undo),
        Err(_) => Outcome::refuse(&shared::link_unavailable(EN)),
    })
}

pub struct LinkPicker {
    source: String,
    parent: String,
    app_title: String,
    searched: String,
    loaded_pages: usize,
    next: Option<PageCursor>,
    loaded: Vec<centraid_search::Target>,
}

impl LinkPicker {
    pub fn new(source: String, parent: String, app_title: String) -> Self {
        Self {
            source,
            parent,
            app_title,
            searched: String::new(),
            loaded_pages: 1,
            next: None,
            loaded: Vec::new(),
        }
    }
}

impl RoomScreen for LinkPicker {
    fn key(&self) -> String {
        format!("{}/link", self.parent)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let linked = b.run(&entity_reads::LINKED, &Args::new().text("id", &self.source));
        let mut excluded = match linked {
            Ok(answer) => answer.rows,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&shared::link_picker_title(EN))
                    .back(&mut b.sel, &self.app_title)
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        excluded.push(self.source.clone());
        let query = b.ui.fields.get_or("query", "").value().to_owned();
        let mut field = super::form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "query",
            &shared::link_search_label(EN),
            wire::RoomTextKind::Line,
            &query,
            160,
        );
        field = field.focused();
        let form = super::form::form(
            vec![field.build()],
            Vec::new(),
            super::form::Save::Explicit(super::form::explicit(
                &mut b.sel,
                super::form::Explicit {
                    save_label: &shared::kit_done(EN),
                    save: Handler::Tag("cancel".to_owned()),
                    cancel_label: &shared::kit_done(EN),
                    cancel: Handler::Tag("cancel".to_owned()),
                    save_enabled: false,
                    dirty: false,
                    drafted: false,
                },
            )),
        );
        let mut sections = vec![form];
        if query != self.searched {
            self.searched.clone_from(&query);
            self.loaded_pages = 1;
            self.loaded.clear();
        }
        self.next = None;
        if !query.trim().is_empty() {
            let mut after = None;
            let mut loaded = Vec::new();
            for _ in 0..self.loaded_pages {
                let mut request =
                    SearchRequest::across(Vec::<String>::new(), query.clone(), SEARCH_LIMIT)
                        .excluding(excluded.clone());
                if let Some(cursor) = after.clone() {
                    request.page = PageRequest::after(SEARCH_LIMIT, cursor);
                }
                let page = match b.door.search_page(&request) {
                    Ok(SearchAnswer::Data { page, .. }) => page,
                    Ok(SearchAnswer::Denied(denial)) => {
                        sections.push(blocks::prose(
                            denial
                                .message
                                .as_deref()
                                .unwrap_or(&shared::read_failed(EN)),
                        ));
                        break;
                    }
                    Err(_) => {
                        sections.push(blocks::prose(&shared::read_failed(EN)));
                        break;
                    }
                };
                after = page.next.clone();
                loaded.extend(page.rows);
                if after.is_none() {
                    break;
                }
            }
            self.next = after;
            self.loaded = loaded;
            if self.loaded.is_empty() {
                sections.push(blocks::empty(
                    glyph("Link", ""),
                    &shared::link_no_results(EN),
                    "",
                    None,
                ));
            } else {
                let rows: Vec<wire::RoomBlock> = self
                    .loaded
                    .iter()
                    .map(|target| {
                        blocks::row(
                            &mut b.sel,
                            &format!("target/{}", target.id),
                            &target.title,
                            Handler::Tag(format!("add:{}", target.id)),
                        )
                        .meta(&target.subtitle)
                        .into_block()
                    })
                    .collect();
                let mut section =
                    blocks::section(&mut b.sel, "section/results", &shared::link_results(EN))
                        .blocks(rows);
                if self.next.is_some() {
                    section = section.block(
                        blocks::row(
                            &mut b.sel,
                            "results/next",
                            &shared::kit_show_more(EN),
                            Handler::Tag("next".to_owned()),
                        )
                        .into_block(),
                    );
                }
                sections.push(section.into_block());
            }
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::link_picker_title(EN))
            .back(&mut b.sel, &self.app_title)
            .ready(sections)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "next" {
            if self.next.is_some() {
                self.loaded_pages = self.loaded_pages.saturating_add(1);
            }
            return Outcome::default();
        }
        if tag == "cancel" {
            return Outcome::pop();
        }
        if let Some(target) = tag.strip_prefix("add:") {
            if target == self.source {
                return Outcome::refuse(&shared::link_unavailable(EN));
            }
            return match e.door.act(&Act::new(
                "link.add",
                json!({"a": &self.source, "b": target}),
            )) {
                Ok(done) => {
                    let mut outcome = Outcome::done(&done.sentence, done.undo);
                    outcome.nav = super::screen::Nav::Pop;
                    outcome
                }
                Err(_) => Outcome::refuse(&shared::link_unavailable(EN)),
            };
        }
        Outcome::default()
    }
}
