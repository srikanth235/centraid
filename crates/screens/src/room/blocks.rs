//! Constructors for room protocol blocks. Builders register selector meaning; shells own layout.

use centraid_api_proto::core_v1 as wire;
use wire::room_block::Kind as B;

use super::selector::{Handler, Sel};
use crate::strings::{Locale, shared};

const EN: Locale = Locale::En;

#[must_use]
pub fn block(kind: B) -> wire::RoomBlock {
    wire::RoomBlock { kind: Some(kind) }
}

#[must_use]
pub fn glyph(icon: &str, hue_key: &str) -> wire::RoomGlyph {
    wire::RoomGlyph {
        icon: icon.to_owned(),
        hue_key: hue_key.to_owned(),
        tinted: false,
        mark: None,
    }
}

/// The rooms of the brand mark: A Apps, B Backups, C Chat, D Data, clockwise from the top.
pub const ROOM_A: u32 = 1;
pub const ROOM_B: u32 = 2;
pub const ROOM_C: u32 = 4;
pub const ROOM_D: u32 = 8;

/// The brand mark with the rooms in `lit` solid, `coming` dashed in their colour and the rest neutral.
#[must_use]
pub fn courtyard(lit: u32, coming: u32) -> wire::CourtyardMark {
    wire::CourtyardMark {
        lit,
        coming,
        ..wire::CourtyardMark::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomProgress {
    Done,
    Next,
    Pending,
}

#[must_use]
pub fn room_bar(room: u32, progress: RoomProgress) -> wire::CourtyardMark {
    let (lit, coming) = match progress {
        RoomProgress::Done => (room, 0),
        RoomProgress::Next => (0, room),
        RoomProgress::Pending => (0, 0),
    };
    wire::CourtyardMark {
        lit,
        coming,
        bar: true,
        room,
        ..wire::CourtyardMark::default()
    }
}

/// A glyph drawn as the brand mark with `lit` rooms solid, where an icon would go.
#[must_use]
pub fn mark_glyph(lit: u32) -> wire::RoomGlyph {
    wire::RoomGlyph {
        mark: Some(courtyard(lit, 0)),
        ..glyph("", "")
    }
}

#[must_use]
pub fn glyph_mark(icon: &str, hue_key: &str) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Glyph(glyph(icon, hue_key))),
    }
}

/// A glyph in its hue on that hue's wash.
#[must_use]
pub fn tinted_glyph_mark(icon: &str, hue_key: &str) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Glyph(wire::RoomGlyph {
            tinted: true,
            ..glyph(icon, hue_key)
        })),
    }
}

/// A notification drawn as the phone shows it: the app's tile, its source, title and body.
#[must_use]
pub fn notice(sel: &mut Sel, id: &str, source: &str, title: &str, body: &str) -> wire::RoomBlock {
    block(B::Notice(wire::RoomNotice {
        selector_id: sel.anchor(id),
        source: source.to_owned(),
        title: title.to_owned(),
        body: body.to_owned(),
    }))
}

/// The violet band on an earlier version: what moment it shows, and that it is read only.
#[must_use]
pub fn banner(title: &str, body: &str) -> wire::RoomBlock {
    block(B::Banner(wire::RoomBanner {
        title: title.to_owned(),
        body: body.to_owned(),
        ..Default::default()
    }))
}

/// One sentence about what the phone keeps from this page, and the key that changes it.
#[must_use]
pub fn line(sentence: &str, action: Option<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Banner(wire::RoomBanner {
        title: sentence.to_owned(),
        tone: wire::RoomTone::Neutral as i32,
        action,
        ..Default::default()
    }))
}

/// An amber band with `icon` before its words: what a member must know before going on.
#[must_use]
pub fn warning(icon: &str, text: &str) -> wire::RoomBlock {
    block(B::Banner(wire::RoomBanner {
        title: text.to_owned(),
        tone: wire::RoomTone::Warning as i32,
        icon: icon.to_owned(),
        ..Default::default()
    }))
}

/// A colour dot (a tag's colour): `hue_key` is a colour key.
#[must_use]
pub fn dot_mark(hue_key: &str) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Dot(wire::RoomDot {
            hue_key: hue_key.to_owned(),
        })),
    }
}

#[must_use]
pub fn initials_mark(text: &str, hue_key: &str, round: bool) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Initials(wire::RoomInitials {
            text: text.to_owned(),
            hue_key: hue_key.to_owned(),
            round,
            photo: String::new(),
        })),
    }
}

/// A person's round mark: their letters, and their picture over them once the room is built.
#[must_use]
pub fn person_mark(letters: &str, hue_key: &str, person: &str) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Initials(wire::RoomInitials {
            text: letters.to_owned(),
            hue_key: hue_key.to_owned(),
            round: true,
            photo: person.to_owned(),
        })),
    }
}

#[must_use]
pub fn thumb_mark(reference: &str, alt: &str, hue_key: &str) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Thumb(wire::RoomThumb {
            r#ref: reference.to_owned(),
            alt: alt.to_owned(),
            hue_key: hue_key.to_owned(),
            ..Default::default()
        })),
    }
}

/// A tick drawn in a colour of its own: a calendar shown or hidden on Calendars.
pub fn hued_check_mark(
    sel: &mut Sel,
    id: &str,
    state: wire::RoomCheckState,
    hue_key: &str,
    handler: Handler,
) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Check(wire::RoomCheck {
            selector_id: sel.on(id, handler),
            state: state as i32,
            hue_key: hue_key.to_owned(),
            square: true,
        })),
    }
}

/// A round tick in an app's colour: a task done, in the colour of the app that holds it.
pub fn round_hued_check_mark(
    sel: &mut Sel,
    id: &str,
    state: wire::RoomCheckState,
    hue_key: &str,
    handler: Handler,
) -> wire::RoomMark {
    wire::RoomMark {
        kind: Some(wire::room_mark::Kind::Check(wire::RoomCheck {
            selector_id: sel.on(id, handler),
            state: state as i32,
            hue_key: hue_key.to_owned(),
            square: false,
        })),
    }
}

#[must_use]
pub fn chip(label: &str, tone: wire::RoomTone) -> wire::RoomChip {
    wire::RoomChip {
        label: label.to_owned(),
        tone: tone as i32,
        remove_selector_id: String::new(),
        icon: String::new(),
        selector_id: String::new(),
        remove_label: String::new(),
    }
}

pub fn removable_chip(sel: &mut Sel, id: &str, label: &str, handler: Handler) -> wire::RoomChip {
    wire::RoomChip {
        label: label.to_owned(),
        tone: wire::RoomTone::Neutral as i32,
        remove_selector_id: sel.on(id, handler),
        icon: String::new(),
        selector_id: String::new(),
        remove_label: String::new(),
    }
}

pub fn action(
    sel: &mut Sel,
    id: &str,
    label: &str,
    icon: &str,
    handler: Handler,
) -> wire::RoomAction {
    wire::RoomAction {
        selector_id: sel.on(id, handler),
        label: label.to_owned(),
        icon: icon.to_owned(),
        enabled: true,
        destructive: false,
        primary: false,
        quiet: false,
        link: false,
        tonal: false,
        value: String::new(),
    }
}

pub fn destructive(
    sel: &mut Sel,
    id: &str,
    label: &str,
    icon: &str,
    handler: Handler,
) -> wire::RoomAction {
    wire::RoomAction {
        destructive: true,
        ..action(sel, id, label, icon, handler)
    }
}

pub fn menu_item(sel: &mut Sel, id: &str, label: &str, handler: Handler) -> wire::RoomMenuItem {
    wire::RoomMenuItem {
        selector_id: sel.on(id, handler),
        label: label.to_owned(),
        enabled: true,
        ..wire::RoomMenuItem::default()
    }
}

#[must_use]
pub fn iconed_item(mut item: wire::RoomMenuItem, icon: &str) -> wire::RoomMenuItem {
    icon.clone_into(&mut item.icon);
    item
}

#[must_use]
pub fn submenu(label: &str, items: Vec<wire::RoomMenuItem>) -> wire::RoomMenuItem {
    wire::RoomMenuItem {
        label: label.to_owned(),
        enabled: true,
        submenu: items,
        ..wire::RoomMenuItem::default()
    }
}

#[must_use]
pub fn menu_section(heading: &str, items: Vec<wire::RoomMenuItem>) -> wire::RoomMenuSection {
    wire::RoomMenuSection {
        heading: heading.to_owned(),
        items,
    }
}

/// A menu addressed as `id` (the control that opens it). `sel` comes last so the items inside
/// can be built in the same expression.
pub fn menu(id: &str, sections: Vec<wire::RoomMenuSection>, sel: &mut Sel) -> wire::RoomMenu {
    wire::RoomMenu {
        selector_id: sel.anchor(id),
        sections,
        ..wire::RoomMenu::default()
    }
}

#[must_use]
pub fn menu_block(menu: wire::RoomMenu) -> wire::RoomBlock {
    block(B::Menu(menu))
}

pub struct Hero(wire::RoomHero);

#[must_use]
pub fn hero(title: &str) -> Hero {
    Hero(wire::RoomHero {
        title: title.to_owned(),
        ..wire::RoomHero::default()
    })
}

impl Hero {
    #[must_use]
    pub(super) fn title_edit(mut self, edit: wire::RoomInlineText) -> Self {
        self.0.title_edit = Some(Box::new(edit));
        self
    }

    #[must_use]
    pub(super) fn body_edit(mut self, edit: wire::RoomInlineText) -> Self {
        self.0.body_edit = Some(Box::new(edit));
        self
    }

    #[must_use]
    pub fn noun(mut self, noun: &str) -> Self {
        self.0.noun = noun.to_owned();
        self
    }

    #[must_use]
    pub fn mark(mut self, mark: wire::RoomMark) -> Self {
        self.0.mark = Some(mark);
        self
    }

    /// What a tap on the mark offers.
    #[must_use]
    pub fn mark_menu(mut self, label: &str, menu: wire::RoomMenu) -> Self {
        self.0.mark_menu = Some(Box::new(menu));
        self.0.mark_menu_label = label.to_owned();
        self
    }

    /// The other of two people, and the word between them.
    #[must_use]
    pub fn joined(mut self, label: &str, mark: wire::RoomMark) -> Self {
        self.0.joined_label = label.to_owned();
        self.0.joined_mark = Some(mark);
        self
    }

    #[must_use]
    pub fn starred(mut self, label: &str) -> Self {
        self.0.starred = label.to_owned();
        self
    }

    #[must_use]
    pub fn line(mut self, line: &str) -> Self {
        self.0.lines.push(line.to_owned());
        self
    }

    #[must_use]
    pub fn chip(mut self, chip: wire::RoomChip) -> Self {
        self.0.chips.push(chip);
        self
    }

    #[must_use]
    pub fn leading(mut self) -> Self {
        self.0.leading = true;
        self
    }

    #[must_use]
    pub fn carded(mut self) -> Self {
        self.0.carded = true;
        self
    }

    #[must_use]
    pub fn primary(mut self, action: wire::RoomAction) -> Self {
        self.0.primary = Some(action);
        self
    }

    #[must_use]
    pub fn block(self) -> wire::RoomBlock {
        block(B::Hero(self.0))
    }
}

pub struct Section(wire::RoomSection);

pub fn section(sel: &mut Sel, id: &str, heading: &str) -> Section {
    Section(wire::RoomSection {
        selector_id: sel.anchor(id),
        heading: heading.to_owned(),
        ..wire::RoomSection::default()
    })
}

impl Section {
    #[must_use]
    pub fn hue(mut self, hue_key: &str) -> Self {
        self.0.hue_key = hue_key.to_owned();
        self
    }

    #[must_use]
    pub fn rail(mut self) -> Self {
        self.0.rail = true;
        self
    }

    #[must_use]
    pub fn grouped(mut self) -> Self {
        self.0.grouped = true;
        self
    }

    #[must_use]
    pub fn count_label(mut self, label: &str) -> Self {
        self.0.count_label = label.to_owned();
        self
    }

    #[must_use]
    pub fn trailing(mut self, action: wire::RoomAction) -> Self {
        self.0.trailing = Some(action);
        self
    }

    /// Adds `blocks` after what the section already holds.
    #[must_use]
    pub fn blocks_after(mut self, blocks: Vec<wire::RoomBlock>) -> Self {
        self.0.blocks.extend(blocks);
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: &str) -> Self {
        self.0.icon = icon.to_owned();
        self
    }

    #[must_use]
    pub fn icon_hue(mut self, hue_key: &str) -> Self {
        self.0.icon_hue_key = hue_key.to_owned();
        self
    }

    #[must_use]
    pub fn pinned(mut self) -> Self {
        self.0.pinned = true;
        self
    }

    #[must_use]
    pub fn ruled(mut self) -> Self {
        self.0.ruled = true;
        self
    }

    #[must_use]
    pub fn menu(mut self, menu: wire::RoomMenu) -> Self {
        self.0.menu = Some(menu);
        self
    }

    #[must_use]
    pub fn tone(mut self, tone: wire::RoomTone) -> Self {
        self.0.tone = tone as i32;
        self
    }

    #[must_use]
    pub fn style(mut self, style: wire::RoomSectionStyle) -> Self {
        self.0.style = style as i32;
        self
    }

    #[must_use]
    pub fn block(mut self, block: wire::RoomBlock) -> Self {
        self.0.blocks.push(block);
        self
    }

    #[must_use]
    pub fn blocks(mut self, blocks: impl IntoIterator<Item = wire::RoomBlock>) -> Self {
        self.0.blocks.extend(blocks);
        self
    }

    /// More rows follow: the shell sends one tap on this selector as the member nears the end.
    #[must_use]
    pub fn next_page(mut self, sel: &mut Sel, id: &str) -> Self {
        self.0.next_page_selector_id = sel.next_page(id, &self.0.selector_id);
        self
    }

    #[must_use]
    pub fn next_page_failed(mut self) -> Self {
        self.0.next_page_failed = shared::next_page_failed(EN);
        self
    }

    #[must_use]
    pub fn into_block(self) -> wire::RoomBlock {
        block(B::Section(self.0))
    }
}

pub struct Row(wire::RoomRow);

/// The row `selector` of a built room.
pub fn row_of<'a>(room: &'a mut wire::Room, selector: &str) -> Option<&'a mut wire::RoomRow> {
    fn find<'a>(
        blocks: &'a mut [wire::RoomBlock],
        selector: &str,
    ) -> Option<&'a mut wire::RoomRow> {
        blocks
            .iter_mut()
            .find_map(|block| match block.kind.as_mut()? {
                B::Row(row) => (row.selector_id == selector).then_some(&mut **row),
                B::Section(section) => find(&mut section.blocks, selector),
                _ => None,
            })
    }
    match room.state.as_mut()? {
        wire::room::State::Ready(ready) => find(&mut ready.blocks, selector),
        _ => None,
    }
}

/// A row whose tap is `id`.
pub fn row(sel: &mut Sel, id: &str, title: &str, handler: Handler) -> Row {
    Row(wire::RoomRow {
        selector_id: sel.on(id, handler),
        title: title.to_owned(),
        ..wire::RoomRow::default()
    })
}

/// A row nothing taps (a finished fact in a list).
pub fn still_row(sel: &mut Sel, id: &str, title: &str) -> Row {
    Row(wire::RoomRow {
        selector_id: sel.anchor(id),
        informational: true,
        title: title.to_owned(),
        ..wire::RoomRow::default()
    })
}

impl Row {
    #[must_use]
    pub fn snippet(mut self, snippet: &str) -> Self {
        self.0.snippet = snippet.to_owned();
        self
    }

    #[must_use]
    pub fn current(mut self, current: bool) -> Self {
        self.0.current = current;
        self
    }

    #[must_use]
    pub fn title_mono(mut self) -> Self {
        self.0.title_mono = true;
        self
    }

    #[must_use]
    pub fn meta(mut self, meta: &str) -> Self {
        self.0.meta = meta.to_owned();
        self
    }

    #[must_use]
    pub fn trailing(mut self, text: &str, tone: wire::RoomTone) -> Self {
        self.0.trailing = text.to_owned();
        self.0.trailing_tone = tone as i32;
        self
    }

    #[must_use]
    pub fn strong_title(mut self) -> Self {
        self.0.title_strong = true;
        self
    }

    #[must_use]
    pub fn trailing_key(mut self, sel: &mut Sel, id: &str, text: &str, handler: Handler) -> Self {
        self.0.trailing = text.to_owned();
        self.0.trailing_tone = wire::RoomTone::Accent as i32;
        self.0.trailing_selector_id = sel.on(id, handler);
        self
    }

    /// A switch at the trailing edge; flipping it is the row's tap.
    #[must_use]
    pub fn toggle(mut self, on: bool) -> Self {
        self.0.toggle = Some(wire::RoomToggle {
            on,
            disclosure: false,
        });
        self
    }

    /// The meta line ends in a run drawn in the app's colour.
    #[must_use]
    pub fn boxed(mut self, hue: &str) -> Self {
        self.0.box_hue = hue.to_owned();
        self
    }

    #[must_use]
    pub fn repeats(mut self) -> Self {
        self.0.repeats = true;
        self
    }

    #[must_use]
    pub fn title_alert(mut self, chars: usize) -> Self {
        self.0.title_alert_chars = u32::try_from(chars).unwrap_or(0);
        self
    }

    #[must_use]
    pub fn meta_person(mut self, run: &str) -> Self {
        self.0.meta_person = run.to_owned();
        self
    }

    #[must_use]
    pub fn meta_accent(mut self, run: &str) -> Self {
        self.0.meta_accent = run.to_owned();
        self
    }

    /// The room is selecting: a round box leads the row, ticked when `selected`.
    #[must_use]
    pub fn picking(mut self, selected: bool) -> Self {
        self.0.picking = true;
        self.0.selected = selected;
        self
    }

    /// The chips follow the meta words on their line.
    #[must_use]
    pub fn chips_inline(mut self) -> Self {
        self.0.chips_inline = true;
        self
    }

    /// A star after the title.
    #[must_use]
    pub fn meta_tone(mut self, tone: wire::RoomTone) -> Self {
        self.0.meta_tone = tone as i32;
        self
    }

    /// A drag to a new place arrives as `field`, naming the row this one now stands before.
    #[must_use]
    pub fn movable(mut self, sel: &mut Sel, id: &str, field: &str) -> Self {
        self.0.move_selector_id = sel.on(id, Handler::Field(field.to_owned()));
        self
    }

    /// A grip leads the row and drags it; a drop arrives as `tag`, naming the row it now stands before.
    #[must_use]
    pub fn grip(mut self, sel: &mut Sel, id: &str, tag: &str) -> Self {
        self.0.move_selector_id = sel.on(id, Handler::Tag(tag.to_owned()));
        self.0.move_grip = true;
        self
    }

    #[must_use]
    pub fn indent(mut self) -> Self {
        self.0.indent = true;
        self
    }

    #[must_use]
    pub fn swipe_before(
        mut self,
        sel: &mut Sel,
        id: &str,
        label: &str,
        icon: &str,
        handler: Handler,
    ) -> Self {
        self.0.swipe_before.push(wire::RoomSwipe {
            selector_id: sel.on(id, handler),
            label: label.to_owned(),
            icon: icon.to_owned(),
        });
        self
    }

    #[must_use]
    pub fn toggle_key(mut self, sel: &mut Sel, id: &str, on: bool, handler: Handler) -> Self {
        self.0.toggle = Some(wire::RoomToggle {
            on,
            disclosure: false,
        });
        self.0.toggle_selector_id = sel.on(id, handler);
        self
    }

    #[must_use]
    pub fn starred(mut self) -> Self {
        self.0.starred = true;
        self
    }

    /// A trailing amount, drawn strong; a plain `trailing` value is drawn as meta.
    #[must_use]
    pub fn amount(mut self, text: &str, tone: wire::RoomTone) -> Self {
        self.0.trailing_figure = true;
        self.trailing(text, tone)
    }

    /// An amount against its plan: "₹9,200 of ₹23,200" over a bar that far along.
    #[must_use]
    pub fn plan(mut self, rest: &str, bar_bp: u32) -> Self {
        self.0.trailing_rest = rest.to_owned();
        self.0.bar_bp = Some(bar_bp);
        self
    }

    #[must_use]
    pub fn chip(mut self, chip: wire::RoomChip) -> Self {
        self.0.chips.push(chip);
        self
    }

    #[must_use]
    pub fn mark(mut self, mark: wire::RoomMark) -> Self {
        self.0.mark = Some(mark);
        self
    }

    #[must_use]
    pub fn a11y(mut self, label: &str) -> Self {
        self.0.a11y_label = label.to_owned();
        self
    }

    /// A chevron at the trailing edge, where the board draws one.
    #[must_use]
    pub fn chevron(mut self) -> Self {
        self.0.chevron = true;
        self
    }

    #[must_use]
    pub fn destructive(mut self) -> Self {
        self.0.destructive = true;
        self
    }

    /// The row adds to the list it closes: its title and mark are drawn in the app's colour.
    #[must_use]
    pub fn add(mut self) -> Self {
        self.0.add = true;
        self
    }

    #[must_use]
    pub fn dimmed(mut self) -> Self {
        self.0.dimmed = true;
        self
    }

    #[must_use]
    pub fn pending(mut self) -> Self {
        self.0.pending = true;
        self
    }

    #[must_use]
    pub fn selected(mut self, on: bool) -> Self {
        self.0.selected = on;
        self
    }

    #[must_use]
    pub fn menu(mut self, menu: wire::RoomMenu) -> Self {
        self.0.menu = Some(menu);
        self
    }

    /// The row's menu behind a trailing "…" key as well as a long-press.
    #[must_use]
    pub fn menu_key(mut self, menu: wire::RoomMenu) -> Self {
        self.0.menu = Some(menu);
        self.0.menu_key = true;
        self
    }

    /// A trailing ✕ that takes the row off its list; `label` is what a screen reader says.
    #[must_use]
    pub fn remove_key(mut self, sel: &mut Sel, id: &str, label: &str, handler: Handler) -> Self {
        self.0.remove_selector_id = sel.on(id, handler);
        self.0.remove_label = label.to_owned();
        self
    }

    /// A trailing Link key that joins the row's item to the page's own; `label` is what a screen
    /// reader says.
    #[must_use]
    pub fn link_key(mut self, sel: &mut Sel, id: &str, label: &str, handler: Handler) -> Self {
        self.0.link_selector_id = sel.on(id, handler);
        self.0.link_label = label.to_owned();
        self
    }

    /// A trailing (i) that opens the row's details; `label` is what a screen reader says.
    #[must_use]
    pub fn info_key(mut self, sel: &mut Sel, id: &str, label: &str, handler: Handler) -> Self {
        self.0.info_selector_id = sel.on(id, handler);
        self.0.info_label = label.to_owned();
        self
    }

    /// The trailing swipe: move to trash with no confirm.
    #[must_use]
    pub fn swipe(mut self, sel: &mut Sel, id: &str, label: &str, handler: Handler) -> Self {
        self.0.swipe = Some(wire::RoomSwipe {
            selector_id: sel.on(id, handler),
            label: label.to_owned(),
            icon: "Trash".to_owned(),
        });
        self
    }

    #[must_use]
    pub fn build(self) -> wire::RoomRow {
        self.0
    }

    #[must_use]
    pub fn into_block(self) -> wire::RoomBlock {
        block(B::Row(Box::new(self.0)))
    }
}

#[must_use]
pub fn fact(label: &str, value: &str, kind: wire::RoomFactKind) -> wire::RoomFact {
    wire::RoomFact {
        label: label.to_owned(),
        value: value.to_owned(),
        kind: kind as i32,
        ..wire::RoomFact::default()
    }
}

/// A quiet line under a fact's value.
#[must_use]
pub fn noted(mut fact: wire::RoomFact, note: &str) -> wire::RoomFact {
    fact.note = note.to_owned();
    fact
}

/// A fact whose value opens (a link, a phone, an address) and copies.
pub fn fact_actions(
    sel: &mut Sel,
    mut fact: wire::RoomFact,
    id: &str,
    open: Option<Handler>,
    copy: Option<Handler>,
) -> wire::RoomFact {
    if let Some(open) = open {
        fact.open_selector_id = sel.on(format!("{id}/open"), open);
    }
    if let Some(copy) = copy {
        fact.copy_selector_id = sel.on(format!("{id}/copy"), copy);
    }
    fact
}

#[must_use]
pub fn fact_keys(
    mut fact: wire::RoomFact,
    keys: Vec<wire::RoomAction>,
    menu: Option<wire::RoomMenu>,
) -> wire::RoomFact {
    fact.keys = keys;
    fact.menu = menu;
    fact
}

/// A masked value: `value` stays empty until the member reveals it.
pub fn sealed_fact(sel: &mut Sel, label: &str, id: &str, reveal: Handler) -> wire::RoomFact {
    wire::RoomFact {
        label: label.to_owned(),
        kind: wire::RoomFactKind::Secret as i32,
        sealed: true,
        reveal_selector_id: sel.on(format!("{id}/reveal"), reveal),
        ..wire::RoomFact::default()
    }
}

#[must_use]
pub fn facts(facts: Vec<wire::RoomFact>) -> wire::RoomBlock {
    block(B::Facts(wire::RoomFacts {
        facts,
        ..wire::RoomFacts::default()
    }))
}

/// A card of attributes, one line each: the label leading, the value trailing.
#[must_use]
pub fn inline_facts(facts: Vec<wire::RoomFact>) -> wire::RoomBlock {
    block(B::Facts(wire::RoomFacts {
        facts,
        inline: true,
        ..wire::RoomFacts::default()
    }))
}

#[must_use]
pub fn option(id: &str, label: &str, selected: bool) -> wire::RoomOption {
    wire::RoomOption {
        id: id.to_owned(),
        label: label.to_owned(),
        selected,
        ..Default::default()
    }
}

/// A choice whose change is the room's `tag`.
pub fn choice(
    sel: &mut Sel,
    id: &str,
    label: &str,
    style: wire::RoomChoiceStyle,
    multiple: bool,
    options: Vec<wire::RoomOption>,
    tag: &str,
) -> wire::RoomChoice {
    wire::RoomChoice {
        selector_id: sel.on(id, Handler::Tag(tag.to_owned())),
        label: label.to_owned(),
        style: style as i32,
        multiple,
        options,
        mark: None,
        carded: false,
        tinted: false,
        label_hidden: false,
    }
}

#[must_use]
pub fn choice_block(choice: wire::RoomChoice) -> wire::RoomBlock {
    block(B::Choice(choice))
}

#[must_use]
pub fn figure(label: &str, value: &str, caption: &str, tone: wire::RoomTone) -> wire::RoomBlock {
    block(B::Figure(wire::RoomFigure {
        label: label.to_owned(),
        value: value.to_owned(),
        caption: caption.to_owned(),
        tone: tone as i32,
        selector_id: String::new(),
        ..Default::default()
    }))
}

/// One part of a figure's value; a unit part is drawn smaller and in meta.
#[must_use]
pub fn figure_part(text: &str, unit: bool) -> wire::RoomFigurePart {
    wire::RoomFigurePart {
        text: text.to_owned(),
        unit,
    }
}

/// A finished quantity as parts: every word with a digit is a number, the rest are its units ("7 h 12 min").
#[must_use]
pub fn figure_parts_of(text: &str) -> Vec<wire::RoomFigurePart> {
    text.split_whitespace()
        .map(|word| figure_part(word, !word.chars().any(|c| c.is_ascii_digit())))
        .collect()
}

/// A figure as it stands, for a room that fills its plan bar and columns (Money's month).
#[must_use]
pub fn figure_block(figure: wire::RoomFigure) -> wire::RoomBlock {
    block(B::Figure(figure))
}

#[must_use]
pub fn prose(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        spans: Vec::new(),
        rich: Vec::new(),
        ..Default::default()
    }))
}

/// What Locker just made, large in a card of its own.
#[must_use]
pub fn made(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        centred: true,
        carded: true,
        strong: true,
        ..Default::default()
    }))
}

#[must_use]
pub fn placeholder_card(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        carded: true,
        ..Default::default()
    }))
}

#[must_use]
pub fn legend(glyph: &str, text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        quiet: true,
        lead: glyph.to_owned(),
        ..Default::default()
    }))
}

#[must_use]
pub fn strong(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        strong: true,
        ..Default::default()
    }))
}

#[must_use]
pub fn quiet(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        quiet: true,
        ..Default::default()
    }))
}

/// The small quiet note under a section's heading.
#[must_use]
pub fn footnote(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        quiet: true,
        small: true,
        ..Default::default()
    }))
}

#[must_use]
pub fn footer(text: &str) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        centred: true,
        ..Default::default()
    }))
}

/// Prose read as Markdown: `text` is the source, `rich` its lines.
#[must_use]
pub fn rich_prose(text: &str, rich: Vec<wire::RoomRichLine>) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        spans: Vec::new(),
        rich,
        ..Default::default()
    }))
}

/// Formatted lines in a note's small size and ink (what the marks in a version mean).
#[must_use]
pub fn small_rich_prose(rich: Vec<wire::RoomRichLine>) -> wire::RoomBlock {
    block(B::Prose(wire::RoomProse {
        rich,
        small: true,
        ..Default::default()
    }))
}

/// A card of prose led by a mark, with the first run of `bold` in the text drawn bold (Health's Highlights).
#[must_use]
pub fn marked_prose(text: &str, bold: &str, mark: wire::RoomMark) -> wire::RoomBlock {
    let span = |text: &str, bold: bool| wire::RoomRichSpan {
        kind: wire::RoomRichSpanKind::Text as i32,
        text: text.to_owned(),
        bold,
        ..Default::default()
    };
    let spans = match text.find(bold).filter(|_| !bold.is_empty()) {
        Some(at) => [
            (&text[..at], false),
            (bold, true),
            (&text[at + bold.len()..], false),
        ]
        .into_iter()
        .filter(|(part, _)| !part.is_empty())
        .map(|(part, strong)| span(part, strong))
        .collect(),
        None => vec![span(text, false)],
    };
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        rich: vec![wire::RoomRichLine {
            kind: wire::RoomRichLineKind::Paragraph as i32,
            spans,
            ..Default::default()
        }],
        mark: Some(mark),
        ..Default::default()
    }))
}

/// Prose with link ranges (in chars), each a selector.
pub fn prose_with_links(
    sel: &mut Sel,
    text: &str,
    links: Vec<(u32, u32, &str, Handler)>,
) -> wire::RoomBlock {
    let spans = links
        .into_iter()
        .map(|(start, end, id, handler)| wire::RoomLinkSpan {
            start,
            end,
            selector_id: sel.on(id, handler),
        })
        .collect();
    block(B::Prose(wire::RoomProse {
        text: text.to_owned(),
        spans,
        rich: Vec::new(),
        ..Default::default()
    }))
}

pub fn media(
    sel: &mut Sel,
    id: &str,
    kind: wire::RoomMediaKind,
    thumb: wire::RoomThumb,
    handler: Handler,
) -> wire::RoomMedia {
    wire::RoomMedia {
        selector_id: sel.on(id, handler),
        kind: kind as i32,
        thumb: Some(thumb),
        ..wire::RoomMedia::default()
    }
}

#[must_use]
pub fn media_block(media: wire::RoomMedia) -> wire::RoomBlock {
    block(B::Media(media))
}

#[must_use]
pub fn progress(
    label: &str,
    done: u64,
    total: u64,
    count_label: &str,
    cancel: Option<wire::RoomAction>,
) -> wire::RoomBlock {
    block(B::Progress(wire::RoomProgress {
        label: label.to_owned(),
        done,
        total,
        count_label: count_label.to_owned(),
        cancel,
        courtyard: false,
    }))
}

#[must_use]
pub fn empty_or(
    glyph: wire::RoomGlyph,
    sentence: &str,
    action: Option<wire::RoomAction>,
    also: Option<wire::RoomAction>,
) -> wire::RoomBlock {
    block(B::Empty(wire::RoomEmpty {
        glyph: Some(glyph),
        title: sentence.to_owned(),
        body: String::new(),
        action,
        also,
    }))
}

#[must_use]
pub fn empty(
    glyph: wire::RoomGlyph,
    sentence: &str,
    action: Option<wire::RoomAction>,
) -> wire::RoomBlock {
    empty_or(glyph, sentence, action, None)
}

#[must_use]
pub fn no_match(hue: &str, term: &str) -> wire::RoomBlock {
    let body = crate::strings::fill(
        &crate::strings::shared::no_match_body(EN),
        &[("term", term)],
    );
    explained(
        glyph("Search", hue),
        &crate::strings::shared::no_match_title(EN),
        &body,
        None,
    )
}

#[must_use]
pub fn explained(
    glyph: wire::RoomGlyph,
    title: &str,
    body: &str,
    action: Option<wire::RoomAction>,
) -> wire::RoomBlock {
    block(B::Empty(wire::RoomEmpty {
        glyph: Some(glyph),
        title: title.to_owned(),
        body: body.to_owned(),
        action,
        also: None,
    }))
}

#[must_use]
pub fn wall(
    title: &str,
    body: &str,
    note: &str,
    unlock: wire::RoomAction,
    failure: &str,
) -> wire::RoomBlock {
    block(B::Wall(wire::RoomWall {
        title: title.to_owned(),
        body: body.to_owned(),
        note: note.to_owned(),
        unlock: Some(unlock),
        failure: failure.to_owned(),
        ask_now: false,
    }))
}

pub fn tile(
    sel: &mut Sel,
    id: &str,
    label: &str,
    subtitle: &str,
    glyph: wire::RoomGlyph,
    handler: Handler,
) -> wire::RoomTile {
    wire::RoomTile {
        selector_id: sel.on(id, handler),
        label: label.to_owned(),
        subtitle: subtitle.to_owned(),
        glyph: Some(glyph),
    }
}

#[must_use]
pub fn tiles(tiles: Vec<wire::RoomTile>) -> wire::RoomBlock {
    block(B::Tiles(wire::RoomTiles {
        tiles,
        compact: false,
    }))
}

/// Tiles drawn compact, two to a row.
#[must_use]
pub fn compact_tiles(tiles: Vec<wire::RoomTile>) -> wire::RoomBlock {
    block(B::Tiles(wire::RoomTiles {
        tiles,
        compact: true,
    }))
}

/// Glyph keys on one bar, evenly spaced (the inline add row's, docked on the keyboard).
#[must_use]
pub fn toolbar(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        toolbar: true,
        ..wire::RoomActions::default()
    }))
}

/// White keys of equal width in one row, each with its glyph, stacked at the largest text.
#[must_use]
pub fn key_row(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        keys: true,
        ..wire::RoomActions::default()
    }))
}

/// Round glyph buttons with the label beneath; the `primary` one is filled.
#[must_use]
pub fn round_actions(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        round: true,
        ..wire::RoomActions::default()
    }))
}

#[must_use]
pub fn round_picks(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        round: true,
        picks: true,
        ..wire::RoomActions::default()
    }))
}

#[must_use]
pub fn intro(
    title: &str,
    body: &str,
    points: Vec<wire::RoomIntroPoint>,
    primary: wire::RoomAction,
    secondary: Option<wire::RoomAction>,
) -> wire::RoomBlock {
    block(B::Intro(wire::RoomIntro {
        title: title.to_owned(),
        body: body.to_owned(),
        points,
        primary: Some(primary),
        secondary,
    }))
}

/// Health's metric cards: wide cards, then small tiles two to a row.
#[must_use]
pub fn health_metrics(metrics: Vec<wire::RoomHealthMetric>) -> wire::RoomBlock {
    block(B::HealthMetrics(wire::RoomHealthMetrics { metrics }))
}

/// An item's tags as chips, then the dashed add chip.
#[must_use]
pub fn tags(
    sel: &mut Sel,
    id: &str,
    chips: Vec<wire::RoomChip>,
    add: Option<wire::RoomAction>,
    a11y_label: &str,
) -> wire::RoomBlock {
    block(B::Tags(wire::RoomTags {
        selector_id: sel.anchor(id),
        chips,
        add,
        a11y_label: a11y_label.to_owned(),
        input: None,
        close_selector_id: String::new(),
    }))
}

/// An item's tags with the inline field open where the add chip was.
#[must_use]
pub fn tags_open(
    sel: &mut Sel,
    id: &str,
    chips: Vec<wire::RoomChip>,
    input: wire::RoomField,
    close_selector_id: &str,
    a11y_label: &str,
) -> wire::RoomBlock {
    block(B::Tags(wire::RoomTags {
        selector_id: sel.anchor(id),
        chips,
        add: None,
        a11y_label: a11y_label.to_owned(),
        input: Some(Box::new(input)),
        close_selector_id: close_selector_id.to_owned(),
    }))
}

/// A page's closing verbs as outline pills side by side.
#[must_use]
pub fn action_pills(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        ..wire::RoomActions::default()
    }))
}

/// Things to pick from, as round chips that wrap; the chosen one is `primary`.
pub fn pick_pills(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        wrap: true,
        ..wire::RoomActions::default()
    }))
}

/// A page's closing verbs as full-width outline pills, one to a line (a transaction's Set a category … Move to trash).
#[must_use]
pub fn action_stack(actions: Vec<wire::RoomAction>) -> wire::RoomBlock {
    block(B::Actions(wire::RoomActions {
        actions,
        stacked: true,
        ..wire::RoomActions::default()
    }))
}

/// Documents as cards, three to a row (Docs' Recents).
#[must_use]
pub fn doc_cards(cards: Vec<wire::RoomDocCard>) -> wire::RoomBlock {
    block(B::DocCards(wire::RoomDocCards { cards }))
}

/// A strip of photo shelf cards (Collections).
#[must_use]
pub fn photo_shelves(shelves: Vec<wire::RoomPhotoShelf>) -> wire::RoomBlock {
    block(B::PhotoShelves(wire::RoomPhotoShelves {
        shelves,
        ..Default::default()
    }))
}

/// Home's widgets, folded: the widgets in board order and the rows they pack into.
#[must_use]
pub fn widgets(widgets: wire::RoomWidgets) -> wire::RoomBlock {
    block(B::Widgets(widgets))
}

#[must_use]
pub fn trash(rows: Vec<wire::RoomTrashRow>, empty_trash: wire::RoomAction) -> wire::RoomTrash {
    wire::RoomTrash {
        rows,
        empty_trash: Some(wire::RoomAction {
            link: true,
            ..empty_trash
        }),
        ..Default::default()
    }
}

#[must_use]
pub fn trash_block(trash: wire::RoomTrash) -> wire::RoomBlock {
    block(B::Trash(trash))
}

/// What a confirm block says and does.
pub struct Confirm<'a> {
    pub class: wire::RoomConfirmClass,
    pub title: &'a str,
    pub body: &'a str,
    pub warning: &'a str,
    pub confirm_label: &'a str,
    pub confirm: Handler,
    pub cancel_label: &'a str,
    pub cancel: Handler,
}

/// The outlined or owner confirm. `confirm` runs on the confirm key, `cancel` on Cancel.
pub fn confirm(sel: &mut Sel, spec: Confirm<'_>) -> wire::RoomBlock {
    block(B::Confirm(wire::RoomConfirm {
        class: spec.class as i32,
        title: spec.title.to_owned(),
        body: spec.body.to_owned(),
        warning: spec.warning.to_owned(),
        confirm_label: spec.confirm_label.to_owned(),
        confirm_selector_id: sel.on("confirm/yes", spec.confirm),
        cancel_label: spec.cancel_label.to_owned(),
        cancel_selector_id: sel.on("confirm/no", spec.cancel),
    }))
}

#[must_use]
pub fn attachments(items: Vec<wire::RoomRow>, add: Option<wire::RoomMenu>) -> wire::RoomBlock {
    block(B::Attachments(wire::RoomAttachments {
        heading: shared::footer_attachments(EN),
        items,
        add,
    }))
}

#[must_use]
pub fn says_field(
    sel: &mut Sel,
    id: &str,
    label: &str,
    stated: &str,
    mine: &str,
    take: Handler,
) -> wire::RoomSaysField {
    wire::RoomSaysField {
        label: label.to_owned(),
        stated: stated.to_owned(),
        mine: mine.to_owned(),
        take_selector_id: sel.on(id, take),
    }
}

#[must_use]
pub fn says(
    source: wire::RoomSaysSource,
    heading: &str,
    fields: Vec<wire::RoomSaysField>,
    take_label: &str,
) -> wire::RoomBlock {
    block(B::Says(wire::RoomSays {
        source: source as i32,
        heading: heading.to_owned(),
        fields,
        take_label: take_label.to_owned(),
    }))
}

pub fn earlier_versions(sel: &mut Sel, count: u32, open: Handler) -> wire::RoomBlock {
    block(B::EarlierVersions(wire::RoomEarlierVersions {
        summary: shared::versions_title(crate::strings::Locale::En),
        count,
        selector_id: sel.on("earlier", open),
    }))
}

pub fn origin(sel: &mut Sel, line: &str, open: Option<Handler>) -> wire::RoomBlock {
    block(B::Origin(wire::RoomOrigin {
        line: line.to_owned(),
        selector_id: open
            .map(|handler| sel.on("origin", handler))
            .unwrap_or_default(),
    }))
}

/// The four canvases: a block that owns the room's scrolling area. Its own selector is claimed
/// here and its events are the room's `Tag` for it.
pub fn canvas(sel: &mut Sel, id: &str, tag: &str) -> String {
    sel.on(id, Handler::Tag(tag.to_owned()))
}

#[must_use]
pub fn calendar_grid(grid: wire::RoomCalendarGrid) -> wire::RoomBlock {
    block(B::CalendarGrid(grid))
}

#[must_use]
pub fn photo_grid(grid: wire::RoomPhotoGrid) -> wire::RoomBlock {
    block(B::PhotoGrid(Box::new(grid)))
}

#[must_use]
pub fn photo_crop(crop: wire::RoomPhotoCrop) -> wire::RoomBlock {
    block(B::PhotoCrop(Box::new(crop)))
}

#[must_use]
pub fn photo_circle(circle: wire::RoomPhotoCircle) -> wire::RoomBlock {
    block(B::PhotoCircle(circle))
}

#[must_use]
pub fn note_editor(editor: wire::RoomNoteEditor) -> wire::RoomBlock {
    block(B::NoteEditor(Box::new(editor)))
}

#[must_use]
pub fn chart(chart: wire::RoomChart) -> wire::RoomBlock {
    block(B::Chart(chart))
}

#[must_use]
pub fn month(month: wire::RoomMonth) -> wire::RoomBlock {
    block(B::Month(month))
}

#[must_use]
pub fn sets(sets: wire::RoomSets) -> wire::RoomBlock {
    block(B::Sets(sets))
}
