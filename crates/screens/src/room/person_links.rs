//! The one picker that joins an item to another: the people on a document or a photograph (the
//! section on its page), a transaction's "With" row, and "Link to…" on every item's page and menu.
//! A tap on a row adds the link, and a tap on one already linked takes it off. A Locker item is
//! joined only from its own page, to an account, a place or a person, and no other item is offered
//! one.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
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
const SEARCH: &str = "picker_query";
const MATCHES: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tie {
    /// A document about someone.
    About,
    /// A photograph someone is in.
    Depicts,
    /// A transaction with someone.
    With,
    /// Any item linked to any other.
    LinkedTo,
}

impl Tie {
    const ALL: [Self; 4] = [Self::About, Self::Depicts, Self::With, Self::LinkedTo];

    fn rel(self) -> &'static str {
        match self {
            Self::About => "about",
            Self::Depicts => "depicts",
            Self::With => "with",
            Self::LinkedTo => "linked",
        }
    }

    fn heading(self) -> String {
        match self {
            Self::About => shared::people_about(EN),
            Self::Depicts => shared::people_in_photo(EN),
            Self::With => shared::with_label(EN),
            Self::LinkedTo => shared::footer_linked_to(EN),
        }
    }

    fn title(self) -> String {
        match self {
            Self::LinkedTo => shared::link_picker_title(EN),
            _ => shared::people_add(EN),
        }
    }

    fn search_label(self, from_locker: bool) -> String {
        match self {
            Self::LinkedTo if from_locker => shared::link_picker_search(EN),
            Self::LinkedTo => shared::link_picker_search_all(EN),
            _ => shared::people_search(EN),
        }
    }

    fn none(self) -> String {
        match self {
            Self::LinkedTo => shared::link_none(EN),
            _ => shared::people_none(EN),
        }
    }

    fn add(self, id: &str, target: &str) -> Act {
        match self {
            Self::LinkedTo => Act::new("link.add", json!({ "a": id, "b": target })),
            _ => Act::new(
                "edge.add",
                json!({ "from": id, "rel": self.rel(), "to": target }),
            ),
        }
    }

    fn remove(self, id: &str, target: &str) -> Act {
        match self {
            Self::LinkedTo => Act::new("link.remove", json!({ "a": id, "b": target })),
            _ => Act::new(
                "edge.remove",
                json!({ "from": id, "rel": self.rel(), "to": target }),
            ),
        }
    }
}

#[must_use]
pub fn picker_route(tie: Tie, id: &str) -> String {
    format!("{PREFIX}{}/{id}", tie.rel())
}

/// Where "Link to…" opens, for the item `id`.
#[must_use]
pub fn link_route(id: &str) -> String {
    picker_route(Tie::LinkedTo, id)
}

pub fn section(b: &mut Build<'_>, id: &str, tie: Tie) -> wire::RoomBlock {
    section_of(b, id, tie, true).unwrap_or_else(|| {
        blocks::section(&mut b.sel, "section/people-on", &tie.heading()).into_block()
    })
}

/// The section only while someone is linked; the header menu sets or changes it.
pub fn section_if_set(b: &mut Build<'_>, id: &str, tie: Tie) -> Option<wire::RoomBlock> {
    section_of(b, id, tie, false)
}

fn section_of(b: &mut Build<'_>, id: &str, tie: Tie, with_add: bool) -> Option<wire::RoomBlock> {
    let people = b
        .run(
            &entity_reads::PEOPLE_ON,
            &Args::new().text("id", id).text("rel", tie.rel()),
        )
        .map(|answer| answer.rows)
        .unwrap_or_default();
    let mut rows: Vec<wire::RoomBlock> = people
        .into_iter()
        .map(|(person, name)| {
            blocks::row(
                &mut b.sel,
                &format!("person-link/{person}"),
                &name,
                Handler::Open(format!("person/{person}")),
            )
            .mark(super::people::avatar(&name, &person))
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
    if !with_add && rows.is_empty() {
        return None;
    }
    if with_add {
        rows.push(
            blocks::row(
                &mut b.sel,
                "person-link/add",
                &shared::people_add(EN),
                Handler::Open(picker_route(tie, id)),
            )
            .mark(blocks::glyph_mark("Plus", ""))
            .into_block(),
        );
    }
    Some(
        blocks::section(&mut b.sel, "section/people-on", &tie.heading())
            .blocks(rows)
            .into_block(),
    )
}

/// The words of a bank line worth asking People about.
const NAME_WORDS: usize = 3;

fn name_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The first person whose whole name is written in one of `texts`, and was not refused.
fn proposed(
    b: &mut Build<'_>,
    texts: &[&str],
    refused: &BTreeSet<String>,
) -> Option<(String, String)> {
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
                    && !refused.contains(&hit.id)
            });
            if let Some(hit) = found {
                return Some((hit.id, hit.title));
            }
        }
    }
    None
}

/// A transaction's "With" row, and the proposal under it while it names no one.
pub fn with_blocks(
    b: &mut Build<'_>,
    txn: &str,
    texts: &[&str],
    refused: &BTreeSet<String>,
) -> Vec<wire::RoomBlock> {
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
        Handler::Open(picker_route(Tie::With, txn)),
    )
    .trailing(&said, wire::RoomTone::Neutral)
    .chevron()
    .into_block();
    let mut out = vec![row];
    if !people.is_empty() {
        return out;
    }
    let Some((person, name)) = proposed(b, texts, refused) else {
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

/// "Not them": the page does not propose that person again until it is opened again.
pub fn refuse_with(refused: &mut BTreeSet<String>, tag: &str) -> Option<Outcome> {
    let person = tag.strip_prefix("with:not:")?;
    refused.insert(person.to_owned());
    Some(Outcome::default())
}

pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        let (rel, id) = key.strip_prefix(PREFIX)?.split_once('/')?;
        let tie = Tie::ALL.into_iter().find(|tie| tie.rel() == rel)?;
        Some(Box::new(Picker {
            tie,
            id: id.to_owned(),
        }))
    }))
}

struct Picker {
    tie: Tie,
    id: String,
}

struct Candidate {
    id: String,
    kind: String,
    title: String,
}

impl Picker {
    fn candidates(
        &self,
        b: &mut Build<'_>,
        term: &str,
        from_locker: bool,
    ) -> Result<Vec<Candidate>, String> {
        if self.tie == Tie::LinkedTo && !from_locker {
            return super::mention::candidates_of(b, term, MATCHES).map(|found| {
                found
                    .into_iter()
                    .filter(|hit| hit.id != self.id)
                    .map(|hit| Candidate {
                        id: hit.id,
                        kind: hit.kind,
                        title: hit.title,
                    })
                    .collect()
            });
        }
        let kinds: &[&str] = if self.tie == Tie::LinkedTo {
            &["account", "place", "person"]
        } else {
            &["person"]
        };
        if term.is_empty() {
            let mut found = Vec::new();
            for kind in kinds {
                let page = b
                    .run(
                        &entity_reads::TITLES_BY_KIND_PAGE,
                        &Args::new().text("kind", *kind),
                    )
                    .map_err(|refused| refused.0)?;
                found.extend(page.rows.into_iter().map(|row| Candidate {
                    id: row.id,
                    kind: row.kind,
                    title: row.title,
                }));
            }
            return Ok(found);
        }
        let request =
            SearchRequest::across(kinds.iter().map(|kind| (*kind).to_owned()), term, MATCHES)
                .excluding(vec![self.id.clone()]);
        match b.door.search_page(&request).map_err(|refused| refused.0)? {
            SearchAnswer::Data { page, .. } => Ok(page
                .rows
                .into_iter()
                .map(|hit| Candidate {
                    id: hit.id,
                    kind: hit.entity,
                    title: hit.title,
                })
                .collect()),
            _ => Ok(Vec::new()),
        }
    }

    fn linked(&self, b: &mut Build<'_>) -> BTreeSet<String> {
        match self.tie {
            Tie::LinkedTo => b
                .all(&entity_reads::LINKED, &Args::new().text("id", &self.id))
                .map(|linked| linked.into_iter().collect())
                .unwrap_or_default(),
            _ => b
                .run(
                    &entity_reads::PEOPLE_ON,
                    &Args::new().text("id", &self.id).text("rel", self.tie.rel()),
                )
                .map(|answer| answer.rows.into_iter().map(|(person, _)| person).collect())
                .unwrap_or_default(),
        }
    }
}

impl RoomScreen for Picker {
    fn key(&self) -> String {
        picker_route(self.tie, &self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, &self.key()).title(&self.tie.title());
        let term = b.ui.fields.value(SEARCH).unwrap_or("").trim().to_owned();
        let from_locker = self.tie == Tie::LinkedTo
            && b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                .is_ok_and(|meta| meta.rows.iter().any(|row| row.kind == "locker_item"));
        let found = match self.candidates(b, &term, from_locker) {
            Ok(found) => found,
            Err(sentence) => {
                return sheet
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let linked = self.linked(b);
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            SEARCH,
            "",
            wire::RoomTextKind::Search,
            "",
            200,
        )
        .hint(&self.tie.search_label(from_locker))
        .build();
        let mut content = vec![form::form(vec![search], Vec::new(), Save::None)];
        let rows: Vec<wire::RoomBlock> = found
            .iter()
            .map(|candidate| {
                let held = linked.contains(&candidate.id);
                let verb = if held { "unpick" } else { "pick" };
                let title = if candidate.title.trim().is_empty() {
                    super::link_picker::kind_word(&candidate.kind)
                } else {
                    candidate.title.clone()
                };
                let mark = if candidate.kind == "person" {
                    super::people::avatar(&candidate.title, &candidate.id)
                } else {
                    blocks::glyph_mark(
                        super::search_view::kind_icon(&candidate.kind),
                        super::search_view::app_of(&candidate.kind),
                    )
                };
                let mut row = blocks::row(
                    &mut b.sel,
                    &format!("pick/{}", candidate.id),
                    &title,
                    Handler::Tag(format!("{verb}:{}", candidate.id)),
                )
                .mark(mark)
                .selected(held);
                if self.tie == Tie::LinkedTo {
                    row = row.meta(&super::link_picker::kind_word(&candidate.kind));
                }
                row.into_block()
            })
            .collect();
        if !rows.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/people", "")
                    .blocks(rows)
                    .into_block(),
            );
        } else if term.is_empty() {
            content.push(blocks::empty(
                glyph("Users", ""),
                &self.tie.none(),
                "",
                None,
            ));
        }
        sheet.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let act = if let Some(target) = tag.strip_prefix("pick:") {
            self.tie.add(&self.id, target)
        } else if let Some(target) = tag.strip_prefix("unpick:") {
            self.tie.remove(&self.id, target)
        } else {
            return Outcome::default();
        };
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
