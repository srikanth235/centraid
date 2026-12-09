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

const NOT_THEM: &str = "money.with.not_them.";
/// The words of a bank line worth asking People about.
const NAME_WORDS: usize = 3;

fn name_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The first person whose whole name is written in one of `texts`, and was not refused.
fn proposed(b: &mut Build<'_>, txn: &str, texts: &[&str]) -> Option<(String, String)> {
    for text in texts {
        let written = name_words(text);
        for word in written.iter().filter(|w| w.len() >= 3).take(NAME_WORDS) {
            let request = SearchRequest::across(vec!["person".to_owned()], word.clone(), MATCHES);
            let Ok(SearchAnswer::Data { page, .. }) = b.door.search_page(&request) else {
                continue;
            };
            let found = page.rows.into_iter().find(|hit| {
                let name = name_words(&hit.title);
                !name.is_empty()
                    && name.iter().all(|part| written.contains(part))
                    && b.door
                        .device_get(&format!("{NOT_THEM}{txn}.{}", hit.id))
                        .is_none()
            });
            if let Some(hit) = found {
                return Some((hit.id, hit.title));
            }
        }
    }
    None
}

/// A transaction's "With" row, and the proposal under it while it names no one.
pub fn with_blocks(b: &mut Build<'_>, txn: &str, texts: &[&str]) -> Vec<wire::RoomBlock> {
    let people = b
        .run(
            &entity_reads::PEOPLE_ON,
            &Args::new().text("id", txn).text("rel", "with"),
        )
        .map(|answer| answer.rows)
        .unwrap_or_default();
    let names: Vec<&str> = people.iter().map(|(_, name)| name.as_str()).collect();
    let said = if names.is_empty() {
        shared::with_no_one(EN)
    } else {
        names.join(", ")
    };
    let row = blocks::row(
        &mut b.sel,
        "with/set",
        &shared::with_label(EN),
        Handler::Open(format!("money/txn/{txn}/with")),
    )
    .trailing(&said, wire::RoomTone::Neutral)
    .chevron()
    .into_block();
    let mut out = vec![row];
    if !people.is_empty() {
        return out;
    }
    let Some((person, name)) = proposed(b, txn, texts) else {
        return out;
    };
    let mut confirm = blocks::action(
        &mut b.sel,
        "with/confirm",
        &shared::with_confirm(EN),
        "",
        Handler::Act(Act::new(
            "edge.add",
            json!({ "from": txn, "rel": "with", "to": person }),
        )),
    );
    confirm.primary = true;
    let refuse = blocks::action(
        &mut b.sel,
        "with/not-them",
        &shared::with_not_them(EN),
        "",
        Handler::Tag(format!("with:not:{person}")),
    );
    let first = name.split_whitespace().next().unwrap_or(&name).to_owned();
    out.push(
        blocks::section(
            &mut b.sel,
            "section/with",
            &fill(&shared::with_question(EN), &[("name", &first)]),
        )
        .block(blocks::prose(&fill(
            &shared::with_in_people(EN),
            &[("name", &name)],
        )))
        .block(blocks::action_pills(vec![confirm, refuse]))
        .into_block(),
    );
    out
}

/// "Not them": this phone does not propose that person for that transaction again.
pub fn refuse_with(e: &mut Event<'_>, tag: &str, txn: &str) -> Option<Outcome> {
    let person = tag.strip_prefix("with:not:")?;
    Some(
        match e.door.device_put(&format!("{NOT_THEM}{txn}.{person}"), "1") {
            Ok(()) => Outcome::default(),
            Err(refused) => Outcome::refuse(&refused.0),
        },
    )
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

#[cfg(test)]
mod tests {
    use super::name_words;

    #[test]
    fn a_bank_line_and_a_name_split_into_the_same_words() {
        let written = name_words("UPI PRIYA R 4412");
        assert!(
            name_words("Priya R")
                .iter()
                .all(|part| written.contains(part))
        );
        assert!(
            !name_words("Priya Nair")
                .iter()
                .all(|part| written.contains(part))
        );
    }
}
