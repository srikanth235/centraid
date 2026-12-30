//! What the note and document editors share while words are written: the words with their marks read,
//! the keys above the keyboard, and the sheets that ask for a link or a caption.

mod history;

use std::ops::Range;

use centraid_api_proto::core_v1 as wire;
use serde_json::json;
use wire::RoomNoteFormat as Key;

use self::history::{History, Selected, Words};
use super::blocks;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::{Handler, Sel};
use crate::kit::rich_text::{self, Edit, Format, Line, LineKind, Style, edit, link, table::Align};
use crate::strings::{Locale, notes as words, shared};

const EN: Locale = Locale::En;
const MAX_WORDS: usize = 500;
const MAX_ADDRESS: usize = 2000;

/// A text being written, read once for each change to it.
#[derive(Default)]
pub(super) struct Writing {
    title: String,
    body: String,
    lines: Vec<Line>,
    /// A block of `body` is still words because one of its marks is being written.
    held: bool,
    /// Not Markdown: its lines are never joined into blocks, nor continued by a Return.
    plain: bool,
    /// Where the caret stood after the last change, in bytes.
    caret: Option<usize>,
    /// The selection the core made, for the shell to take with the words.
    placed: Selected,
    history: History,
    /// The last change took something out, and the status line can undo it.
    removed: bool,
    pub accepted_seq: u64,
    pub trigger: Option<(String, String)>,
    pub pins: Vec<(String, String)>,
    asked: Option<Asked>,
}

/// What an open sheet will change.
enum Asked {
    Link(Range<usize>),
    Caption(usize),
}

/// What a key did.
pub(super) enum Did {
    Nothing,
    Changed,
    /// Something was taken out: what the status line says of it.
    Removed(String),
    Ask(String),
    Photo,
}

impl Writing {
    pub fn new(title: String, body: String, plain: bool) -> Self {
        let mut writing = Self {
            title,
            plain,
            ..Self::default()
        };
        writing.read(body, None);
        writing
    }

    pub fn accept_edit(&mut self, seq: u64) -> bool {
        if seq <= self.accepted_seq {
            return false;
        }
        self.accepted_seq = seq;
        true
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn caret(&self) -> usize {
        self.caret.unwrap_or_default()
    }

    /// Reads `body` around the caret, or as words with no caret in them, and gives back the words before it.
    fn read(&mut self, body: String, caret: Option<usize>) -> String {
        (self.lines, self.held) = match caret {
            _ if self.plain => (rich_text::parse_plain(&body), false),
            Some(caret) => rich_text::parse_writing(&body, caret),
            None => (rich_text::parse(&body), false),
        };
        self.caret = caret;
        self.placed = None;
        self.removed = false;
        std::mem::replace(&mut self.body, body)
    }

    pub fn place_at(&mut self, units: u32) {
        let at = rich_text::byte_at(&self.body, units as usize);
        self.placed = Some(at..at);
    }

    /// A key, a menu or a pick: one step of the history.
    fn step(&mut self, body: String, before: Selected, after: Selected) {
        let was = self.read(body, after.as_ref().map(|at| at.end));
        self.placed.clone_from(&after);
        let title = self.title.as_str();
        let [was, now] = [was.as_str(), self.body.as_str()].map(|body| Words { title, body });
        self.history.step(was, now, before, after);
    }

    /// The saved words were changed by something other than this editor, which ends the history. When it was
    /// only the status line taking back the last removal, that step is undone here and the rest stays.
    /// Whether it was.
    pub fn changed_outside(&mut self, title: &str, body: &str) -> bool {
        let taken_back = self.removed
            && matches!(self.turn(true), Did::Changed)
            && (self.title(), self.body()) == (title, body);
        if !taken_back {
            title.clone_into(&mut self.title);
            self.read(body.to_owned(), None);
            self.history = History::default();
        }
        taken_back
    }

    /// The words the shell sent after an edit, mended where a list, table or code block goes on. Whether
    /// they are other words than before.
    pub fn typed(&mut self, title: &str, body: &str, caret: u32) -> bool {
        if (title, body) == (self.title(), self.body()) {
            return false;
        }
        self.trigger = None;
        let stood = self.caret;
        let was_title = std::mem::replace(&mut self.title, title.to_owned());
        let was = |body| Words {
            title: &was_title,
            body,
        };
        if body == self.body {
            let now = Words { title, body };
            let caret = stood.unwrap_or_default();
            self.history
                .typed(was(body), (body, caret), now, stood, caret);
            return true;
        }
        let caret = rich_text::byte_at(body, caret as usize);
        let mended = (!self.plain)
            .then(|| rich_text::mend(&self.body, &self.lines, body, caret))
            .flatten();
        let placed = mended.as_ref().map(|edit| edit.selection.clone());
        let at = placed.as_ref().map_or(caret, |at| at.end);
        let next = mended.map_or_else(|| body.to_owned(), |edit| edit.body);
        let was_body = self.read(next, Some(at));
        self.placed = placed;
        let now = Words {
            title,
            body: &self.body,
        };
        self.history
            .typed(was(&was_body), (body, caret), now, stood, at);
        true
    }

    /// Undo, or Redo.
    fn turn(&mut self, back: bool) -> Did {
        let mut body = std::mem::take(&mut self.body);
        let turned = if back {
            self.history.undo(&mut self.title, &mut body)
        } else {
            self.history.redo(&mut self.title, &mut body)
        };
        let Some(selected) = turned else {
            self.body = body;
            return Did::Nothing;
        };
        self.trigger = None;
        self.read(body, selected.as_ref().map(|at| at.end));
        self.placed = selected;
        Did::Changed
    }

    /// `asks` is the route the link sheet opens under.
    pub fn format(&mut self, asked: &wire::RoomNoteFormatted, asks: &str) -> Did {
        let at = rich_text::byte_at(&self.body, asked.start as usize);
        let at = at..rich_text::byte_at(&self.body, asked.end as usize).max(at);
        let format = match asked.format() {
            Key::Unspecified => return Did::Nothing,
            Key::Undo => return self.turn(true),
            Key::Redo => return self.turn(false),
            Key::Link => {
                let link = link::link_under(&self.body, &self.lines, at);
                return Did::Ask(self.ask_link(link, asks));
            }
            Key::InsertPhoto => {
                self.caret = Some(at.end);
                return Did::Photo;
            }
            Key::Heading => Format::Heading,
            Key::Checklist => Format::Checklist,
            Key::Bullets => Format::Bullets,
            Key::Numbers => Format::Numbers,
            Key::Bold => Format::Mark(Style::Bold),
            Key::Italic => Format::Mark(Style::Italic),
            Key::Strike => Format::Mark(Style::Strike),
            Key::Highlight => Format::Mark(Style::Highlight),
            Key::Mention => Format::Mention,
            Key::Tag => Format::Tag,
            Key::Indent => Format::Indent,
            Key::Outdent => Format::Outdent,
            Key::InsertTable => Format::InsertTable,
            Key::InsertCode => Format::InsertCode,
            Key::AlignStart => Format::Align(Align::Start),
            Key::AlignCenter => Format::Align(Align::Center),
            Key::AlignEnd => Format::Align(Align::End),
            Key::ColumnBefore => Format::ColumnBefore,
            Key::ColumnAfter => Format::ColumnAfter,
            Key::ColumnDelete => Format::ColumnDelete,
            Key::RowAbove => Format::RowAbove,
            Key::RowBelow => Format::RowBelow,
            Key::RowDelete => Format::RowDelete,
            Key::TableDelete => Format::TableDelete,
            Key::NextCell => Format::NextCell,
            Key::Back => Format::Back,
            Key::WriteBelow => Format::WriteBelow,
        };
        let Some(edit) = rich_text::apply(&self.body, &self.lines, at.clone(), format) else {
            return Did::Nothing;
        };
        let changed = edit.body != self.body;
        let tables = self.tables();
        self.step(edit.body, Some(at), Some(edit.selection));
        self.trigger = match asked.format() {
            Key::Mention => Some(("@".to_owned(), String::new())),
            Key::Tag => Some(("#".to_owned(), String::new())),
            _ => None,
        };
        match asked.format() {
            _ if !changed => Did::Nothing,
            Key::ColumnDelete | Key::RowDelete | Key::TableDelete if self.tables() < tables => {
                self.took_out(words::table_deleted(EN))
            }
            Key::ColumnDelete => self.took_out(words::column_deleted(EN)),
            Key::RowDelete => self.took_out(words::row_deleted(EN)),
            _ => Did::Changed,
        }
    }

    fn took_out(&mut self, sentence: String) -> Did {
        self.removed = true;
        Did::Removed(sentence)
    }

    fn tables(&self) -> usize {
        let table = |line: &&Line| matches!(line.kind, LineKind::Table(_));
        self.lines.iter().filter(table).count()
    }

    fn ask_link(&mut self, link: link::WebLink, asks: &str) -> String {
        let route = json!({
            "words": if link.bare { "" } else { link.words.as_str() },
            "address": link.address,
        });
        self.asked = Some(Asked::Link(link.at));
        format!("{asks}{LINK}{route}")
    }

    /// The nth web link of the words, as they are drawn.
    fn nth_link(&self, nth: &str) -> Option<link::WebLink> {
        let lines = rich_text::parse(&self.body);
        let nth = nth.parse().ok()?;
        link::web_links(&self.body, &lines).into_iter().nth(nth)
    }

    /// The menus of a drawn link and a drawn picture. `None`: the tag is not theirs.
    pub fn on_menu(&mut self, tag: &str, asks: &str) -> Option<Did> {
        if let Some(nth) = tag.strip_prefix("web:edit:") {
            let link = self.nth_link(nth);
            return Some(link.map_or(Did::Nothing, |link| Did::Ask(self.ask_link(link, asks))));
        }
        if let Some(nth) = tag.strip_prefix("web:remove:") {
            let edit = self
                .nth_link(nth)
                .and_then(|link| link::unlink(&self.body, &link));
            return Some(self.changed_by(edit));
        }
        let (verb, line) = tag.strip_prefix("picture:")?.split_once(':')?;
        let line: usize = line.parse().ok()?;
        let lines = rich_text::parse(&self.body);
        let picture = lines.iter().find_map(|each| match &each.kind {
            LineKind::Picture(picture) if each.index == line => Some(picture),
            _ => None,
        })?;
        Some(match verb {
            "caption" => {
                self.asked = Some(Asked::Caption(line));
                Did::Ask(format!("{asks}{CAPTION}{}", picture.caption))
            }
            "up" | "down" => {
                let moved = edit::move_picture(&self.body, &lines, line, verb == "up");
                self.changed_by(moved.map(|body| Edit {
                    selection: body.len()..body.len(),
                    body,
                }))
            }
            "remove" => match self.changed_by(edit::remove_picture(&self.body, &lines, line)) {
                Did::Changed => self.took_out(words::picture_removed(EN)),
                nothing => nothing,
            },
            _ => return None,
        })
    }

    /// Words changed by a menu, not by the caret, which the shell keeps where it is.
    fn changed_by(&mut self, edit: Option<Edit>) -> Did {
        let Some(edit) = edit else {
            return Did::Nothing;
        };
        self.step(edit.body, None, None);
        Did::Changed
    }

    /// Ticks or clears the checklist line at `line` where it is drawn. Whether there is one.
    pub fn check(&mut self, line: &str) -> bool {
        let flipped = line
            .parse()
            .ok()
            .and_then(|line| rich_text::toggle(&self.body, line));
        flipped.map(|body| self.step(body, None, None)).is_some()
    }

    /// The answer of the sheet that was asked. Whether the words changed.
    pub fn answered(&mut self, answer: &str) -> bool {
        match self.asked.take() {
            Some(Asked::Link(at)) if self.body.get(at.clone()).is_some() => {
                let Some((address, words)) = answer.split_once('\n') else {
                    return false;
                };
                let edit = link::write_link(&self.body, &self.lines, at.clone(), words, address);
                self.step(edit.body, Some(at), Some(edit.selection));
                true
            }
            Some(Asked::Caption(line)) => {
                let lines = rich_text::parse(&self.body);
                let Some((line, picture)) = lines.iter().find_map(|each| match &each.kind {
                    LineKind::Picture(picture) if each.index == line => Some((each, picture)),
                    _ => None,
                }) else {
                    return false;
                };
                let body = edit::caption_picture(&self.body, line, &picture.asset, answer);
                self.step(body, None, None);
                true
            }
            _ => false,
        }
    }

    /// `written` in the place of the `@name` or `#word` being typed.
    pub fn pick(&mut self, written: &str) -> bool {
        let Some((trigger, query)) = self.trigger.take() else {
            return false;
        };
        let needle = format!("{trigger}{query}");
        let at = match self.caret {
            Some(caret) if self.body[..caret].ends_with(&needle) => caret - needle.len(),
            _ => match self.body.rfind(&needle) {
                Some(at) => at,
                None => return false,
            },
        };
        let mut body = self.body.clone();
        let stood = at + needle.len();
        body.replace_range(at..stood, written);
        let caret = at + written.len();
        self.step(body, Some(stood..stood), Some(caret..caret));
        true
    }

    pub fn pick_item(&mut self, picked: &str) -> bool {
        let Some((id, title)) = picked.split_once(':') else {
            return false;
        };
        let found = self.pick(&format!("[[{title}]]"));
        if found {
            self.pins.push((title.to_owned(), id.to_owned()));
        }
        found
    }

    pub fn trigger(&mut self, typed: &wire::RoomNoteTriggered) {
        self.trigger =
            (!typed.trigger.is_empty()).then(|| (typed.trigger.clone(), typed.query.clone()));
    }

    pub fn insert_picture(&mut self, asset: &str, caption: &str) {
        let at = self.caret.unwrap_or(self.body.len());
        let edit = edit::insert_picture(&self.body, &self.lines, at, asset, caption);
        self.step(edit.body, Some(at..at), Some(edit.selection));
    }

    /// The body drawn, and cut into the parts the shell edits.
    pub fn drawn(
        &self,
        sel: &mut Sel,
        taps: &mut dyn rich_text::Taps,
    ) -> (Vec<wire::RoomRichLine>, Vec<wire::RoomNotePart>) {
        let whole;
        let lines = if self.held {
            whole = rich_text::parse(&self.body);
            &whole
        } else {
            &self.lines
        };
        let rich = rich_text::wire_lines(sel, &self.body, lines, taps);
        let parts = rich_text::wire_parts(&self.body, &self.lines, &rich, self.caret);
        (rich, parts)
    }

    /// Where the caret stands for the shell to take, and the other end of what it selects.
    pub fn selection(&self) -> (Option<u32>, Option<u32>) {
        let Some(placed) = &self.placed else {
            return (None, None);
        };
        let mut units = rich_text::Units::new(&self.body);
        let start = units.at(placed.start);
        let end = (!placed.is_empty()).then(|| units.at(placed.end));
        (Some(start), end)
    }

    /// Undo and Redo, in the top bar.
    pub fn turns(&self, sel: &mut Sel) -> [Option<wire::RoomNoteKey>; 2] {
        let mut make = Keys {
            sel,
            at: "editor/keys".to_owned(),
        };
        let (back, forward) = (self.history.can_undo(), self.history.can_redo());
        [
            (Key::Undo, shared::undo_label(EN), "Undo", back),
            (Key::Redo, shared::redo_label(EN), "Redo", forward),
        ]
        .map(|(format, label, icon, enabled)| {
            let mut key = make.key(format, label, icon);
            if let Some(action) = &mut key.action {
                action.enabled = enabled;
            }
            Some(key)
        })
    }
}

/// The keys above the keyboard for each place the caret can stand. A text with no attachments of its
/// own has no Insert.
#[must_use]
pub(super) fn keys(sel: &mut Sel, inserts: bool) -> Vec<wire::RoomNoteKeys> {
    use wire::RoomNotePlace as Place;
    [Place::Text, Place::List, Place::Table, Place::Code]
        .into_iter()
        .map(|place| {
            let at = format!("editor/keys/{}", place.as_str_name().to_ascii_lowercase());
            let mut make = Keys { sel, at };
            let indents = |make: &mut Keys<'_>| {
                [
                    make.key(Key::Outdent, words::format_outdent(EN), "IndentLess"),
                    make.key(Key::Indent, words::format_indent(EN), "IndentMore"),
                ]
            };
            let keys = match place {
                Place::Table => vec![make.style(false), make.row(), make.column()],
                Place::Code => indents(&mut make).into(),
                _ => {
                    let checklist = words::format_checklist(EN);
                    let mut keys = vec![
                        make.key(Key::Checklist, checklist, "ListChecks"),
                        make.style(true),
                    ];
                    keys.extend(inserts.then(|| make.insert()));
                    if place == Place::List {
                        keys.extend(indents(&mut make));
                    } else {
                        keys.push(make.key(Key::Mention, words::format_mention(EN), "AtSign"));
                        keys.push(make.key(Key::Tag, words::format_add_tag(EN), "Hash"));
                    }
                    keys
                }
            };
            wire::RoomNoteKeys {
                place: place as i32,
                keys,
            }
        })
        .collect()
}

struct Keys<'a> {
    sel: &'a mut Sel,
    at: String,
}

impl Keys<'_> {
    fn action(&mut self, id: &str, label: &str, icon: &str) -> Option<wire::RoomAction> {
        Some(wire::RoomAction {
            selector_id: self.sel.anchor(format!("{}/{id}", self.at)),
            label: label.to_owned(),
            icon: icon.to_owned(),
            enabled: true,
            ..Default::default()
        })
    }

    fn key(&mut self, format: Key, label: String, icon: &str) -> wire::RoomNoteKey {
        let name = format.as_str_name().trim_start_matches("ROOM_NOTE_FORMAT_");
        wire::RoomNoteKey {
            action: self.action(&name.to_ascii_lowercase(), &label, icon),
            format: format as i32,
            ..Default::default()
        }
    }

    fn mark(&mut self, format: Key, label: String, icon: &str) -> wire::RoomNoteKey {
        wire::RoomNoteKey {
            in_row: true,
            ..self.key(format, label, icon)
        }
    }

    fn delete(&mut self, format: Key, label: String, divided: bool) -> wire::RoomNoteKey {
        let mut key = self.key(format, label, "Trash");
        key.divided = divided;
        if let Some(action) = &mut key.action {
            action.destructive = true;
        }
        key
    }

    fn style(&mut self, lines: bool) -> wire::RoomNoteKey {
        let mut menu = vec![
            self.mark(Key::Bold, words::format_bold(EN), "Bold"),
            self.mark(Key::Italic, words::format_italic(EN), "Italic"),
            self.mark(Key::Strike, words::format_strike(EN), "Strikethrough"),
            self.mark(Key::Highlight, words::format_highlight(EN), "Highlighter"),
        ];
        if lines {
            menu.extend([
                self.key(Key::Heading, words::format_heading(EN), "Heading"),
                self.key(Key::Bullets, words::format_bullet_list(EN), "Bullets"),
                self.key(Key::Numbers, words::format_number_list(EN), "ListNumbers"),
            ]);
        }
        menu.push(self.key(Key::Link, words::format_link(EN), "Link"));
        wire::RoomNoteKey {
            action: self.action("style", &words::format_style(EN), "TextStyle"),
            menu,
            ..Default::default()
        }
    }

    fn insert(&mut self) -> wire::RoomNoteKey {
        let menu = vec![
            self.key(Key::InsertPhoto, words::insert_photo(EN), "Image"),
            self.key(Key::InsertTable, words::insert_table(EN), "Table"),
            self.key(Key::InsertCode, words::insert_code(EN), "Code"),
        ];
        wire::RoomNoteKey {
            action: self.action("insert", &words::format_insert(EN), "Plus"),
            menu,
            ..Default::default()
        }
    }

    fn row(&mut self) -> wire::RoomNoteKey {
        let menu = vec![
            self.key(Key::RowAbove, words::row_above(EN), "RowAbove"),
            self.key(Key::RowBelow, words::row_below(EN), "RowBelow"),
            self.delete(Key::RowDelete, words::row_delete(EN), true),
            self.delete(Key::TableDelete, words::table_delete(EN), false),
        ];
        wire::RoomNoteKey {
            action: self.action("row", &words::table_row(EN), ""),
            menu,
            ..Default::default()
        }
    }

    fn column(&mut self) -> wire::RoomNoteKey {
        self.at.push_str("/column");
        let menu = vec![
            self.mark(Key::AlignStart, words::align_left(EN), "AlignStart"),
            self.mark(Key::AlignCenter, words::align_center(EN), "AlignCenter"),
            self.mark(Key::AlignEnd, words::align_right(EN), "AlignEnd"),
            self.key(Key::ColumnBefore, words::column_before(EN), "ColumnBefore"),
            self.key(Key::ColumnAfter, words::column_after(EN), "ColumnAfter"),
            self.delete(Key::ColumnDelete, words::column_delete(EN), true),
            self.delete(Key::TableDelete, words::table_delete(EN), false),
        ];
        wire::RoomNoteKey {
            action: self.action("menu", &words::table_column(EN), ""),
            menu,
            ..Default::default()
        }
    }
}

pub(super) const LINK: &str = "link/";
pub(super) const CAPTION: &str = "caption/";

/// The sheet `asks` a route under `app` names, or `None` when it is not one of these.
pub(super) fn sheet(app: &str, rest: &str) -> Option<Box<dyn RoomScreen>> {
    if let Some(asked) = rest.strip_prefix(LINK) {
        let asked: serde_json::Value = serde_json::from_str(asked).ok()?;
        let text = |key: &str| asked[key].as_str().unwrap_or_default().to_owned();
        return Some(Box::new(LinkSheet {
            route: format!("{app}{rest}"),
            words: text("words"),
            address: text("address"),
            refused: false,
        }));
    }
    let caption = rest.strip_prefix(CAPTION)?;
    Some(Box::new(CaptionSheet {
        route: format!("{app}{rest}"),
        caption: caption.to_owned(),
    }))
}

struct LinkSheet {
    route: String,
    words: String,
    address: String,
    refused: bool,
}

impl RoomScreen for LinkSheet {
    fn key(&self) -> String {
        self.route.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let editing = !self.address.is_empty();
        let mut field = |name: &str, label: &str, kind, initial: &str, most| {
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                name,
                label,
                kind,
                initial,
                most,
            )
        };
        let line = wire::RoomTextKind::Line;
        let said = field(
            "words",
            &words::field_link_words(EN),
            line,
            &self.words,
            MAX_WORDS,
        );
        let mut address = field(
            "address",
            &words::field_link_address(EN),
            wire::RoomTextKind::Url,
            &self.address,
            MAX_ADDRESS,
        )
        .required();
        if self.refused {
            address = address.error(&words::field_link_address_wrong(EN));
        }
        let mut fields = vec![said.build(), address.build()];
        let first = usize::from(!self.words.is_empty());
        fields[first].focused = !editing;
        let typed = b.ui.fields.value("address").unwrap_or_default();
        let (title, save_label) = if editing {
            (words::link_edit(EN), shared::kit_save(EN))
        } else {
            (words::link_add_title(EN), words::link_add(EN))
        };
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &shared::kit_cancel(EN),
                save_enabled: !typed.trim().is_empty(),
                dirty: typed != self.address
                    || b.ui.fields.value("words").unwrap_or_default() != self.words,
                drafted: false,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        room(wire::RoomKind::Sheet, &self.route)
            .title(&title)
            .ready(vec![form::form(fields, Vec::new(), Save::Explicit(save))])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match tag {
            "cancel" => Outcome::pop(),
            "save" => {
                let field = |name: &str| e.ui.fields.value(name).unwrap_or_default().to_owned();
                match link::typed_address(&field("address")) {
                    Some(address) => Outcome::answer(&format!(
                        "{address}\n{}",
                        field("words").replace(['\n', '\r'], " ")
                    )),
                    None => {
                        self.refused = true;
                        Outcome::default()
                    }
                }
            }
            _ => {
                self.refused = false;
                Outcome::default()
            }
        }
    }
}

struct CaptionSheet {
    route: String,
    caption: String,
}

impl RoomScreen for CaptionSheet {
    fn key(&self) -> String {
        self.route.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let caption = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "caption",
            &words::field_caption(EN),
            wire::RoomTextKind::Line,
            &self.caption,
            MAX_WORDS,
        );
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                cancel_label: &shared::kit_cancel(EN),
                save_enabled: true,
                dirty: b.ui.fields.value("caption").unwrap_or_default() != self.caption,
                drafted: false,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let form = form::form(vec![caption.build()], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.route)
            .title(&words::picture_caption(EN))
            .ready(vec![form::ready_to_type(form, true)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match tag {
            "cancel" => Outcome::pop(),
            "save" => {
                let caption = e.ui.fields.value("caption").unwrap_or_default();
                Outcome::answer(&caption.replace(['\n', '\r'], " "))
            }
            _ => Outcome::default(),
        }
    }
}

/// Before the id of a note's file: the tap shares it.
pub(super) const SHARE_ASSET: &str = "share-asset:";

/// The hold menu of a picture among the words, `asset` being the file while the note holds it. `up`
/// and `down` are whether anything stands there.
pub(super) fn picture_menu(
    sel: &mut Sel,
    line: usize,
    asset: Option<&str>,
    (up, down): (bool, bool),
) -> wire::RoomMenu {
    let mut items = Vec::new();
    if let Some(asset) = asset {
        let share = blocks::menu_item(
            sel,
            &format!("picture/{line}/share"),
            &words::picture_share(EN),
            Handler::Tag(format!("{SHARE_ASSET}{asset}")),
        );
        items.push(blocks::iconed_item(share, "Share"));
    }
    let mut item = |verb: &str, label: String, icon: &str| {
        let item = blocks::menu_item(
            sel,
            &format!("picture/{line}/{verb}"),
            &label,
            Handler::Tag(format!("picture:{verb}:{line}")),
        );
        blocks::iconed_item(item, icon)
    };
    items.push(item("caption", words::picture_caption(EN), "Pencil"));
    let mut above = item("up", words::picture_up(EN), "ArrowUp");
    above.enabled = up;
    let mut below = item("down", words::picture_down(EN), "ArrowDown");
    below.enabled = down;
    items.extend([above, below]);
    let mut remove = item("remove", words::picture_remove(EN), "Trash");
    remove.destructive = true;
    blocks::menu(
        &format!("picture/{line}/menu"),
        vec![
            blocks::menu_section("", items),
            blocks::menu_section("", vec![remove]),
        ],
        sel,
    )
}
