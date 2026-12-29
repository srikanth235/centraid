//! How two people are related: who the other one is, what they are to this person, and what this
//! person is to them. Both words are saved together, so either page shows them.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity, people as reads};
use centraid_domain::read::Args;
use centraid_vault::commands::person::reciprocal_relation;
use centraid_vault::model::fold_label;
use serde_json::json;

use super::blocks;
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::people::{avatar, capitalised, lowered};
use super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, people as words, shared};

const EN: Locale = Locale::En;
const OWN: &str = "relation_own";
const BACK_OWN: &str = "relation_back_own";
const MAX_WORD_CHARS: usize = 60;
const WORDS: [&str; 12] = [
    "partner",
    "mother",
    "father",
    "sister",
    "brother",
    "daughter",
    "son",
    "friend",
    "colleague",
    "manager",
    "doctor",
    "neighbour",
];
/// What the other side may be: the same words, and those that say neither a man nor a woman.
const BACK_WORDS: [&str; 17] = [
    "partner",
    "parent",
    "mother",
    "father",
    "child",
    "daughter",
    "son",
    "sibling",
    "sister",
    "brother",
    "friend",
    "colleague",
    "manager",
    "report",
    "doctor",
    "patient",
    "neighbour",
];

pub(super) fn add_route(person: &str) -> String {
    format!("person/{person}/relation")
}

pub(super) fn edit_route(person: &str, other: &str) -> String {
    format!("person/{person}/relation/{other}")
}

pub(super) fn pick_route(person: &str) -> String {
    format!("person/{person}/relation-with")
}

/// The answer of the picker for a name that nobody in People has.
pub(super) const NEW_NAME: &str = "new:";

#[derive(Clone)]
struct Other {
    id: String,
    name: String,
    new: bool,
}

#[derive(Default)]
pub(super) struct RelationSheet {
    person: String,
    name: String,
    /// Opened from a relationship the page shows, whose other person stays.
    editing: bool,
    other: Option<Other>,
    chosen: Option<String>,
    kind: String,
    back: String,
    /// The other side is the member's own choice, so a new word on this side leaves it.
    back_said: bool,
    choosing_back: Option<String>,
    touched: bool,
}

impl RelationSheet {
    pub(super) fn new(person: &str, other: Option<&str>) -> Self {
        Self {
            person: person.to_owned(),
            editing: other.is_some(),
            chosen: other.map(str::to_owned),
            ..Self::default()
        }
    }

    fn title_of(b: &mut Build<'_>, id: &str) -> Result<String, String> {
        b.run(&entity::META_BY_ID, &Args::new().text("id", id))
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .map(|meta| meta.title)
            .ok_or_else(|| words::not_found(EN))
    }

    /// Takes up who was chosen, with the words the two already have.
    fn open(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        if self.name.is_empty() {
            self.name = Self::title_of(b, &self.person)?;
        }
        let Some(chosen) = self.chosen.take() else {
            return Ok(());
        };
        if let Some(name) = chosen.strip_prefix(NEW_NAME) {
            self.other = Some(Other {
                id: super::mint_uuid_v7(b.door.now_ms()),
                name: name.to_owned(),
                new: true,
            });
            return Ok(());
        }
        let name = Self::title_of(b, &chosen)?;
        let held = b
            .all(
                &reads::RELATIONS,
                &Args::new().text("person", self.person.as_str()),
            )
            .map_err(|refused| refused.0)?
            .into_iter()
            .find(|relation| relation.id == chosen);
        if let Some(held) = held {
            self.back_said = !held.back.is_empty()
                && reciprocal_relation(&held.relation) != Some(fold_label(&held.back).as_str());
            self.back = held.back;
            self.kind = held.relation;
            b.ui.fields.reset(OWN, own_word(&self.kind, &WORDS));
        }
        self.other = Some(Other {
            id: chosen,
            name,
            new: false,
        });
        Ok(())
    }

    fn say(&mut self, kind: &str) {
        self.touched = true;
        self.kind = kind.trim().to_owned();
        if !self.back_said {
            self.back = reciprocal_relation(&self.kind)
                .unwrap_or_default()
                .to_owned();
        }
    }

    /// The names in a sentence about both: first names, unless they share one.
    fn short_names(&self, other: &str) -> (String, String) {
        let first = |name: &str| {
            name.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        let (one, two) = (first(&self.name), first(other));
        if fold_label(&one) == fold_label(&two) {
            (self.name.clone(), other.to_owned())
        } else {
            (one, two)
        }
    }

    fn sentence(&self, other: &str) -> String {
        let (one, two) = self.short_names(other);
        let is = |who: &str, whose: &str, word: &str| {
            fill(
                &words::relation_is(EN),
                &[("who", who), ("whose", whose), ("word", &in_a_line(word))],
            )
        };
        let mut said = Vec::new();
        if !self.kind.is_empty() {
            said.push(is(other, &one, &self.kind));
        }
        if !self.back.is_empty() {
            said.push(is(
                if said.is_empty() { &self.name } else { &one },
                &two,
                &self.back,
            ));
        }
        if said.is_empty() {
            said.push(fill(
                &words::relation_ask(EN),
                &[("who", other), ("whom", &one)],
            ));
        }
        said.join(" ")
    }

    fn choose_back(&self, b: &mut Build<'_>, other: &str, held: &str) -> wire::Room {
        let (one, two) = self.short_names(other);
        let own = own_word(held, &BACK_WORDS);
        let mut pills = pills(b, "relation/back", &BACK_WORDS, held);
        let mut unsaid = blocks::action(
            &mut b.sel,
            "relation/back/none",
            &words::relation_unsaid(EN),
            "",
            Handler::Tag("back:".to_owned()),
        );
        unsaid.primary = held.is_empty();
        pills.push(unsaid);
        let word = own_field(b, BACK_OWN, &own);
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("back-done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("back-cancel".to_owned()),
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&fill(
                &words::relation_is_whose(EN),
                &[("who", &one), ("whose", &two)],
            ))
            .ready(vec![
                blocks::pick_pills(pills),
                form::form(vec![word], Vec::new(), Save::Explicit(save)),
            ])
            .build()
    }

    fn save(&self, e: &Event<'_>) -> Outcome {
        let Some(other) = &self.other else {
            return Outcome::default();
        };
        let word = |word: &str| (!word.is_empty()).then(|| word.to_owned());
        let mut acts = Vec::new();
        if other.new {
            acts.push(Act::new(
                "person.add",
                json!({ "id": other.id, "title": other.name }),
            ));
        }
        acts.push(relationship(
            &self.person,
            &other.id,
            word(&self.kind),
            word(&self.back),
        ));
        let said = if self.editing {
            words::relation_changed(EN)
        } else {
            words::relation_added(EN)
        };
        leave(e.door, &acts, &said)
    }
}

fn relationship(person: &str, other: &str, kind: Option<String>, back: Option<String>) -> Act {
    Act::new(
        "person.set_relationship",
        json!({ "id": person, "related_id": other, "kind": kind, "back": back }),
    )
}

fn leave(door: &dyn Door, acts: &[Act], said: &str) -> Outcome {
    match door.act_together(acts) {
        Ok(false) => Outcome::pop(),
        Ok(undo) => Outcome {
            nav: Nav::Pop,
            ..Outcome::done(said, undo)
        },
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// A word the member typed with a capital, as it reads after a name. "HR" stays as it is.
pub(super) fn in_a_line(word: &str) -> String {
    if word.chars().nth(1).is_some_and(char::is_uppercase) {
        word.to_owned()
    } else {
        lowered(word)
    }
}

/// `word` when it is none of the words offered as pills.
fn own_word(word: &str, offered: &[&str]) -> String {
    if offered.contains(&fold_label(word).as_str()) {
        String::new()
    } else {
        capitalised(word)
    }
}

fn pills(b: &mut Build<'_>, at: &str, offered: &[&str], held: &str) -> Vec<wire::RoomAction> {
    let verb = if at == "relation/back" {
        "back"
    } else {
        "kind"
    };
    let held = fold_label(held);
    offered
        .iter()
        .map(|word| {
            let mut pill = blocks::action(
                &mut b.sel,
                &format!("{at}/{word}"),
                &capitalised(word),
                "",
                Handler::Tag(format!("{verb}:{word}")),
            );
            pill.primary = held == *word;
            pill
        })
        .collect()
}

fn own_field(b: &mut Build<'_>, name: &str, value: &str) -> wire::RoomField {
    form::text(
        &mut b.sel,
        &mut b.ui.fields,
        name,
        &words::relation_own(EN),
        wire::RoomTextKind::Line,
        value,
        MAX_WORD_CHARS,
    )
    .hint(&words::relation_own_hint(EN))
    .build()
}

impl RoomScreen for RelationSheet {
    fn key(&self) -> String {
        match &self.other {
            Some(other) if self.editing => edit_route(&self.person, &other.id),
            _ => add_route(&self.person),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = if self.editing {
            words::relation_title(EN)
        } else {
            words::relation_add(EN)
        };
        if let Err(sentence) = self.open(b) {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&title)
                .back(&mut b.sel, &shared::kit_dismiss(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        let other = self.other.clone();
        if let (Some(other), Some(held)) = (&other, &self.choosing_back) {
            return self.choose_back(b, &other.name, held);
        }
        let mut content = Vec::new();
        if let Some(other) = &other {
            content.push(
                blocks::hero(&self.sentence(&other.name))
                    .mark(avatar(&self.name, &self.person))
                    .joined(&in_a_line(&self.kind), avatar(&other.name, &other.id))
                    .block(),
            );
        }
        let tap = match &other {
            Some(other) if self.editing => Handler::Open(format!("person/{}", other.id)),
            _ => Handler::Open(pick_route(&self.person)),
        };
        let shown = other
            .as_ref()
            .map_or_else(|| words::relation_choose(EN), |other| other.name.clone());
        let who = blocks::row(
            &mut b.sel,
            "relation/person",
            &words::relation_person(EN),
            tap,
        )
        .trailing(&shown, wire::RoomTone::Neutral)
        .chevron()
        .into_block();
        content.push(
            blocks::section(&mut b.sel, "section/relation-person", "")
                .block(who)
                .into_block(),
        );
        let pills = pills(b, "relation/word", &WORDS, &self.kind);
        content.push(
            blocks::section(
                &mut b.sel,
                "section/relation-word",
                &words::relation_title(EN),
            )
            .block(blocks::pick_pills(pills))
            .into_block(),
        );
        let own = own_field(b, OWN, "");
        let save_label = if self.editing {
            shared::kit_done(EN)
        } else {
            words::relation_add_key(EN)
        };
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                save: Handler::Tag("save".to_owned()),
                cancel_label: "",
                cancel: Handler::Back,
                save_enabled: other.is_some() && !(self.kind.is_empty() && self.back.is_empty()),
                dirty: self.touched,
                drafted: false,
            },
        );
        content.push(form::form(vec![own], Vec::new(), Save::Explicit(save)));
        if let Some(other) = &other {
            let (one, two) = self.short_names(&other.name);
            let back = if self.back.is_empty() {
                words::relation_unsaid(EN)
            } else {
                capitalised(&self.back)
            };
            let row = blocks::row(
                &mut b.sel,
                "relation/back",
                &fill(
                    &words::relation_is_whose(EN),
                    &[("who", &one), ("whose", &two)],
                ),
                Handler::Tag("back-open".to_owned()),
            )
            .trailing(&back, wire::RoomTone::Neutral)
            .chevron()
            .into_block();
            content.push(
                blocks::section(&mut b.sel, "section/relation-back", "")
                    .block(row)
                    .into_block(),
            );
            content.push(blocks::footnote(&words::relation_note(EN)));
        }
        if self.editing {
            content.push(blocks::action_stack(vec![blocks::destructive(
                &mut b.sel,
                "relation/remove",
                &words::relation_remove(EN),
                "",
                Handler::Tag("remove".to_owned()),
            )]));
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(word) = tag.strip_prefix("kind:") {
            e.ui.fields.reset(OWN, "");
            self.say(word);
            return Outcome::default();
        }
        if let Some(word) = tag.strip_prefix("back:") {
            e.ui.fields.reset(BACK_OWN, "");
            self.choosing_back = Some(word.to_owned());
            return Outcome::default();
        }
        match (tag, input) {
            (OWN, Input::Text(word)) => self.say(word),
            (BACK_OWN, Input::Text(word)) => self.choosing_back = Some(word.trim().to_owned()),
            ("back-open", _) => {
                e.ui.fields
                    .reset(BACK_OWN, own_word(&self.back, &BACK_WORDS));
                self.choosing_back = Some(self.back.clone());
            }
            ("back-done", _) => {
                if let Some(back) = self.choosing_back.take() {
                    self.touched = true;
                    self.back_said = reciprocal_relation(&self.kind).unwrap_or_default() != back;
                    self.back = back;
                }
            }
            ("back-cancel", _) => self.choosing_back = None,
            ("save", _) => return self.save(e),
            ("remove", _) => {
                if let Some(other) = &self.other {
                    let act = relationship(&self.person, &other.id, None, None);
                    return leave(e.door, &[act], &words::relation_removed(EN));
                }
            }
            _ => {}
        }
        Outcome::default()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.chosen = Some(answer.to_owned());
    }
}
