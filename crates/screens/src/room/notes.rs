use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, notes as reads};
use centraid_domain::read::Args;
use centraid_vault::model::fold_label;
use serde_json::json;
use std::collections::BTreeMap;

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::rich_text;
use crate::strings::{Locale, fill, home as home_words, notes as words, shared};

pub const NOTES: &str = "notes";
pub const NOTEBOOKS: &str = "notes/notebooks";
pub const JOURNAL: &str = "notes/journal";
pub const TAGS: &str = "notes/tags";
pub const NEW_NOTE: &str = "notes/new";
pub const NEW_NOTEBOOK: &str = "notes/notebooks/new";
pub const TRASH: &str = "notes/trash";
const SELECT_NOTES: &str = "notes/select";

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
        .exact(NEW_NOTE, || Box::new(NoteEditor::new_note(None, None)))
        .exact(NEW_NOTEBOOK, || Box::new(NewNotebookForm::default()))
        .exact(TRASH, || Box::new(NotesTrash::default()))
        .exact("notes/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("notes/new/in/") {
                return Some(Box::new(NoteEditor::new_note(Some(id.to_owned()), None)));
            }
            if let Some(day) = key.strip_prefix("notes/new/journal/") {
                return Some(Box::new(JournalEntryForm::new(day)));
            }
            if let Some(id) = key.strip_prefix("notes/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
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
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashNotebookConfirm {
                        id: id.to_owned(),
                        leaves_page: false,
                    }));
                }
                if let Some(id) = rest.strip_suffix("/rename") {
                    return Some(Box::new(RenameForm::new(id.to_owned(), Renamed::Notebook)));
                }
                if let Some(id) = rest.strip_suffix("/trash-leave") {
                    return Some(Box::new(TrashNotebookConfirm {
                        id: id.to_owned(),
                        leaves_page: true,
                    }));
                }
                return Some(Box::new(NotebookDetail {
                    id: rest.to_owned(),
                    loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix("notes/tag/") {
                if let Some(id) = rest.strip_suffix("/rename") {
                    return Some(Box::new(RenameForm::new(id.to_owned(), Renamed::Tag)));
                }
                if let Some((from, into)) = rest.split_once("/merge/") {
                    return Some(Box::new(MergeTagConfirm {
                        from: from.to_owned(),
                        into: into.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(MergeTagPick {
                        id: id.to_owned(),
                        loaded: 50,
                    }));
                }
                return Some(Box::new(TagDetail {
                    id: rest.to_owned(),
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

fn notes_band(sel: &mut Sel, active_tab: &str) -> wire::RoomBand {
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
    let more_items = vec![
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

fn note_row_menu(sel: &mut Sel, prefix: &str, note: &reads::NoteRow) -> wire::RoomMenu {
    let id = &note.id;
    let star_act = if note.starred {
        Act::new(
            "flag.clear/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    } else {
        Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    };
    let mut trash = blocks::menu_item(
        sel,
        &format!("{prefix}/{id}/menu/trash"),
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
    );
    trash.destructive = true;
    let star_label = if note.starred {
        words::menu_unstar(EN)
    } else {
        words::menu_star(EN)
    };
    let items = vec![
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/open"),
            &words::menu_open(EN),
            Handler::Open(format!("notes/note/{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("{prefix}/{id}/menu/star"),
            &star_label,
            Handler::Act(star_act),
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
            Handler::SelectWith(id.to_owned()),
        ),
        trash,
    ];
    blocks::menu(
        &format!("{prefix}/{id}/menu"),
        vec![blocks::menu_section("", items)],
        sel,
    )
}

fn share_note(e: &mut Event<'_>, id: &str) -> Outcome {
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
    door: &dyn super::door::Door,
    sel: &mut Sel,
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
    let title = note.title.clone();
    let mut meta = match note.journal_on.as_deref() {
        Some(day) => match note.mood.as_deref().map(str::trim) {
            Some(mood) if !mood.is_empty() => {
                format!("{} · {mood}", super::said::day(EN, door, day))
            }
            _ => super::said::day(EN, door, day),
        },
        None => fill(
            &words::row_edited(EN),
            &[("day", &super::said::day_in_line(EN, door, &note.at))],
        ),
    };
    if let Some(book) = note.parent_id.as_ref().and_then(|id| notebooks.get(id)) {
        meta = format!("{meta} · {book}");
    }
    let mut row = blocks::row(sel, &format!("{prefix}/{id}"), &title, tap)
        .snippet(&snippet_of(&note.head, &title))
        .meta(&meta)
        .selected(selected);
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
    if selecting {
        row = row.picking(selected);
    }
    if !selecting {
        let menu = note_row_menu(sel, prefix, note);
        row = row.menu(menu).swipe(
            sel,
            &format!("{prefix}/{id}/swipe"),
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
        );
    }
    row.into_block()
}

/// The body read into lines, each `[[title]]` resolved through the note's mention rows: a person
/// is a mention chip, another item a link in its app's colour, a title nothing carries a missing
/// link. A title the rows do not hold yet (words not saved) is a plain link.
fn rich_lines(b: &mut Build<'_>, id: Option<&str>, body: &str) -> Vec<wire::RoomRichLine> {
    let mut targets = BTreeMap::new();
    let mut trashed = std::collections::BTreeSet::new();
    if let Some(id) = id
        && let Ok(rows) = b.run(&reads::MENTIONS, &Args::new().text("id", id))
    {
        for row in rows.rows {
            if row.to_id.is_some() && row.target_kind.is_none() {
                trashed.insert(row.ordinal);
            }
            let target = row
                .to_id
                .zip(row.target_kind)
                .zip(row.target_title)
                .map(|((id, kind), title)| (id, kind, title));
            let slot = targets
                .entry((row.ordinal, row.wikilink.to_ascii_lowercase()))
                .or_insert(None);
            if slot.is_none() {
                *slot = target;
            }
        }
    }
    let mut check = |sel: &mut Sel, line: usize| -> String {
        sel.on(
            format!("check/{line}"),
            Handler::Tag(format!("check:{line}")),
        )
    };
    let mut ordinal = -1_i64;
    let mut missing = 0usize;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    rich_text::wire_lines(
        &mut b.sel,
        body,
        |sel, title| {
            ordinal += 1;
            match targets.get(&(ordinal, title.to_ascii_lowercase())) {
                Some(Some((to_id, kind, label))) => rich_text::LinkTarget {
                    label: Some(label.clone()),
                    kind: if kind == "person" {
                        wire::RoomRichSpanKind::Mention
                    } else {
                        wire::RoomRichSpanKind::Link
                    },
                    hue_key: super::chat::app_of_kind(kind).0.to_owned(),
                    selector_id: {
                        let n = seen.entry(to_id.clone()).or_insert(0);
                        *n += 1;
                        let key = if *n == 1 {
                            format!("link/{to_id}")
                        } else {
                            format!("link/{to_id}/{n}")
                        };
                        sel.on(
                            key,
                            Handler::Open(super::home::route_for_entity(kind, to_id)),
                        )
                    },
                },
                Some(None) if trashed.contains(&ordinal) => rich_text::LinkTarget {
                    label: None,
                    kind: wire::RoomRichSpanKind::Trashed,
                    hue_key: String::new(),
                    selector_id: String::new(),
                },
                Some(None) => {
                    missing += 1;
                    rich_text::LinkTarget {
                        label: None,
                        kind: wire::RoomRichSpanKind::Missing,
                        hue_key: String::new(),
                        selector_id: sel.on(
                            format!("missing/{missing}"),
                            Handler::Open(format!("notes/missing/{title}")),
                        ),
                    }
                }
                None => rich_text::LinkTarget {
                    label: None,
                    kind: wire::RoomRichSpanKind::Link,
                    hue_key: String::new(),
                    selector_id: String::new(),
                },
            }
        },
        Some(&mut check),
    )
}

/// What the saved words link to: `(id, kind, title)`, each item once.
fn outgoing_links(b: &mut Build<'_>, id: &str) -> Vec<(String, String, String)> {
    let mut seen = std::collections::BTreeSet::new();
    b.run(&reads::MENTIONS, &Args::new().text("id", id))
        .map(|answer| answer.rows)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| Some((row.to_id?, row.target_kind?, row.target_title?)))
        .filter(|(to_id, ..)| seen.insert(to_id.clone()))
        .collect()
}

fn first_missing_link(b: &mut Build<'_>, id: Option<&str>) -> Option<String> {
    b.run(&reads::MENTIONS, &Args::new().text("id", id?))
        .ok()?
        .rows
        .into_iter()
        .find(|row| row.to_id.is_none())
        .map(|row| row.wikilink)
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

/// The first line of the body that is not the title, as plain words: list, checklist, quote
/// and heading marks dropped, a `[[link]]` as its words.
fn snippet_of(head: &str, title: &str) -> String {
    head.lines()
        .map(|line| {
            let mut line = line.trim();
            for mark in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "> "] {
                if let Some(rest) = line.strip_prefix(mark) {
                    line = rest.trim();
                    break;
                }
            }
            untagged(&super::search_view::unlinked(heading_text(line)))
        })
        .filter(|line| !line.is_empty())
        .find(|line| line != title.trim())
        .map(|line| line.chars().take(120).collect())
        .unwrap_or_default()
}

/// A note's search row says why it matched (nothing for its title, which shows it), then when it
/// was edited and where it is filed.
fn say_why(b: &mut Build<'_>, content: &mut [wire::RoomBlock], term: &str) {
    let hits: Vec<centraid_search::Target> = b.ui.search_hits().to_vec();
    let books = notebook_titles(b);
    let wanted = term.trim().trim_start_matches('#').to_lowercase();
    let by_tag = term.trim().starts_with('#');
    let folded = centraid_vault::model::fold_label(&wanted);
    for block in content {
        let Some(wire::room_block::Kind::Section(section)) = block.kind.as_mut() else {
            continue;
        };
        if by_tag {
            let kept: Vec<_> = std::mem::take(&mut section.blocks)
                .into_iter()
                .filter(|row| {
                    let Some(wire::room_block::Kind::Row(row)) = row.kind.as_ref() else {
                        return true;
                    };
                    hits.iter()
                        .find(|hit| hit.entity == "note" && row.selector_id.ends_with(&hit.id))
                        .is_none_or(|hit| {
                            b.run(&reads::NOTE_TAGS, &Args::new().text("id", &hit.id))
                                .is_ok_and(|answer| {
                                    answer.rows.iter().any(|tag| {
                                        centraid_vault::model::fold_label(&tag.title)
                                            .starts_with(&folded)
                                    })
                                })
                        })
                })
                .collect();
            section.blocks = kept;
        }
        for row in &mut section.blocks {
            let Some(wire::room_block::Kind::Row(row)) = row.kind.as_mut() else {
                continue;
            };
            let Some(hit) = hits
                .iter()
                .find(|hit| hit.entity == "note" && row.selector_id.ends_with(&hit.id))
            else {
                continue;
            };
            let Some(note) = b
                .run(&reads::BY_ID, &Args::new().text("id", &hit.id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
            else {
                continue;
            };
            let book = note.parent_id.as_ref().and_then(|id| books.get(id));
            row.mark = None;
            if hit.in_earlier_version {
                row.snippet = shared::search_in_earlier_version(EN);
                row.snippet_highlights.clear();
            } else if !hit.title_highlights.is_empty() {
                row.snippet.clear();
                row.snippet_highlights.clear();
            } else if by_tag || row.snippet.is_empty() {
                let tag = b
                    .run(&reads::NOTE_TAGS, &Args::new().text("id", &hit.id))
                    .ok()
                    .and_then(|answer| {
                        answer
                            .rows
                            .into_iter()
                            .find(|tag| tag.title.to_lowercase().contains(&wanted))
                    });
                row.snippet = match (tag, book) {
                    (Some(tag), _) => fill(&words::search_tagged(EN), &[("tag", &tag.title)]),
                    (None, Some(book)) if book.to_lowercase().contains(&wanted) => {
                        fill(&words::search_in_book(EN), &[("title", book)])
                    }
                    _ => String::new(),
                };
            }
            let edited = fill(
                &words::search_edited(EN),
                &[(
                    "date",
                    &super::said::day_in_line(EN, b.door, &note.updated_at),
                )],
            );
            row.meta = match book {
                Some(book) => format!("{edited} · {book}"),
                None => edited,
            };
        }
    }
}

/// The line without a heading's hashes: `# Heading` loses them, `#tag` keeps its own.
fn heading_text(line: &str) -> &str {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        line[hashes..].trim()
    } else {
        line
    }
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
    for line in head.lines().map(str::trim_start) {
        if line.starts_with("- [ ]") {
            total += 1;
        } else if line.starts_with("- [x]") || line.starts_with("- [X]") {
            total += 1;
            done += 1;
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

fn note_display_title(title: &str, body: &str) -> String {
    let title = title.trim();
    if !title.is_empty() {
        return title.chars().take(MAX_NAME_CHARS).collect();
    }
    let first = body.split('\n').next().unwrap_or_default();
    let fallback: String = rich_text::parse(first)
        .first()
        .map(rich_text::Line::words)
        .unwrap_or_default()
        .trim()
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
    trash.icon = "Trash".to_owned();
    let mut organize = blocks::menu_item(
        sel,
        "selection/organize",
        &shared::organize(EN),
        Handler::Open(super::organize::route(ids)),
    );
    organize.icon = "Tag".to_owned();
    let move_to = super::organize::move_item(sel, "selection/move", "note", ids);
    let mut star = blocks::menu_item(
        sel,
        "selection/star",
        &words::menu_star(EN),
        Handler::Act(Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": ids }),
        )),
    );
    star.icon = "Star".to_owned();
    let mut actions = vec![organize];
    actions.extend(move_to);
    actions.extend([star, trash]);
    actions
}

/// The same menu with its glyphs, in the order its rows were written.
fn with_glyphs(mut menu: wire::RoomMenu, icons: &[&str]) -> wire::RoomMenu {
    let items = menu
        .sections
        .iter_mut()
        .flat_map(|section| section.items.iter_mut());
    for (item, icon) in items.zip(icons) {
        item.icon = (*icon).to_owned();
    }
    menu
}

fn first_open_card(b: &mut Build<'_>) -> wire::RoomBlock {
    first::first_open(
        b,
        first::FirstOpen {
            app: "notes",
            icon: "Book",
            hue: "notes",
            sentence: home_words::first_open_notes(EN),
            action: None,
            tail: first::Tail::Write,
            refused: None,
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
        if let Some(out) = super::export::handle(e, tag, input) {
            return Some(out);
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
    let band = notes_band(&mut b.sel, key);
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
        let notebooks = notebook_titles(b);
        let only_starred = b.ui.is_filtered(FILTER_STARRED);
        let about_kind = if b.ui.is_filtered(FILTER_ABOUT_PEOPLE) {
            Some("person")
        } else if b.ui.is_filtered(FILTER_ABOUT_EVENTS) {
            Some("event")
        } else {
            None
        };
        let term = b.ui.search_term().trim().to_owned();

        let answer = if let Some(kind) = about_kind {
            b.pages(
                &reads::ABOUT_KIND,
                &Args::new().text("kind", kind),
                self.loaded,
                LastPage::Trim,
            )
        } else if only_starred {
            if self.sort == SORT_TITLE {
                b.pages(
                    &reads::STARRED_BY_TITLE,
                    &Args::new(),
                    self.loaded,
                    LastPage::Trim,
                )
            } else {
                b.pages(&reads::STARRED, &Args::new(), self.loaded, LastPage::Trim)
            }
        } else if self.sort == SORT_TITLE {
            b.pages(
                &reads::LIST_BY_TITLE,
                &Args::new(),
                self.loaded,
                LastPage::Trim,
            )
        } else {
            b.pages(&reads::LIST, &Args::new(), self.loaded, LastPage::Trim)
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, NOTES)
                    .title(&words::title(EN))
                    .band(notes_band(&mut b.sel, NOTES))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let rows = answer.rows;

        if !term.is_empty()
            && let Err(sentence) = search_view::load(b.ui, b.door, &["note", "notebook"], &term)
        {
            return room(wire::RoomKind::AppPlace, NOTES)
                .title(&words::title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .band(notes_band(&mut b.sel, NOTES))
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
        let count_str = words::notes_count(
            EN,
            if term.is_empty() {
                rows.len()
            } else {
                b.ui.search_hits().len()
            } as u64,
        );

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
            content = search_view::rows(&mut b.sel, b.ui, selecting);
            say_why(b, &mut content, &term);
            if content.is_empty() {
                let body = fill(&words::empty_search_body(EN), &[("term", &term)]);
                content.push(blocks::empty(
                    glyph("Search", "notes"),
                    &words::empty_search_title(EN),
                    &body,
                    None,
                ));
            }
        } else if rows.is_empty() {
            if term.is_empty() {
                content.push(first_open_card(b));
            } else {
                let body = fill(&words::empty_search_body(EN), &[("term", &term)]);
                content.push(blocks::empty(
                    glyph("Search", "notes"),
                    &words::empty_search_title(EN),
                    &body,
                    None,
                ));
            }
        } else if !only_starred && about_kind.is_none() && !first::holds(b, "note") {
            content.push(first_open_card(b));
            let starters: Vec<_> = rows
                .iter()
                .map(|row| {
                    let sel_on = b.ui.is_picked(&row.id);
                    build_note_row(
                        b.door, &mut b.sel, "note", row, &notebooks, selecting, sel_on,
                    )
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/starters", &words::section_starters(EN))
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(starters)
                    .into_block(),
            );
        } else {
            let (starred_rows, regular_rows): (Vec<_>, Vec<_>) =
                if !only_starred && about_kind.is_none() && term.is_empty() {
                    rows.iter().partition(|r| r.starred)
                } else {
                    (Vec::new(), rows.iter().collect())
                };

            if !starred_rows.is_empty() {
                let blocks_starred: Vec<_> = starred_rows
                    .iter()
                    .map(|row| {
                        let sel_on = b.ui.is_picked(&row.id);
                        build_note_row(
                            b.door, &mut b.sel, "starred", row, &notebooks, selecting, sel_on,
                        )
                    })
                    .collect();
                content.push(
                    blocks::section(&mut b.sel, "section/starred", &words::section_starred(EN))
                        .icon("Star")
                        .icon_hue(NOTES)
                        .blocks(blocks_starred)
                        .into_block(),
                );
            }

            if !regular_rows.is_empty() {
                let blocks_regular: Vec<_> = regular_rows
                    .iter()
                    .map(|row| {
                        let sel_on = b.ui.is_picked(&row.id);
                        build_note_row(
                            b.door, &mut b.sel, "note", row, &notebooks, selecting, sel_on,
                        )
                    })
                    .collect();
                let heading = if starred_rows.is_empty() {
                    String::new()
                } else {
                    words::section_notes(EN)
                };
                let mut sec =
                    blocks::section(&mut b.sel, "section/notes", &heading).blocks(blocks_regular);

                if answer.next.is_some() {
                    sec = sec.next_page(&mut b.sel, "section/notes/more");
                }
                content.push(sec.into_block());
            }
        }

        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = notes_band(&mut b.sel, NOTES);

        let (filter_menu, filters) = super::frame::split_filters(filter_menu, 1);
        room(wire::RoomKind::AppPlace, NOTES)
            .title(&words::title(EN))
            .subtitle(&count_str)
            .filter_select(&mut b.sel, filter_menu, filters, b.ui)
            .key(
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
        if let Some(id) = tag.strip_prefix("share:") {
            return share_note(e, id);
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
            mark: glyph("Search", "notes"),
            nothing: &words::empty_search_title(EN),
            no_match: &words::empty_search_body(EN),
        },
        |b, key| notes_band(&mut b.sel, key),
        |b, term| {
            let mut found = search_view::rows(&mut b.sel, b.ui, false);
            say_why(b, &mut found, term);
            found
        },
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
            .pages(&reads::NOTEBOOKS, &Args::new(), self.loaded, LastPage::Keep)
            .and_then(|books| Ok((books, b.live_of_kind("notebook")?)));
        let (books, book_count) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, NOTEBOOKS)
                    .title(&words::notebooks_title(EN))
                    .band(notes_band(&mut b.sel, NOTEBOOKS))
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
                &words::empty_notebooks_title(EN),
                &words::empty_notebooks_body(EN),
                Some(add),
            ));
        } else {
            let rows: Vec<_> = books
                .rows
                .iter()
                .map(|book| {
                    let id = &book.id;
                    let mut trash = blocks::menu_item(
                        &mut b.sel,
                        &format!("book/{id}/menu/trash"),
                        &shared::trash_move(EN),
                        Handler::Open(format!("notes/notebook/{id}/trash-confirm")),
                    );
                    trash.destructive = true;
                    let menu = with_glyphs(
                        blocks::menu(
                            &format!("book/{id}/menu"),
                            vec![blocks::menu_section(
                                "",
                                vec![
                                    blocks::menu_item(
                                        &mut b.sel,
                                        &format!("book/{id}/menu/open"),
                                        &words::menu_open(EN),
                                        Handler::Open(format!("notes/notebook/{id}")),
                                    ),
                                    blocks::menu_item(
                                        &mut b.sel,
                                        &format!("book/{id}/menu/rename"),
                                        &words::menu_rename(EN),
                                        Handler::Open(format!("notes/notebook/{id}/rename")),
                                    ),
                                    trash,
                                ],
                            )],
                            &mut b.sel,
                        ),
                        &["ArrowRight", "Pencil", "Trash"],
                    );
                    let held = held_notes(b, id);
                    blocks::row(
                        &mut b.sel,
                        &format!("book/{id}"),
                        &book.title,
                        Handler::Open(format!("notes/notebook/{id}")),
                    )
                    .mark(blocks::glyph_mark("Book", "notes"))
                    .trailing(&held.to_string(), wire::RoomTone::Neutral)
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

        let band = notes_band(&mut b.sel, NOTEBOOKS);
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

/// How many live notes a notebook holds: one bounded aggregate read per notebook.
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
                    "",
                    None,
                )])
                .build();
        };

        let answer = match b.pages(
            &reads::IN_NOTEBOOK,
            &Args::new().text("notebook", &self.id),
            self.loaded,
            LastPage::Trim,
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

        b.ui.list(answer.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let new_in_book = format!("notes/new/in/{}", self.id);
        let count_str = words::notes_count(EN, answer.rows.len() as u64);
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
                &words::empty_notebook_body(EN),
                Some(add),
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_note_row(b.door, &mut b.sel, "note", row, &notebooks, selecting, on)
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/notes", "").blocks(rows);
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/notes/more");
            }
            content.push(sec.into_block());
        }

        let mut trash = blocks::menu_item(
            &mut b.sel,
            "header/menu/trash",
            &shared::trash_move(EN),
            Handler::Open(format!("notes/notebook/{}/trash-leave", self.id)),
        );
        trash.destructive = true;
        let menu = with_glyphs(
            blocks::menu(
                "header/menu",
                vec![blocks::menu_section(
                    "",
                    vec![
                        blocks::menu_item(
                            &mut b.sel,
                            "header/menu/add",
                            &words::add_note(EN),
                            Handler::Open(new_in_book),
                        ),
                        blocks::menu_item(
                            &mut b.sel,
                            "header/menu/rename",
                            &words::menu_rename(EN),
                            Handler::Open(format!("notes/notebook/{}/rename", self.id)),
                        ),
                        trash,
                    ],
                )],
                &mut b.sel,
            ),
            &["Plus", "Pencil", "Trash"],
        );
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

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("share:") {
            return share_note(e, id);
        }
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
                    let mut out = Outcome::done(&words::notebook_created(EN), done.undo);
                    out.nav = super::screen::Nav::Pop;
                    return out;
                }
                Err(refused) => return Outcome::refuse(&refused.0),
            }
        }
        Outcome::default()
    }
}

/// Trashing a notebook from its own page leaves for the Notebooks list, since the page is gone.
struct TrashNotebookConfirm {
    id: String,
    leaves_page: bool,
}

impl RoomScreen for TrashNotebookConfirm {
    fn key(&self) -> String {
        let tail = if self.leaves_page {
            "trash-leave"
        } else {
            "trash-confirm"
        };
        format!("notes/notebook/{}/{tail}", self.id)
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
                &words::trash_notebook_body(EN, held_count),
                &[("title", &title)],
            )
        } else {
            fill(&words::trash_notebook_empty_body(EN), &[("title", &title)])
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::trash_notebook_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::trash_notebook_confirm(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::trash_notebook_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = if self.leaves_page {
                        super::screen::Nav::Replace(NOTEBOOKS.to_owned())
                    } else {
                        super::screen::Nav::Leave(self.id.clone())
                    };
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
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
        let answer = match b.pages(&reads::JOURNAL, &Args::new(), self.loaded, LastPage::Trim) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, JOURNAL)
                    .title(&words::title(EN))
                    .band(notes_band(&mut b.sel, JOURNAL))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let today = b.door.today();
        let new_today = format!("notes/new/journal/{today}");
        b.ui.list(answer.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let count_str = words::entries_count(EN, answer.rows.len() as u64);
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            content.push(blocks::empty(
                wire::RoomGlyph::default(),
                &words::empty_journal_title(EN),
                &words::empty_journal_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_note_row(
                        b.door, &mut b.sel, "journal", row, &notebooks, selecting, on,
                    )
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
        let band = notes_band(&mut b.sel, JOURNAL);
        let journal_menu = blocks::menu("journal-filter-menu", Vec::new(), &mut b.sel);
        room(wire::RoomKind::AppPlace, JOURNAL)
            .title(&words::title(EN))
            .subtitle(if answer.rows.is_empty() {
                ""
            } else {
                &count_str
            })
            .filter_select(&mut b.sel, journal_menu, Vec::new(), b.ui)
            .key(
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
        if let Some(id) = tag.strip_prefix("share:") {
            return share_note(e, id);
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

const JOURNAL_DRAFT: &str = "journal";

/// A journal entry: the day's mood and a few lines, both required.
struct JournalEntryForm {
    day: String,
    /// The day the entry is for: the page's, or the day the words kept unsaved were written for.
    entry_day: String,
    loaded: bool,
    drafted: bool,
    error: Option<String>,
}

impl JournalEntryForm {
    fn new(day: &str) -> Self {
        Self {
            day: day.to_owned(),
            entry_day: day.to_owned(),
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
        let mood_sheet = super::mention::take(b, "mood");
        let entry_sheet = super::mention::take(b, "entry");
        let mood = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "mood",
            &words::field_mood(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required()
        .mentions(mood_sheet);
        let mut entry = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "entry",
            &words::field_entry(EN),
            wire::RoomTextKind::Paragraph,
            "",
            60_000,
        )
        .required()
        .mentions(entry_sheet);
        if let Some(err) = &self.error {
            entry = entry.error(err);
        }
        let filled = |name: &str| {
            b.ui.fields
                .value(name)
                .is_some_and(|value| !value.trim().is_empty())
        };
        let save_enabled = filled("mood") && filled("entry");
        let typed = filled("mood") || filled("entry");
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled,
                dirty: typed,
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let block = form::form(
            vec![mood.build(), entry.build()],
            Vec::new(),
            Save::Explicit(save),
        );
        let mut page = room(wire::RoomKind::Sheet, &self.key()).title(&words::add_entry(EN));
        if self.entry_day != self.day {
            page = page.subtitle(&crate::kit::civil::long(
                EN,
                &self.entry_day,
                &b.door.today(),
            ));
        }
        page.back(&mut b.sel, &words::title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "cancel" {
            super::draft::clear(e.door, JOURNAL_DRAFT);
            return Outcome::pop();
        }
        if tag != "save" {
            super::mention::pick_any(&mut e.ui.fields, &["mood", "entry"], tag);
            self.keep_draft(e);
            return Outcome::default();
        }
        let mood = e.ui.fields.value("mood").unwrap_or("").trim().to_owned();
        let entry = e.ui.fields.value("entry").unwrap_or("").trim().to_owned();
        if mood.is_empty() || entry.is_empty() {
            return Outcome::default();
        }
        let act = Act::new(
            "note.create",
            json!({
                "id": mint_uuid_v7(e.door.now_ms()),
                "title": "",
                "body": entry,
                "journal_on": self.entry_day,
                "mood": mood,
                "mentions": e.ui.fields.pins_of(&["mood", "entry"]),
            }),
        );
        match e.door.act(&act) {
            Ok(done) => {
                super::draft::clear(e.door, JOURNAL_DRAFT);
                let mut out = Outcome::done(&words::entry_saved(EN), done.undo);
                out.nav = super::screen::Nav::Pop;
                out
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
    if let Some(day) = note.journal_on.as_deref() {
        let day = super::said::day(EN, b.door, day);
        return Some(match note.mood.as_deref().map(str::trim) {
            Some(mood) if !mood.is_empty() => format!("{day} · {mood}"),
            _ => day,
        });
    }
    note.parent_id.as_ref().and_then(|id| {
        b.run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|meta| meta.title)
            .filter(|title| !title.trim().is_empty())
    })
}

/// What the note's menu counts beside Attachments, Linked to, Tags, Properties and History.
#[derive(Default)]
struct MenuCounts {
    attachments: u64,
    linked: u64,
    tags: u64,
    properties: u64,
    versions: u64,
}

struct NoteEditor {
    id: Option<String>,
    notebook_id: Option<String>,
    journal_on: Option<String>,
    title: String,
    body: String,
    rev: u64,
    accepted_seq: u64,
    expected_rev: Option<i64>,
    /// `expected_rev` before the vault's newer words were taken in.
    typed_over_rev: Option<i64>,
    loaded: bool,
    autosave_phase: wire::RoomAutosavePhase,
    autosave_label: String,
    /// The vault moved past `expected_rev`: nothing saves until the member reloads.
    conflict: bool,
    trigger: Option<(String, String)>,
    pins: Vec<(String, String)>,
    /// The page was opened to write a new note, so it keeps asking for the keyboard after its
    /// first save gives it the note's own key.
    born_new: bool,
    /// Where the caret stood after the last edit, as a byte offset into `body`.
    caret: usize,
    confirm_discard: bool,
}

impl NoteEditor {
    fn new_note(notebook_id: Option<String>, journal_on: Option<String>) -> Self {
        let default_title = journal_on.clone().unwrap_or_default();
        Self {
            id: None,
            notebook_id,
            journal_on,
            title: default_title,
            body: String::new(),
            rev: 0,
            accepted_seq: 0,
            expected_rev: None,
            typed_over_rev: None,
            loaded: true,
            autosave_phase: wire::RoomAutosavePhase::Clean,
            autosave_label: String::new(),
            conflict: false,
            trigger: None,
            pins: Vec::new(),
            born_new: true,
            confirm_discard: false,
            caret: 0,
        }
    }

    fn existing(id: String) -> Self {
        Self {
            id: Some(id),
            notebook_id: None,
            journal_on: None,
            title: String::new(),
            body: String::new(),
            rev: 0,
            accepted_seq: 0,
            expected_rev: None,
            typed_over_rev: None,
            loaded: false,
            autosave_phase: wire::RoomAutosavePhase::Clean,
            autosave_label: String::new(),
            conflict: false,
            trigger: None,
            pins: Vec::new(),
            born_new: false,
            confirm_discard: false,
            caret: 0,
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
        let mut starred = false;
        let mut counts = MenuCounts::default();
        let mut subtitle: Option<String> = None;
        let mut chips = Vec::new();
        let mut tags: Option<Box<wire::RoomTags>> = None;
        let mut byline = String::new();
        let mut assets_blocks = Vec::new();
        let mut footer_blocks = Vec::new();
        let initial_load = !self.loaded;
        let typing = centraid_vault::commands::inline_tag::unfinished(&self.body, self.caret);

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
                        "",
                        None,
                    )])
                    .build();
            };
            if !self.loaded {
                self.title = note.title.clone();
                self.body = note.body.clone();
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
            let edited = fill(
                &words::row_edited(EN),
                &[(
                    "day",
                    &super::said::day_in_line(EN, b.door, &note.updated_at),
                )],
            );
            byline = match subtitle.as_deref().filter(|_| note.journal_on.is_none()) {
                Some(book) => format!("{book} · {edited}"),
                None => edited,
            };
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
                    self.title = note.title.clone();
                    self.body = note.body.clone();
                    self.caret = 0;
                    self.typed_over_rev = self.expected_rev.replace(row.seq);
                    self.rev += 1;
                }
                counts.versions = u64::try_from(row.count).unwrap_or_default();
            }

            if let Ok(assets) = b.run(&reads::ASSETS, &Args::new().text("id", &id)) {
                for asset in assets.rows {
                    let kind = if asset.media_type.starts_with("video/") {
                        wire::RoomMediaKind::Video
                    } else if asset.media_type.starts_with("image/") {
                        wire::RoomMediaKind::Image
                    } else {
                        wire::RoomMediaKind::File
                    };
                    let mut media = blocks::media(
                        &mut b.sel,
                        &format!("asset/{}", asset.id),
                        kind,
                        wire::RoomThumb {
                            r#ref: asset.blob,
                            alt: asset.name.clone(),
                            hue_key: "notes".to_owned(),
                            ..Default::default()
                        },
                        Handler::Tag(format!("asset:{}", asset.id)),
                    );
                    media.caption = asset.name;
                    assets_blocks.push(media);
                }
            }

            counts.attachments = b
                .run(&entity_reads::ATTACHMENTS, &Args::new().text("id", &id))
                .map_or(0, |att| att.rows.len() as u64)
                + assets_blocks.len() as u64;
            counts.linked = b
                .all(&entity_reads::LINKED, &Args::new().text("id", &id))
                .map_or(0, |links| links.len() as u64)
                + outgoing_links(b, &id).len() as u64;
            counts.tags = b
                .run(&reads::NOTE_TAGS, &Args::new().text("id", &id))
                .map_or(0, |tags| {
                    tags.rows
                        .iter()
                        .filter(|tag| {
                            Some(fold_label(&tag.title)) != typing.as_deref().map(fold_label)
                        })
                        .count() as u64
                });
            let props = parse_properties(note.properties.as_deref());
            counts.properties = props.len() as u64;
            if !props.is_empty() {
                let facts: Vec<_> = props
                    .iter()
                    .map(|(k, v)| blocks::fact(k, &property_display(v), wire::RoomFactKind::Text))
                    .collect();
                footer_blocks.push(
                    blocks::section(
                        &mut b.sel,
                        "section/properties",
                        &words::section_properties(EN),
                    )
                    .trailing(blocks::action(
                        &mut b.sel,
                        "properties/edit",
                        &words::menu_properties(EN),
                        "List",
                        Handler::Open(format!("notes/note/{id}/properties")),
                    ))
                    .block(blocks::facts(facts))
                    .into_block(),
                );
            }

            if let Some(label) = arrived_label {
                let line = fill(&shared::origin_line(EN), &[("label", &label)]);
                footer_blocks.push(blocks::origin(&mut b.sel, &line, None));
            }
        }

        let mut suggest = self.trigger.clone().map(|(trig, query)| {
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

        let rich = rich_lines(b, self.id.as_deref(), &self.body);
        let missing = first_missing_link(b, self.id.as_deref())
            .and_then(|title| link_span(&self.body, &title).map(|span| (title, span)));
        let (missing_label, missing_action, (missing_start, missing_end)) = match missing {
            Some((title, span)) => (
                fill(&words::missing_title(EN), &[("title", &title)]),
                Some(blocks::action(
                    &mut b.sel,
                    "editor/missing",
                    &words::missing_create(EN),
                    "",
                    Handler::Open(format!("notes/missing/{title}")),
                )),
                span,
            ),
            None => (String::new(), None, (0, 0)),
        };
        let editor_sel = blocks::canvas(&mut b.sel, "editor", "editor");
        let toolbar = blocks::editor_toolbar(&mut b.sel);
        let editor_block = blocks::note_editor(wire::RoomNoteEditor {
            toolbar,
            selector_id: editor_sel,
            title: self.title.clone(),
            body: self.body.clone(),
            rev: self.rev,
            accepted_seq: self.accepted_seq,
            read_only: false,
            focused: self.born_new || self.body.is_empty(),
            autosave: Some(wire::RoomAutosave {
                phase: self.autosave_phase as i32,
                label: match self.autosave_phase {
                    wire::RoomAutosavePhase::Clean | wire::RoomAutosavePhase::Saved => {
                        shared::autosave_saved(EN)
                    }
                    _ => self.autosave_label.clone(),
                },
                refused: self.autosave_phase == wire::RoomAutosavePhase::Refused,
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
            }),
            suggest,
            assets: assets_blocks,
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
        });

        let mut blocks_out = vec![editor_block];
        blocks_out.extend(footer_blocks);

        let page_title = note_display_title(&self.title, &self.body);

        let mut frame = if self.holds_unsaved_text() {
            let label = b.parent_or(&words::title(EN));
            room(wire::RoomKind::Editor, &self.key()).back_to(
                &mut b.sel,
                &label,
                Handler::Tag("leave".to_owned()),
            )
        } else {
            room(wire::RoomKind::Editor, &self.key()).back_from(b, &words::title(EN))
        };

        if let Some(line) = subtitle.or_else(|| self.journal_on.clone()) {
            frame = frame.subtitle(&line);
        }

        if let Some(id) = &self.id {
            let star_act = if starred {
                Act::new(
                    "flag.clear/starred",
                    json!({ "flag": "starred", "ids": [id] }),
                )
            } else {
                Act::new(
                    "flag.set/starred",
                    json!({ "flag": "starred", "ids": [id] }),
                )
            };
            let mut trash = blocks::menu_item(
                &mut b.sel,
                "header/menu/trash",
                &shared::trash_move(EN),
                Handler::Tag("trash".to_owned()),
            );
            trash.destructive = true;
            let star_label = if starred {
                words::menu_unstar(EN)
            } else {
                words::menu_star(EN)
            };
            trash.icon = "Trash".to_owned();
            let icon = |mut item: wire::RoomMenuItem, icon: &str| {
                item.icon = icon.to_owned();
                item
            };
            let counted = |mut item: wire::RoomMenuItem, icon: &str, count: u64| {
                item.icon = icon.to_owned();
                item.chevron = true;
                if count > 0 {
                    item.value = count.to_string();
                }
                item
            };
            let mut menu = blocks::menu(
                "header/menu",
                vec![
                    blocks::menu_section(
                        "",
                        vec![
                            icon(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/star",
                                    &star_label,
                                    Handler::Act(star_act),
                                ),
                                "Star",
                            ),
                            counted(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/attachments",
                                    &words::menu_attachments(EN),
                                    Handler::Open(format!("notes/note/{id}/attachments")),
                                ),
                                "Paperclip",
                                counts.attachments,
                            ),
                            counted(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/linked",
                                    &words::menu_linked(EN),
                                    Handler::Open(format!("notes/note/{id}/linked")),
                                ),
                                "Link",
                                counts.linked,
                            ),
                            counted(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/tags",
                                    &words::menu_tags(EN),
                                    Handler::Tag("tag-field:open".to_owned()),
                                ),
                                "Tag",
                                counts.tags,
                            ),
                            counted(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/properties",
                                    &words::menu_properties(EN),
                                    Handler::Open(format!("notes/note/{id}/properties")),
                                ),
                                "List",
                                counts.properties,
                            ),
                            counted(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/versions",
                                    &words::menu_versions(EN),
                                    Handler::Open(format!("notes/note/{id}/versions")),
                                ),
                                "History",
                                counts.versions,
                            ),
                        ],
                    ),
                    blocks::menu_section(
                        "",
                        vec![
                            icon(
                                blocks::menu_item(
                                    &mut b.sel,
                                    "header/menu/share",
                                    &words::menu_share(EN),
                                    Handler::Tag("share".to_owned()),
                                ),
                                "Share",
                            ),
                            trash,
                        ],
                    ),
                ],
                &mut b.sel,
            );
            menu.title.clone_from(&page_title);
            menu.sheet = true;
            frame = frame.menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu);
        }

        frame.ready(blocks_out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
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
                    self.accepted_seq = edit.seq;
                    if edit.title == self.title && edit.body == self.body {
                        return Outcome::default();
                    }
                    if edit.rev < self.rev {
                        self.expected_rev = self.typed_over_rev;
                    }
                    self.title = edit.title.clone();
                    let caret = byte_at_utf16(&edit.body, edit.caret as usize);
                    self.body = rich_text::continue_list(&self.body, &edit.body, caret)
                        .unwrap_or_else(|| edit.body.clone());
                    self.caret = caret;
                    self.trigger = None;
                    return self.autosave(e);
                }
                Input::Canvas(wire::room_canvas_event::Kind::NoteTrigger(trig)) => {
                    if trig.trigger.is_empty() {
                        self.trigger = None;
                    } else {
                        self.trigger = Some((trig.trigger.clone(), trig.query.clone()));
                    }
                    return Outcome::default();
                }
                _ => {}
            }
        }
        if tag == "reload" {
            self.conflict = false;
            self.loaded = false;
            self.autosave_phase = wire::RoomAutosavePhase::Clean;
            self.autosave_label.clear();
            return Outcome::default();
        }
        match tag {
            "leave" => {
                let mut saved = self.autosave(e);
                if self.autosave_phase == wire::RoomAutosavePhase::Refused {
                    self.confirm_discard = true;
                    return Outcome::default();
                }
                saved.nav = super::screen::Nav::Pop;
                return saved;
            }
            "discard:yes" => return Outcome::pop(),
            "discard:no" => {
                self.confirm_discard = false;
                return Outcome::default();
            }
            _ => {}
        }
        if let Some(line) = tag.strip_prefix("check:") {
            let flipped = line
                .parse()
                .ok()
                .and_then(|line| rich_text::toggle(&self.body, line));
            let Some(body) = flipped else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            self.body = body;
            return self.autosave(e);
        }
        if let Some(label) = tag.strip_prefix("suggest-tag:") {
            let Some((trigger, query)) = self.trigger.take() else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            let needle = format!("{trigger}{query}");
            let Some(start) = self.body.rfind(&needle) else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            self.body.replace_range(
                start..start + needle.len(),
                &format!("#{} ", centraid_vault::commands::inline_tag::written(label)),
            );
            return self.autosave(e);
        }
        if let Some(picked) = tag.strip_prefix("suggest:") {
            let Some((id, title)) = picked.split_once(':') else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            self.pins.push((title.to_owned(), id.to_owned()));
            if let Some((trigger, query)) = self.trigger.take() {
                let needle = format!("{trigger}{query}");
                if let Some(start) = self.body.rfind(&needle) {
                    self.body
                        .replace_range(start..start + needle.len(), &format!("[[{title}]]"));
                } else {
                    return Outcome::refuse(&shared::read_failed(EN));
                }
            } else {
                return Outcome::refuse(&shared::read_failed(EN));
            }
            return self.autosave(e);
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
            return super::export::share(&self.title, "note", Some(&self.body), &words::shared(EN));
        }
        Outcome::default()
    }
}

impl NoteEditor {
    fn pin_input(&self) -> serde_json::Value {
        self.pins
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
            && (self.id.is_some() || !self.title.trim().is_empty() || !self.body.trim().is_empty())
    }

    fn autosave(&mut self, e: &mut Event<'_>) -> Outcome {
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
                "body": self.body,
                "expected_rev": expected_rev,
                "mentions": self.pin_input(),
            });
            if let Some(day) = &self.journal_on {
                input["journal_on"] = json!(day);
            }
            match e.door.act(&Act::new("note.edit", input).quiet()) {
                Ok(done) => {
                    if let Some(rev) = done.output.as_ref().and_then(|value| value["rev"].as_i64())
                    {
                        self.expected_rev = Some(rev);
                    }
                    self.autosave_phase = wire::RoomAutosavePhase::Saved;
                    self.autosave_label = shared::autosave_saved(EN);
                    Outcome::default()
                }
                Err(refused) => {
                    self.autosave_phase = wire::RoomAutosavePhase::Refused;
                    if self.changed_elsewhere(e.door, id) {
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
            let id = mint_uuid_v7(e.door.now_ms());
            let mut input = json!({
                "id": id,
                "title": title,
                "body": self.body,
                "mentions": self.pin_input(),
            });
            if let Some(book) = &self.notebook_id {
                input["notebook_id"] = json!(book);
            }
            if let Some(day) = &self.journal_on {
                input["journal_on"] = json!(day);
            }
            match e.door.act(&Act::new("note.create", input)) {
                Ok(done) => {
                    self.id = Some(id);
                    self.expected_rev = Some(0);
                    self.autosave_phase = wire::RoomAutosavePhase::Saved;
                    self.autosave_label = shared::autosave_saved(EN);
                    Outcome::done(&words::note_created(EN), done.undo)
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

/// The byte offset of the `units`th UTF-16 code unit in `text`, as the shells count a caret.
fn byte_at_utf16(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, ch) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

/// A note's title as its menu and sheets name it, from the vault.
fn stored_title(b: &mut Build<'_>, id: &str) -> String {
    b.run(&reads::BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|note| note_display_title(&note.title, &note.body))
        .unwrap_or_else(|| words::title(EN))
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
        let mut items: Vec<wire::RoomRow> = match b.run(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            Ok(att) => att
                .rows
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
        if let Ok(assets) = b.run(&reads::ASSETS, &Args::new().text("id", &self.id)) {
            for asset in assets.rows {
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
            let mut outgoing: Vec<wire::RoomRow> = outgoing_links(b, &self.id)
                .into_iter()
                .map(|(to_id, kind, label)| {
                    blocks::row(
                        &mut b.sel,
                        &format!("linked/{to_id}"),
                        &label,
                        Handler::Open(super::home::route_for_entity(&kind, &to_id)),
                    )
                    .meta(&super::link_picker::kind_word(&kind))
                    .mark(blocks::glyph_mark(
                        super::search_view::kind_icon(&kind),
                        super::search_view::app_of(&kind),
                    ))
                    .remove_key(
                        &mut b.sel,
                        &format!("linked/{to_id}/remove"),
                        &fill(&shared::mention_remove_named(EN), &[("title", &label)]),
                        Handler::Tag(format!("outgoing:remove:{to_id}")),
                    )
                    .build()
                })
                .collect();
            let mut linked = connected.linked;
            if let Some(wire::room_block::Kind::Linked(block)) =
                linked.as_mut().and_then(|block| block.kind.as_mut())
            {
                block.items.append(&mut outgoing);
            }
            if !outgoing.is_empty() {
                content.push(blocks::linked(outgoing));
            }
            content.extend(linked);
            content.extend(connected.mentioned);
            content.extend(connected.unlinked);
            content.extend(connected.around);
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(target) = tag.strip_prefix("outgoing:remove:") {
            let act = Act::new(
                "link.remove_mention",
                json!({ "source": self.id, "target": target }),
            );
            return match e.door.act(&act) {
                Ok(done) => Outcome::done(&done.sentence, done.undo),
                Err(_) => Outcome::refuse(&shared::link_unavailable(EN)),
            };
        }
        super::link_picker::handle_unlink(e, tag, &self.id).unwrap_or_default()
    }
}

/// A `[[link]]` to a title no note carries: offer to write that note.
struct MissingNoteSheet {
    title: String,
}

impl RoomScreen for MissingNoteSheet {
    fn key(&self) -> String {
        format!("notes/missing/{}", self.title)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let heading = fill(&words::missing_title(EN), &[("title", &self.title)]);
        let create = blocks::row(
            &mut b.sel,
            "create",
            &words::missing_create(EN),
            Handler::Tag("create".to_owned()),
        )
        .mark(blocks::glyph_mark("Plus", "notes"))
        .into_block();
        room(wire::RoomKind::Sheet, &self.key())
            .title(&heading)
            .ready(vec![create])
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
                let mut out = Outcome::done(&words::note_created(EN), done.undo);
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
            let select = blocks::action(
                &mut b.sel,
                "empty/select",
                &words::empty_tags_action(EN),
                "CheckCircle",
                Handler::Tag("select-notes".to_owned()),
            );
            content.push(blocks::empty(
                glyph("Tag", "notes"),
                &words::empty_tags_title(EN),
                &words::empty_tags_body(EN),
                Some(select),
            ));
        } else {
            let rows: Vec<_> = tags
                .rows
                .iter()
                .map(|tag| {
                    let id = &tag.id;
                    let menu = with_glyphs(
                        blocks::menu(
                            &format!("tag/{id}/menu"),
                            vec![blocks::menu_section(
                                "",
                                vec![
                                    blocks::menu_item(
                                        &mut b.sel,
                                        &format!("tag/{id}/menu/rename"),
                                        &words::menu_rename(EN),
                                        Handler::Open(format!("notes/tag/{id}/rename")),
                                    ),
                                    blocks::menu_item(
                                        &mut b.sel,
                                        &format!("tag/{id}/menu/merge"),
                                        &words::menu_merge(EN),
                                        Handler::Open(format!("notes/tag/{id}/merge")),
                                    ),
                                    delete_tag(&mut b.sel, &format!("tag/{id}/menu/delete"), id),
                                ],
                            )],
                            &mut b.sel,
                        ),
                        &["Pencil", "GitBranch", "Trash"],
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("tag/{id}"),
                        &format!("#{}", tag.title),
                        Handler::Open(format!("notes/tag/{id}")),
                    )
                    .trailing(
                        &words::notes_count(EN, u64::try_from(tag.uses).unwrap_or(0)),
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
        if let Some(id) = tag.strip_prefix("tag-delete:") {
            return delete_tag_now(e, id, false);
        }
        Outcome::default()
    }
}

fn delete_tag(sel: &mut Sel, key: &str, id: &str) -> wire::RoomMenuItem {
    let mut item = blocks::menu_item(
        sel,
        key,
        &words::menu_delete_tag(EN),
        Handler::Tag(format!("tag-delete:{id}")),
    );
    item.destructive = true;
    item
}

/// Deleting a tag acts at once: it comes off everything that wears it, and off the notes' words,
/// and Undo puts it all back in one step. The notes stay.
fn delete_tag_now(e: &mut Event<'_>, id: &str, leave: bool) -> Outcome {
    let reader = match e.door.reader() {
        Ok(reader) => reader,
        Err(refused) => return Outcome::refuse(&refused.0),
    };
    let Some(title) = reader
        .run(&reads::TAG_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|tag| tag.title)
    else {
        return Outcome::refuse(&words::tag_not_found(EN));
    };
    let Ok(worn) = reader.all(&reads::TAG_WEARERS, &Args::new().text("tag", id)) else {
        return Outcome::refuse(&shared::read_failed(EN));
    };
    let ids: Vec<String> = worn.into_iter().map(|row| row.id).collect();
    if ids.len() > 200 {
        return Outcome::refuse(&words::tag_too_widely_worn(EN));
    }
    let act = if ids.is_empty() {
        Act::new("entity.purge", json!({ "id": id }))
    } else {
        Act::new("tag.remove", json!({ "ids": ids, "label": title }))
    };
    match e.door.act(&act) {
        Ok(done) => {
            let mut out = Outcome::done(&words::tag_deleted(EN), done.undo);
            if leave {
                out.nav = super::screen::Nav::Pop;
            }
            out
        }
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

struct TagDetail {
    id: String,
    loaded: usize,
}

impl RoomScreen for TagDetail {
    fn key(&self) -> String {
        format!("notes/tag/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let notebooks = notebook_titles(b);
        let tag = match b.run(&reads::TAG_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::tags_title(EN))
                    .back_from(b, &words::tags_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(tag) = tag else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::tags_title(EN))
                .back_from(b, &words::tags_title(EN))
                .ready(vec![blocks::empty(
                    glyph("Tag", "notes"),
                    &words::tag_not_found(EN),
                    "",
                    None,
                )])
                .build();
        };
        let notes = match b.pages(
            &reads::BY_TAG,
            &Args::new().text("tag", &self.id),
            self.loaded,
            LastPage::Trim,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&tag.title)
                    .back_from(b, &words::tags_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.ui.list(notes.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let count_str = words::notes_count(EN, notes.rows.len() as u64);
        let mut content = Vec::new();
        if notes.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Tag", "notes"),
                &words::empty_tag_notes_title(EN),
                &words::empty_tag_notes_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = notes
                .rows
                .iter()
                .map(|row| {
                    let on = b.ui.is_picked(&row.id);
                    build_note_row(b.door, &mut b.sel, "note", row, &notebooks, selecting, on)
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/notes", "").blocks(rows);
            if notes.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/notes/more");
            }
            content.push(sec.into_block());
        }
        let menu = with_glyphs(
            blocks::menu(
                "header/menu",
                vec![blocks::menu_section(
                    "",
                    vec![
                        blocks::menu_item(
                            &mut b.sel,
                            "header/menu/rename",
                            &words::menu_rename(EN),
                            Handler::Open(format!("notes/tag/{}/rename", self.id)),
                        ),
                        blocks::menu_item(
                            &mut b.sel,
                            "header/menu/merge",
                            &words::menu_merge(EN),
                            Handler::Open(format!("notes/tag/{}/merge", self.id)),
                        ),
                        delete_tag(&mut b.sel, "header/menu/delete", &self.id),
                    ],
                )],
                &mut b.sel,
            ),
            &["Pencil", "GitBranch", "Trash"],
        );
        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&tag.title)
            .subtitle(&count_str)
            .back_from(b, &words::tags_title(EN))
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix("tag-delete:") {
            return delete_tag_now(e, id, true);
        }
        if let Some(id) = tag.strip_prefix("share:") {
            return share_note(e, id);
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

#[derive(Clone, Copy)]
enum Renamed {
    Tag,
    Notebook,
}

struct RenameForm {
    id: String,
    what: Renamed,
    initialized: bool,
    original: String,
    error: Option<String>,
}

impl RenameForm {
    fn new(id: String, what: Renamed) -> Self {
        Self {
            id,
            what,
            initialized: false,
            original: String::new(),
            error: None,
        }
    }
}

impl RoomScreen for RenameForm {
    fn key(&self) -> String {
        match self.what {
            Renamed::Tag => format!("notes/tag/{}/rename", self.id),
            Renamed::Notebook => format!("notes/notebook/{}/rename", self.id),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.initialized {
            self.initialized = true;
            let current = match self.what {
                Renamed::Tag => b
                    .run(&reads::TAG_BY_ID, &Args::new().text("id", &self.id))
                    .ok()
                    .and_then(|answer| answer.rows.into_iter().next())
                    .map(|tag| tag.title),
                Renamed::Notebook => b
                    .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                    .ok()
                    .and_then(|answer| answer.rows.into_iter().next())
                    .map(|meta| meta.title),
            };
            if let Some(title) = current {
                b.ui.fields.get_or("name", &title);
                self.original = title;
            }
        }
        let (label, title) = match self.what {
            Renamed::Tag => (words::field_tag_name(EN), words::rename_tag_title(EN)),
            Renamed::Notebook => (
                words::field_notebook_name(EN),
                words::rename_notebook_title(EN),
            ),
        };
        let mut field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &label,
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required();
        if let Some(err) = &self.error {
            field = field.error(err);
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
                dirty: name_val != self.original,
                drafted: false,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Back,
            },
        );
        let block = form::form(vec![field.build()], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_title_required(EN));
                return Outcome::default();
            }
            if matches!(self.what, Renamed::Tag)
                && let Some(other) = e.door.reader().ok().and_then(|reader| {
                    reader
                        .all(&reads::TAGS, &Args::new())
                        .ok()
                        .and_then(|tags| {
                            tags.into_iter().find(|tag| {
                                tag.id != self.id
                                    && centraid_vault::model::fold_label(&tag.title)
                                        == centraid_vault::model::fold_label(&name)
                            })
                        })
                })
            {
                return Outcome::push(&format!("notes/tag/{}/merge/{}", self.id, other.id));
            }
            let act = Act::new("entity.retitle", json!({ "id": self.id, "title": name }));
            return match e.door.act(&act) {
                Ok(done) => {
                    let sentence = match self.what {
                        Renamed::Tag => words::tag_renamed(EN),
                        Renamed::Notebook => words::notebook_renamed(EN),
                    };
                    let mut out = Outcome::done(&sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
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
                &words::merge_empty_title(EN),
                &words::merge_empty_body(EN),
                None,
            ));
        } else {
            let heading = fill(&words::merge_pick_heading(EN), &[("title", &from_title)]);
            let rows: Vec<_> = others
                .iter()
                .map(|target| {
                    blocks::row(
                        &mut b.sel,
                        &format!("target/{}", target.id),
                        &target.title,
                        Handler::Open(format!("notes/tag/{}/merge/{}", self.id, target.id)),
                    )
                    .mark(blocks::glyph_mark("Tag", "notes"))
                    .into_block()
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/targets", &heading).blocks(rows);
            if tags.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/targets/more");
            }
            content.push(sec.into_block());
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::merge_tag_title(EN))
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

struct MergeTagConfirm {
    from: String,
    into: String,
}

impl RoomScreen for MergeTagConfirm {
    fn key(&self) -> String {
        format!("notes/tag/{}/merge/{}", self.from, self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_title = b
            .run(&reads::TAG_BY_ID, &Args::new().text("id", &self.from))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|t| t.title)
            .unwrap_or_default();
        let uses = b
            .all(&reads::TAG_WEARERS, &Args::new().text("tag", &self.from))
            .map_or(0, |worn| worn.len() as u64);
        let into_title = b
            .run(&reads::TAG_BY_ID, &Args::new().text("id", &self.into))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|t| t.title)
            .unwrap_or_default();
        let body = fill(
            &words::merge_confirm_body(EN),
            &[
                ("from", &from_title),
                ("into", &into_title),
                ("notes", &words::notes_count(EN, uses)),
            ],
        );
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::merge_confirm_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::merge_confirm_action(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::merge_confirm_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new(
                "concept.merge",
                json!({ "from": self.from, "into": self.into }),
            );
            return match e.door.act(&act) {
                Ok(_) => {
                    let mut out = Outcome::done(&words::tag_merged(EN), false);
                    out.nav = super::screen::Nav::Replace(TAGS.to_owned());
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct NotesTrash {
    loaded: usize,
}

impl Default for NotesTrash {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for NotesTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.pages(&reads::TRASH, &Args::new(), self.loaded, LastPage::Trim) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back_from(b, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Trash", "notes"),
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
                    let meta = super::said::trash_line(EN, b.door, &row.purge_at);
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [&row.id] }))),
                        Handler::Open(format!("notes/trash/purge/{}", row.id)),
                    )
                })
                .collect();
            let empty_btn = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("notes/trash/empty".to_owned()),
            );
            let mut trash =
                blocks::trash(blocks::glyph("FileText", "notes"), rows, Some(empty_btn));
            if answer.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/more", "trash");
            }
            content.push(blocks::trash_block(trash));
        }
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back_from(b, &words::title(EN))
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
        format!("notes/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = fill(
            &shared::trash_purge_title(EN),
            &[("noun", &shared::trash_noun_note(EN))],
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
        "notes/trash/empty".to_owned()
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
                json!({ "kinds": ["note", "notebook"] }),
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

fn parse_properties(raw: Option<&str>) -> serde_json::Map<String, serde_json::Value> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return serde_json::Map::new();
    };
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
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
                        sentence: words::property_saved(EN),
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
                        "",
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
                &words::properties_empty_title(EN),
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
