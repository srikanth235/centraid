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
    /// "Around this": derived suggestions (a shared person, the same place, about the same time),
    /// each with a "…" key to Link or Hide it, and the way to the pairs the member hid.
    pub around: Option<wire::RoomBlock>,
}

/// How many suggestions a page shows, and how wide "about the same time" is, each side.
const AROUND_SHOWN: usize = 6;
const AROUND_WINDOW_MS: i64 = 12 * 3_600_000;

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

/// The window of time around an anchor, in milliseconds, from its instant or its written day.
fn anchor_ms(anchor: &entity_reads::AroundAnchor) -> Option<i64> {
    if let Some(ms) = anchor.ms {
        return Some(ms);
    }
    let text = anchor.text.as_deref()?;
    let days = crate::kit::civil::epoch_day_of(text.get(..10)?)?;
    let part = |range: std::ops::Range<usize>| -> i64 {
        text.get(range)
            .and_then(|digits| digits.parse().ok())
            .unwrap_or(0)
    };
    Some(days * 86_400_000 + part(11..13) * 3_600_000 + part(14..16) * 60_000)
}

fn around(b: &mut Build<'_>, id: &str) -> Result<Option<wire::RoomBlock>, String> {
    let page = Args::new().text("id", id);
    let kind = b
        .run(&entity_reads::META_BY_ID, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next()
        .map(|meta| meta.kind);
    // A Locker item is never suggested and has no suggestions: what it holds stays where it is.
    if kind.as_deref().is_none_or(|kind| kind == "locker_item") {
        return Ok(None);
    }
    let anchor = b
        .run(&entity_reads::AROUND_ANCHOR, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next();
    let mut found: Vec<entity_reads::AroundCandidate> = b
        .run(&entity_reads::AROUND_PEOPLE, &page)
        .map_err(|refused| refused.0)?
        .rows;
    if let Some(place) = anchor.as_ref().and_then(|anchor| anchor.place.as_deref()) {
        found.extend(
            b.run(
                &entity_reads::AROUND_PLACE,
                &Args::new().text("id", id).text("place", place),
            )
            .map_err(|refused| refused.0)?
            .rows,
        );
    }
    if let Some(at) = anchor.as_ref().and_then(anchor_ms) {
        let (from, to) = (at - AROUND_WINDOW_MS, at + AROUND_WINDOW_MS);
        let iso = |ms: i64| centraid_vault::clock::format_iso_ms(ms);
        let (from_iso, to_iso) = (iso(from), iso(to));
        let args = Args::new()
            .text("id", id)
            .text("from_text", from_iso.get(..16).unwrap_or(&from_iso))
            .text("to_text", to_iso.get(..16).unwrap_or(&to_iso))
            .day("from_day", from_iso.get(..10).unwrap_or(&from_iso))
            .day("to_day", to_iso.get(..10).unwrap_or(&to_iso))
            .int("from_ms", from)
            .int("to_ms", to);
        found.extend(
            b.run(&entity_reads::AROUND_TIME, &args)
                .map_err(|refused| refused.0)?
                .rows,
        );
    }
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|candidate| seen.insert(candidate.id.clone()));
    found.truncate(AROUND_SHOWN);
    let mut rows = Vec::new();
    for candidate in found {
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
        let why = match candidate.why {
            "person" => shared::around_why_person(EN),
            "place" => shared::around_why_place(EN),
            _ => shared::around_why_time(EN),
        };
        let items = vec![
            blocks::menu_item(
                &mut b.sel,
                &format!("around/{}/link", target.id),
                &shared::around_link(EN),
                Handler::Act(Act::new("link.add", json!({"a": id, "b": target.id}))),
            ),
            blocks::menu_item(
                &mut b.sel,
                &format!("around/{}/hide", target.id),
                &shared::around_hide(EN),
                Handler::Act(Act::new(
                    "link.hide_around",
                    json!({"a": id, "b": target.id}),
                )),
            ),
        ];
        let menu = blocks::menu(
            &format!("around/{}/menu", target.id),
            vec![blocks::menu_section("", items)],
            &mut b.sel,
        );
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("around/{}", target.id),
                &target.title,
                Handler::Open(super::home::route_for_entity(&target.kind, &target.id)),
            )
            .meta(&format!("{} · {why}", kind_word(&target.kind)))
            .menu_key(menu)
            .build(),
        );
    }
    let hidden = b
        .run(&entity_reads::AROUND_HIDDEN, &page)
        .map_err(|refused| refused.0)?
        .rows;
    if !hidden.is_empty() {
        rows.push(
            blocks::row(
                &mut b.sel,
                "around/hidden",
                &shared::around_hidden_row(EN),
                Handler::Open(format!("around/hidden/{id}")),
            )
            .chevron()
            .trailing(&hidden.len().to_string(), wire::RoomTone::Unspecified)
            .build(),
        );
    }
    Ok((!rows.is_empty()).then(|| blocks::mentioned_in(&shared::around_heading(EN), rows)))
}

/// The pairs the member hid from one item's "Around this", each with the way back.
struct AroundHidden {
    id: String,
}

pub fn registry() -> super::screen::Registry {
    super::screen::Registry::new().with(Box::new(|key| {
        key.strip_prefix("around/hidden/")
            .map(|id| Box::new(AroundHidden { id: id.to_owned() }) as Box<dyn RoomScreen>)
    }))
}

impl RoomScreen for AroundHidden {
    fn key(&self) -> String {
        format!("around/hidden/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let hidden = match b.run(
            &entity_reads::AROUND_HIDDEN,
            &Args::new().text("id", &self.id),
        ) {
            Ok(answer) => answer.rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&shared::around_hidden_title(EN))
                    .back(&mut b.sel, &shared::around_heading(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = vec![blocks::prose(&shared::around_hidden_note(EN))];
        if hidden.is_empty() {
            content.push(blocks::prose(&shared::around_hidden_none(EN)));
        }
        for other in hidden {
            content.push(
                blocks::row(
                    &mut b.sel,
                    &format!("hidden/{}", other.id),
                    &other.title,
                    Handler::Act(Act::new(
                        "link.unhide_around",
                        json!({"a": &self.id, "b": other.id}),
                    )),
                )
                .trailing(&shared::around_show_again(EN), wire::RoomTone::Unspecified)
                .into_block(),
            );
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&shared::around_hidden_title(EN))
            .back(&mut b.sel, &shared::around_heading(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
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
