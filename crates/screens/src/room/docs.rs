use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{docs as reads, entity as entity_reads};
use centraid_domain::read::{Args, Read};
use serde_json::json;

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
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

fn when(door: &dyn Door, iso: &str) -> String {
    let local = door.wall_time(iso).unwrap_or_else(|| iso.to_owned());
    let Some(day) = local.get(..10) else {
        return iso.to_owned();
    };
    let today = door.today();
    if day == today {
        shared::today(EN)
    } else if crate::kit::civil::plus_days(&today, -1).as_deref() == Some(day) {
        shared::yesterday(EN)
    } else {
        crate::kit::civil::short_date(EN, day)
    }
}

fn kind_icon(kind: super::doc_kind::Kind) -> &'static str {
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

fn file_name(title: &str, media_type: &str) -> String {
    if super::doc_kind::extension_of(title).is_some() {
        return title.to_owned();
    }
    match super::doc_kind::extension_for(media_type) {
        Some(ext) => format!("{title}.{ext}"),
        None => title.to_owned(),
    }
}

fn kind_size(media_type: &str, title: &str, size: i64) -> String {
    fill(
        &shared::footer_kind_size(EN),
        &[
            ("kind", &badge(media_type, title)),
            ("size", &format_bytes(size)),
        ],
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

fn docs_in(b: &mut Build<'_>, folder: &str) -> u64 {
    b.run(
        &entity_reads::HELD_COUNTS,
        &Args::new().text("home", folder),
    )
    .map(|answer| {
        answer
            .rows
            .iter()
            .filter(|held| held.kind == "document")
            .map(|held| held.count.max(0) as u64)
            .sum()
    })
    .unwrap_or(0)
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
            &words::more_followed(EN),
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

fn share_doc(e: &mut Event<'_>, id: &str) -> Outcome {
    let Ok(reader) = e.door.reader() else {
        return Outcome::refuse(&shared::read_failed(EN));
    };
    let detail = match reader.run(&reads::BY_ID, &Args::new().text("id", id)) {
        Ok(answer) => answer.rows.into_iter().next(),
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    let Some(doc) = detail else {
        return Outcome::refuse(&words::not_found(EN));
    };
    super::export::share(
        &doc.title,
        "document",
        doc.body_text.as_deref(),
        &words::shared(EN),
    )
}

const PREVIEWED: &str = "previewed";

fn not_on_this_phone(door: &dyn Door, id: &str, blob: &str) -> bool {
    let located = door.call(&wire::Request {
        kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
            refs: vec![wire::ContentRef {
                content_id: blob.to_owned(),
                owner_type: "document".to_owned(),
                owner_id: id.to_owned(),
                picture: false,
                tile: false,
            }],
        })),
    });
    matches!(
        located.map(|response| response.kind),
        Ok(Some(wire::response::Kind::ContentUrls(urls)))
            if urls.urls.first().is_some_and(|url| url.source == wire::ContentSource::None as i32)
    )
}

/// The document itself in the phone's own viewer, from the path the vault keeps its bytes at.
fn preview_doc(e: &mut Event<'_>, id: &str) -> Outcome {
    let Ok(reader) = e.door.reader() else {
        return Outcome::refuse(&shared::read_failed(EN));
    };
    let Some(doc) = reader
        .run(&reads::BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
    else {
        return Outcome::refuse(&words::not_found(EN));
    };
    let located = e.door.call(&wire::Request {
        kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
            refs: vec![wire::ContentRef {
                content_id: doc.blob.clone(),
                owner_type: "document".to_owned(),
                owner_id: id.to_owned(),
                picture: false,
                tile: false,
            }],
        })),
    });
    let path = match located.map(|response| response.kind) {
        Ok(Some(wire::response::Kind::ContentUrls(urls))) => urls
            .urls
            .into_iter()
            .next()
            .filter(|url| url.source == wire::ContentSource::Store as i32)
            .and_then(|url| url.path)
            .filter(|path| !path.is_empty()),
        _ => None,
    };
    let Some(path) = path else {
        return Outcome::refuse(&shared::original_unavailable(EN));
    };
    Outcome::effect(
        PREVIEWED,
        wire::shell_effect::Kind::PreviewFile(wire::ShellPreviewFile {
            path,
            name: doc.title,
            media_type: doc.media_type,
        }),
    )
}

fn star_act(id: &str, starred: bool) -> Act {
    let verb = if starred {
        "flag.clear/starred"
    } else {
        "flag.set/starred"
    };
    Act::new(verb, json!({ "flag": "starred", "ids": [id] }))
}

fn doc_row_menu(sel: &mut Sel, prefix: &str, doc: &reads::DocRow) -> wire::RoomMenu {
    let id = &doc.id;
    let mut trash = blocks::menu_item(
        sel,
        &format!("{prefix}/{id}/menu/trash"),
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
    );
    trash.destructive = true;
    let star_label = if doc.starred {
        words::menu_unstar(EN)
    } else {
        words::menu_star(EN)
    };
    let items = vec![
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/open"),
            &words::menu_open(EN),
            Handler::Open(format!("docs/doc/{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/star"),
            &star_label,
            Handler::Act(star_act(id, doc.starred)),
        ),
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/share"),
            &words::menu_share(EN),
            Handler::Tag(format!("share:{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/select"),
            &words::menu_select(EN),
            Handler::SelectMode(true),
        ),
        trash,
    ];
    blocks::menu(
        &format!("{prefix}/{id}/menu"),
        vec![blocks::menu_section("", items)],
        sel,
    )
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
    let tap = if selecting {
        Handler::Pick(id.clone())
    } else {
        Handler::Open(format!("docs/doc/{id}"))
    };
    let mut row = blocks::row(sel, &format!("{prefix}/{id}"), &doc.title, tap).selected(selected);
    row = match style {
        RowStyle::Library => {
            let glyph = kind_icon(super::doc_kind::kind_of(&doc.media_type, &doc.title));
            let kind_and_size = kind_size(&doc.media_type, &doc.title, doc.size);
            row.meta(&fill(
                &words::library_meta(EN),
                &[("file", &kind_and_size), ("date", &when(door, &doc.at))],
            ))
            .mark(preview_mark(doc, glyph))
        }
        RowStyle::InFolder => row
            .trailing(
                &kind_size(&doc.media_type, &doc.title, doc.size),
                wire::RoomTone::Neutral,
            )
            .mark(blocks::glyph_mark(
                kind_icon(super::doc_kind::kind_of(&doc.media_type, &doc.title)),
                "docs",
            )),
    };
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

fn build_doc_card(
    door: &dyn Door,
    sel: &mut Sel,
    doc: &reads::DocRow,
    selecting: bool,
    selected: bool,
) -> wire::RoomDocCard {
    let prefix = "doc";
    let id = &doc.id;
    let tap = if selecting {
        Handler::Pick(id.clone())
    } else {
        Handler::Open(format!("docs/doc/{id}"))
    };
    let badge = badge(&doc.media_type, &doc.title);
    let meta = fill(
        &shared::footer_date_size(EN),
        &[
            ("date", &when(door, &doc.at)),
            ("size", &format_bytes(doc.size)),
        ],
    );
    let kind = super::doc_kind::kind_of(&doc.media_type, &doc.title);
    let mark = kind_icon(kind);
    wire::RoomDocCard {
        selector_id: sel.on(format!("{prefix}/{id}"), tap),
        title: doc.title.clone(),
        a11y_label: format!("{}, {meta}", doc.title),
        meta,
        badge,
        glyph: Some(blocks::glyph(mark, "docs")),
        selected,
        menu: (!selecting).then(|| doc_row_menu(sel, prefix, doc)),
        thumb: preview(doc),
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
            shown.push(line.chars().take(room).collect::<String>());
            break;
        }
        room -= width;
        shown.push(line.to_owned());
    }
    Some(format!("{}\n…", shown.join("\n")))
}

pub(super) const PREVIEW_MAX_BYTES: i64 = 25 * 1024 * 1024;

fn preview(doc: &reads::DocRow) -> Option<wire::RoomThumb> {
    let kind = super::doc_kind::kind_of(&doc.media_type, &doc.title);
    let text = doc.media_type.starts_with("text/");
    ((kind.drawn_whole() || text) && doc.size <= PREVIEW_MAX_BYTES && !doc.blob.is_empty()).then(
        || wire::RoomThumb {
            r#ref: doc.id.clone(),
            alt: doc.title.clone(),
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

fn preview_mark(doc: &reads::DocRow, fallback: &str) -> wire::RoomMark {
    match preview(doc) {
        Some(thumb) => wire::RoomMark {
            kind: Some(wire::room_mark::Kind::Thumb(thumb)),
        },
        None => blocks::glyph_mark(fallback, "docs"),
    }
}

fn selection_actions(sel: &mut Sel, ids: &[String]) -> Vec<wire::RoomMenuItem> {
    if ids.is_empty() {
        return Vec::new();
    }
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    vec![
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            Handler::Open(super::organize::route(ids)),
        ),
        super::organize::move_item(sel, "selection/move", ids),
        blocks::menu_item(
            sel,
            "selection/star",
            &words::menu_star(EN),
            Handler::Act(Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": ids }),
            )),
        ),
        trash,
    ]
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
            .run(&centraid_domain::apps::notes::TAGS, &Args::new())
            .map(|answer| {
                answer
                    .rows
                    .into_iter()
                    .map(|tag| (tag.id, tag.title))
                    .collect()
            })
            .unwrap_or_default();
        let mut filters = Filters::of(b.ui, b.door.now_ms());
        filters.label = self
            .labels
            .iter()
            .find(|(id, _)| b.ui.is_filtered(&format!("{LABEL_FILTER}{id}")))
            .map(|(id, _)| id.clone())
            .unwrap_or_default();
        let answer = match b.pages(
            self.sort.read(),
            &filters.args(),
            self.loaded,
            LastPage::Trim,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, DOCS)
                    .title(&words::recents_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let total = b
            .run(&reads::LIBRARY_COUNT, &Args::new())
            .ok()
            .and_then(|answer| answer.rows.first().copied())
            .unwrap_or(0);
        let rows = answer.rows;

        if !term.is_empty()
            && let Err(sentence) = search_view::load(b.ui, b.door, &["document", "folder"], &term)
        {
            return room(wire::RoomKind::AppPlace, DOCS)
                .title(&words::recents_title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }

        let ids: Vec<String> = if term.is_empty() {
            rows.iter().map(|r| r.id.clone()).collect()
        } else {
            b.ui.search_hits().iter().map(|r| r.id.clone()).collect()
        };
        b.ui.list(ids);

        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let filter_menu = self.filter_menu(b);

        let mut content = Vec::new();
        if !term.is_empty() {
            content = search_view::rows(&mut b.sel, b.ui, selecting);
            if content.is_empty() {
                let body = fill(&words::empty_search_body(EN), &[("term", &term)]);
                content.push(blocks::empty(
                    glyph("Search", "docs"),
                    &words::empty_search_title(EN),
                    &body,
                    None,
                ));
            }
        } else if rows.is_empty() && b.ui.filtering() {
            content.push(blocks::empty(
                glyph("FileText", "docs"),
                &words::empty_filtered_title(EN),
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
                    action: Some((Handler::Open(ADD_SHEET.to_owned()), add_label)),
                    tail: first::Tail::None,
                    refused: None,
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
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/documents/more");
            }
            content.push(sec.into_block());
        }

        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = docs_band(b, DOCS);
        let place = room(wire::RoomKind::AppPlace, DOCS)
            .title(&words::recents_title(EN))
            .subtitle(&if total > 0 {
                words::recents_count(EN, u64::try_from(total).unwrap_or(0))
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

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(out) = super::export::handle(e, tag, input) {
            return out;
        }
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
        if let Some(id) = tag.strip_prefix("share:") {
            return share_doc(e, id);
        }
        Outcome::default()
    }
}

struct StarredList {
    loaded: usize,
}

impl RoomScreen for StarredList {
    fn key(&self) -> String {
        STARRED.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.pages(&reads::STARRED, &Args::new(), self.loaded, LastPage::Trim) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, STARRED)
                    .title(&words::starred_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.ui.list(answer.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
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
                &words::empty_starred_title(EN),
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
        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = docs_band(b, STARRED);
        let place = room(wire::RoomKind::AppPlace, STARRED)
            .title(&words::starred_title(EN))
            .subtitle(&words::docs_count(EN, total));
        add_key(place, &mut b.sel, ADD_SHEET.to_owned())
            .band(band)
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
        if let Some(id) = tag.strip_prefix("share:") {
            return share_doc(e, id);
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
        let folder_route = match &self.folder_id {
            Some(id) => format!("docs/folders/new/in/{id}"),
            None => NEW_FOLDER.to_owned(),
        };
        let menu = blocks::menu(
            "add/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "add/scan",
                        &words::add_scan(EN),
                        Handler::Tag("scan".to_owned()),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "add/file",
                        &words::add_choose_file(EN),
                        Handler::Tag("file".to_owned()),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "add/text",
                        &words::add_text_doc(EN),
                        Handler::Open(text_route),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "add/folder",
                        &words::add_folder(EN),
                        Handler::Open(folder_route),
                    ),
                ],
            )],
            &mut b.sel,
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::add_menu(EN))
            .ready(vec![blocks::menu_block(menu)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(mut outcome) = super::attachments::handle(e, tag, input) {
            if tag == "attachment:pick:file:"
                && outcome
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
            _ => Outcome::default(),
        }
    }
}

fn folder_row(b: &mut Build<'_>, folder: &reads::FolderRow, with_menu: bool) -> wire::RoomBlock {
    let id = folder.id.clone();
    let count = words::docs_count(EN, docs_in(b, &id));
    let mut row = blocks::row(
        &mut b.sel,
        &format!("folder/{id}"),
        &folder.title,
        Handler::Open(format!("docs/folder/{id}")),
    )
    .meta(&count)
    .mark(blocks::glyph_mark("Folder", "docs"));
    if with_menu {
        let mut trash = blocks::menu_item(
            &mut b.sel,
            &format!("folder/{id}/menu/trash"),
            &shared::trash_move(EN),
            Handler::Open(format!("docs/folder/{id}/trash-confirm")),
        );
        trash.destructive = true;
        let menu = blocks::menu(
            &format!("folder/{id}/menu"),
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        &format!("folder/{id}/menu/open"),
                        &words::menu_open(EN),
                        Handler::Open(format!("docs/folder/{id}")),
                    ),
                    trash,
                ],
            )],
            &mut b.sel,
        );
        row = row.menu(menu);
    }
    row.into_block()
}

struct FoldersList {
    loaded: usize,
}

impl RoomScreen for FoldersList {
    fn key(&self) -> String {
        FOLDERS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let folders = match b.run(&reads::FOLDERS, &Args::new()) {
            Ok(answer) => answer.rows,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, FOLDERS)
                    .title(&words::browse_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let loose = match b.pages(&reads::TOP_LEVEL, &Args::new(), self.loaded, LastPage::Trim) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, FOLDERS)
                    .title(&words::browse_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if folders.is_empty() && loose.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_folder(EN),
                "FolderPlus",
                Handler::Open(NEW_FOLDER.to_owned()),
            );
            content.push(blocks::empty(
                glyph("Folder", "docs"),
                &words::empty_folders_title(EN),
                &words::empty_folders_body(EN),
                Some(add),
            ));
        } else {
            if !folders.is_empty() {
                let rows: Vec<_> = folders.iter().map(|f| folder_row(b, f, true)).collect();
                content.push(
                    blocks::section(&mut b.sel, "section/folders", &words::section_folders(EN))
                        .blocks(rows)
                        .into_block(),
                );
            }
            if !loose.rows.is_empty() {
                let rows: Vec<_> = loose
                    .rows
                    .iter()
                    .map(|row| {
                        build_doc_row(b.door, &mut b.sel, row, RowStyle::Library, false, false)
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
        let band = docs_band(b, FOLDERS);
        let place = room(wire::RoomKind::AppPlace, FOLDERS)
            .title(&words::browse_title(EN))
            .subtitle(&words::folders_count(EN, folders.len() as u64));
        add_key(place, &mut b.sel, ADD_SHEET.to_owned())
            .band(band)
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
        if let Some(id) = tag.strip_prefix("share:") {
            return share_doc(e, id);
        }
        Outcome::default()
    }
}

struct FolderDetail {
    id: String,
    loaded: usize,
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
                    "",
                    None,
                )])
                .build();
        };
        let parent = path
            .len()
            .checked_sub(2)
            .and_then(|i| path.get(i))
            .map_or_else(|| words::browse_title(EN), |(_, name)| name.clone());

        let subfolders = b
            .run(&reads::SUBFOLDERS, &Args::new().text("folder", &self.id))
            .map(|a| a.rows)
            .unwrap_or_default();
        let docs = match b.pages(
            &reads::IN_FOLDER,
            &Args::new().text("folder", &self.id),
            self.loaded,
            LastPage::Trim,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&title)
                    .back(&mut b.sel, &parent)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let add_in_folder = format!("docs/add/in/{}", self.id);
        let mut content = Vec::new();
        if subfolders.is_empty() && docs.rows.is_empty() {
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
                &words::empty_folder_body(EN),
                Some(add),
            ));
        } else {
            if !subfolders.is_empty() {
                let rows: Vec<_> = subfolders.iter().map(|f| folder_row(b, f, true)).collect();
                content.push(
                    blocks::section(&mut b.sel, "section/folders", "")
                        .blocks(rows)
                        .into_block(),
                );
            }
            if !docs.rows.is_empty() {
                let rows: Vec<_> = docs
                    .rows
                    .iter()
                    .map(|row| {
                        build_doc_row(b.door, &mut b.sel, row, RowStyle::InFolder, false, false)
                    })
                    .collect();
                let mut sec = blocks::section(&mut b.sel, "section/documents", "").blocks(rows);
                if docs.next.is_some() {
                    sec = sec.next_page(&mut b.sel, "section/documents/more");
                }
                content.push(sec.into_block());
            }
        }

        let count = docs_in(b, &self.id);
        let trail = breadcrumb(path.iter().map(|(_, name)| name.as_str()));
        let mut crumbs = vec![wire::RoomCrumb {
            label: words::title(EN),
            selector_id: b.sel.on("crumb/docs", Handler::Open(DOCS.to_owned())),
        }];
        for (index, (id, name)) in path.iter().enumerate() {
            let selector_id = if index + 1 == path.len() {
                String::new()
            } else {
                b.sel.on(
                    format!("crumb/{id}"),
                    Handler::Open(format!("docs/folder/{id}")),
                )
            };
            crumbs.push(wire::RoomCrumb {
                label: name.clone(),
                selector_id,
            });
        }
        let caption = if subfolders.is_empty() && docs.rows.is_empty() {
            String::new()
        } else {
            words::docs_count(EN, count)
        };
        let subtitle = if subfolders.is_empty() && docs.rows.is_empty() {
            trail
        } else {
            fill(
                &words::folder_subtitle(EN),
                &[("path", &trail), ("count", &words::docs_count(EN, count))],
            )
        };
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&subtitle)
            .crumbs(crumbs, &caption)
            .back(&mut b.sel, &parent);
        add_key(page, &mut b.sel, add_in_folder)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        if let Some(id) = tag.strip_prefix("share:") {
            return share_doc(e, id);
        }
        Outcome::default()
    }
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(DOCS, || Box::new(DocsList::default()))
        .exact(FOLDERS, || Box::new(FoldersList { loaded: 50 }))
        .exact(STARRED, || Box::new(StarredList { loaded: 50 }))
        .exact(FOLLOWED, || Box::new(FollowedFoldersPage))
        .exact(ADD_SHEET, || Box::new(AddDocSheet { folder_id: None }))
        .exact(NEW_FOLDER, || Box::new(NewFolderForm::new(None)))
        .exact(NEW_TEXT, || Box::new(TextDocForm::new_doc(None)))
        .exact(TRASH, || Box::new(DocsTrash::default()))
        .exact("docs/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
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
            if let Some(id) = key.strip_prefix("docs/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(rest) = key.strip_prefix("docs/folder/") {
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashFolderConfirm { id: id.to_owned() }));
                }
                return Some(Box::new(FolderDetail {
                    id: rest.to_owned(),
                    loaded: 50,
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
                return Some(Box::new(DocDetail {
                    id: rest.to_owned(),
                    editing: None,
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
    confirm_discard: bool,
}

impl NewFolderForm {
    fn new(parent_id: Option<String>) -> Self {
        Self {
            parent_id,
            loaded_draft: false,
            error: None,
            dirty: false,
            drafted: false,
            confirm_discard: false,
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
        if self.confirm_discard {
            let confirm = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &words::discard_title(EN),
                    body: &words::discard_body(EN),
                    warning: "",
                    confirm_label: &words::discard_confirm(EN),
                    confirm: Handler::Tag("discard:yes".to_owned()),
                    cancel_label: &words::discard_keep(EN),
                    cancel: Handler::Tag("discard:no".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::discard_title(EN))
                .ready(vec![confirm])
                .build();
        }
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
        let block = form::form(vec![name_field.build()], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::new_folder_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "cancel" {
            if self.dirty || self.drafted {
                self.confirm_discard = true;
                return Outcome::default();
            }
            if let Some(key) = draft_key(e.door, "folder") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "discard:yes" {
            if let Some(key) = draft_key(e.door, "folder") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "discard:no" {
            self.confirm_discard = false;
            return Outcome::default();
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
                    let mut out = Outcome::done(&words::folder_created(EN), done.undo);
                    out.nav = super::screen::Nav::Pop;
                    return out;
                }
                Err(refused) => return Outcome::refuse(&refused.0),
            }
        }
        Outcome::default()
    }
}

struct TrashFolderConfirm {
    id: String,
}

impl RoomScreen for TrashFolderConfirm {
    fn key(&self) -> String {
        format!("docs/folder/{}/trash-confirm", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| shared::trash_untitled(EN));
        let held_count: u64 = b
            .run(
                &entity_reads::HELD_COUNTS,
                &Args::new().text("home", &self.id),
            )
            .map(|a| a.rows.iter().map(|h| h.count.max(0) as u64).sum())
            .unwrap_or(0);
        let body = if held_count > 0 {
            fill(
                &words::trash_folder_body(EN, held_count),
                &[("title", &title)],
            )
        } else {
            fill(&words::trash_folder_empty_body(EN), &[("title", &title)])
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::trash_folder_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::trash_folder_confirm(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::trash_folder_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => {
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

/// A new text document: a name and words, kept as a draft until Save. An existing one is edited
/// in place on its page ([`DocDetail`]).
struct TextDocForm {
    folder_id: Option<String>,
    initialized: bool,
    error: Option<String>,
    dirty: bool,
    drafted: bool,
    confirm_discard: bool,
}

impl TextDocForm {
    fn new_doc(folder_id: Option<String>) -> Self {
        Self {
            folder_id,
            initialized: false,
            error: None,
            dirty: false,
            drafted: false,
            confirm_discard: false,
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
        if self.confirm_discard {
            let confirm = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &words::discard_title(EN),
                    body: &words::discard_body(EN),
                    warning: "",
                    confirm_label: &words::discard_confirm(EN),
                    confirm: Handler::Tag("discard:yes".to_owned()),
                    cancel_label: &words::discard_keep(EN),
                    cancel: Handler::Tag("discard:no".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::discard_title(EN))
                .ready(vec![confirm])
                .build();
        }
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
        let block = form::form(
            vec![name_field.build(), body_field.build()],
            Vec::new(),
            save,
        );
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::new_text_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "cancel" {
            if self.dirty || self.drafted {
                self.confirm_discard = true;
                return Outcome::default();
            }
            if let Some(key) = draft_key(e.door, "document") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "discard:yes" {
            if let Some(key) = draft_key(e.door, "document") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "discard:no" {
            self.confirm_discard = false;
            return Outcome::default();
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
                    let mut out = Outcome::done(&words::doc_created(EN), done.undo);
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
}

/// The words of a text document while they are being edited on its page.
struct TextEdit {
    body: String,
    rev: u64,
    expected_rev: Option<i64>,
    autosave_phase: wire::RoomAutosavePhase,
    trigger: Option<(String, String)>,
    pins: Vec<(String, String)>,
}

/// A document whose text is Markdown, read as such; any other text is drawn as written.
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
            Ok(done) => Outcome::done(&words::doc_saved(EN), done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    /// The tap on the words: the page becomes their editor, from the words and version it holds.
    fn start_editing(&mut self, e: &mut Event<'_>) -> Outcome {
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
        let Some(doc) = doc.filter(|doc| doc.media_type.to_ascii_lowercase().starts_with("text/"))
        else {
            return Outcome::refuse(&words::not_found(EN));
        };
        self.editing = Some(TextEdit {
            body: doc.body_text.unwrap_or_default(),
            rev: 0,
            expected_rev: rev,
            autosave_phase: wire::RoomAutosavePhase::Clean,
            trigger: None,
            pins: Vec::new(),
        });
        Outcome::default()
    }

    /// Save what the editor holds, as one more autosave of this visit.
    fn autosave(&mut self, e: &mut Event<'_>) -> Outcome {
        let Some(edit) = self.editing.as_mut() else {
            return Outcome::default();
        };
        let Some(expected_rev) = edit.expected_rev else {
            edit.autosave_phase = wire::RoomAutosavePhase::Refused;
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let pins: Vec<serde_json::Value> = edit
            .pins
            .iter()
            .map(|(title, id)| json!({ "title": title, "id": id }))
            .collect();
        let input = json!({
            "id": self.id,
            "body_text": edit.body,
            "expected_rev": expected_rev,
            "mentions": pins,
        });
        match e.door.act(&Act::new("document.edit", input).quiet()) {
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
                    if edited.body == edit.body {
                        return Some(Outcome::default());
                    }
                    edit.body = edited.body.clone();
                    edit.rev = edited.seq;
                    edit.trigger = None;
                    self.autosave(e)
                }
                Input::Canvas(wire::room_canvas_event::Kind::NoteTrigger(trig)) => {
                    edit.trigger = (!trig.trigger.is_empty())
                        .then(|| (trig.trigger.clone(), trig.query.clone()));
                    Outcome::default()
                }
                _ => Outcome::default(),
            });
        }
        let picked = tag.strip_prefix("suggest:")?;
        let Some((id, title)) = picked.split_once(':') else {
            return Some(Outcome::refuse(&shared::read_failed(EN)));
        };
        let Some((trigger, query)) = edit.trigger.take() else {
            return Some(Outcome::refuse(&shared::read_failed(EN)));
        };
        let needle = format!("{trigger}{query}");
        let Some(start) = edit.body.rfind(&needle) else {
            return Some(Outcome::refuse(&shared::read_failed(EN)));
        };
        edit.body
            .replace_range(start..start + needle.len(), &format!("[[{title}]]"));
        edit.pins.push((title.to_owned(), id.to_owned()));
        edit.rev += 1;
        Some(self.autosave(e))
    }

    /// The page while its words are being edited: the editor alone, with Done and the save's
    /// state above it.
    fn editing_room(
        &mut self,
        b: &mut Build<'_>,
        base_rev: String,
        menu: wire::RoomMenu,
    ) -> Option<wire::Room> {
        let (body, rev, phase, trigger) = {
            let edit = self.editing.as_ref()?;
            (
                edit.body.clone(),
                edit.rev,
                edit.autosave_phase,
                edit.trigger.clone(),
            )
        };
        let suggest = trigger.map(|(trig, query)| super::mention::sheet(b, "suggest", trig, query));
        let label = match phase {
            wire::RoomAutosavePhase::Refused => shared::autosave_not_saved(EN),
            wire::RoomAutosavePhase::Saving => shared::autosave_saving(EN),
            _ => shared::autosave_saved(EN),
        };
        let editor_sel = blocks::canvas(&mut b.sel, "editor", "editor");
        let toolbar = blocks::editor_toolbar(&mut b.sel);
        let editor = blocks::note_editor(wire::RoomNoteEditor {
            toolbar,
            selector_id: editor_sel,
            title: String::new(),
            body,
            rev,
            base_revision_id: base_rev,
            read_only: false,
            focused: true,
            autosave: None,
            suggest,
            assets: Vec::new(),
            rich: Vec::new(),
            body_only: true,
            chips: Vec::new(),
            starred: false,
            byline: String::new(),
            missing_label: String::new(),
            missing_action: None,
            missing_start: 0,
            missing_end: 0,
            tags: None,
        });
        Some(
            room(wire::RoomKind::Editor, &format!("{}/editing", self.key()))
                .title(&label)
                .back_to(
                    &mut b.sel,
                    &shared::kit_done(EN),
                    Handler::Tag("done".to_owned()),
                )
                .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
                .ready(vec![editor])
                .build(),
        )
    }
}

/// The document page's ••• menu, the same while its words are being edited.
/// The items that link to a document and the ones that mention it are one "Mentioned in" list.
fn mentioned_in(
    linked: Option<wire::RoomBlock>,
    mentioned: Option<wire::RoomBlock>,
) -> Option<wire::RoomBlock> {
    use wire::room_block::Kind;
    let mut rows = Vec::new();
    for block in [linked, mentioned].into_iter().flatten() {
        match block.kind {
            Some(Kind::Linked(held)) => rows.extend(held.items),
            Some(Kind::MentionedIn(held)) => rows.extend(held.items),
            _ => {}
        }
    }
    (!rows.is_empty()).then(|| blocks::mentioned_in(&shared::footer_mentioned(EN), rows))
}

fn doc_menu(
    sel: &mut Sel,
    id: &str,
    starred: bool,
    missing: bool,
    editable: bool,
) -> wire::RoomMenu {
    let star_label = if starred {
        words::menu_unstar(EN)
    } else {
        words::menu_star(EN)
    };
    let mut trash = blocks::menu_item(
        sel,
        "header/menu/trash",
        &shared::trash_move(EN),
        Handler::Tag("trash".to_owned()),
    );
    trash.destructive = true;
    let mut items = vec![
        blocks::menu_item(
            sel,
            "header/menu/star",
            &star_label,
            Handler::Act(star_act(id, starred)),
        ),
        blocks::menu_item(
            sel,
            "header/menu/tag",
            &shared::organize(EN),
            Handler::Open(super::organize::route(&[id])),
        ),
        blocks::menu_item(
            sel,
            "header/menu/download",
            &words::menu_download(EN),
            Handler::Tag("download".to_owned()),
        ),
        blocks::menu_item(
            sel,
            "header/menu/about",
            &shared::people_about_menu(EN),
            Handler::Open(super::person_links::picker_route(
                super::person_links::Tie::About,
                id,
            )),
        ),
        blocks::menu_item(
            sel,
            "header/menu/versions",
            &words::menu_versions(EN),
            Handler::Open(format!("docs/doc/{id}/versions")),
        ),
        trash,
    ];
    if editable {
        items.insert(
            0,
            blocks::menu_item(
                sel,
                "header/menu/edit",
                &words::menu_edit(EN),
                Handler::Tag("edit".to_owned()),
            ),
        );
    }
    if !missing {
        items.insert(
            if editable { 5 } else { 4 },
            blocks::menu_item(
                sel,
                "header/menu/share",
                &words::menu_share(EN),
                Handler::Tag("share".to_owned()),
            ),
        );
    }
    blocks::menu("header/menu", vec![blocks::menu_section("", items)], sel)
}

impl RoomScreen for DocDetail {
    fn key(&self) -> String {
        format!("docs/doc/{}", self.id)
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
                    "",
                    None,
                )])
                .build();
        };

        if self.editing.is_some() {
            let base_rev = b
                .run(
                    &entity_reads::REVISION_HEAD,
                    &Args::new().text("id", &self.id),
                )
                .ok()
                .and_then(|head| head.rows.first().map(|row| row.seq.to_string()))
                .unwrap_or_default();
            let menu = doc_menu(&mut b.sel, &self.id, doc.starred, false, false);
            if let Some(editing) = self.editing_room(b, base_rev, menu) {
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
            let media_kind = if kind == super::doc_kind::Kind::Image {
                wire::RoomMediaKind::Image
            } else {
                wire::RoomMediaKind::File
            };
            let thumb = wire::RoomThumb {
                r#ref: self.id.clone(),
                alt: doc.title.clone(),
                hue_key: "docs".to_owned(),
                content_hash: doc.blob.clone(),
                media_type: doc.media_type.clone(),
                text: String::new(),
            };
            let mut preview = blocks::media(
                &mut b.sel,
                "doc/preview",
                media_kind,
                thumb,
                Handler::Tag("preview".to_owned()),
            );
            if kind == super::doc_kind::Kind::Pdf {
                preview.aspect_milli = 334 * 1_000 / 396;
            }
            content.push(blocks::media_block(preview));
        } else if !doc.media_type.to_ascii_lowercase().starts_with("text/") {
            content.push(
                blocks::row(
                    &mut b.sel,
                    "doc/open",
                    &shared::kit_open(EN),
                    Handler::Tag("preview".to_owned()),
                )
                .mark(blocks::glyph_mark(kind_icon(kind), DOCS))
                .into_block(),
            );
        }
        let text_doc = doc.media_type.to_ascii_lowercase().starts_with("text/");
        let markdown = is_markdown(&doc.media_type, &doc.title);
        let whole = doc.body_text.as_deref().unwrap_or_default();
        let capped = if text_doc { text_card(whole) } else { None }.unwrap_or_default();
        let body = if capped.is_empty() {
            whole
        } else {
            capped.as_str()
        };
        if !missing && (text_doc || !body.is_empty()) {
            let mut prose = if markdown && !body.is_empty() {
                let mut check = |sel: &mut Sel, line: usize| -> String {
                    sel.on(
                        format!("check/{line}"),
                        Handler::Tag(format!("check:{line}")),
                    )
                };
                let rich = rich_text::wire_lines(
                    &mut b.sel,
                    body,
                    |_, _| rich_text::LinkTarget {
                        kind: wire::RoomRichSpanKind::Link,
                        hue_key: String::new(),
                        selector_id: String::new(),
                        label: None,
                    },
                    text_doc.then_some(&mut check as rich_text::CheckSelector<'_>),
                );
                blocks::rich_prose(body, rich)
            } else {
                blocks::prose(body)
            };
            if text_doc && let Some(wire::room_block::Kind::Prose(words)) = prose.kind.as_mut() {
                words.edit_selector_id = b.sel.on("body/open", Handler::Tag("preview".to_owned()));
            }
            content.push(prose);
        }

        let day = when(b.door, &doc.updated_at);
        let day = if day == shared::today(EN) || day == shared::yesterday(EN) {
            day.to_lowercase()
        } else {
            day
        };
        let changed = fill(&words::fact_changed(EN), &[("day", &day)]);
        let kind = kind.name(EN);
        let mut facts = vec![blocks::fact(
            &fill(
                &shared::footer_kind_size(EN),
                &[("kind", &kind), ("size", &format_bytes(doc.size))],
            ),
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
        if let Ok(labels) = b.run(
            &centraid_domain::apps::notes::NOTE_TAGS,
            &Args::new().text("id", &self.id),
        ) && !labels.rows.is_empty()
        {
            let titles: Vec<&str> = labels.rows.iter().map(|tag| tag.title.as_str()).collect();
            facts.push(blocks::fact(
                &words::fact_tags(EN),
                &titles.join(" · "),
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
                &when(b.door, created),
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

        if let Ok(att) = b.run(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            let items: Vec<_> = att
                .rows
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
            let add = super::attachments::add_menu(&mut b.sel);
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
            content.extend(mentioned_in(connected.linked, connected.mentioned));
            content.extend(connected.unlinked);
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

        let star_act = star_act(&self.id, doc.starred);
        let star_label = if doc.starred {
            words::menu_unstar(EN)
        } else {
            words::menu_star(EN)
        };
        let menu = doc_menu(
            &mut b.sel,
            &self.id,
            doc.starred,
            missing,
            !missing && doc.media_type.to_ascii_lowercase().starts_with("text/"),
        );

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
                Handler::Tag("download".to_owned()),
            )
        } else {
            (
                "bar/share",
                "Share",
                words::menu_share(EN),
                false,
                false,
                Handler::Tag("share".to_owned()),
            )
        };
        let bar = [
            first_key,
            (
                "bar/star",
                "Star",
                star_label.clone(),
                false,
                doc.starred,
                Handler::Act(star_act.clone()),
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
            .title(&file_name(&doc.title, &doc.media_type))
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
        if let Some(outcome) = super::link_picker::handle_unlink(e, tag, &self.id) {
            return outcome;
        }
        if let Some(out) = super::export::handle(e, tag, input) {
            return out;
        }
        if let Some(out) = super::attachments::on(e, tag, input, &self.id) {
            return out;
        }
        match tag {
            "edit" => return self.start_editing(e),
            "done" => {
                self.editing = None;
                return Outcome::default();
            }
            _ => {}
        }
        if let Some(line) = tag.strip_prefix("check:") {
            return self.toggle(e, line);
        }
        match tag {
            "download" => {
                let reader = match e.door.reader() {
                    Ok(reader) => reader,
                    Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
                };
                let doc = match reader.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
                };
                let Some(doc) = doc else {
                    return Outcome::refuse(&words::not_found(EN));
                };
                super::export::download_original(e, &doc.blob)
            }
            "share" => share_doc(e, &self.id),
            "preview" => preview_doc(e, &self.id),
            PREVIEWED => match super::export::effect_outcome(input) {
                Some(wire::shell_effect_result::Outcome::Failed(failed)) if !failed.cancelled => {
                    Outcome::refuse(&shared::original_unavailable(EN))
                }
                _ => Outcome::default(),
            },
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

struct FollowedFoldersPage;

impl RoomScreen for FollowedFoldersPage {
    fn key(&self) -> String {
        FOLLOWED.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let origins = match b.run(&reads::FOLLOWED_FOLDERS, &Args::new()) {
            Ok(answer) => answer.rows,
            Err(err) => {
                return room(wire::RoomKind::Sheet, FOLLOWED)
                    .title(&words::followed_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let live: Vec<_> = origins
            .into_iter()
            .filter(|origin| origin.retired_at.is_none())
            .collect();
        let mut content = Vec::new();
        if live.is_empty() {
            content.push(blocks::empty(
                glyph("Folder", "docs"),
                &words::empty_followed_title(EN),
                &words::empty_followed_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = live
                .iter()
                .map(|origin| {
                    let held = origin
                        .fills
                        .as_deref()
                        .map_or(0, |folder| docs_in(b, folder));
                    blocks::row(
                        &mut b.sel,
                        &format!("followed/{}", origin.id),
                        &fill(&words::followed_stop_row(EN), &[("name", &origin.label)]),
                        Handler::Open(format!("follow/stop/files:{}", origin.external_ref)),
                    )
                    .meta(&words::followed_stays(EN, held))
                    .mark(blocks::glyph_mark("Folder", ""))
                    .into_block()
                })
                .collect();
            content.extend(rows);
            content.push(blocks::prose(&words::followed_body(EN)));
        }
        room(wire::RoomKind::Sheet, FOLLOWED)
            .title(&words::followed_title(EN))
            .ready(content)
            .build()
    }
}

struct DocsTrash {
    loaded: usize,
}

impl Default for DocsTrash {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for DocsTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.pages(&reads::TRASH, &Args::new(), self.loaded, LastPage::Trim) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let count = answer.rows.len() as u64;
        let heading = if count == 0 {
            shared::trash_title(EN)
        } else {
            shared::trash_count(EN, count)
        };
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Trash", "docs"),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let title = if row.title.is_empty() {
                        shared::trash_untitled(EN)
                    } else {
                        row.title.clone()
                    };
                    let meta = super::said::trash_line(EN, b.door, &row.deleted_at, &row.purge_at);
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [&row.id] }))),
                        Handler::Open(format!("docs/trash/purge/{}", row.id)),
                    )
                })
                .collect();
            let empty_btn = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("docs/trash/empty".to_owned()),
            );
            let mut trash = blocks::trash(
                &heading,
                blocks::glyph("FileText", "docs"),
                rows,
                Some(empty_btn),
            );
            if answer.next.is_some() {
                trash.next_page_selector_id = b
                    .sel
                    .on("trash/more", Handler::NextPage("trash".to_owned()));
            }
            content.push(blocks::trash_block(trash));
        }
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back(&mut b.sel, &words::title(EN))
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

struct PurgeConfirm {
    id: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("docs/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = fill(
            &shared::trash_purge_title(EN),
            &[("noun", &shared::trash_noun_document(EN))],
        );
        let body = format!(
            "{} {}",
            shared::trash_purge_lead(EN),
            shared::trash_cannot_undo(EN)
        );
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new("entity.purge", json!({ "id": self.id }));
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, false);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "docs/trash/empty".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: "",
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_empty_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new(
                "entity.empty_trash",
                json!({ "kind": "document", "with_kind": "folder" }),
            );
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, false);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}
