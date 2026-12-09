//! The people on a document or a photograph (the section on its page and the sheet that adds
//! one), and the sheet that links a note, a person, a document or a photo to an item.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, people as people_reads};
use centraid_domain::read::Args;
use centraid_search::{Answer as SearchAnswer, SearchRequest};
use serde_json::json;

use super::blocks::{self, glyph};
use super::form::{self, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const PREFIX: &str = "person-link/";
const LINK_PREFIX: &str = "link-add/";
const QUERY: &str = "link_query";
const MATCHES: usize = 20;

#[must_use]
pub fn add_route(id: &str) -> String {
    format!("{LINK_PREFIX}{id}")
}

#[derive(Clone, Copy)]
pub enum Tie {
    /// A document about someone.
    About,
    /// A photograph someone is in.
    Depicts,
}

impl Tie {
    fn rel(self) -> &'static str {
        match self {
            Self::About => "about",
            Self::Depicts => "depicts",
        }
    }

    fn heading(self) -> String {
        match self {
            Self::About => shared::people_about(EN),
            Self::Depicts => shared::people_in_photo(EN),
        }
    }
}

pub fn section(b: &mut Build<'_>, id: &str, tie: Tie) -> wire::RoomBlock {
    let people = b
        .run(
            &entity_reads::PEOPLE_ON,
            &Args::new().text("id", id).text("rel", tie.rel()),
        )
        .map(|answer| answer.rows)
        .unwrap_or_default();
    let rows: Vec<wire::RoomBlock> = people
        .into_iter()
        .map(|(person, name)| {
            blocks::row(
                &mut b.sel,
                &format!("person-link/{person}"),
                &name,
                Handler::Open(format!("person/{person}")),
            )
            .remove_key(
                &mut b.sel,
                &format!("person-link/{person}/remove"),
                &fill(&shared::link_remove_named(EN), &[("title", &name)]),
                Handler::Act(Act::new(
                    "edge.remove",
                    json!({ "from": id, "rel": tie.rel(), "to": person }),
                )),
            )
            .into_block()
        })
        .collect();
    let add = blocks::action(
        &mut b.sel,
        "person-link/add",
        &shared::people_add(EN),
        "Plus",
        Handler::Open(format!("{PREFIX}{}/{id}", tie.rel())),
    );
    blocks::section(&mut b.sel, "section/people-on", &tie.heading())
        .trailing(add)
        .blocks(rows)
        .into_block()
}

pub fn registry() -> Registry {
    Registry::new()
        .with(Box::new(|key| {
            let id = key.strip_prefix(LINK_PREFIX)?.to_owned();
            Some(Box::new(LinkAdd { id }))
        }))
        .with(Box::new(|key| {
            let (rel, id) = key.strip_prefix(PREFIX)?.split_once('/')?;
            let tie = [Tie::About, Tie::Depicts]
                .into_iter()
                .find(|tie| tie.rel() == rel)?;
            Some(Box::new(Picker {
                tie,
                id: id.to_owned(),
            }))
        }))
}

struct LinkAdd {
    id: String,
}

impl RoomScreen for LinkAdd {
    fn key(&self) -> String {
        add_route(&self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            QUERY,
            &shared::link_find(EN),
            wire::RoomTextKind::Line,
            "",
            200,
        )
        .focused()
        .build();
        let mut content = vec![form::form(
            vec![query],
            Vec::new(),
            Save::Autosave(form::autosave(wire::RoomAutosavePhase::Clean, "")),
        )];
        let term = b.ui.fields.value(QUERY).unwrap_or("").trim().to_owned();
        if !term.is_empty() {
            let kinds = ["note", "person", "document", "photo"]
                .map(str::to_owned)
                .to_vec();
            let request =
                SearchRequest::across(kinds, term, MATCHES).excluding(vec![self.id.clone()]);
            if let Ok(SearchAnswer::Data { page, .. }) = b.door.search_page(&request) {
                for hit in page.rows {
                    content.push(
                        blocks::row(
                            &mut b.sel,
                            &format!("pick/{}", hit.id),
                            &hit.title,
                            Handler::Tag(format!("pick:{}", hit.id)),
                        )
                        .meta(&super::link_picker::kind_word(&hit.entity))
                        .into_block(),
                    );
                }
            }
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::link_add_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(target) = tag.strip_prefix("pick:") else {
            return Outcome::default();
        };
        let act = Act::new("link.add", json!({ "a": self.id, "b": target }));
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::done(&done.sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct Picker {
    tie: Tie,
    id: String,
}

impl RoomScreen for Picker {
    fn key(&self) -> String {
        format!("{PREFIX}{}/{}", self.tie.rel(), self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, &self.key()).title(&shared::people_add(EN));
        let people = match b.run(&people_reads::LIST, &Args::new()) {
            Ok(answer) => answer.rows,
            Err(refused) => {
                return sheet
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let rows: Vec<wire::RoomBlock> = people
            .iter()
            .map(|person| {
                blocks::row(
                    &mut b.sel,
                    &format!("pick/{}", person.id),
                    &person.title,
                    Handler::Tag(format!("pick:{}", person.id)),
                )
                .into_block()
            })
            .collect();
        let content = if rows.is_empty() {
            vec![blocks::empty(
                glyph("Users", ""),
                &shared::people_none(EN),
                "",
                None,
            )]
        } else {
            vec![
                blocks::section(&mut b.sel, "section/people", "")
                    .blocks(rows)
                    .into_block(),
            ]
        };
        sheet.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(person) = tag.strip_prefix("pick:") else {
            return Outcome::default();
        };
        let act = Act::new(
            "edge.add",
            json!({ "from": self.id, "rel": self.tie.rel(), "to": person }),
        );
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::done(&done.sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
