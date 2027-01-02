//! What a PDF takes pages from, and the folder a new one goes in. Each sheet answers the room under it.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::cards::PageSource;
use centraid_domain::apps::{docs, entity, photos};
use centraid_domain::read::Args;
use centraid_search::{Answer as SearchAnswer, SearchRequest};

use super::super::blocks::{self, glyph};
use super::super::form::{self, Save};
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, LastPage, Outcome, RoomScreen};
use super::super::selector::Handler;
use super::{found, gives_pages, is_pdf, name_of, thumb, words};
use crate::strings::{Locale, docs as doc_words, moving, shared};

const EN: Locale = Locale::En;
pub(super) const SOURCES: &str = "docs/pages-from";
pub(super) const FOLDERS: &str = "docs/pdf-folder/";
pub(super) const SOURCE: &str = "source:";
pub(super) const FOLDER: &str = "folder:";
/// A PDF is opened before it is taken, so one that cannot give its pages says so where it was picked.
const PDF_SOURCE: &str = "pdf:";
const SEARCH: &str = "pages-from";
const MATCHES: usize = 20;
const NEWEST: usize = 12;

pub(super) struct Sources;

fn newest(b: &mut Build<'_>) -> Result<Vec<PageSource>, String> {
    let mut ids = Vec::new();
    for media_type in [super::PDF, "image/"] {
        let args = Args::new()
            .int("since", 0)
            .text("mt", media_type)
            .text("label", "");
        let page = b.run(&docs::LIBRARY, &args).map_err(|refused| refused.0)?;
        ids.extend(page.rows.into_iter().take(NEWEST).map(|doc| doc.id));
    }
    let page = b
        .run(&photos::LIBRARY_GRID, &Args::new())
        .map_err(|refused| refused.0)?;
    ids.extend(
        page.rows
            .into_iter()
            .filter(|photo| photo.form == "photo")
            .take(NEWEST)
            .map(|photo| photo.id),
    );
    in_order(b, &ids)
}

fn in_order(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<PageSource>, String> {
    let files = found(b, ids)?;
    Ok(ids
        .iter()
        .filter_map(|id| files.iter().find(|file| file.id == *id))
        .filter(|file| gives_pages(&file.media_type))
        .cloned()
        .collect())
}

fn matching(b: &mut Build<'_>, term: &str) -> Result<Vec<PageSource>, String> {
    let kinds = ["document", "photo"].map(str::to_owned);
    let request = SearchRequest::across(kinds, term, MATCHES).direct();
    let ids: Vec<String> = match b.door.search_page(&request).map_err(|refused| refused.0)? {
        SearchAnswer::Data { page, .. } => page.rows.into_iter().map(|hit| hit.id).collect(),
        _ => Vec::new(),
    };
    in_order(b, &ids)
}

fn row(b: &mut Build<'_>, file: &PageSource) -> wire::RoomBlock {
    let name = name_of(file).trim();
    let title = if name.is_empty() {
        words::untitled_photo(EN)
    } else {
        name.to_owned()
    };
    let kind = if is_pdf(&file.media_type) {
        doc_words::kind_pdf(EN)
    } else if file.document {
        doc_words::kind_image(EN)
    } else {
        words::untitled_photo(EN)
    };
    blocks::row(
        &mut b.sel,
        &format!("source/{}", file.id),
        &title,
        Handler::Tag(format!(
            "{}{}",
            if is_pdf(&file.media_type) {
                PDF_SOURCE
            } else {
                SOURCE
            },
            file.id
        )),
    )
    .meta(&kind)
    .mark(wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Thumb(thumb(file, String::new()))),
    })
    .into_block()
}

impl RoomScreen for Sources {
    fn key(&self) -> String {
        SOURCES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, SOURCES)
            .title(&words::add_pages(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        let term = b.ui.fields.value(SEARCH).unwrap_or("").trim().to_owned();
        let files = if term.is_empty() {
            newest(b)
        } else {
            matching(b, &term)
        };
        let files = match files {
            Ok(files) => files,
            Err(sentence) => {
                return sheet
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
            200,
        )
        .hint(&words::pick_search(EN))
        .build();
        let mut content = vec![form::form(vec![search], Vec::new(), Save::None)];
        for (id, heading, document) in [
            ("section/documents", words::pick_documents(EN), true),
            ("section/photos", words::pick_photos(EN), false),
        ] {
            let rows: Vec<_> = files
                .iter()
                .filter(|file| file.document == document)
                .map(|file| row(b, file))
                .collect();
            if !rows.is_empty() {
                content.push(
                    blocks::section(&mut b.sel, id, &heading)
                        .blocks(rows)
                        .into_block(),
                );
            }
        }
        if files.is_empty() {
            content.push(if term.is_empty() {
                blocks::empty(glyph("FileText", "docs"), &words::pick_none(EN), None)
            } else {
                blocks::no_match("docs", &term)
            });
        }
        sheet.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(id) = tag.strip_prefix(PDF_SOURCE) else {
            return if tag.starts_with(SOURCE) {
                Outcome::answer(tag)
            } else {
                Outcome::default()
            };
        };
        match e.door.pdf_form(id) {
            Ok(_) => Outcome::answer(&format!("{SOURCE}{id}")),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

pub(super) struct Folders {
    present: String,
    loaded: usize,
}

impl Folders {
    const PAGE: usize = entity::CONTAINERS_BY_KIND.decl.bound;

    pub(super) fn new(present: String) -> Self {
        Self {
            present,
            loaded: Self::PAGE,
        }
    }
}

impl RoomScreen for Folders {
    fn key(&self) -> String {
        format!("{FOLDERS}{}", self.present)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::folder(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        let args = Args::new()
            .text("kind", "folder")
            .text("member", "document");
        let places = match b.pages(
            &entity::CONTAINERS_BY_KIND,
            &args,
            self.loaded,
            LastPage::Keep,
        ) {
            Ok(places) => places,
            Err(refused) => {
                return sheet
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut rows = vec![
            blocks::row(
                &mut b.sel,
                "folder/none",
                &moving::no_folder(EN),
                Handler::Tag(FOLDER.to_owned()),
            )
            .mark(blocks::glyph_mark("FileText", "docs"))
            .selected(self.present.is_empty())
            .into_block(),
        ];
        rows.extend(places.rows.iter().map(|place| {
            blocks::row(
                &mut b.sel,
                &format!("folder/{}", place.id),
                &place.title,
                Handler::Tag(format!("{FOLDER}{}", place.id)),
            )
            .meta(place.home.as_deref().unwrap_or_default())
            .mark(blocks::glyph_mark("Folder", "docs"))
            .selected(self.present == place.id)
            .into_block()
        }));
        let mut section = blocks::section(&mut b.sel, "section/folders", "").blocks(rows);
        if places.next.is_some() {
            section = section.next_page(&mut b.sel, "section/folders/more");
        }
        sheet.ready(vec![section.into_block()]).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with(FOLDER) {
            return Outcome::answer(tag);
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(Self::PAGE);
        }
        Outcome::default()
    }
}
