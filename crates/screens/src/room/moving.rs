//! MOVE TO. The one sheet that puts items in another folder, notebook, list or calendar: a new
//! one first, then those there are with the present one marked, and none at all where that is
//! allowed.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity::{self, ContainerRow, EntityMeta};
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::frame::room;
use super::naming;
use super::organize;
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, docs, fill, moving as words, notes, shared};

const EN: Locale = Locale::En;
const PAGE: usize = entity::CONTAINERS_BY_KIND.decl.bound;
const PLACES: &str = "organize/move";
const NONE: &str = "none";

pub(super) struct MoveTo {
    ids: Vec<String>,
    loaded: usize,
    naming: bool,
    items: Vec<EntityMeta>,
}

/// How one kind of container reads in the sheet.
struct Home {
    kind: &'static str,
    hue: &'static str,
    add: String,
    /// Standing in no container, where an item may.
    none: Option<(String, wire::RoomMark)>,
    held: Option<fn(Locale, u64) -> String>,
}

fn home(kind: &str) -> Option<Home> {
    Some(match kind {
        "folder" => Home {
            kind: "folder",
            hue: "docs",
            add: words::new_folder(EN),
            none: Some((words::no_folder(EN), blocks::glyph_mark("FileText", "docs"))),
            held: Some(docs::docs_count),
        },
        "notebook" => Home {
            kind: "notebook",
            hue: "notes",
            add: words::new_notebook(EN),
            none: Some((
                words::no_notebook(EN),
                blocks::glyph_mark("FileText", "notes"),
            )),
            held: Some(notes::notes_count),
        },
        "task_list" => Home {
            kind: "task_list",
            hue: "app.reminders",
            add: words::new_list(EN),
            none: Some((
                words::inbox(EN),
                blocks::round_glyph_mark("Inbox", "graphite"),
            )),
            held: None,
        },
        "calendar" => Home {
            kind: "calendar",
            hue: "calendar",
            add: words::new_calendar(EN),
            none: None,
            held: None,
        },
        _ => return None,
    })
}

fn mark(home: &Home, place: &ContainerRow) -> wire::RoomMark {
    match home.kind {
        "task_list" => blocks::round_glyph_mark(
            place.icon.as_deref().unwrap_or("List"),
            centraid_design::list_color_key(&place.id, place.color.as_deref()),
        ),
        "calendar" => blocks::dot_mark(&super::calendar::calendar_hue_key(
            &place.id,
            place.color.as_deref(),
        )),
        "notebook" => blocks::glyph_mark("Book", home.hue),
        _ => blocks::glyph_mark("Folder", home.hue),
    }
}

/// “Lisbon trip”, or "3 notes".
fn named(items: &[EntityMeta]) -> String {
    match items {
        [one] if !one.title.trim().is_empty() => format!("“{}”", one.title.trim()),
        _ => organize::counted(items, items.len()),
    }
}

impl MoveTo {
    pub(super) fn new(ids: Vec<String>) -> Self {
        Self {
            ids,
            loaded: PAGE,
            naming: false,
            items: Vec::new(),
        }
    }

    fn home(&self) -> Option<Home> {
        let kind = organize::container_of(&self.items.first()?.kind)?;
        self.items
            .iter()
            .all(|item| organize::container_of(&item.kind) == Some(kind))
            .then(|| home(kind))?
    }

    /// Where every item sits now: `None` when they sit in different places, and an empty id when
    /// they sit in none.
    fn present(&self) -> Option<&str> {
        let at = |item: &EntityMeta| item.parent_id.as_deref().unwrap_or_default().to_owned();
        let first = self.items.first()?;
        self.items
            .iter()
            .all(|item| at(item) == at(first))
            .then(|| first.parent_id.as_deref().unwrap_or_default())
    }

    fn failed(&self, b: &mut Build<'_>, sentence: &str) -> wire::Room {
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::move_to(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
            .build()
    }

    fn name_place(&self, b: &mut Build<'_>, home: &Home) -> wire::Room {
        let form = naming::name_form(b, home.kind, None, "", Handler::Tag("places".to_owned()));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&home.add)
            .ready(vec![form])
            .build()
    }

    fn go(&self, e: &Event<'_>, mut acts: Vec<Act>, parent: &str, said: &str) -> Outcome {
        acts.push(Act::new(
            "entity.move",
            json!({ "ids": self.ids, "parent": (!parent.is_empty()).then_some(parent) }),
        ));
        match e.door.act_together(&acts) {
            Ok(undo) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(said, undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn said(&self, place: &str) -> String {
        let what = named(&self.items);
        fill(&words::moved_to(EN), &[("what", &what), ("place", place)])
    }
}

impl RoomScreen for MoveTo {
    fn key(&self) -> String {
        organize::move_route(&self.ids)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.items.is_empty() {
            match organize::metas(b, &self.ids) {
                Ok(items) if items.len() == self.ids.len() => self.items = items,
                Ok(_) => return self.failed(b, &shared::read_failed(EN)),
                Err(sentence) => return self.failed(b, &sentence),
            }
        }
        let Some(home) = self.home() else {
            return self.failed(b, &words::nowhere(EN));
        };
        if self.naming {
            return self.name_place(b, &home);
        }
        let member = home.held.map_or("", |_| self.items[0].kind.as_str());
        let args = Args::new().text("kind", home.kind).text("member", member);
        let places = match b.pages(
            &entity::CONTAINERS_BY_KIND,
            &args,
            self.loaded,
            LastPage::Keep,
        ) {
            Ok(places) => places,
            Err(error) => return self.failed(b, &error.0),
        };
        let present = self.present().map(str::to_owned);
        let here = |id: &str| present.as_deref() == Some(id);
        let add = blocks::row(
            &mut b.sel,
            "organize/new",
            &home.add,
            Handler::Tag("new".to_owned()),
        )
        .mark(blocks::glyph_mark("Plus", home.hue))
        .into_block();
        let mut content = vec![
            blocks::section(&mut b.sel, "organize/add", "")
                .block(add)
                .into_block(),
        ];
        let mut rows: Vec<wire::RoomBlock> = places
            .rows
            .iter()
            .filter(|place| !self.ids.contains(&place.id))
            .map(|place| {
                let held = home
                    .held
                    .map(|say| say(EN, u64::try_from(place.held).unwrap_or_default()));
                let meta: Vec<String> = place.home.clone().into_iter().chain(held).collect();
                blocks::row(
                    &mut b.sel,
                    &format!("{PLACES}/{}", place.id),
                    &place.title,
                    if here(&place.id) {
                        Handler::Back
                    } else {
                        Handler::Tag(format!("use:{}", place.id))
                    },
                )
                .mark(mark(&home, place))
                .meta(&meta.join(" · "))
                .selected(here(&place.id))
                .into_block()
            })
            .collect();
        if let Some((title, mark)) = home.none {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    &format!("{PLACES}/{NONE}"),
                    &title,
                    if here("") {
                        Handler::Back
                    } else {
                        Handler::Tag(NONE.to_owned())
                    },
                )
                .mark(mark)
                .selected(here(""))
                .into_block(),
            );
        }
        if !rows.is_empty() {
            let mut section = blocks::section(&mut b.sel, PLACES, "").blocks(rows);
            if places.next.is_some() {
                section = section.next_page(&mut b.sel, "organize/more");
            }
            content.push(section.into_block());
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::move_to(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        let Some(home) = self.home() else {
            return Outcome::default();
        };
        match tag {
            "new" => self.naming = true,
            "places" => {
                self.naming = false;
                naming::forget(e);
            }
            "save" => {
                let Some(name) = naming::typed_name(e) else {
                    return Outcome::default();
                };
                let id = super::mint_uuid_v7(e.door.now_ms());
                let made = Act::new(
                    "container.create",
                    json!({ "id": id, "kind": home.kind, "title": name }),
                );
                return self.go(e, vec![made], &id, &self.said(&name));
            }
            NONE => {
                let n = u64::try_from(self.items.len()).unwrap_or(u64::MAX);
                let out = match home.kind {
                    "folder" => words::moved_out_of_folder(EN, n),
                    "notebook" => words::moved_out_of_notebook(EN, n),
                    _ => return self.go(e, Vec::new(), "", &self.said(&words::inbox(EN))),
                };
                let said = fill(&out, &[("what", &named(&self.items))]);
                return self.go(e, Vec::new(), "", &said);
            }
            _ => {
                if let Some(id) = tag.strip_prefix("use:") {
                    let said = self.said(&naming::title_of(e, id));
                    return self.go(e, Vec::new(), id, &said);
                }
                if tag.strip_prefix("next:") == Some(PLACES) {
                    self.loaded = self.loaded.saturating_add(PAGE);
                }
            }
        }
        Outcome::default()
    }
}
