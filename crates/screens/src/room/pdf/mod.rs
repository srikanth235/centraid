//! WORKING INSIDE A PDF. Each room keeps what the member did to the pages and sends it as one
//! change, so one save is one version of the document and one Undo.

mod combine;
mod fill;
mod find;
mod mark;
mod pages;
mod pick;
mod signature;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::cards::{self, PageSource};
use centraid_vault::pdf::{Change, Form, Point, Rect};
use serde_json::json;

use super::blocks::{self, glyph};
use super::door::Door;
use super::frame::room;
use super::screen::{Build, Event, Nav, Outcome, Registry};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, docs, fill, pdf as words, shared};

const EN: Locale = Locale::En;
const PDF: &str = "application/pdf";
/// The most files one command reads pages from, and the most changes it takes.
const MAX_FILES: usize = 32;
const MAX_CHANGES: usize = 256;

fn base_type(media_type: &str) -> String {
    media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

pub(super) fn is_pdf(media_type: &str) -> bool {
    base_type(media_type) == PDF
}

pub(super) fn gives_pages(media_type: &str) -> bool {
    is_pdf(media_type) || base_type(media_type).starts_with("image/")
}

fn route(id: &str, work: &str) -> String {
    format!("docs/doc/{id}/{work}")
}

pub(super) fn combine_route(ids: &[String]) -> String {
    format!("{}{}", combine::ROUTE, ids.join(","))
}

/// The number of files `Combine` takes from a selection.
pub(super) fn combines(count: usize) -> bool {
    (2..=MAX_FILES).contains(&count)
}

/// Find in document, where the phone can say where on a page the words stand.
pub(super) fn find_item(
    sel: &mut Sel,
    door: &dyn Door,
    at: &str,
    id: &str,
) -> Option<wire::RoomMenuItem> {
    door.finds_in_pdf().then(|| {
        let item = blocks::menu_item(
            sel,
            &format!("{at}/find"),
            &words::menu_find(EN),
            Handler::Open(route(id, "find")),
        );
        blocks::iconed_item(item, "Search")
    })
}

/// What a PDF's own menu adds.
pub(super) fn edit_menu(sel: &mut Sel, at: &str, id: &str) -> wire::RoomMenuItem {
    blocks::iconed_item(
        blocks::submenu(&words::menu_edit(EN), edit_items(sel, at, id)),
        "Pencil",
    )
}

fn edit_items(sel: &mut Sel, at: &str, id: &str) -> Vec<wire::RoomMenuItem> {
    [
        (
            "mark",
            words::menu_mark(EN),
            "Highlighter",
            route(id, "mark"),
        ),
        ("fill", words::menu_fill(EN), "FileEdit", route(id, "fill")),
        (
            "sign",
            words::menu_sign(EN),
            "Signature",
            route(id, "mark/sign"),
        ),
        ("pages", words::menu_pages(EN), "Copy", route(id, "pages")),
        (
            "combine",
            words::menu_combine(EN),
            "Layers",
            combine_route(&[id.to_owned()]),
        ),
    ]
    .into_iter()
    .map(|(name, label, icon, opens)| {
        let id = format!("{at}/{name}");
        blocks::iconed_item(
            blocks::menu_item(sel, &id, &label, Handler::Open(opens)),
            icon,
        )
    })
    .collect()
}

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(pick::SOURCES, || Box::new(pick::Sources))
        .with(Box::new(|key| {
            if let Some(ids) = key.strip_prefix(combine::ROUTE) {
                let ids = ids.split(',').map(str::to_owned).collect();
                return Some(Box::new(combine::Combine::new(ids)));
            }
            if let Some(present) = key.strip_prefix(pick::FOLDERS) {
                return Some(Box::new(pick::Folders::new(present.to_owned())));
            }
            let (id, work) = key.strip_prefix("docs/doc/")?.split_once('/')?;
            match work {
                "find" => Some(Box::new(find::Find::new(id.to_owned()))),
                "fill" => Some(Box::new(fill::Fill::new(id.to_owned()))),
                "mark" => Some(Box::new(mark::Marks::new(id.to_owned(), false))),
                "mark/sign" => Some(Box::new(mark::Marks::new(id.to_owned(), true))),
                "pages" => Some(Box::new(pages::Pages::new(id.to_owned()))),
                "signature" => Some(Box::new(signature::Signature::new(id.to_owned()))),
                _ => {
                    let (field, chosen) = work.strip_prefix("choose/")?.split_once('/')?;
                    Some(Box::new(fill::Choose::new(
                        id.to_owned(),
                        field.parse().ok()?,
                        chosen.parse().ok(),
                    )))
                }
            }
        }))
}

/// The PDF a room works on, as the core can edit it.
struct Open {
    file: PageSource,
    form: Form,
}

/// Why it cannot be worked on, for the page that says so.
struct Shut {
    title: String,
    sentence: String,
    away: bool,
}

fn found(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<PageSource>, String> {
    let mut rows = Vec::with_capacity(ids.len());
    for ids in ids.chunks(cards::BATCH) {
        let page = b
            .run(&cards::PAGE_SOURCES, &cards::args(ids))
            .map_err(|refused| refused.0)?;
        rows.extend(page.rows);
    }
    Ok(rows)
}

impl Open {
    /// Reads the document again only when it changed under a room that holds nothing unsaved.
    fn keep(
        b: &mut Build<'_>,
        id: &str,
        open: &mut Option<Self>,
        busy: bool,
    ) -> Result<bool, Shut> {
        let shut = |title: &str, sentence: String, away| Shut {
            title: title.to_owned(),
            sentence,
            away,
        };
        let file = found(b, &[id.to_owned()])
            .map_err(|sentence| shut("", sentence, false))?
            .into_iter()
            .next()
            .ok_or_else(|| shut("", words::not_found(EN), false))?;
        if let Some(held) = open.as_mut()
            && (busy || held.form.rev == file.rev)
        {
            held.file.title = file.title;
            return Ok(false);
        }
        *open = None;
        let title = name_of(&file).to_owned();
        let form = b.door.pdf_form(id).map_err(|refused| {
            let away = super::docs::not_on_this_phone(b.door, id, &file.blob);
            shut(&title, refused.0, away)
        })?;
        *open = Some(Self { file, form });
        Ok(true)
    }
}

fn name_of(file: &PageSource) -> &str {
    super::doc_kind::name_of(&file.title)
}

fn shut_page(b: &mut Build<'_>, key: &str, id: &str, shut: &Shut) -> wire::Room {
    let action = shut.away.then(|| {
        blocks::action(
            &mut b.sel,
            "shut/download",
            &docs::menu_download(EN),
            "Download",
            super::item_menu::download(id),
        )
    });
    let body = if shut.away || shut.title.is_empty() {
        String::new()
    } else {
        words::still_readable(EN)
    };
    room(wire::RoomKind::Editor, key)
        .title(&shut.title)
        .back(&mut b.sel, &shared::kit_dismiss(EN))
        .ready(vec![blocks::explained(
            glyph("FileText", "docs"),
            &shut.sentence,
            &body,
            action,
        )])
        .build()
}

/// The page a worked-on PDF shows, as its picture's file.
fn sheet_of(id: &str, blob: &str, media_type: &str, title: &str, page: u32) -> wire::RoomThumb {
    wire::RoomThumb {
        r#ref: id.to_owned(),
        alt: words_of_page(title, page),
        hue_key: "docs".to_owned(),
        content_hash: blob.to_owned(),
        media_type: media_type.to_owned(),
        text: String::new(),
    }
}

fn words_of_page(title: &str, page: u32) -> String {
    fill(
        &words::page_said(EN),
        &[("title", title), ("n", &page.to_string())],
    )
}

fn page_of(page: u32, pages: u32) -> String {
    if pages == 0 {
        return String::new();
    }
    fill(
        &words::page_of(EN),
        &[("n", &page.to_string()), ("count", &pages.to_string())],
    )
}

/// The page before and after, where there is one.
fn page_keys(sel: &mut Sel, page: &mut wire::RoomPdfPage) {
    let mut key = |id: &str, to: u32, label: String, icon: &str| {
        blocks::action(sel, id, &label, icon, Handler::Tag(format!("{TURN}{to}")))
    };
    if page.page > 1 {
        page.previous_page = Some(key(
            "page/previous",
            page.page - 1,
            words::previous_page(EN),
            "ChevronLeft",
        ));
    }
    if page.page < page.pages {
        page.next_page = Some(key(
            "page/next",
            page.page + 1,
            words::next_page(EN),
            "ChevronRight",
        ));
    }
}

const TURN: &str = "to-page:";

fn turned_to(tag: &str, pages: u32) -> Option<u32> {
    let page = tag.strip_prefix(TURN)?.parse().ok()?;
    (1..=pages).contains(&page).then_some(page)
}

fn rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

fn rect([x, y, w, h]: Rect) -> wire::RoomPdfRect {
    wire::RoomPdfRect { x, y, w, h }
}

fn strokes(strokes: &[Vec<Point>]) -> Vec<wire::RoomPdfStroke> {
    strokes
        .iter()
        .map(|stroke| wire::RoomPdfStroke {
            points: stroke
                .iter()
                .map(|&[x, y]| wire::RoomPdfPoint { x, y })
                .collect(),
        })
        .collect()
}

/// The same strokes with no more than `most` points in all, each keeping its ends.
fn thin(strokes: &[Vec<Point>], most: usize) -> Vec<Vec<Point>> {
    let points: usize = strokes.iter().map(Vec::len).sum();
    if points <= most {
        return strokes.to_vec();
    }
    let step = points.div_ceil(most.saturating_sub(strokes.len() * 2).max(1));
    strokes
        .iter()
        .map(|stroke| {
            let last = stroke.len().saturating_sub(1);
            stroke
                .iter()
                .enumerate()
                .filter(|(at, _)| at % step == 0 || *at == last)
                .map(|(_, point)| *point)
                .collect()
        })
        .collect()
}

fn thumb(file: &PageSource, alt: String) -> wire::RoomThumb {
    let (hue_key, content_hash, media_type) = if file.document {
        ("docs", file.blob.clone(), base_type(&file.media_type))
    } else {
        ("photos", String::new(), String::new())
    };
    wire::RoomThumb {
        r#ref: file.id.clone(),
        alt,
        hue_key: hue_key.to_owned(),
        content_hash,
        media_type,
        text: String::new(),
    }
}

/// One save: one version of the document and one Undo, and the room closes over it.
fn save(e: &Event<'_>, open: &Open, changes: Vec<Change>) -> Outcome {
    if changes.is_empty() {
        return Outcome::pop();
    }
    if changes.len() > MAX_CHANGES {
        return Outcome::refuse(&words::too_many_changes(EN));
    }
    let act = Act::new(
        "document.edit_pdf",
        json!({ "id": open.file.id, "expected_rev": open.form.rev, "changes": changes }),
    );
    match e.door.act(&act) {
        Ok(done) => Outcome {
            nav: Nav::Pop,
            ..Outcome::done(&done.sentence, done.undo)
        },
        Err(refused) => Outcome::refuse(&refused.0),
    }
}
