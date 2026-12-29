use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, notes as reads};
use centraid_domain::read::{Args, Read};
use centraid_vault::model::fold_label;
use serde_json::json;
use std::collections::BTreeMap;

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
use crate::strings::{Locale, fill, home as home_words, notes as words, shared, tags as tag_words};

pub const NOTES: &str = "notes";
pub const NOTEBOOKS: &str = "notes/notebooks";
pub const JOURNAL: &str = "notes/journal";
pub const TAGS: &str = "notes/tags";
pub const NEW_NOTE: &str = "notes/new";
pub const NEW_NOTEBOOK: &str = "notes/notebooks/new";
pub const TRASH: &str = "notes/trash";
const SELECT_NOTES: &str = "notes/select";
/// What the editor's own sheets are opened under.
const ASKS: &str = "notes/ask/";
const PICKED_PHOTO: &str = "editor:photo";

const EN: Locale = Locale::En;
const MAX_NAME_CHARS: usize = 200;
const FILTER_STARRED: &str = "filter/starred";
const FILTER_ABOUT_PEOPLE: &str = "filter/about-people";
const FILTER_ABOUT_EVENTS: &str = "filter/about-events";
const SORT_UPDATED: &str = "sort/updated";
const SORT_TITLE: &str = "sort/title";

fn picked_name(name: &str) -> String {
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if leaf.is_empty() || leaf.chars().any(char::is_control) {
        format!("{}.md", shared::trash_untitled(EN))
    } else {
        leaf.chars().take(200).collect()
    }
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(NOTES, || Box::new(NotesList::default()))
        .exact(SELECT_NOTES, || {
            Box::new(NotesList {
                select_on_open: true,
                ..NotesList::default()
            })
        })
        .exact(NOTEBOOKS, || {
            Box::new(NotebooksList {
                import: ImportHold::default(),
                loaded: 50,
            })
        })
        .exact(JOURNAL, || Box::new(JournalList::default()))
        .exact(TAGS, || Box::new(TagsList { loaded: 50 }))
        .exact(NEW_NOTE, || Box::new(NoteEditor::new_note(None)))
        .exact(NEW_NOTEBOOK, || Box::new(NewNotebookForm::default()))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("notes/new/in/") {
                return Some(Box::new(NoteEditor::new_note(Some(id.to_owned()))));
            }
            if let Some(day) = key.strip_prefix("notes/new/journal/") {
                return Some(Box::new(JournalEntryForm::new(day)));
            }
            if let Some(rest) = key.strip_prefix(ASKS) {
                return writing::sheet(ASKS, rest);
            }
            if let Some(title) = key.strip_prefix("notes/missing/") {
                return Some(Box::new(MissingNoteSheet {
                    title: title.to_owned(),
                }));
            }
            if let Some(rest) = key.strip_prefix("notes/note/") {
                if let Some(id) = rest.strip_suffix("/attachments") {
                    return Some(Box::new(NoteAttachmentsSheet { id: id.to_owned() }));
                }
                if let Some(id) = rest.strip_suffix("/linked") {
                    return Some(Box::new(NoteLinkedSheet { id: id.to_owned() }));
                }
                if let Some(id) = rest.strip_suffix("/properties") {
                    return Some(Box::new(NotePropertiesSheet::new(id.to_owned())));
                }
                if let Some(page) = super::timeline::resolve(
                    super::timeline::Kind::Note,
                    "notes/note",
                    rest,
                    &words::title(EN),
                ) {
                    return Some(page);
                }
                return Some(Box::new(NoteEditor::existing(rest.to_owned())));
            }
            if let Some(rest) = key.strip_prefix("notes/notebook/") {
                return Some(Box::new(NotebookDetail {
                    id: rest.to_owned(),
                    loaded: 50,
                }));
            }
            if let Some(id) = key
                .strip_prefix("notes/tag/")
                .and_then(|rest| rest.strip_suffix("/merge"))
            {
                return Some(Box::new(MergeTagPick {
                    id: id.to_owned(),
                    loaded: 50,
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

fn notes_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
    let exports = first::holds(b, "note");
    let sel = &mut b.sel;
    let tabs = vec![
        frame::tab(
            sel,
            "tab/notes",
            &words::tab_notes(EN),
            "FileText",
            active_tab == NOTES,
        ),
        frame::tab(
            sel,
            "tab/notebooks",
            &words::tab_notebooks(EN),
            "Book",
            active_tab == NOTEBOOKS,
        ),
        frame::tab(
            sel,
            "tab/journal",
            &words::tab_journal(EN),
            "PenLine",
            active_tab == JOURNAL,
        ),
    ];
    let mut more_items = vec![
        super::more::row(
            sel,
            "more/tags",
            &words::more_tags(EN),
            &words::more_tags_meta(EN),
            "Tag",
            Handler::Open(TAGS.to_owned()),
        ),
        super::more::row(
            sel,
            "more/import",
            &words::more_import(EN),
            &words::more_import_meta(EN),
            "Download",
            Handler::Tag("more:import".to_owned()),
        ),
    ];
    if exports {
        more_items.push(super::more::row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ));
    }
    more_items.push(super::more::trash(sel, Handler::Open(TRASH.to_owned())));
    let more_menu = super::more::sheet(sel, &words::title(EN), Vec::new(), more_items);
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

fn handle_more_or_nav(tag: &str) -> Option<Outcome> {
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/notes" => Some(Outcome::replace(NOTES)),
        "tab:tab/notebooks" => Some(Outcome::replace(NOTEBOOKS)),
        "tab:tab/journal" => Some(Outcome::replace(JOURNAL)),
        "more:import" => Some(Outcome::effect(
            "import:notes:result",
            wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                types: vec!["text/markdown".to_owned(), "text/plain".to_owned()],
                multiple: true,
                temporary: false,
            }),
        )),
        "more:export" => Some(super::export::ask(
            "note.export",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        _ => None,
    }
}

fn note_menu<'a>(sel: &'a mut Sel, at: &str, id: &str, starred: bool) -> ItemMenu<'a> {
    let page = format!("notes/note/{id}");
    ItemMenu::new(sel, at, id)
        .star(starred)
        .link()
        .moves()
        .own(
            "attachments",
            &words::menu_attachments(EN),
            "Paperclip",
            Handler::Open(format!("{page}/attachments")),
        )
        .own(
            "linked",
            &words::menu_linked(EN),
            "Layers",
            Handler::Open(format!("{page}/linked")),
        )
        .own(
            "properties",
            &words::menu_properties(EN),
            "List",
            Handler::Open(format!("{page}/properties")),
        )
        .history(&page)
}

fn note_row_menu(sel: &mut Sel, prefix: &str, note: &reads::NoteRow) -> wire::RoomMenu {
    let id = &note.id;
    note_menu(sel, &format!("{prefix}/{id}/menu"), id, note.starred)
        .share()
        .tag()
        .select(id)
        .trash(item_menu::to_trash(id, false))
        .build()
}

fn book_menu<'a>(sel: &'a mut Sel, at: &str, id: &str) -> ItemMenu<'a> {
    ItemMenu::new(sel, at, id)
        .own(
            "add",
            &words::add_note(EN),
            "Plus",
            Handler::Open(format!("notes/new/in/{id}")),
        )
        .own(
            "rename",
            &words::menu_rename(EN),
            "Pencil",
            Handler::Open(format!("notes/notebook/{id}/rename")),
        )
        .trash(super::trash::move_question("notes", id))
}

pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    let Ok(reader) = e.door.reader() else {
        return Outcome::refuse(&shared::read_failed(EN));
    };
    let detail = match reader.run(&reads::BY_ID, &Args::new().text("id", id)) {
        Ok(answer) => answer.rows.into_iter().next(),
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    let Some(note) = detail else {
        return Outcome::refuse(&words::not_found(EN));
    };
    super::export::share(&note.title, "note", Some(&note.body), &words::shared(EN))
}

fn build_note_row(
    b: &mut Build<'_>,
    prefix: &str,
    note: &reads::NoteRow,
    notebooks: &BTreeMap<String, String>,
    selecting: bool,
    selected: bool,
) -> wire::RoomBlock {
    let id = &note.id;
    let tap = if selecting {
        Handler::Pick(id.clone())
    } else {
        Handler::Open(format!("notes/note/{id}"))
    };
    let book = note
        .parent_id
        .as_ref()
        .and_then(|id| notebooks.get(id))
        .map(String::as_str);
    let mut row = note_look(b, &format!("{prefix}/{id}"), note, book, tap).selected(selected);
    if selecting {
        row = row.picking(selected);
    } else {
        let menu = note_row_menu(&mut b.sel, prefix, note);
        row = row.menu(menu).swipe(
            &mut b.sel,
            &format!("{prefix}/{id}/swipe"),
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
        );
    }
    row.into_block()
}

fn edited(door: &dyn Door, at: &str) -> String {
    fill(
        &words::row_edited(EN),
        &[("day", &super::said::day_in_line(EN, door, at))],
    )
}

fn journal_when(door: &dyn Door, day: &str, mood: Option<&str>) -> String {
    let day = super::said::day(EN, door, day);
    match mood.map(str::trim) {
        Some(mood) if !mood.is_empty() => format!("{day} · {mood}"),
        _ => day,
    }
}

/// What a note's row says, without its menu and swipe.
pub(super) fn note_look(
    b: &mut Build<'_>,
    key: &str,
    note: &reads::NoteRow,
    book: Option<&str>,
    tap: Handler,
) -> blocks::Row {
    let title = note.title.clone();
    let at = note.at.clone();
    let journal = note.journal_on.clone();
    let mood = note.mood.clone();
    let book = book.map(str::to_owned);
    let meta = b.dated_meta(key, move |door| {
        let line = match &journal {
            Some(day) => journal_when(door, day, mood.as_deref()),
            None => edited(door, &at),
        };
        match &book {
            Some(book) => format!("{line} · {book}"),
            None => line,
        }
    });
    let mut row = blocks::row(&mut b.sel, key, &title, tap)
        .snippet(&snippet_of(&note.head, &title, note.markdown))
        .meta(&meta);
    if let Some(about) = &note.about_title {
        row = row
            .chip(blocks::chip(
                &fill(&words::about_line(EN), &[("title", about)]),
                wire::RoomTone::Accent,
            ))
            .chips_inline();
    }
    if let Some((done, total)) = tally_of(&note.head) {
        row = row.trailing(
            &fill(
                &words::row_tally(EN),
                &[("done", &done.to_string()), ("total", &total.to_string())],
            ),
            wire::RoomTone::Accent,
        );
    }
    row
}

/// What a `[[title]]` of the note names.
struct Named {
    id: String,
    kind: String,
    title: String,
    in_trash: bool,
}

/// The note's links by their place in the text: the words typed, and what they name. A link that
/// names several items is the first live one, and is in Trash only when all of them are.
type Links = BTreeMap<i64, (String, Option<Named>)>;

fn links(b: &mut Build<'_>, id: Option<&str>) -> Links {
    let mut links = Links::new();
    let Some(id) = id else {
        return links;
    };
    let Ok(rows) = b.run(&reads::MENTIONS, &Args::new().text("id", id)) else {
        return links;
    };
    for row in rows.rows {
        let named =
            row.to_id
                .zip(row.target_kind)
                .zip(row.target_title)
                .map(|((id, kind), title)| Named {
                    id,
                    kind,
                    title,
                    in_trash: row.in_trash,
                });
        let (_, held) = links.entry(row.ordinal).or_insert((row.wikilink, None));
        let better = match (&*held, &named) {
            (None, Some(_)) => true,
            (Some(held), Some(named)) => held.in_trash && !named.in_trash,
            (_, None) => false,
        };
        if better {
            *held = named;
        }
    }
    links
}

/// What a note's drawn words answer to. Each `[[title]]` is resolved through `links`: a person is a
/// mention chip, another item a link in its app's colour, an item in Trash a grey link that opens it
/// there, and a title nothing carries a missing link. A title `links` does not hold yet (words not
/// saved) is a plain link.
struct NoteTaps<'a> {
    links: &'a Links,
    ordinal: i64,
    missing: usize,
    seen: BTreeMap<String, usize>,
    assets: &'a [reads::NoteAsset],
    /// The first and last lines of the body with anything on them.
    written: (usize, usize),
}

impl NoteTaps<'_> {
    fn key_of(&mut self, id: &str) -> String {
        let n = self.seen.entry(id.to_owned()).or_insert(0);
        *n += 1;
        if *n == 1 {
            format!("link/{id}")
        } else {
            format!("link/{id}/{n}")
        }
    }
}

impl rich_text::Taps for NoteTaps<'_> {
    fn check(&mut self, sel: &mut Sel, line: usize) -> String {
        sel.on(
            format!("check/{line}"),
            Handler::Tag(format!("check:{line}")),
        )
    }

    fn edits_links(&self) -> bool {
        true
    }

    fn link(&mut self, sel: &mut Sel, title: &str) -> rich_text::LinkTarget {
        self.ordinal += 1;
        let links = self.links;
        let named = links
            .get(&self.ordinal)
            .filter(|(typed, _)| typed.eq_ignore_ascii_case(title))
            .map(|(_, named)| named);
        match named {
            Some(Some(named)) if named.in_trash => rich_text::LinkTarget {
                label: Some(named.title.clone()),
                kind: wire::RoomRichSpanKind::Trashed,
                hue_key: String::new(),
                selector_id: super::trash::open_route(&named.kind, &named.id)
                    .map(|page| sel.on(self.key_of(&named.id), Handler::Open(page)))
                    .unwrap_or_default(),
            },
            Some(Some(named)) => rich_text::LinkTarget {
                label: Some(named.title.clone()),
                kind: if named.kind == "person" {
                    wire::RoomRichSpanKind::Mention
                } else {
                    wire::RoomRichSpanKind::Link
                },
                hue_key: super::chat::app_of_kind(&named.kind).0.to_owned(),
                selector_id: sel.on(
                    self.key_of(&named.id),
                    Handler::Open(super::home::route_for_entity(&named.kind, &named.id)),
                ),
            },
            Some(None) => {
                self.missing += 1;
                rich_text::LinkTarget {
                    selector_id: sel.on(
                        format!("missing/{}", self.missing),
                        Handler::Open(format!("notes/missing/{title}")),
                    ),
                    ..rich_text::LinkTarget::still(wire::RoomRichSpanKind::Missing)
                }
            }
            None => rich_text::LinkTarget::still(wire::RoomRichSpanKind::Link),
        }
    }

    fn picture(
        &mut self,
        sel: &mut Sel,
        line: usize,
        picture: &rich_text::Picture,
    ) -> wire::RoomRichPicture {
        let asset = self.assets.iter().find(|asset| asset.id == picture.asset);
        let media = match asset {
            Some(asset) => {
                let mut media = asset_media(sel, &format!("picture/{line}"), asset);
                if let Some(thumb) = media.thumb.as_mut()
                    && !picture.caption.is_empty()
                {
                    thumb.alt.clone_from(&picture.caption);
                }
                media
            }
            None => wire::RoomMedia {
                kind: wire::RoomMediaKind::Image as i32,
                ..Default::default()
            },
        };
        let beside = (self.written.0 < line, line < self.written.1);
        wire::RoomRichPicture {
            media: Some(media),
            caption: picture.caption.clone(),
            menu: Some(writing::picture_menu(
                sel,
                line,
                asset.map(|asset| asset.id.as_str()),
                beside,
            )),
        }
    }
}

/// A file the note holds, opened by a tap.
fn asset_media(sel: &mut Sel, id: &str, asset: &reads::NoteAsset) -> wire::RoomMedia {
    let media_type = asset
        .media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let mut thumb = wire::RoomThumb {
        alt: asset.name.clone(),
        hue_key: "notes".to_owned(),
        ..Default::default()
    };
    let kind = if media_type.starts_with("image/") {
        thumb.r#ref.clone_from(&asset.blob);
        wire::RoomMediaKind::Image
    } else if media_type.starts_with("video/") {
        wire::RoomMediaKind::Video
    } else {
        if asset.size <= super::docs::PREVIEW_MAX_BYTES
            && (media_type.starts_with("text/") || media_type == "application/pdf")
        {
            thumb.content_hash.clone_from(&asset.blob);
            thumb.media_type = media_type;
        }
        wire::RoomMediaKind::File
    };
    let mut media = blocks::media(
        sel,
        id,
        kind,
        thumb,
        Handler::Tag(format!("asset:{}", asset.id)),
    );
    media.caption.clone_from(&asset.name);
    media
}

/// The bar the editor shows while the caret stands in a link that opens nothing: what is wrong, what
/// mends it, and where the link is.
struct Loose {
    label: String,
    action: wire::RoomAction,
    span: (u32, u32),
}

fn loose_link(sel: &mut Sel, links: &Links, body: &str) -> Option<Loose> {
    let (typed, named) = links
        .values()
        .find(|(_, named)| named.as_ref().is_none_or(|named| named.in_trash))?;
    let span = link_span(body, typed)?;
    let (label, says, handler) = match named {
        Some(named) => (
            fill(&words::link_in_trash(EN), &[("title", &named.title)]),
            shared::trash_restore(EN),
            Handler::Act(Act::new("entity.restore", json!({ "ids": [named.id] }))),
        ),
        None => (
            fill(&words::missing_title(EN), &[("title", typed)]),
            words::missing_create(EN),
            Handler::Open(format!("notes/missing/{typed}")),
        ),
    };
    Some(Loose {
        label,
        action: blocks::action(sel, "editor/missing", &says, "", handler),
        span,
    })
}

/// Where `[[title]]` (or `[[title|shown]]`) first stands in `body`, in UTF-16 units, its "]]" included.
fn link_span(body: &str, title: &str) -> Option<(u32, u32)> {
    let open = format!("[[{title}");
    let mut from = 0;
    while let Some(found) = body[from..].find(&open) {
        let start = from + found;
        let after = start + open.len();
        if body[after..].starts_with("]]") || body[after..].starts_with('|') {
            let end = after + body[after..].find("]]")? + 2;
            let units = |byte: usize| u32::try_from(body[..byte].encode_utf16().count()).ok();
            return Some((units(start)?, units(end)?));
        }
        from = after;
    }
    None
}

/// The first line of the body that is not the title, as plain words: marks dropped, a `[[link]]` as
/// its words, a table's row as its cells.
pub(super) fn snippet_of(head: &str, title: &str, markdown: bool) -> String {
    let lines = if markdown {
        rich_text::parse_head(head)
    } else {
        rich_text::parse_plain(head)
    };
    let words = |line: &rich_text::Line| {
        if markdown {
            return line.words();
        }
        let written = line.spans.iter().map(|span| match span.kind {
            rich_text::SpanKind::Link(_) => span.text.as_str(),
            _ => span.source.as_str(),
        });
        written.collect()
    };
    lines
        .iter()
        .map(|line| untagged(&words(line)))
        .filter(|line| !line.is_empty())
        .find(|line| line != title.trim())
        .map(|line| line.chars().take(120).collect())
        .unwrap_or_default()
}

/// The line without its inline `#tags`: they are the note's tags, not its words.
fn untagged(line: &str) -> String {
    line.split_whitespace()
        .filter(|word| {
            !word
                .strip_prefix('#')
                .is_some_and(|tag| tag.starts_with(char::is_alphabetic))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How many of the body's checklist items are done, when it has any.
fn tally_of(head: &str) -> Option<(usize, usize)> {
    let (mut done, mut total) = (0, 0);
    for line in rich_text::parse_head(head) {
        if let rich_text::LineKind::Check(checked) = line.kind {
            total += 1;
            done += usize::from(checked);
        }
    }
    (total > 0).then_some((done, total))
}

fn notebook_titles(b: &mut Build<'_>) -> BTreeMap<String, String> {
    b.all(&reads::NOTEBOOKS, &Args::new())
        .map(|books| {
            books
                .into_iter()
                .filter(|book| !book.title.trim().is_empty())
                .map(|book| (book.id, book.title))
                .collect()
        })
        .unwrap_or_default()
}

/// The number both Home and Notes say: the member's own notes, never a starter or a journal entry.
pub(super) fn own_count(b: &mut Build<'_>) -> Option<usize> {
    counted(b, &reads::OWN_COUNT, &Args::new())
}

fn counted(b: &mut Build<'_>, read: &Read<i64>, args: &Args) -> Option<usize> {
    let answer = b.run(read, args).ok()?;
    usize::try_from(answer.rows.first().copied()?).ok()
}

pub(super) fn note_display_title(title: &str, body: &str) -> String {
    let title = title.trim();
    if !title.is_empty() {
        return title.chars().take(MAX_NAME_CHARS).collect();
    }
    let fallback: String = rich_text::title_words(body)
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    if fallback.is_empty() {
        shared::trash_untitled(EN).to_owned()
    } else {
        fallback
    }
}

fn selection_actions(sel: &mut Sel, ids: &[String]) -> Vec<wire::RoomMenuItem> {
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        super::selecting::act(ids, Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    let organize = blocks::menu_item(
        sel,
        "selection/organize",
        &shared::organize(EN),
        super::selecting::page(ids, super::organize::route),
    );
    let move_to = super::organize::move_item(sel, "selection/move", "note", ids);
    let star = blocks::menu_item(
        sel,
        "selection/star",
        &words::menu_star(EN),
        super::selecting::act(
            ids,
            Act::new("flag.set/starred", json!({ "flag": "starred", "ids": ids })),
        ),
    );
    let mut actions = vec![organize];
    actions.extend(move_to);
    actions.extend([star, trash]);
    actions
}

fn first_open_card(b: &mut Build<'_>) -> wire::RoomBlock {
    first::first_open(
        b,
        first::FirstOpen {
            app: "notes",
            icon: "Book",
            hue: "notes",
            sentence: home_words::first_open_notes(EN),
            action: (
                Handler::Open(NEW_NOTE.to_owned()),
                words::new_note_title(EN),
                "Plus",
            ),
            also: None,
        },
    )
}

struct NotesList {
    loaded: usize,
    sort: &'static str,
    select_on_open: bool,
    import: ImportHold,
}

struct PendingNotesImport {
    input: serde_json::Value,
    /// The vault's dry run: what importing would do.
    report: serde_json::Value,
}

const IMPORT_FILES: usize = 200;
const IMPORT_FILE_BYTES: usize = 60_000;
const IMPORT_READ_BYTES: u64 = 1_048_576;
const IMPORT_TOTAL_BYTES: usize = 4 * 1_048_576;

/// The Import row lives in the band every notes tab shares, so each tab holds the picked file's
/// preview and answers the same events.
#[derive(Default)]
struct ImportHold {
    pending: Option<PendingNotesImport>,
}

fn readable_files(e: &mut Event<'_>, picked: &wire::ShellPicked) -> Vec<(String, String)> {
    let mut total = 0_usize;
    let mut files = Vec::new();
    for file in picked.items.iter().take(IMPORT_FILES) {
        let Some(staged) = file.stage_handle.as_ref() else {
            continue;
        };
        let Ok(bytes) = e.door.held_bytes(&staged.content_hash, IMPORT_READ_BYTES) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        total = total.saturating_add(text.len());
        if text.len() > IMPORT_FILE_BYTES || total > IMPORT_TOTAL_BYTES {
            continue;
        }
        files.push((picked_name(&file.name), text));
    }
    files
}

impl ImportHold {
    fn page(&self, b: &mut Build<'_>, key: &str) -> Option<wire::Room> {
        self.pending
            .as_ref()
            .map(|pending| import_page(b, pending, key))
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
        if tag == "more:import" {
            self.pending = None;
        }
        if tag == "import:confirm"
            && let Some(pending) = self.pending.take()
        {
            return Some(
                match e.door.act(&Act::new("note.import", pending.input.clone())) {
                    Ok(done) => {
                        let notes = done
                            .output
                            .as_ref()
                            .and_then(|output| output["notes"].as_u64())
                            .unwrap_or_default();
                        Outcome::done(&words::import_done(EN, notes), done.undo)
                    }
                    Err(_) => {
                        self.pending = Some(pending);
                        Outcome::refuse(&words::import_failed(EN))
                    }
                },
            );
        }
        if tag == "import:notes:result" {
            return Some(self.picked(e, input));
        }
        handle_more_or_nav(tag)
    }

    fn picked(&mut self, e: &mut Event<'_>, input: &Input) -> Outcome {
        let Input::Effect(result) = input else {
            return Outcome::default();
        };
        let picked = match result.outcome.as_ref() {
            Some(wire::shell_effect_result::Outcome::Failed(failed)) if failed.cancelled => {
                return Outcome::default();
            }
            Some(wire::shell_effect_result::Outcome::Picked(picked)) => picked,
            _ => return Outcome::refuse(&words::import_failed(EN)),
        };
        if picked.items.is_empty() {
            return Outcome::default();
        }
        let files = readable_files(e, picked);
        let Some((first, _)) = files.first() else {
            return Outcome::refuse(&words::import_failed(EN));
        };
        let label = if files.len() == 1 {
            first.clone()
        } else {
            words::import_files(EN, files.len() as u64)
        };
        let mut input = json!({
            "arrived_via": "markdown",
            "arrived_label": label,
            "files": files
                .iter()
                .map(|(path, text)| json!({"path": path, "text": text}))
                .collect::<Vec<_>>(),
            "dry_run": true,
        });
        match e.door.command_result("note.import", &input) {
            Ok(report) => {
                input["dry_run"] = json!(false);
                self.pending = Some(PendingNotesImport { input, report });
                Outcome::default()
            }
            Err(_) => Outcome::refuse(&words::import_failed(EN)),
        }
    }
}

fn import_page(b: &mut Build<'_>, pending: &PendingNotesImport, key: &str) -> wire::Room {
    let count = |key: &str| pending.report[key].as_u64().unwrap_or_default();
    let rows: Vec<wire::RoomBlock> = [
        ("notes", words::import_count_notes(EN)),
        ("links", words::import_count_links(EN)),
        ("tags", words::import_count_tags(EN)),
        ("notebooks", words::import_count_notebooks(EN)),
        ("unresolved", words::import_count_unresolved(EN)),
        ("skipped", words::import_count_skipped(EN)),
    ]
    .into_iter()
    .map(|(key, label)| {
        blocks::still_row(&mut b.sel, &format!("import/count/{key}"), &label)
            .trailing(&count(key).to_string(), wire::RoomTone::Neutral)
            .into_block()
    })
    .collect();
    let mut confirm = blocks::action(
        &mut b.sel,
        "import/confirm",
        &words::import_confirm(EN, count("notes")),
        "",
        Handler::Tag("import:confirm".to_owned()),
    );
    confirm.primary = true;
    confirm.enabled = count("notes") > 0;
    let again = blocks::action(
        &mut b.sel,
        "import/again",
        &words::import_again(EN),
        "",
        Handler::Tag("more:import".to_owned()),
    );
    let content = vec![
        blocks::prose(&words::import_intro(EN)),
        blocks::section(&mut b.sel, "section/import", &words::import_ready(EN))
            .blocks(rows)
            .into_block(),
        blocks::action_stack(vec![confirm, again]),
    ];
    let band = notes_band(b, key);
    room(wire::RoomKind::AppPlace, key)
        .title(&words::import_title(EN))
        .band(band)
        .ready(content)
        .build()
}

impl Default for NotesList {
    fn default() -> Self {
        Self {
            loaded: 50,
            sort: SORT_UPDATED,
            select_on_open: false,
            import: ImportHold::default(),
        }
    }
}

impl RoomScreen for NotesList {
    fn key(&self) -> String {
        NOTES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(page) = self.import.page(b, NOTES) {
            return page;
        }
        if std::mem::take(&mut self.select_on_open) {
            b.ui.select_mode(true);
        }
        let own = own_count(b);
        let only_starred = b.ui.is_filtered(FILTER_STARRED);
        let about_kind = if b.ui.is_filtered(FILTER_ABOUT_PEOPLE) {
            Some("person")
        } else if b.ui.is_filtered(FILTER_ABOUT_EVENTS) {
            Some("event")
        } else {
            None
        };
        let term = b.ui.search_term().trim().to_owned();

        let (rows, more) = if term.is_empty() {
            let answer = if let Some(kind) = about_kind {
                b.selectable(
                    &reads::ABOUT_KIND,
                    &Args::new().text("kind", kind),
                    self.loaded,
                    |row| (&row.id, row.starred),
                )
            } else if only_starred {
                if self.sort == SORT_TITLE {
                    b.selectable(&reads::STARRED_BY_TITLE, &Args::new(), self.loaded, |row| {
                        (&row.id, row.starred)
                    })
                } else {
                    b.selectable(&reads::STARRED, &Args::new(), self.loaded, |row| {
                        (&row.id, row.starred)
                    })
                }
            } else if self.sort == SORT_TITLE {
                b.selectable(&reads::LIST_BY_TITLE, &Args::new(), self.loaded, |row| {
                    (&row.id, row.starred)
                })
            } else {
                b.selectable(&reads::LIST, &Args::new(), self.loaded, |row| {
                    (&row.id, row.starred)
                })
            };
            match answer {
                Ok(answer) => (answer.rows, answer.next.is_some()),
                Err(err) => {
                    return room(wire::RoomKind::AppPlace, NOTES)
                        .title(&words::title(EN))
                        .band(notes_band(b, NOTES))
                        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        } else {
            (Vec::new(), false)
        };

        if !term.is_empty()
            && let Err(sentence) = search_view::load(b.ui, b.door, &["note", "notebook"], &term)
        {
            return room(wire::RoomKind::AppPlace, NOTES)
                .title(&words::title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .band(notes_band(b, NOTES))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }

        let ids: Vec<String> = if term.is_empty() {
            rows.iter().map(|r| r.id.clone()).collect()
        } else {
            search_view::selectable_ids(b.ui)
        };
        let listed = ids.len();
        b.list(ids);

        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let filtered = only_starred || about_kind.is_some();
        let shown = if !term.is_empty() {
            Some(listed)
        } else if let Some(kind) = about_kind {
            counted(b, &reads::ABOUT_KIND_COUNT, &Args::new().text("kind", kind))
        } else if only_starred {
            counted(b, &reads::STARRED_COUNT, &Args::new())
        } else {
            own
        };
        let count_str = shown
            .filter(|shown| *shown > 0)
            .map(|shown| words::notes_count(EN, shown as u64))
            .unwrap_or_default();

        let mut filter_starred = blocks::menu_item(
            &mut b.sel,
            FILTER_STARRED,
            &words::filter_starred(EN),
            Handler::Filter(FILTER_STARRED.to_owned()),
        );
        filter_starred.checked = only_starred;
        let mut about_people = blocks::menu_item(
            &mut b.sel,
            FILTER_ABOUT_PEOPLE,
            &words::filter_about_people(EN),
            Handler::Filter(FILTER_ABOUT_PEOPLE.to_owned()),
        );
        about_people.checked = about_kind == Some("person");
        let mut about_events = blocks::menu_item(
            &mut b.sel,
            FILTER_ABOUT_EVENTS,
            &words::filter_about_events(EN),
            Handler::Filter(FILTER_ABOUT_EVENTS.to_owned()),
        );
        about_events.checked = about_kind == Some("event");

        let mut sort_updated = blocks::menu_item(
            &mut b.sel,
            SORT_UPDATED,
            &words::sort_updated(EN),
            Handler::Tag(SORT_UPDATED.to_owned()),
        );
        sort_updated.checked = self.sort == SORT_UPDATED;
        let mut sort_title = blocks::menu_item(
            &mut b.sel,
            SORT_TITLE,
            &words::sort_title(EN),
            Handler::Tag(SORT_TITLE.to_owned()),
        );
        sort_title.checked = self.sort == SORT_TITLE;

        let filter_menu = blocks::menu(
            "notes-filter-menu",
            vec![
                blocks::menu_section(
                    &words::filter_section_show(EN),
                    vec![filter_starred, about_people, about_events],
                ),
                blocks::menu_section(
                    &words::filter_section_sort(EN),
                    vec![sort_updated, sort_title],
                ),
            ],
            &mut b.sel,
        );

        let mut content = Vec::new();
        if !term.is_empty() {
            content = search_view::rows(b, selecting);
            if content.is_empty() {
                content.push(blocks::no_match("notes", &term));
            }
        } else if rows.is_empty() {
            content.push(first_open_card(b));
        } else {
            let notebooks = notebook_titles(b);
            if !filtered && own == Some(0) {
                content.push(first_open_card(b));
            }
            let (examples, notes): (Vec<_>, Vec<_>) =
                rows.iter().partition(|r| !filtered && r.teaching_starter);
            let (starred_rows, regular_rows): (Vec<_>, Vec<_>) =
                notes.into_iter().partition(|r| !filtered && r.starred);

            if !starred_rows.is_empty() {
                let blocks_starred: Vec<_> = starred_rows
                    .iter()
                    .map(|row| {
                        let sel_on = b.ui.is_picked(&row.id);
                        build_note_row(b, "starred", row, &notebooks, selecting, sel_on)
                    })
                    .collect();
                let mut section =
                    blocks::section(&mut b.sel, "section/starred", &words::section_starred(EN))
                        .icon("Star")
                        .icon_hue(NOTES)
                        .blocks(blocks_starred);
                if more && regular_rows.is_empty() {
                    section = section.next_page(&mut b.sel, "section/starred/more");
                }
                content.push(section.into_block());
            }

            if !regular_rows.is_empty() {
                let blocks_regular: Vec<_> = regular_rows
                    .iter()
                    .map(|row| {
                        let sel_on = b.ui.is_picked(&row.id);
                        build_note_row(b, "note", row, &notebooks, selecting, sel_on)
                    })
                    .collect();
                let heading = if starred_rows.is_empty() {
                    String::new()
                } else {
                    words::section_notes(EN)
                };
                let mut sec =
                    blocks::section(&mut b.sel, "section/notes", &heading).blocks(blocks_regular);

                if more {
                    sec = sec.next_page(&mut b.sel, "section/notes/more");
                }
                content.push(sec.into_block());
            }
            if !examples.is_empty() {
                let starters: Vec<_> = examples
                    .iter()
                    .map(|row| {
                        let sel_on = b.ui.is_picked(&row.id);
                        build_note_row(b, "note", row, &notebooks, selecting, sel_on)
                    })
                    .collect();
                content.push(
                    blocks::section(&mut b.sel, "section/starters", &words::section_starters(EN))
                        .style(wire::RoomSectionStyle::Eyebrow)
                        .blocks(starters)
                        .into_block(),
                );
            }
        }

        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = notes_band(b, NOTES);

        let mut page = room(wire::RoomKind::AppPlace, NOTES)
            .title(&words::title(EN))
            .subtitle(&count_str);
        if filtered || selecting || own != Some(0) {
            let (filter_menu, filters) = super::frame::split_filters(filter_menu, 1);
            page = page.filter_select(&mut b.sel, filter_menu, filters, b.ui);
        }
        page.key(
            &mut b.sel,
            "header/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::add_note(EN),
            Handler::Open(NEW_NOTE.to_owned()),
        )
        .band(band)
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
        .ready(content)
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(out) = self.import.on(e, tag, input) {
            return out;
        }
        if tag == SORT_UPDATED {
            self.sort = SORT_UPDATED;
            return Outcome::default();
        }
        if tag == SORT_TITLE {
            self.sort = SORT_TITLE;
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
            kinds: &["note", "notebook"],
            hue: "notes",
        },
        notes_band,
        |b| Ok(search_view::rows(b, false)),
    )
}

struct NotebooksList {
    import: ImportHold,
    loaded: usize,
}

impl RoomScreen for NotebooksList {
    fn key(&self) -> String {
        NOTEBOOKS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(page) = self.import.page(b, NOTEBOOKS) {
            return page;
        }
        if let Some(found) = search_results(b, NOTEBOOKS) {
            return found;
        }
        let read = b
            .pages(
                &entity_reads::CONTAINERS_BY_KIND,
                &Args::new().text("kind", "notebook").text("member", "note"),
                self.loaded,
                LastPage::Keep,
            )
            .and_then(|books| Ok((books, b.live_of_kind("notebook")?)));
        let (books, book_count) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, NOTEBOOKS)
                    .title(&words::notebooks_title(EN))
                    .band(notes_band(b, NOTEBOOKS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let count_str = words::notebooks_count(EN, book_count);
        let mut content = Vec::new();
        if books.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_notebook(EN),
                "Plus",
                Handler::Open(NEW_NOTEBOOK.to_owned()),
            );
            content.push(blocks::empty(
                glyph("Book", "notes"),
                &words::empty_notebooks_body(EN),
                Some(add),
            ));
        } else {
            let rows: Vec<_> = books
                .rows
                .iter()
                .map(|book| {
                    let id = &book.id;
                    let menu = book_menu(&mut b.sel, &format!("book/{id}/menu"), id).build();
                    blocks::row(
                        &mut b.sel,
                        &format!("book/{id}"),
                        &book.title,
                        Handler::Open(format!("notes/notebook/{id}")),
                    )
                    .mark(blocks::glyph_mark("Book", "notes"))
                    .trailing(&book.held.to_string(), wire::RoomTone::Neutral)
                    .menu(menu)
                    .into_block()
                })
                .collect();
            let mut sec = blocks::section(
                &mut b.sel,
                "section/notebooks",
                &words::section_notebooks(EN),
            )
            .blocks(rows);
            if books.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/notebooks/more");
            }
            content.push(sec.into_block());
        }

        let band = notes_band(b, NOTEBOOKS);
        room(wire::RoomKind::AppPlace, NOTEBOOKS)
            .title(&words::notebooks_title(EN))
            .subtitle(&count_str)
            .key(
                &mut b.sel,
                "header/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_notebook(EN),
                Handler::Open(NEW_NOTEBOOK.to_owned()),
            )
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        self.import.on(e, tag, input).unwrap_or_default()
    }
}

/// How many live notes a notebook holds.
fn held_notes(b: &mut Build<'_>, id: &str) -> u64 {
    b.run(&entity_reads::HELD_COUNTS, &Args::new().text("home", id))
        .map(|held| {
            held.rows
                .iter()
                .filter(|row| row.kind == "note")
                .map(|row| u64::try_from(row.count).unwrap_or_default())
                .sum()
        })
        .unwrap_or_default()
}

struct NotebookDetail {
    id: String,
    loaded: usize,
}

impl RoomScreen for NotebookDetail {
    fn key(&self) -> String {
        format!("notes/notebook/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let notebooks = notebook_titles(b);
        let meta = match b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::notebooks_title(EN))
                    .back_from(b, &words::notebooks_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(book) = meta else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::notebooks_title(EN))
                .back_from(b, &words::notebooks_title(EN))
                .ready(vec![blocks::empty(
                    glyph("Book", "notes"),
                    &words::notebook_not_found(EN),
                    None,
                )])
                .build();
        };

        let answer = match b.selectable(
            &reads::IN_NOTEBOOK,
            &Args::new().text("notebook", &self.id),
            self.loaded,
            |row| (&row.id, row.starred),
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&book.title)
                    .back_from(b, &words::notebooks_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        b.list(answer.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let new_in_book = format!("notes/new/in/{}", self.id);
        let count_str = if answer.rows.is_empty() {
            String::new()
        } else {
            words::notes_count(EN, held_notes(b, &self.id))
        };
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_note(EN),
                "Plus",
                Handler::Open(new_in_book.clone()),
            );
            content.push(blocks::empty(
                glyph("Journal", "notes"),
                &words::empty_notebook_title(EN),
                Some(add),
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_note_row(b, "note", row, &notebooks, selecting, on)
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/notes", "").blocks(rows);
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/notes/more");
            }
            content.push(sec.into_block());
        }

        let menu = book_menu(&mut b.sel, "header/menu", &self.id).build();
        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&book.title)
            .subtitle(&count_str)
            .back_from(b, &words::notebooks_title(EN))
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct NewNotebookForm {
    loaded_draft: bool,
    drafted: bool,
    dirty: bool,
    error: Option<String>,
}

impl RoomScreen for NewNotebookForm {
    fn key(&self) -> String {
        NEW_NOTEBOOK.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded_draft {
            self.loaded_draft = true;
            if let Some(key) = draft_key(b.door, "notebook")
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
            &words::field_notebook_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required();
        if let Some(err) = &self.error {
            name_field = name_field.error(err);
        }
        let name_val = b.ui.fields.value("name").unwrap_or("").to_owned();
        let (name_field, free) = super::naming::judged(b, "notebook", &name_val, None, name_field);
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: free && !name_val.trim().is_empty(),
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
        room(wire::RoomKind::Sheet, NEW_NOTEBOOK)
            .title(&words::new_notebook_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "cancel" {
            if let Some(key) = draft_key(e.door, "notebook") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if let Some(id) = tag.strip_prefix("use:") {
            if let Some(key) = draft_key(e.door, "notebook") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::swap(&format!("notes/notebook/{id}"));
        }
        if tag == "name" && matches!(input, Input::Text(_)) {
            self.dirty = true;
            self.drafted = draft_key(e.door, "notebook").is_some_and(|key| {
                let payload = json!({
                    "v": 1,
                    "kind": "notebook",
                    "fields": { "name": e.ui.fields.value("name").unwrap_or("") },
                    "saved_at": e.door.now_ms(),
                });
                e.door.device_put(&key, &payload.to_string()).is_ok()
            });
            return Outcome::default();
        }
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_title_required(EN));
                return Outcome::default();
            }
            let id = mint_uuid_v7(e.door.now_ms());
            let act = Act::new(
                "container.create",
                json!({ "id": id, "kind": "notebook", "title": name }),
            );
            match e.door.act(&act) {
                Ok(done) => {
                    if let Some(key) = draft_key(e.door, "notebook") {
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

struct JournalList {
    loaded: usize,
    import: ImportHold,
}

impl Default for JournalList {
    fn default() -> Self {
        Self {
            loaded: 50,
            import: ImportHold::default(),
        }
    }
}

impl RoomScreen for JournalList {
    fn key(&self) -> String {
        JOURNAL.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(page) = self.import.page(b, JOURNAL) {
            return page;
        }
        if let Some(found) = search_results(b, JOURNAL) {
            return found;
        }
        let notebooks = notebook_titles(b);
        let answer = match b.selectable(&reads::JOURNAL, &Args::new(), self.loaded, |row| {
            (&row.id, row.starred)
        }) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, JOURNAL)
                    .title(&words::tab_journal(EN))
                    .band(notes_band(b, JOURNAL))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let today = b.door.today();
        let new_today = format!("notes/new/journal/{today}");
        b.list(answer.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let bare = answer.rows.is_empty();
        let count_str = counted(b, &reads::JOURNAL_COUNT, &Args::new())
            .filter(|entries| *entries > 0)
            .map(|entries| words::entries_count(EN, entries as u64))
            .unwrap_or_default();
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            content.push(blocks::empty(
                glyph("PenLine", "notes"),
                &words::empty_journal_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "empty/add",
                    &words::add_entry(EN),
                    "Plus",
                    Handler::Open(new_today.clone()),
                )),
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_note_row(b, "journal", row, &notebooks, selecting, on)
                })
                .collect();
            let mut sec =
                blocks::section(&mut b.sel, "section/entries", &words::section_entries(EN))
                    .blocks(rows);
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/entries/more");
            }
            content.push(sec.into_block());
        }

        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = notes_band(b, JOURNAL);
        let mut page = room(wire::RoomKind::AppPlace, JOURNAL)
            .title(&words::tab_journal(EN))
            .subtitle(&count_str);
        if !bare {
            let select = blocks::menu("journal-filter-menu", Vec::new(), &mut b.sel);
            page = page.filter_select(&mut b.sel, select, Vec::new(), b.ui);
        }
        page.key(
            &mut b.sel,
            "header/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::add_entry(EN),
            Handler::Open(new_today),
        )
        .band(band)
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
        .ready(content)
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(out) = self.import.on(e, tag, input) {
            return out;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

const JOURNAL_DRAFT: &str = "journal";

fn moods() -> [String; 5] {
    [
        words::mood_great(EN),
        words::mood_good(EN),
        words::mood_okay(EN),
        words::mood_low(EN),
        words::mood_rough(EN),
    ]
}

/// A journal entry: a few lines about the day, and its mood when the member picks one.
struct JournalEntryForm {
    day: String,
    /// The day the entry is for: the page's, or the day the words kept unsaved were written for.
    entry_day: String,
    resumed: bool,
    loaded: bool,
    drafted: bool,
    error: Option<String>,
}

impl JournalEntryForm {
    fn new(day: &str) -> Self {
        Self {
            day: day.to_owned(),
            entry_day: day.to_owned(),
            resumed: false,
            loaded: false,
            drafted: false,
            error: None,
        }
    }

    fn load_draft(&mut self, b: &mut Build<'_>) {
        let Some(held) = super::draft::read(b.door, JOURNAL_DRAFT) else {
            return;
        };
        let text = |name: &str| held.get(name).and_then(serde_json::Value::as_str);
        for name in ["mood", "entry"] {
            b.ui.fields.get_or(name, text(name).unwrap_or_default());
        }
        if let Some(day) = text("day") {
            day.clone_into(&mut self.entry_day);
        }
        self.resumed = true;
        self.drafted = true;
    }

    fn keep_draft(&mut self, e: &Event<'_>) {
        let [mood, entry] = ["mood", "entry"].map(|name| e.ui.fields.value(name).unwrap_or(""));
        if mood.trim().is_empty() && entry.trim().is_empty() {
            super::draft::clear(e.door, JOURNAL_DRAFT);
            self.drafted = false;
            return;
        }
        self.drafted = super::draft::write(
            e.door,
            JOURNAL_DRAFT,
            &json!({ "route": self.key(), "day": self.entry_day, "mood": mood, "entry": entry }),
        );
    }
}

impl RoomScreen for JournalEntryForm {
    fn key(&self) -> String {
        format!("notes/new/journal/{}", self.day)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !std::mem::replace(&mut self.loaded, true) {
            self.load_draft(b);
        }
        let entry_sheet = super::mention::take(b, "entry");
        let picked = b.ui.fields.get_or("mood", "").value().to_owned();
        let mood = form::choice(
            &mut b.sel,
            "mood",
            &words::field_mood(EN),
            wire::RoomChoiceStyle::Chips,
            moods()
                .iter()
                .map(|mood| blocks::option(mood, mood, *mood == picked))
                .collect(),
        );
        let mut entry = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "entry",
            &words::field_entry(EN),
            wire::RoomTextKind::Paragraph,
            "",
            60_000,
        )
        .hint(&words::field_entry_hint(EN))
        .mentions(entry_sheet);
        if let Some(err) = &self.error {
            entry = entry.error(err);
        }
        let written =
            b.ui.fields
                .value("entry")
                .is_some_and(|entry| !entry.trim().is_empty());
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: written,
                dirty: written || !picked.is_empty(),
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let block = form::ready_to_type(
            form::form(
                vec![entry.build(), mood.build()],
                Vec::new(),
                Save::Explicit(save),
            ),
            true,
        );
        let mut page = room(wire::RoomKind::Sheet, &self.key()).title(&words::add_entry(EN));
        if self.entry_day != self.day {
            page = page.subtitle(&crate::kit::civil::long(
                EN,
                &self.entry_day,
                &b.door.today(),
            ));
        }
        page.back(&mut b.sel, &words::tab_journal(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "cancel" {
            super::draft::clear(e.door, JOURNAL_DRAFT);
            return Outcome::pop();
        }
        if tag == "mood"
            && let Input::Option(mood) = input
        {
            let again = e.ui.fields.value("mood") == Some(mood.as_str());
            e.ui.fields.reset("mood", if again { "" } else { mood });
        }
        if tag != "save" {
            super::mention::pick_any(&mut e.ui.fields, &["entry"], tag);
            self.keep_draft(e);
            return Outcome::default();
        }
        let mood = e.ui.fields.value("mood").unwrap_or("").trim().to_owned();
        let entry = e.ui.fields.value("entry").unwrap_or("").trim().to_owned();
        if entry.is_empty() {
            return Outcome::default();
        }
        let mut note = json!({
            "id": mint_uuid_v7(e.door.now_ms()),
            "title": "",
            "body": entry,
            "journal_on": self.entry_day,
            "mentions": e.ui.fields.pins_of(&["entry"]),
        });
        if !mood.is_empty() {
            note["mood"] = json!(mood);
        }
        let act = Act::new("note.create", note);
        match e.door.act(&act) {
            Ok(done) => {
                super::draft::clear(e.door, JOURNAL_DRAFT);
                let mut out = Outcome::done(&done.sentence, done.undo);
                out.nav = super::screen::Nav::Pop;
                if !self.resumed && self.entry_day == e.door.today() {
                    super::location::capture(e.door, &done, out)
                } else {
                    out
                }
            }
            Err(refused) => {
                self.error = Some(refused.0.clone());
                Outcome::refuse(&refused.0)
            }
        }
    }
}

/// What the note is about, as the chip above its title.
fn about_chips(b: &mut Build<'_>, note: &reads::NoteDetail) -> Vec<wire::RoomChip> {
    b.run(&reads::ABOUT, &Args::new().text("id", &note.id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|about| {
            blocks::chip(
                &fill(&words::about_line(EN), &[("title", &about.title)]),
                wire::RoomTone::Accent,
            )
        })
        .into_iter()
        .collect()
}

/// The note's tags, each with its remove, then the add chip or the inline field.
fn note_tags(b: &mut Build<'_>, id: &str) -> Option<Box<wire::RoomTags>> {
    match super::organize::tag_block(b, &[id.to_owned()], false) {
        Ok(wire::RoomBlock {
            kind: Some(wire::room_block::Kind::Tags(tags)),
            ..
        }) => Some(Box::new(tags)),
        _ => None,
    }
}

/// The journal day and mood, else the notebook the note is in.
fn editor_when(b: &mut Build<'_>, note: &reads::NoteDetail) -> Option<String> {
    if let Some(day) = &note.journal_on {
        return Some(journal_when(b.door, day, note.mood.as_deref()));
    }
    note.parent_id.as_ref().and_then(|id| {
        b.run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|meta| meta.title)
            .filter(|title| !title.trim().is_empty())
    })
}

struct NoteEditor {
    id: Option<String>,
    notebook_id: Option<String>,
    journal_on: Option<String>,
    title: String,
    writing: Writing,
    rev: u64,
    expected_rev: Option<i64>,
    /// `expected_rev` before the vault's newer words were taken in.
    typed_over_rev: Option<i64>,
    loaded: bool,
    autosave_phase: wire::RoomAutosavePhase,
    autosave_label: String,
    /// The vault moved past `expected_rev`: nothing saves until the member reloads.
    conflict: bool,
    /// The words before something was taken out of them, for the status line's Undo to come back to.
    before: Option<rich_text::Edit>,
    /// The page was opened to write a new note, so it keeps asking for the keyboard after its
    /// first save gives it the note's own key.
    born_new: bool,
    confirm_discard: bool,
}

impl NoteEditor {
    fn new_note(notebook_id: Option<String>) -> Self {
        Self {
            id: None,
            notebook_id,
            journal_on: None,
            title: String::new(),
            writing: Writing::new(String::new(), false),
            rev: 0,
            expected_rev: None,
            typed_over_rev: None,
            loaded: true,
            autosave_phase: wire::RoomAutosavePhase::Clean,
            autosave_label: String::new(),
            conflict: false,
            before: None,
            born_new: true,
            confirm_discard: false,
        }
    }

    fn existing(id: String) -> Self {
        Self {
            id: Some(id),
            notebook_id: None,
            journal_on: None,
            title: String::new(),
            writing: Writing::new(String::new(), false),
            rev: 0,
            expected_rev: None,
            typed_over_rev: None,
            loaded: false,
            autosave_phase: wire::RoomAutosavePhase::Clean,
            autosave_label: String::new(),
            conflict: false,
            before: None,
            born_new: false,
            confirm_discard: false,
        }
    }
}

impl RoomScreen for NoteEditor {
    fn key(&self) -> String {
        match &self.id {
            Some(id) => format!("notes/note/{id}"),
            None => NEW_NOTE.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.confirm_discard {
            return text_editor::ask_before_dropping(b, &self.key());
        }
        let mut starred = false;
        let mut subtitle: Option<String> = None;
        let mut chips = Vec::new();
        let mut tags: Option<Box<wire::RoomTags>> = None;
        let mut byline = String::new();
        let mut assets = Vec::new();
        let mut details = Vec::new();
        let initial_load = !self.loaded;
        let typing = centraid_vault::commands::inline_tag::unfinished(
            self.writing.body(),
            self.writing.caret(),
        );

        if let Some(id) = self.id.clone() {
            let detail = match b.run(&reads::BY_ID, &Args::new().text("id", &id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(err) => {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::title(EN))
                        .back_from(b, &words::title(EN))
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(note) = detail else {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::title(EN))
                    .back_from(b, &words::title(EN))
                    .ready(vec![blocks::empty(
                        glyph("Journal", "notes"),
                        &words::not_found(EN),
                        None,
                    )])
                    .build();
            };
            if !self.loaded {
                self.title = note.title.clone();
                let seq = self.writing.accepted_seq;
                self.writing = Writing::new(note.body.clone(), note.format != "markdown");
                self.writing.accepted_seq = seq;
                self.journal_on = note.journal_on.clone();
                self.notebook_id = note.parent_id.clone();
                self.loaded = true;
            }
            starred = note.starred;
            subtitle = editor_when(b, &note);
            chips = about_chips(b, &note);
            tags = note_tags(b, &id);
            if let (Some(tags), Some(typing)) = (tags.as_mut(), &typing) {
                let chip = format!("#{typing}");
                tags.chips
                    .retain(|tag| fold_label(&tag.label) != fold_label(&chip));
            }
            let book = subtitle.clone().filter(|_| note.journal_on.is_none());
            let journal = note.journal_on.clone();
            let mood = note.mood.clone();
            let at = note.updated_at.clone();
            let line = move |door: &dyn Door| {
                let edited = edited(door, &at);
                match &book {
                    Some(book) => format!("{book} · {edited}"),
                    None => edited,
                }
            };
            byline = line(b.door);
            b.day_clock(move |door, room| {
                if let (Some(day), Some(header)) = (&journal, &mut room.header) {
                    header.subtitle = journal_when(door, day, mood.as_deref());
                }
                if let Some(wire::room::State::Ready(ready)) = &mut room.state {
                    for block in &mut ready.blocks {
                        if let Some(wire::room_block::Kind::NoteEditor(editor)) = &mut block.kind {
                            editor.byline = line(door);
                        }
                    }
                }
            });
            let arrived_label = note.arrived_label;

            if let Ok(head) = b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", &id))
                && let Some(row) = head.rows.first()
            {
                if initial_load {
                    self.expected_rev = Some(row.seq);
                } else if !self.conflict
                    && self.expected_rev != Some(row.seq)
                    && self.autosave_phase != wire::RoomAutosavePhase::Refused
                {
                    let undone = self
                        .before
                        .take_if(|before| before.body == note.body && self.title == note.title);
                    if let Some(before) = undone {
                        self.expected_rev = Some(row.seq);
                        self.writing.take(before);
                    } else {
                        self.title = note.title.clone();
                        self.writing.set(note.body.clone(), None);
                        self.typed_over_rev = self.expected_rev.replace(row.seq);
                        self.rev += 1;
                    }
                }
            }

            assets = b
                .all(&reads::ASSETS, &Args::new().text("id", &id))
                .unwrap_or_default();

            details.extend(property_facts(&mut b.sel, &id, note.properties.as_deref()));
            if let Some(label) = arrived_label {
                let line = fill(&shared::origin_line(EN), &[("label", &label)]);
                details.push(blocks::origin(&mut b.sel, &line, None));
            }
        }

        let mut suggest = self.writing.trigger.clone().map(|(trig, query)| {
            if trig == "#" {
                super::mention::tag_sheet(b, query, "suggest-tag:", &[], typing.as_deref())
            } else {
                super::mention::sheet(b, "suggest", trig, query)
            }
        });
        if let (Some(sheet), Some(own)) = (suggest.as_mut(), self.id.as_deref()) {
            sheet
                .candidates
                .retain(|candidate| !candidate.selector_id.ends_with(own));
        }

        let links = links(b, self.id.as_deref());
        let lines = self.writing.lines();
        let on = |line: &&rich_text::Line| !line.is_blank();
        let mut taps = NoteTaps {
            links: &links,
            ordinal: -1,
            missing: 0,
            seen: BTreeMap::new(),
            assets: &assets,
            written: (
                lines.iter().find(on).map_or(0, |line| line.index),
                lines.iter().rfind(on).map_or(0, |line| line.index),
            ),
        };
        let (rich, parts) = self.writing.drawn(&mut b.sel, &mut taps);
        let strip = assets
            .iter()
            .filter(|asset| {
                !lines.iter().any(|line| {
                    matches!(&line.kind, rich_text::LineKind::Picture(picture) if picture.asset == asset.id)
                })
            })
            .map(|asset| asset_media(&mut b.sel, &format!("asset/{}", asset.id), asset))
            .collect();
        let (missing_label, missing_action, (missing_start, missing_end)) =
            match loose_link(&mut b.sel, &links, self.writing.body()) {
                Some(loose) => (loose.label, Some(loose.action), loose.span),
                None => (String::new(), None, (0, 0)),
            };
        let editor_sel = blocks::canvas(&mut b.sel, "editor", "editor");
        let (caret, caret_end) = self.writing.selection();
        let editor_block = blocks::note_editor(wire::RoomNoteEditor {
            keys: writing::keys(&mut b.sel, true),
            parts,
            caret,
            caret_end,
            selector_id: editor_sel,
            title: self.title.clone(),
            body: self.writing.body().to_owned(),
            rev: self.rev,
            accepted_seq: self.writing.accepted_seq,
            read_only: false,
            focused: self.born_new || self.writing.body().is_empty(),
            autosave: (self.id.is_some()
                || self.autosave_phase == wire::RoomAutosavePhase::Refused)
                .then(|| wire::RoomAutosave {
                    reload_label: if self.conflict {
                        shared::stale_reload_label(EN)
                    } else {
                        String::new()
                    },
                    reload_selector_id: if self.conflict {
                        b.sel.on("editor/reload", Handler::Tag("reload".to_owned()))
                    } else {
                        String::new()
                    },
                    ..text_editor::saved(self.autosave_phase, &self.autosave_label)
                }),
            suggest,
            assets: strip,
            rich,
            body_only: false,
            chips,
            tags,
            starred,
            byline,
            missing_label,
            missing_action,
            missing_start,
            missing_end,
            details,
        });

        let mut frame = text_editor::bar(
            b,
            &self.key(),
            "",
            &words::title(EN),
            self.holds_unsaved_text(),
        );

        if let Some(line) = subtitle.or_else(|| self.journal_on.clone()) {
            frame = frame.subtitle(&line);
        }

        if let Some(id) = &self.id {
            let recorded = super::location::recorded(b, id);
            let menu = note_menu(&mut b.sel, "header/menu", id, starred)
                .location(recorded)
                .share_by(Handler::Tag("share".to_owned()))
                .tag_by(Handler::Tag("tag-field:open".to_owned()))
                .trash(Handler::Tag("trash".to_owned()))
                .build();
            frame = frame.menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu);
        }

        frame.ready(vec![editor_block]).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(id) = self.id.as_deref()
            && let Some(outcome) = asset_action(e, id, tag)
        {
            return outcome;
        }
        if let Some(id) = self.id.clone()
            && let Some(outcome) = super::organize::tag_on(e, &[id], tag)
        {
            return outcome;
        }
        if tag == "editor" {
            match input {
                Input::Canvas(wire::room_canvas_event::Kind::NoteEdit(edit)) => {
                    self.writing.accepted_seq = edit.seq;
                    if edit.title == self.title && edit.body == self.writing.body() {
                        return Outcome::default();
                    }
                    self.typed_over(edit.rev);
                    self.title = edit.title.clone();
                    self.writing.typed(&edit.body, edit.caret);
                    self.writing.trigger = None;
                    return self.autosave(e.door);
                }
                Input::Canvas(wire::room_canvas_event::Kind::NoteFormat(asked)) => {
                    self.writing.accepted_seq = asked.seq;
                    self.typed_over(asked.rev);
                    let before = self.writing.kept();
                    let did = self.writing.format(asked, ASKS);
                    return self.after(e.door, did, before);
                }
                Input::Canvas(wire::room_canvas_event::Kind::NoteTrigger(typed)) => {
                    self.writing.trigger(typed);
                    return Outcome::default();
                }
                _ => {}
            }
        }
        if tag == PICKED_PHOTO {
            return match super::attachments::picked("photo", input) {
                Ok(Some(file)) => self.put_picture(e.door, &file),
                Ok(None) => Outcome::default(),
                Err(refused) => Outcome::refuse(&refused),
            };
        }
        if let Some(asset) = tag.strip_prefix(writing::SHARE_ASSET) {
            return self.share_asset(e, asset);
        }
        let before = self.writing.kept();
        if let Some(did) = self.writing.on_menu(tag, ASKS) {
            return self.after(e.door, did, before);
        }
        if tag == "reload" {
            self.conflict = false;
            self.loaded = false;
            self.autosave_phase = wire::RoomAutosavePhase::Clean;
            return Outcome::default();
        }
        if tag == text_editor::LEAVE {
            let mut saved = self.autosave(e.door);
            if self.autosave_phase == wire::RoomAutosavePhase::Refused {
                self.confirm_discard = true;
                return Outcome::default();
            }
            saved.nav = super::screen::Nav::Pop;
            return saved;
        }
        if let Some(out) = text_editor::answered(tag, &mut self.confirm_discard) {
            return out;
        }
        if let Some(line) = tag.strip_prefix("check:") {
            let flipped = line
                .parse()
                .ok()
                .and_then(|line| rich_text::toggle(self.writing.body(), line));
            let Some(body) = flipped else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            self.writing.set(body, None);
            return self.autosave(e.door);
        }
        let picked = if let Some(label) = tag.strip_prefix("suggest-tag:") {
            let label = centraid_vault::commands::inline_tag::written(label);
            Some(self.writing.pick(&format!("#{label} ")))
        } else {
            tag.strip_prefix("suggest:")
                .map(|picked| self.writing.pick_item(picked))
        };
        if let Some(picked) = picked {
            return if picked {
                self.autosave(e.door)
            } else {
                Outcome::refuse(&shared::read_failed(EN))
            };
        }
        if tag == "trash"
            && let Some(id) = &self.id
        {
            let act = Act::new("entity.trash", json!({ "ids": [id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if tag == "share" && self.id.is_some() {
            let body = rich_text::without_pictures(self.writing.body());
            return super::export::share(&self.title, "note", Some(&body), &words::shared(EN));
        }
        Outcome::default()
    }

    fn on_answer(&mut self, door: &dyn Door, answer: &str) {
        if self.writing.answered(answer) {
            let _ = self.autosave(door);
        }
    }
}

impl NoteEditor {
    /// Words typed over an older `rev` are saved against the version they were typed over.
    fn typed_over(&mut self, rev: u64) {
        if rev < self.rev {
            self.expected_rev = self.typed_over_rev;
        }
    }

    fn after(&mut self, door: &dyn Door, did: Did, before: rich_text::Edit) -> Outcome {
        match did {
            Did::Nothing => Outcome::default(),
            Did::Ask(route) => Outcome::push(&route),
            Did::Photo => Outcome::effect(
                PICKED_PHOTO,
                wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto::default()),
            ),
            Did::Changed => self.autosave(door),
            Did::Removed(sentence) => {
                self.before = Some(before);
                self.save(door, Some(&sentence))
            }
        }
    }

    /// Keep the picked photo with the note, and put it where the caret stood.
    fn put_picture(&mut self, door: &dyn Door, file: &super::attachments::Picked) -> Outcome {
        if self.id.is_none() {
            let made = self.save(door, None);
            if self.id.is_none() {
                return made;
            }
        }
        let mut input = json!({
            "id": self.id,
            "blob": file.blob,
            "name": file.name,
            "media_type": file.media_type,
        });
        if let Some(rev) = self.expected_rev {
            input["expected_rev"] = json!(rev);
        }
        let output = match door.act(&Act::new("note.asset_add", input).quiet()) {
            Ok(done) => done.output.unwrap_or_default(),
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        self.expected_rev = output["rev"].as_i64().or(self.expected_rev);
        if let Some(asset) = output["asset_id"].as_str()
            && file.media_type.starts_with("image/")
        {
            self.writing.insert_picture(asset, "");
        }
        self.autosave(door)
    }

    fn share_asset(&self, e: &Event<'_>, asset: &str) -> Outcome {
        let Some(asset) = self.id.as_deref().and_then(|note| asset_of(e, note, asset)) else {
            return Outcome::refuse(&shared::share_failed(EN));
        };
        let Some(path) = super::attachments::original_path(e.door, asset_ref(&asset)) else {
            return Outcome::refuse(&shared::share_failed(EN));
        };
        let item = wire::ShellShareItem {
            name: asset.name.clone(),
            media_type: asset.media_type,
            path,
            ..Default::default()
        };
        super::export::share_files(vec![item], &asset.name, false)
    }

    fn pin_input(&self) -> serde_json::Value {
        self.writing
            .pins
            .iter()
            .map(|(title, id)| json!({ "title": title, "id": id }))
            .collect()
    }

    fn changed_elsewhere(&self, door: &dyn Door, id: &str) -> bool {
        door.reader()
            .ok()
            .and_then(|reader| {
                reader
                    .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))
                    .ok()
            })
            .and_then(|answer| answer.rows.first().map(|row| row.seq))
            .is_some_and(|head| Some(head) != self.expected_rev)
    }

    /// Whether leaving now would drop text the vault refused.
    fn holds_unsaved_text(&self) -> bool {
        self.autosave_phase == wire::RoomAutosavePhase::Refused
            && (self.id.is_some()
                || !self.title.trim().is_empty()
                || !self.writing.body().trim().is_empty())
    }

    fn autosave(&mut self, door: &dyn Door) -> Outcome {
        if self.id.is_none()
            && self.title.trim().is_empty()
            && rich_text::blank_checklist(self.writing.body())
        {
            self.autosave_phase = wire::RoomAutosavePhase::Clean;
            return Outcome::default();
        }
        self.save(door, None)
    }

    /// `removed` says what was taken out: a save of its own, which the status line can undo.
    fn save(&mut self, door: &dyn Door, removed: Option<&str>) -> Outcome {
        if self.conflict {
            return Outcome::default();
        }
        // Empty titles are intentional: the visible title is derived from the current body at
        // render time, so editing its first line never freezes stale derived text in storage.
        let title = self.title.trim();
        if let Some(id) = &self.id {
            let Some(expected_rev) = self.expected_rev else {
                self.autosave_phase = wire::RoomAutosavePhase::Refused;
                self.autosave_label = shared::autosave_not_saved(EN);
                return Outcome::refuse(&shared::read_failed(EN));
            };
            let mut input = json!({
                "id": id,
                "title": title,
                "body": self.writing.body(),
                "expected_rev": expected_rev,
                "mentions": self.pin_input(),
            });
            if let Some(day) = &self.journal_on {
                input["journal_on"] = json!(day);
            }
            let act = Act::new("note.edit", input);
            let act = if removed.is_some() { act } else { act.quiet() };
            match door.act(&act) {
                Ok(done) => {
                    if let Some(rev) = done.output.as_ref().and_then(|value| value["rev"].as_i64())
                    {
                        self.expected_rev = Some(rev);
                    }
                    self.autosave_phase = wire::RoomAutosavePhase::Saved;
                    removed.map_or_else(Outcome::default, |sentence| {
                        Outcome::done(sentence, done.undo)
                    })
                }
                Err(refused) => {
                    self.autosave_phase = wire::RoomAutosavePhase::Refused;
                    if self.changed_elsewhere(door, id) {
                        self.conflict = true;
                        self.autosave_label = fill(
                            &shared::stale_changed_note(EN),
                            &[("noun", &words::note_noun(EN))],
                        );
                    } else {
                        self.autosave_label = shared::autosave_not_saved(EN);
                    }
                    Outcome::refuse(&refused.0)
                }
            }
        } else {
            let id = mint_uuid_v7(door.now_ms());
            let mut input = json!({
                "id": id,
                "title": title,
                "body": self.writing.body(),
                "mentions": self.pin_input(),
            });
            if let Some(book) = &self.notebook_id {
                input["notebook_id"] = json!(book);
            }
            if let Some(day) = &self.journal_on {
                input["journal_on"] = json!(day);
            }
            match door.act(&Act::new("note.create", input)) {
                Ok(done) => {
                    self.id = Some(id);
                    self.expected_rev = Some(0);
                    self.autosave_phase = wire::RoomAutosavePhase::Saved;
                    let out = Outcome::done(&done.sentence, done.undo);
                    if self
                        .journal_on
                        .as_ref()
                        .is_none_or(|day| day == &door.today())
                    {
                        super::location::capture(door, &done, out)
                    } else {
                        out
                    }
                }
                Err(refused) => {
                    self.autosave_phase = wire::RoomAutosavePhase::Refused;
                    self.autosave_label = shared::autosave_not_saved(EN);
                    Outcome::refuse(&refused.0)
                }
            }
        }
    }
}

/// A note's title as its menu and sheets name it, from the vault.
fn stored_title(b: &mut Build<'_>, id: &str) -> String {
    b.run(&reads::BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|note| note_display_title(&note.title, &note.body))
        .unwrap_or_else(|| words::title(EN))
}

fn asset_of(e: &Event<'_>, note: &str, asset: &str) -> Option<reads::NoteAsset> {
    let args = Args::new().text("id", note).text("asset", asset);
    let answer = e.door.reader().ok()?.run(&reads::ASSET, &args).ok()?;
    answer.rows.into_iter().next()
}

fn asset_ref(asset: &reads::NoteAsset) -> wire::ContentRef {
    wire::ContentRef {
        content_id: asset.blob.clone(),
        owner_type: "note_asset".to_owned(),
        owner_id: asset.id.clone(),
        ..Default::default()
    }
}

fn asset_action(e: &Event<'_>, note: &str, tag: &str) -> Option<Outcome> {
    let asset = asset_of(e, note, tag.strip_prefix("asset:")?);
    let opened = asset.and_then(|asset| {
        let file = asset_ref(&asset);
        super::attachments::preview_file(e, file, asset.name, asset.media_type, false)
    });
    Some(opened.unwrap_or_else(|| Outcome::refuse(&shared::preview_unavailable(EN))))
}

/// The note menu's Attachments: what is attached, and the + menu.
struct NoteAttachmentsSheet {
    id: String,
}

impl RoomScreen for NoteAttachmentsSheet {
    fn key(&self) -> String {
        format!("notes/note/{}/attachments", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = stored_title(b, &self.id);
        let mut items: Vec<wire::RoomRow> = match b.all(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            Ok(att) => att
                .iter()
                .map(|item| {
                    super::attachments::item(
                        &mut b.sel,
                        item,
                        Handler::Open(super::home::route_for_entity(&item.kind, &item.id)),
                        "notes",
                    )
                })
                .collect(),
            Err(err) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&title)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if let Ok(assets) = b.all(&reads::ASSETS, &Args::new().text("id", &self.id)) {
            for asset in assets {
                let image = asset.media_type.starts_with("image/");
                let row = centraid_domain::apps::entity::AttachmentRow {
                    id: asset.id.clone(),
                    kind: if image { "photo" } else { "file" }.to_owned(),
                    title: asset.name.clone(),
                    media_type: asset.media_type.clone(),
                    size: None,
                };
                let mut item = super::attachments::item(
                    &mut b.sel,
                    &row,
                    Handler::Tag(format!("asset:{}", asset.id)),
                    "notes",
                );
                item.remove_selector_id = b.sel.on(
                    format!("asset/{}/remove", asset.id),
                    Handler::Act(Act::new(
                        "note.asset_remove",
                        json!({ "id": self.id, "asset_id": asset.id }),
                    )),
                );
                item.remove_label = fill(&shared::link_remove_named(EN), &[("title", &asset.name)]);
                if image {
                    item.mark = Some(blocks::thumb_mark(&asset.blob, &asset.name, "notes"));
                }
                items.push(item);
            }
        }
        let add_menu = super::attachments::add_menu(b);
        let block = blocks::attachments(items, Some(add_menu));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = asset_action(e, &self.id, tag) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::handle(e, tag, input) {
            return outcome;
        }
        if let Some(kind) = tag.strip_prefix("attach:") {
            // Note files are note assets, not standalone documents filed inside the note entity.
            return super::attachments::ask(&format!("note-{kind}"), &self.id);
        }
        Outcome::default()
    }
}

/// The note menu's Linked to: what the note links to and the notes that mention it.
struct NoteLinkedSheet {
    id: String,
}

impl RoomScreen for NoteLinkedSheet {
    fn key(&self) -> String {
        format!("notes/note/{}/linked", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = stored_title(b, &self.id);
        let mut content = Vec::new();
        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            content.extend(connected.linked);
            content.extend(connected.around);
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        super::link_picker::handle(e, tag, &self.id).unwrap_or_default()
    }
}

/// A `[[link]]` to a title no live note carries: restore the note of that title when it is in
/// Trash, else offer to write it.
struct MissingNoteSheet {
    title: String,
}

impl RoomScreen for MissingNoteSheet {
    fn key(&self) -> String {
        format!("notes/missing/{}", self.title)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let trashed = b
            .run(
                &reads::TRASHED_BY_TITLE,
                &Args::new().text("title", self.title.trim()),
            )
            .ok()
            .and_then(|answer| answer.rows.into_iter().next());
        let mut rows = Vec::new();
        let heading = match &trashed {
            Some(note) => {
                rows.push(
                    blocks::row(
                        &mut b.sel,
                        "restore",
                        &shared::trash_restore(EN),
                        Handler::Act(
                            Act::new("entity.restore", json!({ "ids": [note.id] })).then_back(),
                        ),
                    )
                    .mark(blocks::glyph_mark("Refresh", "notes"))
                    .into_block(),
                );
                fill(&words::link_in_trash(EN), &[("title", &note.title)])
            }
            None => fill(&words::missing_title(EN), &[("title", &self.title)]),
        };
        rows.push(
            blocks::row(
                &mut b.sel,
                "create",
                &words::missing_create(EN),
                Handler::Tag("create".to_owned()),
            )
            .mark(blocks::glyph_mark("Plus", "notes"))
            .into_block(),
        );
        let choices = blocks::section(&mut b.sel, "section/choices", "")
            .blocks(rows)
            .into_block();
        room(wire::RoomKind::Sheet, &self.key())
            .title(&heading)
            .ready(vec![choices])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag != "create" {
            return Outcome::default();
        }
        let id = mint_uuid_v7(e.door.now_ms());
        let act = Act::new(
            "note.create",
            json!({ "id": id, "title": self.title.trim(), "body": "" }),
        );
        match e.door.act(&act) {
            // The waiting [[link]] resolves to the new note, so the note's link now opens it.
            Ok(done) => {
                let mut out = Outcome::done(&done.sentence, done.undo);
                out.nav = super::screen::Nav::Pop;
                out
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct TagsList {
    loaded: usize,
}

impl RoomScreen for TagsList {
    fn key(&self) -> String {
        TAGS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = b
            .pages(&reads::TAGS, &Args::new(), self.loaded, LastPage::Keep)
            .and_then(|tags| Ok((tags, b.live_of_kind("tag")?)));
        let (tags, tag_count) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TAGS)
                    .title(&words::tags_title(EN))
                    .back_from(b, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let count_str = words::tags_count(EN, tag_count);
        let mut content = Vec::new();
        if tags.rows.is_empty() {
            let next = if own_count(b).unwrap_or_default() > 0 {
                blocks::action(
                    &mut b.sel,
                    "empty/select",
                    &words::empty_tags_action(EN),
                    "CheckCircle",
                    Handler::Tag("select-notes".to_owned()),
                )
            } else {
                blocks::action(
                    &mut b.sel,
                    "empty/add",
                    &words::add_note(EN),
                    "Plus",
                    Handler::Open(NEW_NOTE.to_owned()),
                )
            };
            content.push(blocks::empty(
                glyph("Tag", "notes"),
                &words::empty_tags_body(EN),
                Some(next),
            ));
        } else {
            let rows: Vec<_> = tags
                .rows
                .iter()
                .map(|tag| {
                    let id = &tag.id;
                    let menu = super::tags::menu(&mut b.sel, &format!("tag/{id}/menu"), id);
                    blocks::row(
                        &mut b.sel,
                        &format!("tag/{id}"),
                        &format!("#{}", tag.title),
                        Handler::Open(super::tags::route(id)),
                    )
                    .trailing(
                        &tag_words::items_count(EN, u64::try_from(tag.uses).unwrap_or(0)),
                        wire::RoomTone::Neutral,
                    )
                    .mark(blocks::glyph_mark("Tag", "graphite"))
                    .menu(menu)
                    .into_block()
                })
                .collect();
            let mut sec =
                blocks::section(&mut b.sel, "section/tags", &words::section_tags(EN)).blocks(rows);
            if tags.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/tags/more");
            }
            content.push(sec.into_block());
        }
        room(wire::RoomKind::PushedPage, TAGS)
            .title(&words::tags_title(EN))
            .subtitle(&count_str)
            .back_from(b, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag == "select-notes" {
            return Outcome::replace(SELECT_NOTES);
        }
        if let Some(outcome) = super::tags::remove(e, tag) {
            return outcome;
        }
        Outcome::default()
    }
}

struct MergeTagPick {
    id: String,
    loaded: usize,
}

impl RoomScreen for MergeTagPick {
    fn key(&self) -> String {
        format!("notes/tag/{}/merge", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_title = b
            .run(&reads::TAG_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|t| t.title)
            .unwrap_or_default();
        let tags = b.pages(&reads::TAGS, &Args::new(), self.loaded, LastPage::Keep);
        let tags = match tags {
            Ok(tags) => tags,
            Err(err) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::merge_tag_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let others: Vec<_> = tags.rows.into_iter().filter(|t| t.id != self.id).collect();
        let mut content = Vec::new();
        if others.is_empty() {
            content.push(blocks::empty(
                glyph("Tag", "notes"),
                &words::merge_empty_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = others
                .iter()
                .map(|target| {
                    blocks::row(
                        &mut b.sel,
                        &format!("target/{}", target.id),
                        &format!("#{}", target.title),
                        Handler::Open(super::naming::merge_route("tag", &self.id, &target.id)),
                    )
                    .trailing(
                        &tag_words::items_count(EN, u64::try_from(target.uses).unwrap_or(0)),
                        wire::RoomTone::Neutral,
                    )
                    .mark(blocks::glyph_mark("Tag", "graphite"))
                    .into_block()
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/targets", "").blocks(rows);
            if tags.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/targets/more");
            }
            content.push(sec.into_block());
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&super::naming::merge_pick_title("tag", &from_title))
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

fn parse_properties(raw: Option<&str>) -> serde_json::Map<String, serde_json::Value> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return serde_json::Map::new();
    };
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

/// The note's properties that say something, one line each; a tap opens the sheet that edits them.
fn property_facts(sel: &mut Sel, id: &str, raw: Option<&str>) -> Option<wire::RoomBlock> {
    let facts: Vec<_> = parse_properties(raw)
        .iter()
        .enumerate()
        .filter_map(|(at, (name, value))| {
            let value = property_display(value);
            if value.trim().is_empty() {
                return None;
            }
            let mut fact = blocks::fact(name, &value, wire::RoomFactKind::Text);
            fact.open_selector_id = sel.on(
                format!("properties/{at}"),
                Handler::Open(format!("notes/note/{id}/properties")),
            );
            Some(fact)
        })
        .collect();
    (!facts.is_empty()).then(|| blocks::inline_facts(facts))
}

fn property_display(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => items
            .iter()
            .map(property_display)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        other @ serde_json::Value::Object(_) => other.to_string(),
    }
}

struct NotePropertiesSheet {
    id: String,
    expected_rev: Option<i64>,
    props: BTreeMap<String, serde_json::Value>,
    loaded: bool,
    key_error: Option<String>,
}

impl NotePropertiesSheet {
    fn new(id: String) -> Self {
        Self {
            id,
            expected_rev: None,
            props: BTreeMap::new(),
            loaded: false,
            key_error: None,
        }
    }

    fn save_props(
        &mut self,
        e: &mut Event<'_>,
        props: &BTreeMap<String, serde_json::Value>,
    ) -> Outcome {
        let Some(rev) = self.expected_rev else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let payload_props = if props.is_empty() {
            serde_json::Value::Null
        } else {
            let map: serde_json::Map<String, serde_json::Value> =
                props.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            serde_json::Value::Object(map)
        };
        let act = Act::new(
            "note.edit",
            json!({
                "id": self.id,
                "expected_rev": rev,
                "properties": payload_props,
            }),
        );
        match e.door.act(&act) {
            Ok(done) => {
                self.props = props.clone();
                self.loaded = false;
                if let Some(f) = e.ui.fields.get_mut("key") {
                    f.set("");
                }
                if let Some(f) = e.ui.fields.get_mut("value") {
                    f.set("");
                }
                Outcome {
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for NotePropertiesSheet {
    fn key(&self) -> String {
        format!("notes/note/{}/properties", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(head) = b.run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            ) && let Some(row) = head.rows.first()
            {
                self.expected_rev = Some(row.seq);
            }
            let detail = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(err) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::menu_properties(EN))
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(note) = detail else {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::menu_properties(EN))
                    .ready(vec![blocks::empty(
                        glyph("List", "notes"),
                        &words::not_found(EN),
                        None,
                    )])
                    .build();
            };
            self.props = parse_properties(note.properties.as_deref())
                .into_iter()
                .collect();
            self.loaded = true;
        }

        let mut content = Vec::new();
        if self.props.is_empty() {
            content.push(blocks::empty(
                glyph("List", "notes"),
                &words::properties_empty_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = self
                .props
                .iter()
                .enumerate()
                .map(|(idx, (k, v))| {
                    blocks::row(
                        &mut b.sel,
                        &format!("prop/{idx}"),
                        k,
                        Handler::Tag(format!("select:{k}")),
                    )
                    .trailing(&property_display(v), wire::RoomTone::Neutral)
                    .into_block()
                })
                .collect();
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/properties",
                    &words::section_properties(EN),
                )
                .blocks(rows)
                .into_block(),
            );
        }

        let mut key_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "key",
            &words::field_property_key(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        );
        if let Some(err) = &self.key_error {
            key_field = key_field.error(err);
        }
        let val_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "value",
            &words::field_property_value(EN),
            wire::RoomTextKind::Line,
            "",
            2000,
        );
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let current_key = b.ui.fields.value("key").unwrap_or("").trim().to_owned();
        let current_value = b.ui.fields.value("value").unwrap_or("").trim().to_owned();
        let stored = self.props.get(&current_key).map(property_display);
        let typed = !(current_key.is_empty() && current_value.is_empty())
            && stored.is_none_or(|stored| stored.trim() != current_value);
        let save_spec = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &cancel_label,
                cancel: Handler::Back,
                save_enabled: true,
                dirty: typed,
                drafted: false,
            },
        );
        content.push(form::form(
            vec![key_field.build(), val_field.build()],
            Vec::new(),
            Save::Explicit(save_spec),
        ));
        if !current_key.is_empty() && self.props.contains_key(&current_key) {
            content.push(blocks::action_pills(vec![blocks::destructive(
                &mut b.sel,
                "prop/remove",
                &words::property_remove(EN),
                "Trash",
                Handler::Tag("prop:remove".to_owned()),
            )]));
        }

        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::menu_properties(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "key" {
            self.key_error = None;
            return Outcome::default();
        }
        if let Some(k) = tag.strip_prefix("select:") {
            if let Some(v) = self.props.get(k) {
                e.ui.fields.get_or("key", "");
                if let Some(f) = e.ui.fields.get_mut("key") {
                    f.set(k);
                }
                e.ui.fields.get_or("value", "");
                if let Some(f) = e.ui.fields.get_mut("value") {
                    f.set(property_display(v));
                }
                self.key_error = None;
            }
            return Outcome::default();
        }
        if tag == "prop:remove" {
            let key = e.ui.fields.value("key").unwrap_or("").trim().to_owned();
            if key.is_empty() {
                return Outcome::default();
            }
            let mut next = self.props.clone();
            next.remove(&key);
            return self.save_props(e, &next);
        }
        if tag == "form:save" {
            let key = e.ui.fields.value("key").unwrap_or("").trim().to_owned();
            if key.is_empty() {
                self.key_error = Some(words::property_key_required(EN));
                return Outcome::default();
            }
            let val = e.ui.fields.value("value").unwrap_or("").trim().to_owned();
            let mut next = self.props.clone();
            next.insert(key, serde_json::Value::String(val));
            return self.save_props(e, &next);
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod link_span_tests {
    use super::link_span;

    #[test]
    fn a_link_span_is_counted_in_utf16_units_with_its_brackets() {
        assert_eq!(
            link_span("Plan: [[Old plan]] then", "Old plan"),
            Some((6, 18))
        );
        assert_eq!(link_span("é [[Old plan|it]]", "Old plan"), Some((2, 17)));
        assert_eq!(
            link_span("[[Old planet]] [[Old plan]]", "Old plan"),
            Some((15, 27))
        );
        assert_eq!(link_span("Old plan", "Old plan"), None);
    }
}
