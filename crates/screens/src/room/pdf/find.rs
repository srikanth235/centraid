//! Words in one PDF. The stored text says which pages have them; the phone, which draws the page,
//! says where on it they stand.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::docs;
use centraid_domain::read::Args;
use centraid_domain::spelling::fold_like_index;

use super::super::blocks;
use super::super::form;
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Handler, Sel};
use super::{base_type, words};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const TERM: &str = "find";
const MAX_TERM: usize = 100;

struct Text {
    title: String,
    blob: String,
    media_type: String,
    /// Each page's words, folded; `None` until this phone has read the file.
    pages: Option<Vec<String>>,
}

pub(super) struct Find {
    id: String,
    text: Option<Text>,
    stale: bool,
    term: String,
    /// How often the words stand on each page.
    counts: Vec<u32>,
    /// Pages whose words the phone could not place, because they are in a picture.
    pictures: BTreeSet<u32>,
    page: u32,
    /// Which one stands out on `page`, from 1; none once the member turned the page by hand.
    at: Option<u32>,
}

fn flat(words: &str) -> String {
    fold_like_index(&words.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn index(page: u32) -> usize {
    page.saturating_sub(1) as usize
}

fn number(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1)
}

impl Find {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            text: None,
            stale: true,
            term: String::new(),
            counts: Vec::new(),
            pictures: BTreeSet::new(),
            page: 1,
            at: None,
        }
    }

    fn read(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        if !self.stale && self.text.is_some() {
            b.read(&docs::BY_ID.decl);
            return Ok(());
        }
        let doc = b
            .run(&docs::BY_ID, &Args::new().text("id", &self.id))
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| words::not_found(EN))?;
        let same = self
            .text
            .as_ref()
            .is_some_and(|text| text.blob == doc.blob && text.pages.is_some());
        let pages = if same {
            self.text.take().and_then(|text| text.pages)
        } else {
            doc.body_text
                .as_deref()
                .map(|words| words.split('\u{c}').map(flat).collect())
        };
        self.text = Some(Text {
            title: super::super::doc_kind::name_of(&doc.title).to_owned(),
            blob: doc.blob,
            media_type: doc.media_type,
            pages,
        });
        self.stale = false;
        if !same {
            self.term.clear();
            self.page = self.page.min(self.pages().max(1));
        }
        Ok(())
    }

    fn pages(&self) -> u32 {
        self.text
            .as_ref()
            .and_then(|text| text.pages.as_ref())
            .map_or(0, |pages| u32::try_from(pages.len()).unwrap_or(u32::MAX))
    }

    /// Counts the words again and stands on the nearest, from the page that is open.
    fn look_for(&mut self, typed: &str) {
        let term = flat(typed);
        if term == self.term {
            return;
        }
        self.pictures.clear();
        self.counts = self
            .text
            .as_ref()
            .and_then(|text| text.pages.as_ref())
            .filter(|_| !term.is_empty())
            .map(|pages| {
                pages
                    .iter()
                    .map(|page| u32::try_from(page.matches(&term).count()).unwrap_or(u32::MAX))
                    .collect()
            })
            .unwrap_or_default();
        self.term = term;
        self.at = None;
        self.step(true);
    }

    fn step(&mut self, forward: bool) {
        let here = index(self.page);
        let on_page = self.counts.get(here).copied().unwrap_or_default();
        match (self.at, forward) {
            (Some(at), true) if at < on_page => {
                self.at = Some(at + 1);
                return;
            }
            (Some(at), false) if at > 1 => {
                self.at = Some(at - 1);
                return;
            }
            (None, _) if on_page > 0 => {
                self.at = Some(if forward { 1 } else { on_page });
                return;
            }
            _ => {}
        }
        let count = self.counts.len();
        let next = (1..=count)
            .map(|away| {
                if forward {
                    (here + away) % count
                } else {
                    (here + count - away % count) % count
                }
            })
            .find(|&page| self.counts[page] > 0);
        if let Some(page) = next {
            self.page = number(page);
            self.at = Some(if forward { 1 } else { self.counts[page] });
        }
    }

    fn found(&mut self, found: &wire::RoomPdfFound) {
        if flat(&found.find) != self.term {
            return;
        }
        let Some(held) = self.counts.get_mut(index(found.page)) else {
            return;
        };
        if found.count == 0 {
            if *held > 0 {
                self.pictures.insert(found.page);
            }
            return;
        }
        *held = found.count;
        if found.page == self.page {
            self.at = self.at.map(|at| at.min(found.count));
        }
    }

    fn label(&self) -> String {
        if self.term.is_empty() {
            return String::new();
        }
        let count: u32 = self.counts.iter().sum();
        match self.at {
            _ if count == 0 => words::find_none(EN),
            None => words::find_found(EN, u64::from(count)),
            Some(at) => {
                let before: u32 = self.counts[..index(self.page)].iter().sum();
                fill(
                    &words::find_place(EN),
                    &[
                        ("n", &(before + at).to_string()),
                        ("count", &count.to_string()),
                    ],
                )
            }
        }
    }

    fn caption(&self) -> String {
        match self.text.as_ref().and_then(|text| text.pages.as_ref()) {
            None => words::find_unread(EN),
            Some(pages) if pages.iter().all(String::is_empty) => words::find_no_words(EN),
            _ if self.pictures.contains(&self.page) => words::find_picture(EN),
            _ => String::new(),
        }
    }

    fn bar(&self, sel: &mut Sel, field: wire::RoomField) -> wire::RoomFloatBar {
        let found = self.counts.iter().any(|count| *count > 0);
        let mut key =
            |id: &str, icon: &str, label: &str, handler: Handler, enabled: bool| wire::RoomAction {
                enabled,
                ..blocks::action(sel, id, label, icon, handler)
            };
        let tag = |tag: &str| Handler::Tag(tag.to_owned());
        wire::RoomFloatBar {
            field: Some(field),
            label: self.label(),
            keys: vec![
                key(
                    "find/previous",
                    "ArrowUp",
                    &words::previous_match(EN),
                    tag("previous"),
                    found,
                ),
                key(
                    "find/next",
                    "ArrowDown",
                    &words::next_match(EN),
                    tag("next"),
                    found,
                ),
                key(
                    "find/close",
                    "X",
                    &words::close_find(EN),
                    Handler::Back,
                    true,
                ),
            ],
            ..Default::default()
        }
    }
}

impl RoomScreen for Find {
    fn key(&self) -> String {
        super::route(&self.id, "find")
    }

    fn invalidate_reads(&mut self) {
        self.stale = true;
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Err(sentence) = self.read(b) {
            return room(wire::RoomKind::Editor, &self.key())
                .back(&mut b.sel, &shared::kit_dismiss(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        let field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            TERM,
            &words::menu_find(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TERM,
        )
        .hint(&words::find_hint(EN))
        .label_hidden()
        .focused()
        .build();
        let typed = b.ui.fields.value(TERM).unwrap_or_default().to_owned();
        self.look_for(&typed);
        let pages = self.pages();
        let text = self.text.as_ref().expect("the document was read");
        let mut page = wire::RoomPdfPage {
            selector_id: b.sel.on("page", Handler::Tag("page".to_owned())),
            file: Some(super::sheet_of(
                &self.id,
                &text.blob,
                &base_type(&text.media_type),
                &text.title,
                self.page,
            )),
            page: self.page,
            pages,
            find: if self.pictures.contains(&self.page) {
                String::new()
            } else {
                typed.split_whitespace().collect::<Vec<_>>().join(" ")
            },
            find_current: self.at.unwrap_or_default(),
            caption: self.caption(),
            ..Default::default()
        };
        super::page_keys(&mut b.sel, &mut page);
        let items = super::edit_items(&mut b.sel, "header/menu", &self.id);
        let menu = blocks::menu(
            "header/menu",
            vec![wire::RoomMenuSection {
                items,
                ..Default::default()
            }],
            &mut b.sel,
        );
        let bar = self.bar(&mut b.sel, field);
        room(wire::RoomKind::Editor, &self.key())
            .title(&text.title)
            .subtitle(&super::page_of(self.page, pages))
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .float_bar(bar)
            .ready(vec![blocks::block(wire::room_block::Kind::PdfPage(page))])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("previous", _) => self.step(false),
            ("next", _) => self.step(true),
            ("page", Input::Canvas(wire::room_canvas_event::Kind::PdfFound(found))) => {
                self.found(found);
            }
            _ => {
                if let Some(page) = super::turned_to(tag, self.pages()) {
                    self.page = page;
                    self.at = None;
                }
            }
        }
        Outcome::default()
    }
}
