//! Several PDFs and pictures as one new document, in the order they are listed.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::cards::PageSource;
use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use centraid_vault::pdf::Source;
use serde_json::json;

use super::super::blocks;
use super::super::door::Door;
use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::super::ui::Ui;
use super::{MAX_FILES, found, gives_pages, is_pdf, name_of, pick, words};
use crate::strings::{Locale, docs, fill, shared};

const EN: Locale = Locale::En;
pub(super) const ROUTE: &str = "docs/combine/";
const NAME: &str = "name";
const MAX_NAME_CHARS: usize = 200;

/// One file whose pages can be taken, and how many it has or why it has none to give.
pub(super) struct Piece {
    pub(super) file: PageSource,
    pub(super) pages: Result<usize, String>,
}

impl Piece {
    pub(super) fn load(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<Self>, String> {
        let files = found(b, ids)?;
        Ok(ids
            .iter()
            .filter_map(|id| files.iter().find(|file| file.id == *id))
            .map(|file| Self {
                pages: if !gives_pages(&file.media_type) {
                    Err(words::not_usable(EN))
                } else if is_pdf(&file.media_type) {
                    b.door
                        .pdf_form(&file.id)
                        .map(|form| form.pages.len())
                        .map_err(|refused| refused.0)
                } else {
                    Ok(1)
                },
                file: file.clone(),
            })
            .collect())
    }

    fn title(&self) -> String {
        let name = name_of(&self.file).trim();
        if name.is_empty() && !self.file.document {
            words::untitled_photo(EN)
        } else {
            name.to_owned()
        }
    }

    fn told(&self) -> String {
        match &self.pages {
            Err(sentence) => sentence.clone(),
            Ok(count) if is_pdf(&self.file.media_type) => fill(
                &words::pdf_pages(EN),
                &[("pages", &words::pages(EN, *count as u64))],
            ),
            Ok(_) if self.file.document => words::picture_page(EN),
            Ok(_) => words::photo_page(EN),
        }
    }
}

pub(super) struct Combine {
    ids: Vec<String>,
    wanted: Vec<String>,
    parts: Vec<(u32, Piece)>,
    next: u32,
    folder: Option<String>,
    changed: bool,
    started: bool,
}

impl Combine {
    pub(super) fn new(ids: Vec<String>) -> Self {
        Self {
            wanted: ids.clone(),
            ids,
            parts: Vec::new(),
            next: 0,
            folder: None,
            changed: false,
            started: false,
        }
    }

    fn take_in(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        if self.wanted.is_empty() {
            return Ok(());
        }
        let room = MAX_FILES.saturating_sub(self.parts.len());
        self.wanted.truncate(room);
        let pieces = Piece::load(b, &self.wanted)?;
        self.wanted.clear();
        for piece in pieces {
            self.next += 1;
            self.parts.push((self.next, piece));
        }
        if !self.started {
            self.started = true;
            let mut folders = self.parts.iter().map(|(_, piece)| {
                (piece.file.document)
                    .then(|| piece.file.parent_id.clone())
                    .flatten()
            });
            let first = folders.next().flatten();
            self.folder = first.filter(|first| folders.all(|other| other.as_ref() == Some(first)));
        }
        Ok(())
    }

    fn ready(&self) -> bool {
        !self.parts.is_empty() && self.parts.iter().all(|(_, piece)| piece.pages.is_ok())
    }

    fn row(&self, b: &mut Build<'_>, index: usize) -> wire::RoomBlock {
        let (key, piece) = &self.parts[index];
        let title = piece.title();
        let at = format!("part/{key}");
        let mut items = Vec::new();
        for (way, label, icon, can) in [
            ("up", words::move_up(EN), "ArrowUp", index > 0),
            (
                "down",
                words::move_down(EN),
                "ArrowDown",
                index + 1 < self.parts.len(),
            ),
        ] {
            if can {
                let id = format!("{at}/{way}");
                let handler = Handler::Tag(format!("{way}:{key}"));
                items.push(blocks::iconed_item(
                    blocks::menu_item(&mut b.sel, &id, &label, handler),
                    icon,
                ));
            }
        }
        let mut row = blocks::still_row(&mut b.sel, &at, &title)
            .meta(&piece.told())
            .remove_key(
                &mut b.sel,
                &format!("{at}/remove"),
                &fill(&words::leave_out(EN), &[("title", &title)]),
                Handler::Tag(format!("out:{key}")),
            );
        if piece.pages.is_err() {
            row = row.meta_tone(wire::RoomTone::Warning);
        }
        if !items.is_empty() {
            let menu = blocks::menu(
                &format!("{at}/menu"),
                vec![blocks::menu_section("", items)],
                &mut b.sel,
            );
            row = row
                .menu(menu)
                .grip(&mut b.sel, &format!("{at}/move"), &format!("move:{key}"));
        }
        row.into_block()
    }

    fn create(&self, e: &mut Event<'_>) -> Outcome {
        let name =
            e.ui.fields
                .value(NAME)
                .unwrap_or_default()
                .trim()
                .to_owned();
        if name.is_empty() {
            return Outcome::refuse(&docs::field_name_required(EN));
        }
        if let Some(why) = self
            .parts
            .iter()
            .find_map(|(_, piece)| piece.pages.as_ref().err())
        {
            return Outcome::refuse(why);
        }
        if self.parts.is_empty() {
            return Outcome::refuse(&words::not_found(EN));
        }
        let id = super::super::mint_uuid_v7(e.door.now_ms());
        let sources: Vec<Source> = self
            .parts
            .iter()
            .map(|(_, piece)| Source {
                id: piece.file.id.clone(),
                expected_rev: piece.file.rev,
                pages: None,
            })
            .collect();
        let act = Act::new(
            "document.create_pdf",
            json!({ "id": id, "title": name, "folder_id": self.folder, "sources": sources }),
        );
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: Nav::SwapCreated(format!("docs/doc/{id}")),
                ..Outcome::done(&done.sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for Combine {
    fn key(&self) -> String {
        super::combine_route(&self.ids)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Err(sentence) = self.take_in(b) {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::combine(EN))
                .back(&mut b.sel, &shared::kit_dismiss(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        let initial = self.parts.first().map_or_else(String::new, |(_, piece)| {
            fill(&words::combined_name(EN), &[("title", &piece.title())])
        });
        let name = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            NAME,
            &docs::field_name(EN),
            wire::RoomTextKind::Line,
            &initial,
            MAX_NAME_CHARS,
        )
        .required()
        .build();
        let named =
            b.ui.fields
                .value(NAME)
                .is_some_and(|name| !name.trim().is_empty());
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::create(EN),
                save: Handler::Tag("create".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: named && self.ready(),
                dirty: self.changed,
                drafted: false,
            },
        );
        let mut rows: Vec<_> = (0..self.parts.len())
            .map(|index| self.row(b, index))
            .collect();
        if self.parts.len() < MAX_FILES {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    "parts/add",
                    &words::add_another(EN),
                    Handler::Open(pick::SOURCES.to_owned()),
                )
                .mark(blocks::glyph_mark("Plus", "docs"))
                .add()
                .into_block(),
            );
        }
        let total: usize = self
            .parts
            .iter()
            .filter_map(|(_, piece)| piece.pages.as_ref().ok())
            .sum();
        let parts = blocks::section(&mut b.sel, "section/parts", &words::in_this_order(EN))
            .style(wire::RoomSectionStyle::Card)
            .count_label(&words::pages(EN, total as u64))
            .blocks(rows)
            .into_block();
        let folder = self.folder.as_deref().and_then(|id| {
            b.run(&entity::META_BY_ID, &Args::new().text("id", id))
                .ok()?
                .rows
                .into_iter()
                .next()
                .map(|folder| folder.title)
        });
        let place = blocks::row(
            &mut b.sel,
            "folder",
            &words::folder(EN),
            Handler::Open(format!(
                "{}{}",
                pick::FOLDERS,
                self.folder.as_deref().unwrap_or_default()
            )),
        )
        .trailing(
            &folder.unwrap_or_else(|| words::no_folder(EN)),
            wire::RoomTone::Neutral,
        )
        .chevron()
        .into_block();
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::combine(EN))
            .ready(vec![
                form::form(vec![name], Vec::new(), Save::Explicit(save)),
                parts,
                blocks::section(&mut b.sel, "section/folder", "")
                    .style(wire::RoomSectionStyle::Card)
                    .block(place)
                    .into_block(),
                blocks::quiet(&words::combine_note(EN)),
            ])
            .build()
    }

    fn unsaved(&self, ui: &Ui) -> bool {
        let _ = ui;
        self.changed
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "create" {
            return self.create(e);
        }
        let Some((verb, key)) = tag.split_once(':') else {
            return Outcome::default();
        };
        let Some(from) = key
            .parse::<u32>()
            .ok()
            .and_then(|key| self.parts.iter().position(|(part, _)| *part == key))
        else {
            return Outcome::default();
        };
        match (verb, input) {
            ("out", _) => {
                self.parts.remove(from);
            }
            ("up", _) if from > 0 => self.parts.swap(from, from - 1),
            ("down", _) if from + 1 < self.parts.len() => self.parts.swap(from, from + 1),
            ("move", Input::Option(before)) => {
                let part = self.parts.remove(from);
                let to = before
                    .strip_prefix("part/")
                    .and_then(|key| key.parse::<u32>().ok())
                    .and_then(|key| self.parts.iter().position(|(part, _)| *part == key))
                    .unwrap_or(self.parts.len());
                self.parts.insert(to, part);
            }
            _ => return Outcome::default(),
        }
        self.changed = true;
        Outcome::default()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.changed = true;
        if let Some(id) = answer.strip_prefix(pick::SOURCE) {
            self.wanted = vec![id.to_owned()];
        } else if let Some(id) = answer.strip_prefix(pick::FOLDER) {
            self.folder = (!id.is_empty()).then(|| id.to_owned());
        }
    }
}
