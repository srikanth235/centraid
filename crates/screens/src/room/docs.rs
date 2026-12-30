use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{docs as reads, entity as entity_reads};
use centraid_domain::read::{Args, Read};
use serde_json::json;

use super::blocks::{self, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use super::text_editor;
use super::writing::{self, Did, Writing};
use crate::kit::rich_text;
use crate::strings::{Locale, docs as words, fill, home as home_words, shared};

pub const DOCS: &str = "docs";
pub const FOLDERS: &str = "docs/folders";
pub const STARRED: &str = "docs/starred";
pub const FOLLOWED: &str = "docs/followed";
pub const ADD_SHEET: &str = "docs/add";
pub const NEW_FOLDER: &str = "docs/folders/new";
pub const NEW_TEXT: &str = "docs/new-text";
pub const TRASH: &str = "docs/trash";
/// What the editor's own sheets are opened under.
const ASKS: &str = "docs/ask/";

const EN: Locale = Locale::En;
const MAX_NAME_CHARS: usize = 200;
const MAX_BODY_CHARS: usize = 60_000;
const MAX_FOLDER_DEPTH: usize = 8;
const DAY_MS: i64 = 86_400_000;

const TYPE_FILTERS: [(&str, &str); 5] = [
    ("type/pdf", "application/pdf"),
    ("type/image", "image/"),
    ("type/text", "text/"),
    ("type/audio", "audio/"),
    ("type/video", "video/"),
];
const MODIFIED_FILTERS: [(&str, i64); 3] = [
    ("modified/week", 7),
    ("modified/month", 30),
    ("modified/year", 365),
];
const LABEL_FILTER: &str = "label/";
const VIEW_KEY: &str = "view.docs";
const VIEW_LIST: &str = "view/list";
const VIEW_GRID: &str = "view/grid";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Newest,
    Oldest,
    NameAz,
    NameZa,
    Kind,
    Size,
}

impl Sort {
    const ALL: [Self; 6] = [
        Self::Newest,
        Self::Oldest,
        Self::NameAz,
        Self::NameZa,
        Self::Kind,
        Self::Size,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Newest => "sort/changed-newest",
            Self::Oldest => "sort/changed-oldest",
            Self::NameAz => "sort/name-az",
            Self::NameZa => "sort/name-za",
            Self::Kind => "sort/kind-az",
            Self::Size => "sort/size-largest",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Newest => words::sort_changed_newest(EN),
            Self::Oldest => words::sort_changed_oldest(EN),
            Self::NameAz => words::sort_name_az(EN),
            Self::NameZa => words::sort_name_za(EN),
            Self::Kind => words::sort_kind_az(EN),
            Self::Size => words::sort_size_largest(EN),
        }
    }

    fn read(self) -> &'static Read<reads::DocRow> {
        match self {
            Self::Newest => &reads::LIBRARY,
            Self::Oldest => &reads::LIBRARY_OLDEST,
            Self::NameAz => &reads::LIBRARY_BY_TITLE,
            Self::NameZa => &reads::LIBRARY_BY_TITLE_DESC,
            Self::Kind => &reads::LIBRARY_BY_KIND,
            Self::Size => &reads::LIBRARY_BY_SIZE,
        }
    }
}

fn type_label(id: &str) -> String {
    match id {
        "type/pdf" => words::type_pdf(EN),
        "type/image" => words::type_image(EN),
        "type/text" => words::type_text(EN),
        "type/audio" => words::type_audio(EN),
        "type/video" => words::type_video(EN),
        _ => words::type_any(EN),
    }
}

fn modified_label(id: &str) -> String {
    match id {
        "modified/week" => words::modified_week(EN),
        "modified/month" => words::modified_month(EN),
        "modified/year" => words::modified_year(EN),
        _ => words::modified_any(EN),
    }
}

pub(super) fn kind_icon(kind: super::doc_kind::Kind) -> &'static str {
    use super::doc_kind::Kind;
    match kind {
        Kind::Image => "Image",
        Kind::Video => "Video",
        Kind::Audio => "Music",
        Kind::Spreadsheet => "Table",
        Kind::Pdf | Kind::Presentation | Kind::Document | Kind::Other => "FileText",
    }
}

fn badge(media_type: &str, title: &str) -> String {
    super::doc_kind::extension_of(title)
        .or_else(|| super::doc_kind::extension_for(media_type))
        .map_or_else(
            || super::doc_kind::kind_of(media_type, title).name(EN),
            |ext| ext.to_ascii_uppercase(),
        )
}

/// A size worth saying: nothing under a kilobyte.
pub(super) fn said_size(bytes: i64) -> Option<String> {
    (bytes >= 1_000).then(|| format_bytes(bytes))
}

/// "PDF · 2.1 MB", or the kind alone when the size says nothing.
pub(super) fn sized(kind: &str, bytes: i64) -> String {
    said_size(bytes).map_or_else(
        || kind.to_owned(),
        |size| {
            fill(
                &shared::footer_kind_size(EN),
                &[("kind", kind), ("size", &size)],
            )
        },
    )
}

fn folder_path(b: &mut Build<'_>, folder: &str) -> Vec<(String, String)> {
    let mut path = Vec::new();
    let mut next = Some(folder.to_owned());
    while let Some(id) = next.take() {
        if path.len() >= MAX_FOLDER_DEPTH {
            break;
        }
        let Some(meta) = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .filter(|meta| meta.kind == "folder")
        else {
            break;
        };
        next = meta.parent_id.clone();
        path.push((meta.id, meta.title));
    }
    path.reverse();
    path
}

fn breadcrumb<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    names.into_iter().fold(words::title(EN), |trail, name| {
        fill(
            &words::breadcrumb(EN),
            &[("parent", &trail), ("child", name)],
        )
    })
}

pub(super) fn folder_hint(door: &dyn Door) -> String {
    if door.platform() == "android" {
        words::connect_folder_android(EN)
    } else {
        words::connect_folder_ios(EN)
    }
}

pub(super) fn connected_folders_row(b: &mut Build<'_>) -> wire::RoomBlock {
    let count = b
        .run(&reads::FOLLOWED_FOLDERS_COUNT, &Args::new())
        .ok()
        .and_then(|answer| answer.rows.first().copied())
        .map_or_else(
            || shared::read_failed(EN),
            |n| words::folders_count(EN, n.unsigned_abs()),
        );
    blocks::row(
        &mut b.sel,
        "apps/folders",
        &words::followed_title(EN),
        Handler::Open(FOLLOWED.to_owned()),
    )
    .meta(&count)
    .chevron()
    .into_block()
}

fn docs_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
    let follow_rows = super::follow::items(b, "files");
    let sel = &mut b.sel;
    let tabs = vec![
        frame::tab(
            sel,
            "tab/recents",
            &words::tab_recents(EN),
            "Clock",
            active_tab == DOCS,
        ),
        frame::tab(
            sel,
            "tab/browse",
            &words::tab_browse(EN),
            "Folder",
            active_tab == FOLDERS,
        ),
        frame::tab(
            sel,
            "tab/starred",
            &words::tab_starred(EN),
            "Star",
            active_tab == STARRED,
        ),
    ];
    let more_items = vec![
        super::more::row(
            sel,
            "more/followed",
            &words::followed_title(EN),
            &words::more_followed_meta(EN),
            "Folder",
            Handler::Open(FOLLOWED.to_owned()),
        ),
        super::more::row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ),
        super::more::trash(sel, Handler::Open(TRASH.to_owned())),
    ];
    let more_menu = super::more::sheet(sel, &words::title(EN), follow_rows, more_items);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn handle_more_or_nav(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(outcome) = super::follow::handle(e, tag) {
        return Some(outcome);
    }
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/recents" => Some(Outcome::replace(DOCS)),
        "tab:tab/browse" => Some(Outcome::replace(FOLDERS)),
        "tab:tab/starred" => Some(Outcome::replace(STARRED)),
        "more:export" => Some(super::export::ask(
            "document.export_zip",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        _ => None,
    }
}

pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    let doc = match stored(e, id) {
        Ok(doc) => doc,
        Err(why) => return Outcome::refuse(&why),
    };
    let Some(path) = super::attachments::original_path(e.door, document_ref(id, doc.blob)) else {
        return Outcome::refuse(&shared::original_unavailable(EN));
    };
    let source = doc
        .original_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&doc.title);
    let mut name = centraid_vault::commands::note_portable::file_name(source);
    if std::path::Path::new(&name).extension().is_none()
        && let Some(ext) = super::doc_kind::extension_for(&doc.media_type)
    {
        name = centraid_vault::commands::note_portable::file_name(&format!("{name}.{ext}"));
    }
    super::export::share_items(
        vec![wire::ShellShareItem {
            name,
            media_type: doc.media_type,
            path,
            ..Default::default()
        }],
        &doc.title,
        &words::shared(EN),
        &[],
        false,
    )
}

fn document_ref(id: &str, content_id: String) -> wire::ContentRef {
    wire::ContentRef {
        content_id,
        owner_type: "document".to_owned(),
        owner_id: id.to_owned(),
        ..Default::default()
    }
}

pub(super) fn original(e: &mut Event<'_>, id: &str) -> Outcome {
    match stored(e, id) {
        Ok(doc) => super::export::download_original(e, &doc.blob),
        Err(why) => Outcome::refuse(&why),
    }
}

fn stored(e: &Event<'_>, id: &str) -> Result<reads::DocDetail, String> {
    let reader = e.door.reader().map_err(|_| shared::read_failed(EN))?;
    let found = reader
        .run(&reads::BY_ID, &Args::new().text("id", id))
        .map_err(|_| shared::read_failed(EN))?;
    found
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| words::not_found(EN))
}

pub(super) fn not_on_this_phone(door: &dyn Door, id: &str, blob: &str) -> bool {
    let located = door.call(&wire::Request {
        kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
            refs: vec![document_ref(id, blob.to_owned())],
        })),
    });
    matches!(
        located.map(|response| response.kind),
        Ok(Some(wire::response::Kind::ContentUrls(urls)))
            if urls.urls.first().is_some_and(|url| url.source == wire::ContentSource::None as i32)
    )
}

pub(super) fn preview_doc(e: &Event<'_>, id: &str, play_on_open: bool) -> Outcome {
    let doc = match stored(e, id) {
        Ok(doc) => doc,
        Err(why) => return Outcome::refuse(&why),
    };
    let details = || Outcome::push(&format!("docs/doc/{id}"));
    if play_on_open && !super::attachments::opens_directly(&doc.media_type, &doc.title) {
        return details();
    }
    super::attachments::preview_file(
        e,
        document_ref(id, doc.blob),
        doc.title,
        doc.media_type,
        play_on_open,
    )
    .unwrap_or_else(|| {
        if play_on_open {
            details()
        } else {
            Outcome::refuse(&shared::preview_unavailable(EN))
        }
    })
}

fn doc_tap(doc: &reads::DocRow, selecting: bool) -> Handler {
    if selecting {
        Handler::Pick(doc.id.clone())
    } else if super::attachments::opens_directly(&doc.media_type, &doc.title) {
        super::attachments::play_document(&doc.id)
    } else {
        Handler::Open(format!("docs/doc/{}", doc.id))
    }
}

fn doc_row_menu(sel: &mut Sel, prefix: &str, doc: &reads::DocRow) -> wire::RoomMenu {
    let id = &doc.id;
    let edit = editable_text(&doc.media_type, doc.size, doc.lead_text.as_deref())
        .then(|| Handler::Open(format!("docs/doc/{id}/edit")));
    let at = format!("{prefix}/{id}/menu");
    let pdf = super::pdf::is_pdf(&doc.media_type).then(|| super::pdf::edit_menu(sel, &at, id));
    let mut menu = doc_menu(sel, &at, id, doc.starred, false, edit).own_items(pdf);
    if super::attachments::opens_directly(&doc.media_type, &doc.title) {
        menu = menu.own(
            "details",
            &shared::kit_details(EN),
            "Info",
            Handler::Open(format!("docs/doc/{id}")),
        );
    }
    menu.share()
        .select(id)
        .trash(item_menu::to_trash(id, false))
        .build()
}

fn name_of(title: &str) -> &str {
    super::doc_kind::name_of(title)
}

fn is_text(media_type: &str) -> bool {
    media_type.to_ascii_lowercase().starts_with("text/")
}

// A file imported before text extraction can have a preview but no saved words. Editing
// that as an empty string would let the next autosave replace the original contents.
fn editable_text(media_type: &str, size: i64, text: Option<&str>) -> bool {
    use centraid_vault::commands::note::BODY_BUDGET_BYTES;
    is_text(media_type)
        && usize::try_from(size).is_ok_and(|bytes| bytes <= BODY_BUDGET_BYTES)
        && (size == 0 || text.is_some_and(|s| !s.is_empty() && s.len() <= BODY_BUDGET_BYTES))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowStyle {
    Library,
    InFolder,
}

fn build_doc_row(
    door: &dyn Door,
    sel: &mut Sel,
    doc: &reads::DocRow,
    style: RowStyle,
    selecting: bool,
    selected: bool,
) -> wire::RoomBlock {
    let prefix = "doc";
    let id = &doc.id;
    let tap = doc_tap(doc, selecting);
    let mut row =
        doc_look(door, sel, &format!("{prefix}/{id}"), doc, style, tap).selected(selected);
    if !selecting {
        let menu = doc_row_menu(sel, prefix, doc);
        row = row.menu(menu).swipe(
            sel,
            &format!("{prefix}/{id}/swipe"),
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
        );
    }
    row.into_block()
}

pub(super) fn library_look(
    door: &dyn Door,
    sel: &mut Sel,
    key: &str,
    doc: &reads::DocRow,
    tap: Handler,
) -> blocks::Row {
    if matches!(tap, Handler::OpenSearchResult(_))
        && super::attachments::opens_directly(&doc.media_type, &doc.title)
    {
        let row = doc_look(
            door,
            sel,
            key,
            doc,
            RowStyle::Library,
            super::attachments::play_document(&doc.id),
        );
        return row.menu(doc_row_menu(sel, "doc", doc));
    }
    doc_look(door, sel, key, doc, RowStyle::Library, tap)
}

fn doc_look(
    door: &dyn Door,
    sel: &mut Sel,
    key: &str,
    doc: &reads::DocRow,
    style: RowStyle,
    tap: Handler,
) -> blocks::Row {
    let row = blocks::row(sel, key, name_of(&doc.title), tap);
    let kind_and_size = sized(&badge(&doc.media_type, &doc.title), doc.size);
    match style {
        RowStyle::Library => {
            let glyph = kind_icon(super::doc_kind::kind_of(&doc.media_type, &doc.title));
            row.meta(&fill(
                &words::library_meta(EN),
                &[
                    ("file", &kind_and_size),
                    ("date", &super::said::day(EN, door, &doc.at)),
                ],
            ))
            .mark(preview_mark(doc, glyph))
        }
        RowStyle::InFolder => {
            row.trailing(&kind_and_size, wire::RoomTone::Neutral)
                .mark(blocks::glyph_mark(
                    kind_icon(super::doc_kind::kind_of(&doc.media_type, &doc.title)),
                    "docs",
                ))
        }
    }
}

fn build_doc_card(
    door: &dyn Door,
    sel: &mut Sel,
    doc: &reads::DocRow,
    selecting: bool,
    selected: bool,
) -> wire::RoomDocCard {
    let prefix = "doc";
    let id = &doc.id;
    let tap = doc_tap(doc, selecting);
    let badge = badge(&doc.media_type, &doc.title);
    let day = super::said::day(EN, door, &doc.at);
    let meta = match said_size(doc.size) {
        Some(size) => fill(
            &shared::footer_date_size(EN),
            &[("date", &day), ("size", &size.replace(' ', "\u{a0}"))],
        ),
        None => day,
    };
    let name = name_of(&doc.title);
    let kind = super::doc_kind::kind_of(&doc.media_type, &doc.title);
    let mark = kind_icon(kind);
    wire::RoomDocCard {
        selector_id: sel.on(format!("{prefix}/{id}"), tap),
        title: name.to_owned(),
        a11y_label: format!("{name}, {meta}"),
        meta,
        badge,
        glyph: Some(blocks::glyph(mark, "docs")),
        selected,
        menu: (!selecting).then(|| doc_row_menu(sel, prefix, doc)),
        thumb: preview(doc),
        picking: false,
    }
}

const TEXT_CARD_LINES: usize = 12;
const TEXT_CARD_CHARS: usize = 480;

fn text_card(whole: &str) -> Option<String> {
    if whole.lines().count() <= TEXT_CARD_LINES && whole.chars().count() <= TEXT_CARD_CHARS {
        return None;
    }
    let mut room = TEXT_CARD_CHARS;
    let mut shown = Vec::new();
    for line in whole.lines().take(TEXT_CARD_LINES) {
        let width = line.chars().count();
        if width >= room {
            let cut: String = line.chars().take(room).collect();
            let words = cut
                .rsplit_once(char::is_whitespace)
                .map_or("", |(kept, _)| kept);
            let kept = if shown.is_empty() && words.is_empty() {
                cut.as_str()
            } else {
                words
            };
            if kept.chars().any(char::is_alphanumeric) {
                shown.push(format!("{}…", kept.trim_end()));
                return Some(shown.join("\n"));
            }
            break;
        }
        room -= width;
        shown.push(line.to_owned());
    }
    shown.push("…".to_owned());
    Some(shown.join("\n"))
}

pub(super) const PREVIEW_MAX_BYTES: i64 = 25 * 1024 * 1024;

fn preview(doc: &reads::DocRow) -> Option<wire::RoomThumb> {
    let kind = super::doc_kind::kind_of(&doc.media_type, &doc.title);
    let text = doc.media_type.starts_with("text/");
    ((kind.drawn_whole() || text) && doc.size <= PREVIEW_MAX_BYTES && !doc.blob.is_empty()).then(
        || wire::RoomThumb {
            r#ref: doc.id.clone(),
            alt: name_of(&doc.title).to_owned(),
            hue_key: "docs".to_owned(),
            content_hash: doc.blob.clone(),
            media_type: doc.media_type.clone(),
            text: if text {
                preview_lines(doc.lead_text.as_deref().unwrap_or_default())
            } else {
                String::new()
            },
        },
    )
}

fn preview_lines(lead: &str) -> String {
    lead.lines().take(8).collect::<Vec<_>>().join("\n")
}

/// A row's picture is small: an image can be told at that size, a page of words cannot.
fn preview_mark(doc: &reads::DocRow, fallback: &str) -> wire::RoomMark {
    let image =
        super::doc_kind::kind_of(&doc.media_type, &doc.title) == super::doc_kind::Kind::Image;
    match image.then(|| preview(doc)).flatten() {
        Some(thumb) => wire::RoomMark {
            kind: Some(wire::room_mark::Kind::Thumb(thumb)),
        },
        None => blocks::glyph_mark(fallback, "docs"),
    }
}

fn selection_actions(
    sel: &mut Sel,
    ids: &[String],
    docs: &[reads::DocRow],
) -> Vec<wire::RoomMenuItem> {
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        super::selecting::act(ids, Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    let mut actions = vec![
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            super::selecting::page(ids, super::organize::route),
        ),
        blocks::menu_item(
            sel,
            "selection/star",
            &words::menu_star(EN),
            super::selecting::act(
                ids,
                Act::new("flag.set/starred", json!({ "flag": "starred", "ids": ids })),
            ),
        ),
        trash,
    ];
    if let Some(move_to) = super::organize::move_item(sel, "selection/move", "document", ids) {
        actions.insert(1, move_to);
    }
    let gives_pages = |id: &String| {
        docs.iter()
            .any(|doc| doc.id == *id && super::pdf::gives_pages(&doc.media_type))
    };
    if super::pdf::combines(ids.len()) && ids.iter().all(gives_pages) {
        actions.push(blocks::iconed_item(
            blocks::menu_item(
                sel,
                "selection/combine",
                &crate::strings::pdf::combine(EN),
                super::selecting::page(ids, super::pdf::combine_route),
            ),
            "Layers",
        ));
    }
    actions
}

fn add_key(room: frame::Frame, sel: &mut Sel, route: String) -> frame::Frame {
    room.key(
        sel,
        "header/add",
        wire::RoomKeyRole::Add,
        "Plus",
        &words::add_menu(EN),
        Handler::Open(route),
    )
}

struct Filters {
    media_type: &'static str,
    since_ms: i64,
    label: String,
}

impl Filters {
    fn of(ui: &super::ui::Ui, now_ms: i64) -> Self {
        let media_type = TYPE_FILTERS
            .iter()
            .find(|(id, _)| ui.is_filtered(id))
            .map_or("", |(_, prefix)| prefix);
        let since_ms = MODIFIED_FILTERS
            .iter()
            .find(|(id, _)| ui.is_filtered(id))
            .map_or(0, |(_, days)| now_ms.saturating_sub(days * DAY_MS));
        Self {
            media_type,
            since_ms,
            label: String::new(),
        }
    }

    fn args(&self) -> Args {
        Args::new()
            .int("since", self.since_ms)
            .text("mt", self.media_type)
            .text("label", self.label.clone())
    }
}

fn choice(sel: &mut Sel, id: &str, label: &str, on: bool) -> wire::RoomMenuItem {
    let mut item = blocks::menu_item(sel, id, label, Handler::Tag(format!("pick:{id}")));
    item.checked = on;
    item
}

fn as_list(door: &dyn Door) -> bool {
    door.device_get(VIEW_KEY)
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .is_some_and(|stored| stored["layout"] == VIEW_LIST)
}

struct DocsList {
    loaded: usize,
    sort: Sort,
    labels: Vec<(String, String)>,
}

impl Default for DocsList {
    fn default() -> Self {
        Self {
            loaded: 50,
            sort: Sort::Newest,
            labels: Vec::new(),
        }
    }
}

impl DocsList {
    fn filter_menu(&self, b: &mut Build<'_>) -> (wire::RoomMenu, Vec<wire::RoomMenuSection>) {
        let type_on = TYPE_FILTERS
            .iter()
            .map(|(id, _)| *id)
            .find(|id| b.ui.is_filtered(id));
        let mut types = vec![choice(
            &mut b.sel,
            "type/any",
            &words::type_any(EN),
            type_on.is_none(),
        )];
        for (id, _) in TYPE_FILTERS {
            let on = b.ui.is_filtered(id);
            types.push(choice(&mut b.sel, id, &type_label(id), on));
        }
        let modified_on = MODIFIED_FILTERS
            .iter()
            .map(|(id, _)| *id)
            .find(|id| b.ui.is_filtered(id));
        let mut modified = vec![choice(
            &mut b.sel,
            "modified/any",
            &words::modified_any(EN),
            modified_on.is_none(),
        )];
        for (id, _) in MODIFIED_FILTERS {
            let on = b.ui.is_filtered(id);
            modified.push(choice(&mut b.sel, id, &modified_label(id), on));
        }
        let label_on = self
            .labels
            .iter()
            .find(|(id, _)| b.ui.is_filtered(&format!("{LABEL_FILTER}{id}")));
        let mut labels = vec![choice(
            &mut b.sel,
            "label/any",
            &words::tag_any(EN),
            label_on.is_none(),
        )];
        for (id, title) in &self.labels {
            let key = format!("{LABEL_FILTER}{id}");
            let on = b.ui.is_filtered(&key);
            labels.push(choice(&mut b.sel, &key, title, on));
        }
        let sorts: Vec<_> = Sort::ALL
            .into_iter()
            .map(|sort| {
                let mut item = blocks::menu_item(
                    &mut b.sel,
                    sort.id(),
                    &sort.label(),
                    Handler::Tag(sort.id().to_owned()),
                );
                item.checked = self.sort == sort;
                item
            })
            .collect();
        let list = as_list(b.door);
        let views = [
            (VIEW_LIST, words::view_list(EN), list),
            (VIEW_GRID, words::view_grid(EN), !list),
        ]
        .into_iter()
        .map(|(id, label, on)| {
            let mut item = blocks::menu_item(&mut b.sel, id, &label, Handler::Tag(id.to_owned()));
            item.checked = on;
            item
        })
        .collect();
        let menu = blocks::menu(
            "docs-filter-menu",
            vec![
                blocks::menu_section(&words::filter_section_sort(EN), sorts),
                blocks::menu_section(&words::filter_section_view(EN), views),
            ],
            &mut b.sel,
        );
        let filters = vec![
            blocks::menu_section(&words::filter_type(EN), types),
            blocks::menu_section(&words::filter_modified(EN), modified),
            blocks::menu_section(&words::filter_tag(EN), labels),
        ];
        (menu, filters)
    }

    fn pick(&self, e: &mut Event<'_>, id: &str) {
        let group: Vec<String> = if id.starts_with("type/") {
            TYPE_FILTERS
                .iter()
                .map(|(id, _)| (*id).to_owned())
                .collect()
        } else if id.starts_with("modified/") {
            MODIFIED_FILTERS
                .iter()
                .map(|(id, _)| (*id).to_owned())
                .collect()
        } else {
            self.labels
                .iter()
                .map(|(label, _)| format!("{LABEL_FILTER}{label}"))
                .collect()
        };
        for other in &group {
            if other != id && e.ui.is_filtered(other) {
                e.ui.toggle_filter(other);
            }
        }
        if group.iter().any(|known| known == id) && !e.ui.is_filtered(id) {
            e.ui.toggle_filter(id);
        }
    }
}

impl RoomScreen for DocsList {
    fn key(&self) -> String {
        DOCS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let term = b.ui.search_term().trim().to_owned();
        self.labels = b
            .all(&centraid_domain::apps::notes::TAGS, &Args::new())
            .map(|tags| tags.into_iter().map(|tag| (tag.id, tag.title)).collect())
            .unwrap_or_default();
        let (rows, more) = if term.is_empty() {
            let mut filters = Filters::of(b.ui, b.door.now_ms());
            filters.label = self
                .labels
                .iter()
                .find(|(id, _)| b.ui.is_filtered(&format!("{LABEL_FILTER}{id}")))
                .map(|(id, _)| id.clone())
                .unwrap_or_default();
            match b.selectable(self.sort.read(), &filters.args(), self.loaded, |row| {
                (&row.id, row.starred)
            }) {
                Ok(answer) => (answer.rows, answer.next.is_some()),
                Err(err) => {
                    return room(wire::RoomKind::AppPlace, DOCS)
                        .title(&words::title(EN))
                        .band(docs_band(b, DOCS))
                        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        } else {
            (Vec::new(), false)
        };
        let total = b
            .run(&reads::LIBRARY_COUNT, &Args::new())
            .ok()
            .and_then(|answer| answer.rows.first().copied())
            .unwrap_or(0);

        if !term.is_empty()
            && let Err(sentence) = search_view::load(b.ui, b.door, &["document", "folder"], &term)
        {
            return room(wire::RoomKind::AppPlace, DOCS)
                .title(&words::title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .band(docs_band(b, DOCS))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }

        let ids: Vec<String> = if term.is_empty() {
            rows.iter().map(|r| r.id.clone()).collect()
        } else {
            search_view::selectable_ids(b.ui)
        };
        b.list(ids);

        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let filter_menu = self.filter_menu(b);

        let mut content = Vec::new();
        if !term.is_empty() {
            content = search_view::rows(b, selecting);
            if content.is_empty() {
                content.push(blocks::no_match("docs", &term));
            }
        } else if rows.is_empty() && b.ui.filtering() {
            content.push(blocks::empty(
                glyph("FileText", "docs"),
                &words::empty_filtered_body(EN),
                None,
            ));
        } else if rows.is_empty() {
            let add_label = words::add_document(EN);
            content.push(first::first_open(
                b,
                first::FirstOpen {
                    app: "docs",
                    icon: "Folder",
                    hue: "docs",
                    sentence: home_words::first_open_docs(EN),
                    action: (Handler::Open(ADD_SHEET.to_owned()), add_label, "Plus"),
                    also: None,
                },
            ));
        } else {
            let documents: Vec<wire::RoomBlock> = if as_list(b.door) {
                rows.iter()
                    .map(|row| {
                        let on = b.ui.is_picked(&row.id);
                        build_doc_row(b.door, &mut b.sel, row, RowStyle::Library, selecting, on)
                    })
                    .collect()
            } else {
                let cards = rows
                    .iter()
                    .map(|row| {
                        let on = b.ui.is_picked(&row.id);
                        build_doc_card(b.door, &mut b.sel, row, selecting, on)
                    })
                    .collect();
                vec![blocks::doc_cards(cards)]
            };
            let mut sec = blocks::section(&mut b.sel, "section/documents", "").blocks(documents);
            if more {
                sec = sec.next_page(&mut b.sel, "section/documents/more");
            }
            content.push(sec.into_block());
        }

        let sel_actions = selection_actions(&mut b.sel, &picked, &rows);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = docs_band(b, DOCS);
        let place = room(wire::RoomKind::AppPlace, DOCS)
            .title(&words::title(EN))
            .subtitle(&if total > 0 {
                words::docs_count(EN, u64::try_from(total).unwrap_or(0))
            } else {
                String::new()
            })
            .filter_select(&mut b.sel, filter_menu.0, filter_menu.1, b.ui);
        add_key(place, &mut b.sel, ADD_SHEET.to_owned())
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(out) = handle_more_or_nav(e, tag) {
            return out;
        }
        if let Some(id) = tag.strip_prefix("pick:") {
            self.pick(e, id);
            self.loaded = 50;
            return Outcome::default();
        }
        if tag == VIEW_LIST || tag == VIEW_GRID {
            return match e.door.device_put(
                VIEW_KEY,
                &serde_json::json!({ "v": 1, "layout": tag }).to_string(),
            ) {
                Ok(()) => Outcome::default(),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if let Some(sort) = Sort::ALL.into_iter().find(|sort| sort.id() == tag) {
            self.sort = sort;
            self.loaded = 50;
            return Outcome::default();
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        Outcome::default()
    }
}

fn search_results(b: &mut Build<'_>, key: &str) -> Option<wire::Room> {
    search_view::page(
        b,
        key,
        search_view::Results {
            title: &words::title(EN),
            placeholder: &words::search_placeholder(EN),
            kinds: &["document", "folder"],
            hue: "docs",
        },
        docs_band,
        |b| Ok(search_view::rows(b, false)),
    )
}

struct StarredList {
    loaded: usize,
}

impl RoomScreen for StarredList {
    fn key(&self) -> String {
        STARRED.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_results(b, STARRED) {
            return found;
        }
        let answer = match b.selectable(&reads::STARRED, &Args::new(), self.loaded, |row| {
            (&row.id, row.starred)
        }) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, STARRED)
                    .title(&words::starred_title(EN))
                    .band(docs_band(b, STARRED))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.list(answer.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let total = b
            .run(&reads::STARRED_COUNT, &Args::new())
            .ok()
            .and_then(|answer| answer.rows.first().copied())
            .map_or(0, |n| u64::try_from(n).unwrap_or(0));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let content = if answer.rows.is_empty() {
            vec![blocks::empty(
                glyph("Star", "docs"),
                &words::empty_starred_body(EN),
                None,
            )]
        } else {
            let docs: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_doc_row(b.door, &mut b.sel, row, RowStyle::Library, selecting, on)
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/starred", "").blocks(docs);
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/starred/more");
            }
            vec![sec.into_block()]
        };
        let sel_actions = selection_actions(&mut b.sel, &picked, &answer.rows);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = docs_band(b, STARRED);
        let place = room(wire::RoomKind::AppPlace, STARRED)
            .title(&words::starred_title(EN))
            .subtitle(&words::docs_count(EN, total));
        add_key(place, &mut b.sel, ADD_SHEET.to_owned())
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(out) = handle_more_or_nav(e, tag) {
            return out;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        Outcome::default()
    }
}

struct AddDocSheet {
    folder_id: Option<String>,
}

impl RoomScreen for AddDocSheet {
    fn key(&self) -> String {
        match &self.folder_id {
            Some(id) => format!("docs/add/in/{id}"),
            None => ADD_SHEET.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let text_route = match &self.folder_id {
            Some(id) => format!("docs/new-text/in/{id}"),
            None => NEW_TEXT.to_owned(),
        };
        let camera = b.door.has_camera();
        b.watch(&[super::follow::WATCH]);
        let can_connect = super::follow::status(b.door, "files")
            .is_none_or(|status| super::follow::blocked(&status).is_none());
        let mut item = |id: &str, label: String, icon: &str, handler: Handler| {
            blocks::iconed_item(blocks::menu_item(&mut b.sel, id, &label, handler), icon)
        };
        let mut items = Vec::new();
        if camera {
            items.push(item(
                "add/scan",
                words::add_scan(EN),
                "Camera",
                Handler::Tag("scan".to_owned()),
            ));
        }
        items.push(item(
            "add/file",
            words::add_choose_file(EN),
            "FileText",
            Handler::Tag("file".to_owned()),
        ));
        if can_connect {
            let mut connect = item(
                "add/connect-folder",
                words::add_connect_folder(EN),
                "Refresh",
                Handler::Tag("connect-folder".to_owned()),
            );
            connect.secondary = folder_hint(b.door);
            items.push(connect);
        }
        items.extend([
            item(
                "add/text",
                words::add_text_doc(EN),
                "FileEdit",
                Handler::Open(text_route),
            ),
            item(
                "add/folder",
                words::add_folder(EN),
                "FolderPlus",
                Handler::Tag("folder".to_owned()),
            ),
        ]);
        let menu = blocks::menu(
            "add/menu",
            vec![blocks::menu_section("", items)],
            &mut b.sel,
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::add_menu(EN))
            .ready(vec![blocks::menu_block(menu)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(mut outcome) = super::attachments::handle(e, tag, input) {
            if outcome
                .status
                .as_ref()
                .is_some_and(|status| !status.refused)
            {
                outcome.nav = super::screen::Nav::Pop;
            }
            return outcome;
        }
        match tag {
            "scan" => super::attachments::ask("scan", self.folder_id.as_deref().unwrap_or("")),
            "file" => super::attachments::ask("file", self.folder_id.as_deref().unwrap_or("")),
            "connect-folder" => super::follow::ask(e.door, wire::FollowVerb::Enrol, "files")
                .map_or_else(|refused| Outcome::refuse(&refused.0), |()| Outcome::pop()),
            "folder" => Outcome::swap(&match &self.folder_id {
                Some(id) => format!("docs/folders/new/in/{id}"),
                None => NEW_FOLDER.to_owned(),
            }),
            _ => Outcome::default(),
        }
    }
}

fn folder_summary(b: &mut Build<'_>, id: &str) -> (String, bool) {
    let Some(summary) = b
        .run(&reads::FOLDER_SUMMARY, &Args::new().text("folder", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
    else {
        return (shared::read_failed(EN), false);
    };
    let count = words::docs_here(EN, summary.documents.unsigned_abs());
    if summary.connected {
        (
            fill(
                &words::folder_subtitle(EN),
                &[
                    ("path", &crate::strings::follow::connected(EN)),
                    ("count", &count),
                ],
            ),
            true,
        )
    } else {
        (count, false)
    }
}

fn folder_menu(sel: &mut Sel, at: &str, id: &str, connected: bool) -> wire::RoomMenu {
    let mut menu = ItemMenu::new(sel, at, id).moves();
    if connected {
        menu = menu.own(
            "connected",
            &words::followed_title(EN),
            "Refresh",
            Handler::Open(FOLLOWED.to_owned()),
        );
    }
    menu.own(
        "rename",
        &crate::strings::naming::rename(EN),
        "Pencil",
        Handler::Open(super::naming::rename_route(id)),
    )
    .trash(super::trash::move_question("docs", id))
    .build()
}

fn folder_row(b: &mut Build<'_>, folder: &reads::FolderRow) -> wire::RoomBlock {
    let id = &folder.id;
    let (caption, connected) = folder_summary(b, id);
    let menu = folder_menu(&mut b.sel, &format!("folder/{id}/menu"), id, connected);
    blocks::row(
        &mut b.sel,
        &format!("folder/{id}"),
        &folder.title,
        Handler::Open(format!("docs/folder/{id}")),
    )
    .meta(&caption)
    .mark(blocks::glyph_mark("Folder", "docs"))
    .menu(menu)
    .into_block()
}

struct FoldersList {
    loaded: usize,
    folders_loaded: usize,
}

impl RoomScreen for FoldersList {
    fn key(&self) -> String {
        FOLDERS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_results(b, FOLDERS) {
            return found;
        }
        let read = b
            .pages(
                &reads::FOLDERS,
                &Args::new(),
                self.folders_loaded,
                LastPage::Keep,
            )
            .and_then(|folders| {
                let count = b.run(&reads::FOLDERS_COUNT, &Args::new())?;
                Ok((
                    folders,
                    count.rows.first().map_or(0, |count| count.unsigned_abs()),
                ))
            });
        let (folders, folder_count) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, FOLDERS)
                    .title(&words::browse_title(EN))
                    .band(docs_band(b, FOLDERS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let loose = match b.selectable(&reads::TOP_LEVEL, &Args::new(), self.loaded, |row| {
            (&row.id, row.starred)
        }) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, FOLDERS)
                    .title(&words::browse_title(EN))
                    .band(docs_band(b, FOLDERS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.list(loose.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let mut content = Vec::new();
        if folders.rows.is_empty() && loose.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_folder(EN),
                "FolderPlus",
                Handler::Open(NEW_FOLDER.to_owned()),
            );
            content.push(blocks::empty(
                glyph("Folder", "docs"),
                &words::empty_folders_body(EN),
                Some(add),
            ));
        } else {
            if !folders.rows.is_empty() {
                let rows: Vec<_> = folders.rows.iter().map(|f| folder_row(b, f)).collect();
                let mut sec =
                    blocks::section(&mut b.sel, "section/folders", &words::section_folders(EN))
                        .blocks(rows);
                if folders.next.is_some() {
                    sec = sec.next_page(&mut b.sel, "section/folders/more");
                }
                content.push(sec.into_block());
            }
            if !loose.rows.is_empty() {
                let rows: Vec<_> = loose
                    .rows
                    .iter()
                    .map(|row| {
                        let on = b.ui.is_picked(&row.id);
                        build_doc_row(b.door, &mut b.sel, row, RowStyle::Library, selecting, on)
                    })
                    .collect();
                let mut sec = blocks::section(
                    &mut b.sel,
                    "section/documents",
                    &words::section_documents(EN),
                )
                .blocks(rows);
                if loose.next.is_some() {
                    sec = sec.next_page(&mut b.sel, "section/documents/more");
                }
                content.push(sec.into_block());
            }
        }
        let sel_actions = selection_actions(&mut b.sel, &picked, &loose.rows);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = docs_band(b, FOLDERS);
        let place = room(wire::RoomKind::AppPlace, FOLDERS)
            .title(&words::browse_title(EN))
            .subtitle(&words::folders_count(EN, folder_count));
        add_key(place, &mut b.sel, ADD_SHEET.to_owned())
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(out) = handle_more_or_nav(e, tag) {
            return out;
        }
        if tag == "next:section/folders" {
            self.folders_loaded = self.folders_loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        Outcome::default()
    }
}

struct FolderDetail {
    id: String,
    loaded: usize,
    folders_loaded: usize,
}

impl FolderDetail {
    fn crumbs(&self, sel: &mut Sel, path: &[(String, String)]) -> Vec<wire::RoomCrumb> {
        let mut crumbs = vec![wire::RoomCrumb {
            label: words::title(EN),
            selector_id: sel.on("crumb/docs", Handler::Open(DOCS.to_owned())),
        }];
        crumbs.extend(path.iter().map(|(id, name)| wire::RoomCrumb {
            label: name.clone(),
            selector_id: if *id == self.id {
                String::new()
            } else {
                sel.on(
                    format!("crumb/{id}"),
                    Handler::Open(format!("docs/folder/{id}")),
                )
            },
        }));
        crumbs
    }
}

impl RoomScreen for FolderDetail {
    fn key(&self) -> String {
        format!("docs/folder/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let path = folder_path(b, &self.id);
        let Some((_, title)) = path.last().cloned() else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::browse_title(EN))
                .back(&mut b.sel, &words::browse_title(EN))
                .ready(vec![blocks::empty(
                    glyph("Folder", "docs"),
                    &words::folder_not_found(EN),
                    None,
                )])
                .build();
        };
        let parent = path
            .len()
            .checked_sub(2)
            .and_then(|i| path.get(i))
            .map_or_else(|| words::browse_title(EN), |(_, name)| name.clone());

        let home = Args::new().text("folder", &self.id);
        let read = b
            .pages(
                &reads::SUBFOLDERS,
                &home,
                self.folders_loaded,
                LastPage::Keep,
            )
            .and_then(|folders| {
                let docs = b.selectable(&reads::IN_FOLDER, &home, self.loaded, |row| {
                    (&row.id, row.starred)
                })?;
                Ok((folders, docs))
            });
        let (subfolders, docs) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&title)
                    .back(&mut b.sel, &parent)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        b.list(docs.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let add_in_folder = format!("docs/add/in/{}", self.id);
        let mut content = Vec::new();
        if subfolders.rows.is_empty() && docs.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_menu(EN),
                "",
                Handler::Open(add_in_folder.clone()),
            );
            content.push(blocks::empty(
                glyph("Folder", "docs"),
                &words::empty_folder_title(EN),
                Some(add),
            ));
        } else {
            let mut rows: Vec<_> = subfolders.rows.iter().map(|f| folder_row(b, f)).collect();
            let card = if subfolders.next.is_some() {
                blocks::section(&mut b.sel, "section/folders", "")
                    .blocks(rows)
                    .next_page(&mut b.sel, "section/folders/more")
            } else {
                rows.extend(docs.rows.iter().map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_doc_row(b.door, &mut b.sel, row, RowStyle::InFolder, selecting, on)
                }));
                let card = blocks::section(&mut b.sel, "section/documents", "").blocks(rows);
                if docs.next.is_some() {
                    card.next_page(&mut b.sel, "section/documents/more")
                } else {
                    card
                }
            };
            content.push(card.into_block());
        }

        let (mut caption, connected) = folder_summary(b, &self.id);
        if !connected && subfolders.rows.is_empty() && docs.rows.is_empty() {
            caption.clear();
        }
        let nested = path.len() > 1;
        let crumbs = if nested {
            self.crumbs(&mut b.sel, &path)
        } else {
            Vec::new()
        };
        let subtitle = if nested {
            let trail = breadcrumb(path.iter().map(|(_, name)| name.as_str()));
            if caption.is_empty() {
                trail
            } else {
                fill(
                    &words::folder_subtitle(EN),
                    &[("path", &trail), ("count", &caption)],
                )
            }
        } else {
            caption.clone()
        };
        let sel_actions = selection_actions(&mut b.sel, &picked, &docs.rows);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&subtitle)
            .crumbs(crumbs, &caption)
            .back(&mut b.sel, &parent);
        let menu = folder_menu(&mut b.sel, "header/menu", &self.id, connected);
        let page = page.menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu);
        add_key(page, &mut b.sel, add_in_folder)
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "next:section/folders" {
            self.folders_loaded = self.folders_loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        Outcome::default()
    }
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(DOCS, || Box::new(DocsList::default()))
        .exact(FOLDERS, || {
            Box::new(FoldersList {
                loaded: 50,
                folders_loaded: 50,
            })
        })
        .exact(STARRED, || Box::new(StarredList { loaded: 50 }))
        .exact(FOLLOWED, || Box::new(FollowedFoldersPage { loaded: 50 }))
        .exact(ADD_SHEET, || Box::new(AddDocSheet { folder_id: None }))
        .exact(NEW_FOLDER, || Box::new(NewFolderForm::new(None)))
        .exact(NEW_TEXT, || Box::new(TextDocForm::new_doc(None)))
        .with(Box::new(|key| {
            if let Some(rest) = key.strip_prefix(ASKS) {
                return writing::sheet(ASKS, rest);
            }
            if let Some(id) = key.strip_prefix("docs/add/in/") {
                return Some(Box::new(AddDocSheet {
                    folder_id: Some(id.to_owned()),
                }));
            }
            if let Some(id) = key.strip_prefix("docs/folders/new/in/") {
                return Some(Box::new(NewFolderForm::new(Some(id.to_owned()))));
            }
            if let Some(id) = key.strip_prefix("docs/new-text/in/") {
                return Some(Box::new(TextDocForm::new_doc(Some(id.to_owned()))));
            }
            if let Some(rest) = key.strip_prefix("docs/folder/") {
                return Some(Box::new(FolderDetail {
                    id: rest.to_owned(),
                    loaded: 50,
                    folders_loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix("docs/doc/") {
                if let Some(page) = super::timeline::resolve(
                    super::timeline::Kind::Doc,
                    "docs/doc",
                    rest,
                    &words::title(EN),
                ) {
                    return Some(page);
                }
                let (id, only_editing) = match rest.strip_suffix("/edit") {
                    Some(id) => (id, true),
                    None => (rest, false),
                };
                return Some(Box::new(DocDetail {
                    id: id.to_owned(),
                    editing: None,
                    only_editing,
                }));
            }
            None
        }))
}

fn draft_key(door: &dyn Door, kind: &str) -> Option<String> {
    let vault = door.vault_id();
    if vault.is_empty() {
        None
    } else {
        Some(format!("draft.{vault}.{kind}"))
    }
}

pub(super) fn format_bytes(bytes: i64) -> String {
    crate::kit::quantity::Quantity::bytes(bytes.max(0))
        .words(EN, crate::kit::quantity::UnitsPref::Metric)
}

struct NewFolderForm {
    parent_id: Option<String>,
    loaded_draft: bool,
    error: Option<String>,
    dirty: bool,
    drafted: bool,
}

impl NewFolderForm {
    fn new(parent_id: Option<String>) -> Self {
        Self {
            parent_id,
            loaded_draft: false,
            error: None,
            dirty: false,
            drafted: false,
        }
    }
}

impl RoomScreen for NewFolderForm {
    fn key(&self) -> String {
        match &self.parent_id {
            Some(id) => format!("docs/folders/new/in/{id}"),
            None => NEW_FOLDER.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded_draft {
            self.loaded_draft = true;
            if let Some(key) = draft_key(b.door, "folder")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(name) = val
                    .get("fields")
                    .and_then(|f| f.get("name"))
                    .and_then(|v| v.as_str())
            {
                self.drafted = true;
                b.ui.fields.get_or("name", name);
            }
        }
        let mut name_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::field_folder_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required();
        if let Some(err) = &self.error {
            name_field = name_field.error(err);
        }
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let name_val = b.ui.fields.value("name").unwrap_or("");
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: !name_val.trim().is_empty(),
                dirty: self.dirty,
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let block = form::ready_to_type(
            form::form(vec![name_field.build()], Vec::new(), Save::Explicit(save)),
            true,
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::new_folder_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "cancel" {
            if let Some(key) = draft_key(e.door, "folder") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "name" && matches!(input, Input::Text(_)) {
            self.dirty = true;
            if let Some(key) = draft_key(e.door, "folder") {
                let payload = json!({
                    "v": 1,
                    "kind": "folder",
                    "fields": { "name": e.ui.fields.value("name").unwrap_or("") },
                    "saved_at": e.door.now_ms(),
                });
                self.drafted = e.door.device_put(&key, &payload.to_string()).is_ok();
            }
            return Outcome::default();
        }
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_name_required(EN));
                return Outcome::default();
            }
            let id = mint_uuid_v7(e.door.now_ms());
            let mut input = json!({ "id": id, "kind": "folder", "title": name });
            if let Some(parent) = &self.parent_id {
                input["parent"] = json!(parent);
            }
            match e.door.act(&Act::new("container.create", input)) {
                Ok(done) => {
                    if let Some(key) = draft_key(e.door, "folder") {
                        let _ = e.door.device_delete(&key);
                    }
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    return out;
                }
                Err(refused) => return Outcome::refuse(&refused.0),
            }
        }
        Outcome::default()
    }
}

/// A new text document: a name and words, kept as a draft until Save. An existing one is edited
/// in place on its page ([`DocDetail`]).
struct TextDocForm {
    folder_id: Option<String>,
    initialized: bool,
    error: Option<String>,
    dirty: bool,
    drafted: bool,
}

impl TextDocForm {
    fn new_doc(folder_id: Option<String>) -> Self {
        Self {
            folder_id,
            initialized: false,
            error: None,
            dirty: false,
            drafted: false,
        }
    }
}

impl RoomScreen for TextDocForm {
    fn key(&self) -> String {
        match &self.folder_id {
            Some(folder) => format!("docs/new-text/in/{folder}"),
            None => NEW_TEXT.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.initialized {
            self.initialized = true;
            if let Some(key) = draft_key(b.door, "document")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(fields) = val.get("fields")
            {
                self.drafted = true;
                if let Some(name) = fields.get("name").and_then(|v| v.as_str()) {
                    b.ui.fields.get_or("name", name);
                }
                if let Some(body) = fields.get("body").and_then(|v| v.as_str()) {
                    b.ui.fields.get_or("body", body);
                }
            }
        }
        let mut name_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::field_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required();
        if let Some(err) = &self.error {
            name_field = name_field.error(err);
        }
        let body_sheet = super::mention::take(b, "body");
        let body_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "body",
            &words::field_body(EN),
            wire::RoomTextKind::Source,
            "",
            MAX_BODY_CHARS,
        )
        .mentions(body_sheet);
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let name_val = b.ui.fields.value("name").unwrap_or("");
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: !name_val.trim().is_empty(),
                dirty: self.dirty,
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        ));
        let block = form::ready_to_type(
            form::form(
                vec![name_field.build(), body_field.build()],
                Vec::new(),
                save,
            ),
            true,
        );
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::new_text_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "cancel" {
            if let Some(key) = draft_key(e.door, "document") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        let picked = super::mention::pick(&mut e.ui.fields, "body", tag) == Some(true);
        if picked || tag == "name" || tag == "body" {
            self.dirty = true;
            if let Some(key) = draft_key(e.door, "document") {
                let payload = json!({
                    "v": 1,
                    "kind": "document",
                    "fields": {
                        "name": e.ui.fields.value("name").unwrap_or(""),
                        "body": e.ui.fields.value("body").unwrap_or(""),
                    },
                    "saved_at": e.door.now_ms(),
                });
                self.drafted = e.door.device_put(&key, &payload.to_string()).is_ok();
            }
            return Outcome::default();
        }
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_name_required(EN));
                return Outcome::default();
            }
            let body = e.ui.fields.value("body").unwrap_or("").to_owned();
            let id = mint_uuid_v7(e.door.now_ms());
            let mut input = json!({
                "id": id,
                "title": name,
                "body_text": body,
                "media_type": "text/plain",
                "mentions": e.ui.fields.pins("body"),
            });
            if let Some(folder) = &self.folder_id {
                input["folder_id"] = json!(folder);
            }
            return match e.door.act(&Act::new("document.create_text", input)) {
                Ok(done) => {
                    if let Some(key) = draft_key(e.door, "document") {
                        let _ = e.door.device_delete(&key);
                    }
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

/// A document's page. A text document's words are edited in place, as a note's are: a tap on them
/// opens the editor, each pause saves, and the vault folds a visit's saves into one version.
struct DocDetail {
    id: String,
    editing: Option<TextEdit>,
    only_editing: bool,
}

struct DocTaps {
    editable: bool,
}

impl rich_text::Taps for DocTaps {
    fn link(&mut self, _: &mut Sel, _: &str) -> rich_text::LinkTarget {
        rich_text::LinkTarget::still(wire::RoomRichSpanKind::Link)
    }

    fn check(&mut self, sel: &mut Sel, line: usize) -> String {
        if !self.editable {
            return String::new();
        }
        sel.on(
            format!("check/{line}"),
            Handler::Tag(format!("check:{line}")),
        )
    }
}

/// The words of a text document while they are being edited on its page.
struct TextEdit {
    writing: Writing,
    expected_rev: Option<i64>,
    autosave_phase: wire::RoomAutosavePhase,
    asking: bool,
}

/// A document whose text is Markdown, read as such; any other text is drawn as written.
/// A trashed document's page: the file or its text, with no way to open or change it.
pub(super) fn still(
    b: &mut Build<'_>,
    id: &str,
    title: &str,
    file: &centraid_domain::apps::shared::TrashedFile,
) -> Vec<wire::RoomBlock> {
    let kind = super::doc_kind::kind_of(&file.media_type, title);
    let mut content = Vec::new();
    if file.body.is_empty() && not_on_this_phone(b.door, id, &file.blob) {
        content.push(blocks::placeholder_card(&words::missing(EN)));
    } else if kind.drawn_whole() {
        content.push(blocks::media_block(whole_page(
            &mut b.sel,
            wire::RoomThumb {
                r#ref: id.to_owned(),
                alt: name_of(title).to_owned(),
                hue_key: "docs".to_owned(),
                content_hash: file.blob.clone(),
                media_type: file.media_type.clone(),
                text: String::new(),
            },
            kind,
        )));
    } else if !file.body.is_empty() {
        let text = text_card(&file.body).unwrap_or_else(|| file.body.clone());
        content.push(if is_markdown(&file.media_type, title) {
            super::timeline::still_text(&text)
        } else {
            blocks::prose(&text)
        });
    }
    content.push(blocks::inline_facts(vec![blocks::fact(
        &kind.name(EN),
        &said_size(file.size).unwrap_or_default(),
        wire::RoomFactKind::Text,
    )]));
    content
}

fn whole_page(
    sel: &mut Sel,
    thumb: wire::RoomThumb,
    kind: super::doc_kind::Kind,
) -> wire::RoomMedia {
    let drawn = if kind == super::doc_kind::Kind::Image {
        wire::RoomMediaKind::Image
    } else {
        wire::RoomMediaKind::File
    };
    let mut page = blocks::media(
        sel,
        "doc/preview",
        drawn,
        thumb,
        Handler::Tag("preview".to_owned()),
    );
    if kind == super::doc_kind::Kind::Pdf {
        page.aspect_milli = 334 * 1_000 / 396;
    }
    page
}

fn is_markdown(media_type: &str, title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    media_type.to_ascii_lowercase().contains("markdown")
        || lower.ends_with(".md")
        || lower.ends_with(".markdown")
}

impl DocDetail {
    /// Flip one checklist item in the document's text and save it as an edit of the document.
    fn toggle(&mut self, e: &mut Event<'_>, line: &str) -> Outcome {
        let Ok(reader) = e.door.reader() else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let doc = reader
            .run(&reads::BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next());
        let rev = reader
            .run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            )
            .ok()
            .and_then(|answer| answer.rows.first().map(|row| row.seq));
        let flipped = doc.as_ref().and_then(|doc| {
            let body = doc.body_text.as_deref()?;
            rich_text::toggle(body, line.parse().ok()?)
        });
        let (Some(doc), Some(rev), Some(body)) = (doc, rev, flipped) else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let input = json!({
            "id": self.id,
            "title": doc.title,
            "body_text": body,
            "expected_rev": rev,
        });
        match e.door.act(&Act::new("document.edit", input).quiet()) {
            Ok(done) => Outcome::done(&done.sentence, done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    /// The page becomes its words' editor, from the words and version it holds, at the place `tapped`
    /// in them.
    fn start_editing(
        &mut self,
        door: &dyn Door,
        tapped: Option<&wire::RoomProseTapped>,
    ) -> Outcome {
        let Ok(reader) = door.reader() else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let doc = reader
            .run(&reads::BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next());
        let rev = reader
            .run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            )
            .ok()
            .and_then(|answer| answer.rows.first().map(|row| row.seq));
        let Some(doc) =
            doc.filter(|doc| editable_text(&doc.media_type, doc.size, doc.body_text.as_deref()))
        else {
            return Outcome::refuse(&words::not_found(EN));
        };
        let body = doc.body_text.unwrap_or_default();
        let markdown = is_markdown(&doc.media_type, &doc.title);
        let caret = tapped.map(|tap| {
            if markdown {
                rich_text::place(&body, tap.line, tap.within)
            } else {
                tap.within
            }
        });
        let mut writing = Writing::new(String::new(), body, !markdown);
        if let Some(caret) = caret {
            writing.place_at(caret);
        }
        self.editing = Some(TextEdit {
            writing,
            expected_rev: rev,
            autosave_phase: wire::RoomAutosavePhase::Clean,
            asking: false,
        });
        Outcome::default()
    }

    /// Save what the editor holds, as one more autosave of this visit.
    fn autosave(&mut self, door: &dyn Door) -> Outcome {
        let Some(edit) = self.editing.as_mut() else {
            return Outcome::default();
        };
        let Some(expected_rev) = edit.expected_rev else {
            edit.autosave_phase = wire::RoomAutosavePhase::Refused;
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let pins: Vec<serde_json::Value> = edit
            .writing
            .pins
            .iter()
            .map(|(title, id)| json!({ "title": title, "id": id }))
            .collect();
        let input = json!({
            "id": self.id,
            "body_text": edit.writing.body(),
            "expected_rev": expected_rev,
            "mentions": pins,
        });
        match door.act(&Act::new("document.edit", input).quiet()) {
            Ok(done) => {
                if let Some(rev) = done.output.as_ref().and_then(|value| value["rev"].as_i64()) {
                    edit.expected_rev = Some(rev);
                }
                edit.autosave_phase = wire::RoomAutosavePhase::Saved;
                Outcome::default()
            }
            Err(refused) => {
                edit.autosave_phase = wire::RoomAutosavePhase::Refused;
                Outcome::refuse(&refused.0)
            }
        }
    }

    /// The editor's events: an edit saves, a trigger opens the `@` sheet, a pick writes `[[Title]]`.
    fn on_editor(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
        let edit = self.editing.as_mut()?;
        if tag == "editor" {
            return Some(match input {
                Input::Canvas(wire::room_canvas_event::Kind::NoteEdit(edited)) => {
                    if edit.writing.accept_edit(edited.seq)
                        && edit.writing.typed("", &edited.body, edited.caret)
                    {
                        self.autosave(e.door)
                    } else {
                        Outcome::default()
                    }
                }
                Input::Canvas(wire::room_canvas_event::Kind::NoteFormat(asked)) => {
                    if !edit.writing.accept_edit(asked.seq) {
                        return Some(Outcome::default());
                    }
                    match edit.writing.format(asked, ASKS) {
                        Did::Nothing | Did::Photo => Outcome::default(),
                        Did::Ask(route) => Outcome::push(&route),
                        Did::Changed | Did::Removed(_) => self.autosave(e.door),
                    }
                }
                Input::Canvas(wire::room_canvas_event::Kind::NoteTrigger(typed)) => {
                    edit.writing.trigger(typed);
                    Outcome::default()
                }
                _ => Outcome::default(),
            });
        }
        let picked = tag.strip_prefix("suggest:")?;
        Some(if edit.writing.pick_item(picked) {
            self.autosave(e.door)
        } else {
            Outcome::refuse(&shared::read_failed(EN))
        })
    }

    /// The page while its words are being edited: the editor alone, under the text editors' bar.
    fn editing_room(
        &mut self,
        b: &mut Build<'_>,
        name: &str,
        menu: wire::RoomMenu,
    ) -> Option<wire::Room> {
        let key = format!("{}/editing", self.key());
        if self.editing.as_ref()?.asking {
            return Some(text_editor::ask_before_dropping(b, &key));
        }
        let edit = self.editing.as_ref()?;
        let phase = edit.autosave_phase;
        let suggest = edit
            .writing
            .trigger
            .clone()
            .map(|(trig, query)| super::mention::sheet(b, "suggest", trig, query));
        let editor_sel = blocks::canvas(&mut b.sel, "editor", "editor");
        let (_, parts) = edit.writing.drawn(&mut b.sel, &mut rich_text::Still);
        let (caret, caret_end) = edit.writing.selection();
        let [undo, redo] = edit.writing.turns(&mut b.sel);
        let editor = blocks::note_editor(wire::RoomNoteEditor {
            keys: writing::keys(&mut b.sel, false),
            undo,
            redo,
            parts,
            selector_id: editor_sel,
            body: edit.writing.body().to_owned(),
            accepted_seq: edit.writing.accepted_seq,
            focused: true,
            autosave: Some(text_editor::saved(phase, &shared::autosave_not_saved(EN))),
            suggest,
            body_only: true,
            caret,
            caret_end,
            ..Default::default()
        });
        Some(
            text_editor::bar(
                b,
                &key,
                name,
                &words::title(EN),
                phase == wire::RoomAutosavePhase::Refused,
            )
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .ready(vec![editor])
            .build(),
        )
    }
}

fn open_row(sel: &mut Sel, kind: super::doc_kind::Kind) -> wire::RoomBlock {
    blocks::row(
        sel,
        "doc/open",
        &shared::kit_open(EN),
        Handler::Tag("preview".to_owned()),
    )
    .mark(blocks::glyph_mark(kind_icon(kind), DOCS))
    .into_block()
}

fn doc_menu<'a>(
    sel: &'a mut Sel,
    at: &str,
    id: &str,
    starred: bool,
    missing: bool,
    edit: Option<Handler>,
) -> ItemMenu<'a> {
    let mut menu = ItemMenu::new(sel, at, id).star(starred).tag().link();
    if let Some(edit) = edit {
        menu = menu.own("edit", &words::menu_edit(EN), "Pencil", edit);
    }
    menu = menu.moves().own(
        "about",
        &shared::people_about_menu(EN),
        "User",
        Handler::Open(super::person_links::picker_route(
            super::person_links::Tie::About,
            id,
        )),
    );
    if missing {
        menu = menu.own(
            "download",
            &words::menu_download(EN),
            "Download",
            item_menu::download(id),
        );
    }
    menu.widget().history(&format!("docs/doc/{id}"))
}

impl RoomScreen for DocDetail {
    fn key(&self) -> String {
        let page = format!("docs/doc/{}", self.id);
        if self.only_editing {
            format!("{page}/edit")
        } else {
            page
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let detail = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(doc) = detail else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![blocks::empty(
                    glyph("FileText", "docs"),
                    &words::not_found(EN),
                    None,
                )])
                .build();
        };

        if self.only_editing && self.editing.is_none() {
            self.start_editing(b.door, None);
        }
        if self.editing.is_some() {
            let menu = doc_menu(
                &mut b.sel,
                "header/menu",
                &self.id,
                doc.starred,
                false,
                None,
            )
            .share()
            .trash(Handler::Tag("trash".to_owned()))
            .build();
            if let Some(editing) = self.editing_room(b, name_of(&doc.title), menu) {
                return editing;
            }
        }

        let mut content = Vec::new();
        let kind = super::doc_kind::kind_of(&doc.media_type, &doc.title);
        let missing = doc.body_text.as_deref().unwrap_or_default().is_empty()
            && not_on_this_phone(b.door, &self.id, &doc.blob);
        if missing {
            content.push(blocks::placeholder_card(&words::missing(EN)));
        } else if kind.drawn_whole() {
            let thumb = wire::RoomThumb {
                r#ref: self.id.clone(),
                alt: name_of(&doc.title).to_owned(),
                hue_key: "docs".to_owned(),
                content_hash: doc.blob.clone(),
                media_type: doc.media_type.clone(),
                text: String::new(),
            };
            let mut preview = whole_page(&mut b.sel, thumb, kind);
            if kind == super::doc_kind::Kind::Pdf {
                preview.open_label = words::open_pdf(EN);
                if let Some(thumb) = preview.thumb.as_mut() {
                    "application/pdf".clone_into(&mut thumb.media_type);
                }
            }
            content.push(blocks::media_block(preview));
        } else if !doc.media_type.to_ascii_lowercase().starts_with("text/") {
            content.push(open_row(&mut b.sel, kind));
        }
        let text_doc = is_text(&doc.media_type);
        let editable = editable_text(&doc.media_type, doc.size, doc.body_text.as_deref());
        let markdown = is_markdown(&doc.media_type, &doc.title);
        let whole = doc.body_text.as_deref().unwrap_or_default();
        let capped = if text_doc { text_card(whole) } else { None }.unwrap_or_default();
        let body = if capped.is_empty() {
            whole
        } else {
            capped.as_str()
        };
        if !missing && text_doc && !editable && body.is_empty() {
            content.push(open_row(&mut b.sel, kind));
        } else if !missing && (text_doc || !body.is_empty()) {
            let mut prose = if markdown && !body.is_empty() {
                let rich = rich_text::wire_lines(
                    &mut b.sel,
                    body,
                    &rich_text::parse(body),
                    &mut DocTaps { editable },
                );
                blocks::rich_prose(body, rich)
            } else {
                blocks::prose(body)
            };
            if editable && let Some(wire::room_block::Kind::Prose(words)) = prose.kind.as_mut() {
                words.edit_selector_id = blocks::canvas(&mut b.sel, "body/open", "edit");
            }
            content.push(prose);
            if !capped.is_empty() || (text_doc && !editable) {
                content.push(open_row(&mut b.sel, kind));
            }
        }

        let day = super::said::day_in_line(EN, b.door, &doc.updated_at);
        let changed = fill(&words::fact_changed(EN), &[("day", &day)]);
        let kind = kind.name(EN);
        let mut facts = vec![blocks::fact(
            &sized(&kind, doc.size),
            &changed,
            wire::RoomFactKind::Text,
        )];
        if text_doc {
            let format = if markdown {
                words::format_markdown(EN)
            } else {
                words::format_text(EN)
            };
            facts.push(blocks::fact(
                &words::fact_format(EN),
                &format,
                wire::RoomFactKind::Text,
            ));
        }
        content.push(blocks::inline_facts(facts));
        let mut detail_facts = Vec::new();
        if let Some(created) = doc
            .file_created_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            detail_facts.push(blocks::fact(
                &words::fact_created(EN),
                &super::said::day(EN, b.door, created),
                wire::RoomFactKind::Text,
            ));
        }
        if !detail_facts.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/details", &words::section_details(EN))
                    .style(wire::RoomSectionStyle::Card)
                    .block(blocks::inline_facts(detail_facts))
                    .into_block(),
            );
        }

        if let Ok(att) = b.all(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            let items: Vec<_> = att
                .iter()
                .map(|item| {
                    super::attachments::item(
                        &mut b.sel,
                        item,
                        Handler::Open(super::home::route_for_entity(&item.kind, &item.id)),
                        "docs",
                    )
                })
                .collect();
            let add = super::attachments::add_menu(b);
            content.push(blocks::attachments(items, Some(add)));
        }

        if let Ok(block) = super::organize::tag_block(b, std::slice::from_ref(&self.id), false) {
            content.push(block);
        }
        content.extend(super::person_links::section_if_set(
            b,
            &self.id,
            super::person_links::Tie::About,
        ));
        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            content.extend(connected.linked);
            content.extend(connected.around);
        }

        if let Ok(head) = b.run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &self.id),
        ) && let Some(row) = head.rows.first()
            && row.count > 0
        {
            let count = u32::try_from(row.count).unwrap_or(u32::MAX);
            content.push(blocks::earlier_versions(
                &mut b.sel,
                count,
                Handler::Open(format!("docs/doc/{}/versions", self.id)),
            ));
        }

        if let Some(label) = doc.arrived_label.as_deref() {
            let line = fill(&shared::origin_line(EN), &[("label", label)]);
            content.push(blocks::origin(&mut b.sel, &line, None));
        }

        let edit = (!missing && editable).then(|| Handler::Tag("edit".to_owned()));
        let recorded = super::location::recorded(b, &self.id);
        let pdf = (!missing && super::pdf::is_pdf(&doc.media_type)).then(|| {
            let find = super::pdf::find_item(&mut b.sel, b.door, "header/menu", &self.id);
            let edit = super::pdf::edit_menu(&mut b.sel, "header/menu", &self.id);
            find.into_iter().chain([edit])
        });
        let mut menu = doc_menu(
            &mut b.sel,
            "header/menu",
            &self.id,
            doc.starred,
            missing,
            edit,
        )
        .own_items(pdf.into_iter().flatten());
        if !missing {
            menu = menu.share();
        }
        let menu = menu
            .location(recorded)
            .trash(Handler::Tag("trash".to_owned()))
            .build();

        let path = match doc.parent_id.as_deref() {
            Some(folder) => folder_path(b, folder),
            None => Vec::new(),
        };
        let first_key = if missing {
            (
                "bar/download",
                "Download",
                words::menu_download(EN),
                false,
                false,
                item_menu::download(&self.id),
            )
        } else {
            (
                "bar/share",
                "Share",
                words::menu_share(EN),
                false,
                false,
                item_menu::share(&self.id),
            )
        };
        let bar = [
            first_key,
            (
                "bar/star",
                "Star",
                item_menu::star_label(doc.starred),
                false,
                doc.starred,
                item_menu::star(&self.id, doc.starred),
            ),
            (
                "bar/move",
                "Folder",
                shared::move_to_menu(EN),
                false,
                false,
                Handler::Open(super::organize::move_route(&[&self.id])),
            ),
            (
                "bar/trash",
                "Trash",
                shared::trash_move(EN),
                true,
                false,
                Handler::Tag("trash".to_owned()),
            ),
        ];
        let bar: Vec<_> = bar
            .iter()
            .map(|(id, icon, label, destructive, on, handler)| {
                (
                    *id,
                    *icon,
                    label.as_str(),
                    *destructive,
                    *on,
                    handler.clone(),
                )
            })
            .collect();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(name_of(&doc.title))
            .subtitle(&breadcrumb(path.iter().map(|(_, name)| name.as_str())))
            .back_from(b, &words::title(EN))
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .action_bar(&mut b.sel, bar)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&self.id), tag) {
            return outcome;
        }
        if let Some(outcome) = self.on_editor(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(out) = super::attachments::on(e, tag, input, &self.id) {
            return out;
        }
        if tag == "edit" {
            let tapped = match input {
                Input::Canvas(wire::room_canvas_event::Kind::ProseTap(tap)) => Some(tap),
                _ => None,
            };
            return self.start_editing(e.door, tapped);
        }
        if tag == text_editor::LEAVE {
            let mut saved = self.autosave(e.door);
            if let Some(edit) = self
                .editing
                .as_mut()
                .filter(|edit| edit.autosave_phase == wire::RoomAutosavePhase::Refused)
            {
                edit.asking = true;
                return Outcome::default();
            }
            saved.nav = super::screen::Nav::Pop;
            return saved;
        }
        if let Some(edit) = self.editing.as_mut()
            && let Some(out) = text_editor::answered(tag, &mut edit.asking)
        {
            return out;
        }
        if let Some(line) = tag.strip_prefix("check:") {
            return self.toggle(e, line);
        }
        match tag {
            "preview" => preview_doc(e, &self.id, false),
            "trash" => {
                let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
                match e.door.act(&act) {
                    Ok(done) => {
                        let mut out = Outcome::done(&done.sentence, done.undo);
                        out.nav = super::screen::Nav::Pop;
                        out
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

struct FollowedFoldersPage {
    loaded: usize,
}

impl RoomScreen for FollowedFoldersPage {
    fn key(&self) -> String {
        FOLLOWED.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let origins = match b.pages(
            &reads::FOLLOWED_FOLDERS,
            &Args::new(),
            self.loaded,
            LastPage::Keep,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::Sheet, FOLLOWED)
                    .title(&words::followed_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let follow = super::follow::items(b, "files");
        let connect = super::more::sheet(&mut b.sel, "", follow, Vec::new());
        let mut content = vec![blocks::menu_block(connect)];
        if !origins.rows.is_empty() {
            let rows: Vec<_> = origins
                .rows
                .iter()
                .map(|origin| {
                    blocks::row(
                        &mut b.sel,
                        &format!("followed/{}", origin.id),
                        &fill(&words::followed_stop_row(EN), &[("name", &origin.label)]),
                        Handler::Open(format!("follow/stop/files:{}", origin.external_ref)),
                    )
                    .meta(&words::followed_stays(EN))
                    .mark(blocks::glyph_mark("Folder", ""))
                    .into_block()
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/followed", "").blocks(rows);
            if origins.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/followed/more");
            }
            content.push(sec.into_block());
        }
        room(wire::RoomKind::Sheet, FOLLOWED)
            .title(&words::followed_title(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}
