//! THE ONE PICKER OF PEOPLE: who a document is about, who is in a photograph, who paid, who is on a
//! list, and who a person is merged into. The likely ones come first, and each row has a number or an
//! address, so two of one name can be told apart. Where several can be chosen the rows are ticked and
//! Done puts them all, with one Undo; a name nobody has can be added there and is saved with them.

use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{cards, entity, people as reads, photos as photo_reads};
use centraid_domain::read::Args;
use centraid_search::{Answer as SearchAnswer, SearchRequest};
use centraid_vault::model::fold_label;
use serde_json::json;

use super::blocks::{self, glyph};
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::person_links::{Tie, name_words, picker_route};
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, people as words, photos, shared};

const EN: Locale = Locale::En;
const SEARCH: &str = "picker_query";
const MATCHES: usize = 20;
const LIKELY: usize = 5;
const NAME_WORDS: usize = 3;
const MAX_NAME_CHARS: usize = 200;

pub enum For {
    Tie(Tie),
    List,
    Merge,
    Interaction,
    /// The other person of a relationship: a tap hands them back to the sheet.
    Relative,
}

/// A person on only some of the photos starts unchanged. A tap applies to all, the next
/// clears all, and a third restores the original mix.
#[derive(Default)]
struct PhotoLinks {
    ids: Vec<String>,
    linked: BTreeMap<String, BTreeSet<String>>,
    clear: BTreeSet<String>,
}

impl PhotoLinks {
    fn mixed(&self, person: &str) -> bool {
        self.linked
            .get(person)
            .is_some_and(|on| on.len() < self.ids.len())
    }

    fn read(b: &mut Build<'_>, route: &str) -> Result<Self, String> {
        let mut links = Self {
            ids: super::photos::edit_targets(b, route)?
                .into_iter()
                .map(|photo| photo.id)
                .collect(),
            ..Self::default()
        };
        for page in links.ids.chunks(photo_reads::TILES_AT_ONCE) {
            let pairs = b
                .all(&photo_reads::SELECTION_PEOPLE, &photo_reads::tiles_of(page))
                .map_err(|error| error.0)?;
            for (photo, person) in pairs {
                links.linked.entry(person).or_default().insert(photo);
            }
        }
        Ok(links)
    }
}

pub struct PersonPicker {
    what: For,
    id: String,
    name: String,
    /// Who was chosen when the picker opened, in order.
    held: Option<Vec<String>>,
    picked: BTreeSet<String>,
    photos: PhotoLinks,
    /// Names typed here that nobody had. They are saved with Done.
    made: Vec<reads::Pick>,
    loaded: usize,
}

impl PersonPicker {
    #[must_use]
    pub fn new(what: For, id: &str) -> Self {
        Self {
            what,
            id: id.to_owned(),
            name: String::new(),
            held: None,
            picked: BTreeSet::new(),
            photos: PhotoLinks::default(),
            made: Vec::new(),
            loaded: reads::PICKS.decl.bound,
        }
    }

    fn several(&self) -> bool {
        matches!(self.what, For::Tie(_) | For::List)
    }

    fn title(&self) -> String {
        match self.what {
            For::Tie(Tie::Depicts) if self.id.contains(',') => photos::edit_people(EN),
            For::Tie(_) => shared::people_add(EN),
            For::List => fill(&words::add_member_title(EN), &[("list", &self.name)]),
            For::Merge => super::naming::merge_pick_title("person", &self.name),
            For::Interaction => words::catch_up(EN),
            For::Relative => words::relation_person(EN),
        }
    }

    fn open(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        if self.held.is_some() {
            return Ok(());
        }
        if matches!(self.what, For::Interaction) {
            self.id = b
                .run(&reads::SELF_ID, &Args::new())
                .map_err(|refused| refused.0)?
                .rows
                .into_iter()
                .next()
                .ok_or_else(|| shared::read_failed(EN))?
                .0;
            self.held = Some(Vec::new());
            return Ok(());
        }
        if matches!(self.what, For::Tie(Tie::Depicts)) && self.id.contains(',') {
            self.photos = PhotoLinks::read(b, &self.id)?;
            self.picked = self
                .photos
                .linked
                .keys()
                .filter(|id| !self.photos.mixed(id))
                .cloned()
                .collect();
            self.held = Some(self.photos.linked.keys().cloned().collect());
            return Ok(());
        }
        let meta = b
            .run(&entity::META_BY_ID, &Args::new().text("id", &self.id))
            .map_err(|refused| refused.0)?;
        self.name = meta
            .rows
            .into_iter()
            .next()
            .map(|meta| meta.title)
            .unwrap_or_default();
        let held: Vec<String> = match &self.what {
            For::Tie(tie) => b
                .all(
                    &entity::PEOPLE_ON,
                    &Args::new().text("id", &self.id).text("rel", tie.rel()),
                )
                .map_err(|refused| refused.0)?
                .into_iter()
                .map(|(person, _)| person)
                .collect(),
            For::List => b
                .all(&reads::LIST_MEMBERS, &Args::new().text("list", &self.id))
                .map_err(|refused| refused.0)?
                .into_iter()
                .map(|person| person.id)
                .collect(),
            For::Merge | For::Interaction | For::Relative => Vec::new(),
        };
        self.picked = held.iter().cloned().collect();
        self.held = Some(held);
        Ok(())
    }

    /// Who most likely comes next: for a merge, who has a word of the name or the same number, and
    /// otherwise the starred and whom the member was last in touch with.
    fn likely(&self, b: &mut Build<'_>) -> Result<Vec<String>, String> {
        let refused = |refused: super::door::Refused| refused.0;
        let mut found: Vec<(usize, String)> = Vec::new();
        let mut add = |id: String| match found.iter_mut().find(|(_, held)| *held == id) {
            Some((times, _)) => *times += 1,
            None => found.push((1, id)),
        };
        if !matches!(self.what, For::Merge) {
            for person in b
                .run(&reads::LAST_STARRED, &Args::new())
                .map_err(refused)?
                .rows
            {
                add(person.0);
            }
            for touch in b
                .run(&reads::RECENT_TOUCHES, &Args::new())
                .map_err(refused)?
                .rows
            {
                add(touch.person_id);
            }
        } else {
            for person in b
                .run(
                    &reads::SAME_REACH,
                    &Args::new().text("person", self.id.as_str()),
                )
                .map_err(refused)?
                .rows
            {
                add(person.0);
            }
            for word in name_words(&self.name).into_iter().take(NAME_WORDS) {
                for (id, title) in self.search(b, &word)? {
                    if name_words(&title).iter().any(|own| own.starts_with(&word)) {
                        add(id);
                    }
                }
            }
            found.sort_by_key(|(times, _)| std::cmp::Reverse(*times));
        }
        let held = self.held.iter().flatten().collect::<BTreeSet<_>>();
        Ok(found
            .into_iter()
            .map(|(_, id)| id)
            .filter(|id| *id != self.id && !held.contains(id))
            .take(LIKELY)
            .collect())
    }

    fn search(&self, b: &mut Build<'_>, term: &str) -> Result<Vec<(String, String)>, String> {
        let mut request = SearchRequest::across(vec!["person".to_owned()], term, MATCHES);
        if self.photos.ids.is_empty() {
            request = request.excluding(vec![self.id.clone()]);
        }
        match b.door.search_page(&request).map_err(|refused| refused.0)? {
            SearchAnswer::Data { page, .. } => Ok(page
                .rows
                .into_iter()
                .map(|hit| (hit.id, hit.title))
                .collect()),
            _ => Err(super::search_view::unavailable()),
        }
    }

    fn row(&self, b: &mut Build<'_>, person: &reads::Pick) -> wire::RoomBlock {
        let tap = match self.what {
            For::Interaction => Handler::Tag(format!("log:{}", person.id)),
            For::Relative => Handler::Tag(format!("choose:{}", person.id)),
            For::Merge => Handler::Open(format!("person/{}/merge/{}", self.id, person.id)),
            For::List | For::Tie(_) => Handler::Tag(format!("tick:{}", person.id)),
        };
        let row = blocks::row(
            &mut b.sel,
            &format!("pick/{}", person.id),
            &person.title,
            tap,
        )
        .meta(person.reach.as_deref().unwrap_or_default())
        .mark(super::people::avatar(&person.title, &person.id));
        if self.several() {
            let picked = self.picked.contains(&person.id);
            let row = if !picked && self.photos.mixed(&person.id) {
                let state = if self.photos.clear.contains(&person.id) {
                    photos::people_none(EN)
                } else {
                    photos::people_some(EN)
                };
                row.meta(
                    &person
                        .reach
                        .as_ref()
                        .map_or_else(|| state.clone(), |reach| format!("{state} · {reach}")),
                )
            } else {
                row
            };
            row.picking(picked).into_block()
        } else {
            row.into_block()
        }
    }

    /// Everyone, the chosen and the likely in a section of their own before the rest.
    fn everyone(&self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let likely = self.likely(b)?;
        // A list may hold hundreds: its members are ticked where they stand among everyone.
        let ahead = if matches!(self.what, For::List) {
            0
        } else {
            cards::BATCH
        };
        let mut first: Vec<String> = self.held.iter().flatten().take(ahead).cloned().collect();
        first.extend(likely);
        let mut top = self.made.clone();
        top.extend(picks_of(b, &first)?);
        let all = b
            .pages(&reads::PICKS, &Args::new(), self.loaded, LastPage::Trim)
            .map_err(|refused| refused.0)?;
        let first: BTreeSet<&str> = first.iter().map(String::as_str).collect();
        let rest: Vec<&reads::Pick> = all
            .rows
            .iter()
            .filter(|person| person.id != self.id && !first.contains(person.id.as_str()))
            .collect();
        let mut out = Vec::new();
        if !top.is_empty() {
            let rows: Vec<_> = top.iter().map(|person| self.row(b, person)).collect();
            let heading = if rest.is_empty() {
                String::new()
            } else {
                words::picker_likely(EN)
            };
            out.push(
                blocks::section(&mut b.sel, "section/likely", &heading)
                    .blocks(rows)
                    .into_block(),
            );
        }
        if !rest.is_empty() {
            let rows: Vec<_> = rest.into_iter().map(|person| self.row(b, person)).collect();
            let heading = if out.is_empty() {
                String::new()
            } else {
                words::picker_everyone(EN)
            };
            let mut section = blocks::section(&mut b.sel, "section/people", &heading).blocks(rows);
            if all.next.is_some() {
                section = section.next_page(&mut b.sel, "section/people/next");
            }
            out.push(section.into_block());
        }
        if out.is_empty() {
            let can_add = !matches!(self.what, For::Merge);
            let new = can_add.then(|| {
                blocks::action(
                    &mut b.sel,
                    "empty/new",
                    &words::add_person(EN),
                    "Plus",
                    Handler::Open(super::people::NEW_PERSON.to_owned()),
                )
            });
            let none = if can_add {
                shared::people_none(EN)
            } else {
                words::merge_empty_body(EN)
            };
            out.push(blocks::empty(glyph("User", ""), &none, new));
        }
        Ok(out)
    }

    fn matching(&self, b: &mut Build<'_>, term: &str) -> Result<Vec<wire::RoomBlock>, String> {
        let wanted = fold_label(term);
        let mut found: Vec<reads::Pick> = self
            .made
            .iter()
            .filter(|person| fold_label(&person.title).contains(&wanted))
            .cloned()
            .collect();
        let ids: Vec<String> = self
            .search(b, term)?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        found.extend(picks_of(b, &ids)?);
        let exact = found
            .iter()
            .any(|person| fold_label(&person.title) == wanted);
        let mut out = Vec::new();
        if found.is_empty() {
            out.push(blocks::empty(
                glyph("User", ""),
                &words::picker_nobody(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = found.iter().map(|person| self.row(b, person)).collect();
            out.push(
                blocks::section(&mut b.sel, "section/people", "")
                    .blocks(rows)
                    .into_block(),
            );
        }
        if (self.several() || matches!(self.what, For::Relative)) && !exact {
            let new = blocks::row(
                &mut b.sel,
                "pick/new",
                &fill(&words::picker_new(EN), &[("name", term)]),
                Handler::Tag("new".to_owned()),
            )
            .mark(blocks::glyph_mark("UserPlus", "people"))
            .into_block();
            out.push(
                blocks::section(&mut b.sel, "section/new", "")
                    .block(new)
                    .into_block(),
            );
        }
        Ok(out)
    }

    fn changes(&self) -> (Vec<&String>, Vec<&String>) {
        let held = self
            .held
            .iter()
            .flatten()
            .filter(|id| !self.photos.mixed(id) || self.photos.clear.contains(id.as_str()))
            .collect::<BTreeSet<_>>();
        (
            self.picked.iter().filter(|id| !held.contains(id)).collect(),
            held.iter()
                .filter(|id| !self.picked.contains(id.as_str()))
                .copied()
                .collect(),
        )
    }

    fn rel(&self) -> &'static str {
        match &self.what {
            For::Tie(tie) => tie.rel(),
            For::List | For::Merge | For::Interaction | For::Relative => "contains",
        }
    }

    fn save(&self, e: &Event<'_>) -> Outcome {
        let (added, removed) = self.changes();
        if added.is_empty() && removed.is_empty() {
            return Outcome::pop();
        }
        let edge = |command: &str, from: &str, person: &str| {
            Act::new(
                command,
                json!({ "from": from, "rel": self.rel(), "to": person }),
            )
        };
        let mut acts: Vec<Act> = self
            .made
            .iter()
            .filter(|person| self.picked.contains(&person.id))
            .map(|person| {
                Act::new(
                    "person.add",
                    json!({ "id": person.id, "title": person.title }),
                )
            })
            .collect();
        if self.photos.ids.is_empty() {
            acts.extend(
                added
                    .iter()
                    .map(|person| edge("edge.add", &self.id, person)),
            );
            acts.extend(
                removed
                    .iter()
                    .map(|person| edge("edge.remove", &self.id, person)),
            );
        } else {
            for person in added.iter().chain(&removed) {
                let before = self.photos.linked.get(person.as_str());
                let after = self.picked.contains(person.as_str());
                let command = if after { "edge.add" } else { "edge.remove" };
                for photo in &self.photos.ids {
                    if before.is_some_and(|on| on.contains(photo)) != after {
                        acts.push(edge(command, photo, person));
                    }
                }
            }
        }
        let said = match (added.len() as u64, removed.len() as u64) {
            (n, 0) => words::picker_added(EN, n),
            (0, n) => words::picker_removed(EN, n),
            _ => words::picker_changed(EN),
        };
        match e.door.act_together(&acts) {
            Ok(undo) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&said, undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

/// The people `ids` name, in that order.
pub(super) fn picks_of(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<reads::Pick>, String> {
    let mut found = Vec::with_capacity(ids.len());
    for batch in ids.chunks(cards::BATCH) {
        let mut rows = b
            .run(&reads::PICKS_OF, &cards::args(batch))
            .map_err(|refused| refused.0)?
            .rows;
        rows.sort_by_key(|person| batch.iter().position(|id| *id == person.id));
        found.extend(rows);
    }
    Ok(found)
}

impl RoomScreen for PersonPicker {
    fn key(&self) -> String {
        match &self.what {
            For::Tie(tie) => picker_route(*tie, &self.id),
            For::List => format!("people/list/{}/add", self.id),
            For::Merge => format!("person/{}/merge", self.id),
            For::Interaction => super::people::LOG_INTERACTION.to_owned(),
            For::Relative => super::people_relation::pick_route(&self.id),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let term = b.ui.fields.value(SEARCH).unwrap_or("").trim().to_owned();
        let found = self.open(b).and_then(|()| {
            if term.is_empty() {
                self.everyone(b)
            } else {
                self.matching(b, &term)
            }
        });
        let mut sheet = room(wire::RoomKind::Sheet, &self.key()).title(&self.title());
        let found = match found {
            Ok(found) => found,
            Err(sentence) => {
                return sheet
                    .back(&mut b.sel, &shared::kit_dismiss(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            SEARCH,
            "",
            wire::RoomTextKind::Search,
            "",
            MAX_NAME_CHARS,
        )
        .hint(&shared::people_search(EN))
        .build();
        let save = if self.several() {
            let (added, removed) = self.changes();
            Save::Explicit(form::done(
                &mut b.sel,
                Explicit {
                    save_label: &shared::kit_done(EN),
                    save: Handler::Tag("done".to_owned()),
                    cancel_label: "",
                    cancel: Handler::Back,
                    save_enabled: true,
                    dirty: !added.is_empty() || !removed.is_empty(),
                    drafted: false,
                },
            ))
        } else {
            sheet = sheet.back(&mut b.sel, &shared::kit_dismiss(EN));
            Save::None
        };
        let mut content = vec![form::form(vec![search], Vec::new(), save)];
        content.extend(found);
        sheet.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("log:") {
            return Outcome::swap(&format!("person/{id}/touch-kind"));
        }
        if let Some(id) = tag.strip_prefix("choose:") {
            return Outcome::answer(id);
        }
        if let Some(id) = tag.strip_prefix("tick:") {
            if self.picked.remove(id) {
                if self.photos.mixed(id) {
                    self.photos.clear.insert(id.to_owned());
                }
            } else if !self.photos.clear.remove(id) {
                self.picked.insert(id.to_owned());
            }
            return Outcome::default();
        }
        match tag {
            "new" => {
                let title = e.ui.fields.value(SEARCH).unwrap_or("").trim().to_owned();
                if matches!(self.what, For::Relative) {
                    return Outcome::answer(&format!(
                        "{}{title}",
                        super::people_relation::NEW_NAME
                    ));
                }
                if !title.is_empty() {
                    let id = super::mint_uuid_v7(e.door.now_ms());
                    self.picked.insert(id.clone());
                    self.made.push(reads::Pick {
                        id,
                        title,
                        reach: None,
                    });
                    e.ui.fields.reset(SEARCH, "");
                }
                Outcome::default()
            }
            "done" => self.save(e),
            _ if tag.starts_with("next:") => {
                self.loaded = self.loaded.saturating_add(reads::PICKS.decl.bound);
                Outcome::default()
            }
            _ => Outcome::default(),
        }
    }
}
