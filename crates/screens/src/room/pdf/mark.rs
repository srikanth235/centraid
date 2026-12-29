//! Marks on the pages of one PDF: highlights, pen lines, words and signatures. The phone draws
//! them over the page and reports touches in the page's own units.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_vault::pdf::{
    Change, Colour, Drawing, MAX_POINTS, PageSize, Point, Rect, SIGNATURE_INK, WASH, can_write,
    line_width, signature_width,
};

use super::super::blocks;
use super::super::form;
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Handler, Sel};
use super::super::ui::Ui;
use super::{Open, name_of, rgb, shut_page, signature, thin, words};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const WASHES: [Colour; 4] = [Colour::Yellow, Colour::Green, Colour::Pink, Colour::Blue];
const INKS: [Colour; 4] = [Colour::Black, Colour::Blue, Colour::Red, Colour::Green];
/// The page width these sizes are for; a page of another size scales them.
const PAGE: f64 = 595.0;
const PEN: f64 = 2.5;
const TEXT: f64 = 14.0;
const TEXT_SIZES: [f64; 2] = [6.0, 96.0];
const LEADING: f64 = 1.15;
const MAX_WORDS: usize = 500;
const NAMED_WORDS: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Highlight,
    Pen,
    Text,
    Sign,
}

#[derive(Clone)]
enum Kind {
    Highlight { washes: Vec<Rect>, words: String },
    Pen { stroke: Vec<Point>, width: f64 },
    Text { words: String, size: f64 },
    Signature { drawing: Arc<Drawing> },
}

#[derive(Clone)]
struct Mark {
    key: u32,
    page: u32,
    colour: Colour,
    rect: Rect,
    kind: Kind,
}

struct Typing {
    key: u32,
    /// The words were not there before, so nothing typed leaves nothing to undo.
    new: bool,
}

pub(super) struct Marks {
    id: String,
    sign: bool,
    open: Option<Open>,
    tool: Tool,
    colours: [Colour; 3],
    marks: Vec<Arc<Mark>>,
    past: Vec<Vec<Arc<Mark>>>,
    picked: Option<u32>,
    typing: Option<Typing>,
    /// The mark the last keys moved: a run of them is one Undo.
    nudged: Option<u32>,
    page: u32,
    next: u32,
    asked: Option<Point>,
}

fn name(colour: Colour) -> (&'static str, String) {
    match colour {
        Colour::Yellow => ("yellow", words::yellow(EN)),
        Colour::Green => ("green", words::green(EN)),
        Colour::Pink => ("pink", words::pink(EN)),
        Colour::Blue => ("blue", words::blue(EN)),
        Colour::Red => ("red", words::red(EN)),
        Colour::Black => ("black", words::black(EN)),
    }
}

/// A highlight's colour as it looks on white paper.
fn on_paper(colour: Colour) -> u32 {
    rgb(colour.wash().map(|part| {
        let light = 255.0 - f64::from(part);
        (255.0 - light * WASH).round() as u8
    }))
}

fn field(key: u32) -> String {
    format!("words/{key}")
}

fn around(rects: impl IntoIterator<Item = Rect>) -> Rect {
    let [mut l, mut t, mut r, mut b] = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for [x, y, w, h] in rects {
        l = l.min(x);
        t = t.min(y);
        r = r.max(x + w);
        b = b.max(y + h);
    }
    [l, t, r - l, b - t]
}

/// The part of `rect` that is on the page.
fn inside([x, y, w, h]: Rect, page: &PageSize) -> Option<Rect> {
    if ![x, y, w, h].iter().all(|side| side.is_finite()) {
        return None;
    }
    let l = x.clamp(0.0, page.width);
    let t = y.clamp(0.0, page.height);
    let r = (x + w).clamp(0.0, page.width);
    let b = (y + h).clamp(0.0, page.height);
    (r - l > 0.5 && b - t > 0.5).then_some([l, t, r - l, b - t])
}

/// Moved so that all of it is on the page, which it fits in.
fn kept_on([x, y, w, h]: Rect, page: &PageSize) -> Rect {
    let w = w.min(page.width);
    let h = h.min(page.height);
    [
        x.clamp(0.0, page.width - w),
        y.clamp(0.0, page.height - h),
        w,
        h,
    ]
}

fn wrapped(words: &str, size: f64, room: f64) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in words.lines() {
        let mut now = String::new();
        for word in line.split(' ') {
            let longer = if now.is_empty() {
                word.to_owned()
            } else {
                format!("{now} {word}")
            };
            if now.is_empty() || line_width(&longer, size) <= room {
                now = longer;
            } else {
                lines.push(std::mem::replace(&mut now, word.to_owned()));
            }
            while line_width(&now, size) > room && now.chars().nth(1).is_some() {
                let mut fits = 0;
                for (at, letter) in now.char_indices() {
                    let end = at + letter.len_utf8();
                    if at > 0 && line_width(&now[..end], size) > room {
                        break;
                    }
                    fits = end;
                }
                let rest = now.split_off(fits);
                lines.push(std::mem::replace(&mut now, rest));
            }
        }
        lines.push(now);
    }
    lines.join("\n")
}

/// Words broken into the lines they take from `at` to the page's edge, and the box around them.
fn laid(words: &str, size: f64, [x, y]: Point, page: &PageSize) -> (String, Rect) {
    let edge = size * 0.3;
    let room = (page.width - x - edge)
        .max(size * 8.0)
        .min(page.width - edge);
    let lines = wrapped(words, size, room - 3.0);
    let wide = lines
        .split('\n')
        .map(|line| line_width(line, size))
        .fold(size, f64::max)
        + 3.0;
    let tall = lines.split('\n').count() as f64 * size * LEADING + edge;
    (lines, kept_on([x, y, wide, tall], page))
}

impl Mark {
    fn moves(&self) -> bool {
        matches!(self.kind, Kind::Text { .. } | Kind::Signature { .. })
    }

    fn label(&self) -> String {
        let (_, colour) = name(self.colour);
        let short = |words: &str| {
            let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
            match words.char_indices().nth(NAMED_WORDS) {
                Some((end, _)) => format!("{}…", words[..end].trim_end()),
                None => words,
            }
        };
        match &self.kind {
            Kind::Highlight { words: under, .. } => {
                let under = short(under);
                if under.is_empty() {
                    fill(&words::mark_highlight_bare(EN), &[("colour", &colour)])
                } else {
                    fill(
                        &words::mark_highlight(EN),
                        &[("colour", &colour), ("words", &under)],
                    )
                }
            }
            Kind::Pen { .. } => fill(&words::mark_pen(EN), &[("colour", &colour)]),
            Kind::Text { words: typed, .. } => {
                let typed = short(typed);
                if typed.is_empty() {
                    words::mark_text_empty(EN)
                } else {
                    fill(&words::mark_text(EN), &[("words", &typed)])
                }
            }
            Kind::Signature { .. } => words::mark_signature(EN),
        }
    }

    /// Put in `to`, which keeps the shape it had: a wider box is larger words or a larger drawing.
    fn put(&mut self, to: Rect, page: &PageSize) {
        let [x, y, w, _] = to;
        if ![x, y, w].iter().all(|side| side.is_finite()) || w <= 0.0 {
            return;
        }
        let [_, _, was_wide, was_tall] = self.rect;
        match &mut self.kind {
            Kind::Text { words, size } => {
                let scale = w / was_wide;
                if (scale - 1.0).abs() > 0.01 {
                    let unit = scale_of(page);
                    *size = (*size * scale).clamp(TEXT_SIZES[0] * unit, TEXT_SIZES[1] * unit);
                }
                self.rect = laid(words, *size, [x, y], page).1;
            }
            Kind::Signature { .. } => {
                let shape = was_wide / was_tall;
                let wide = w
                    .max(24.0 * scale_of(page))
                    .min(page.width)
                    .min(page.height * shape);
                self.rect = kept_on([x, y, wide, wide / shape], page);
            }
            Kind::Highlight { .. } | Kind::Pen { .. } => {}
        }
    }

    fn changes(&self, page: &PageSize, changes: &mut Vec<Change>) {
        match &self.kind {
            Kind::Highlight { washes, .. } => {
                changes.extend(washes.iter().map(|&rect| Change::Highlight {
                    page: self.page,
                    rect,
                    colour: self.colour,
                }));
            }
            Kind::Pen { stroke, width } => {
                if let Some(Change::Pen {
                    page,
                    strokes,
                    width: same,
                    colour,
                }) = changes.last_mut()
                    && (*page, *same, *colour) == (self.page, *width, self.colour)
                    && strokes.iter().map(Vec::len).sum::<usize>() + stroke.len() <= MAX_POINTS
                {
                    strokes.push(stroke.clone());
                    return;
                }
                changes.push(Change::Pen {
                    page: self.page,
                    strokes: vec![stroke.clone()],
                    width: *width,
                    colour: self.colour,
                });
            }
            Kind::Text { words, size } => {
                let (text, rect) = laid(words, *size, [self.rect[0], self.rect[1]], page);
                changes.push(Change::Text {
                    page: self.page,
                    rect,
                    text,
                    size: *size,
                    colour: self.colour,
                });
            }
            Kind::Signature { drawing } => changes.push(Change::Signature {
                page: self.page,
                rect: self.rect,
                drawing: Drawing::clone(drawing),
            }),
        }
    }
}

fn scale_of(page: &PageSize) -> f64 {
    page.width.min(page.height) / PAGE
}

fn ink_of(rgb_of: u32, cover_milli: u32, width: f64) -> wire::RoomPdfInk {
    wire::RoomPdfInk {
        rgb: rgb_of,
        cover_milli,
        width,
    }
}

fn wash_of(colour: Colour) -> wire::RoomPdfInk {
    ink_of(rgb(colour.wash()), (WASH * 1000.0) as u32, 0.0)
}

impl Marks {
    pub(super) fn new(id: String, sign: bool) -> Self {
        Self {
            id,
            sign,
            open: None,
            tool: if sign { Tool::Sign } else { Tool::Highlight },
            colours: [Colour::Yellow, Colour::Red, Colour::Black],
            marks: Vec::new(),
            past: Vec::new(),
            picked: None,
            typing: None,
            nudged: None,
            page: 1,
            next: 1,
            asked: None,
        }
    }

    fn size(&self, page: u32) -> Option<PageSize> {
        self.open
            .as_ref()?
            .form
            .pages
            .get(page.checked_sub(1)? as usize)
            .copied()
    }

    fn pages(&self) -> u32 {
        self.open.as_ref().map_or(0, |open| {
            u32::try_from(open.form.pages.len()).unwrap_or(u32::MAX)
        })
    }

    fn mark(&self, key: u32) -> Option<&Arc<Mark>> {
        self.marks.iter().find(|mark| mark.key == key)
    }

    fn palette(&self) -> Option<(usize, [Colour; 4], String)> {
        match self.tool {
            Tool::Highlight => Some((0, WASHES, words::colour_highlight(EN))),
            Tool::Pen => Some((1, INKS, words::colour_pen(EN))),
            Tool::Text => Some((2, INKS, words::colour_text(EN))),
            Tool::Sign => None,
        }
    }

    fn remember(&mut self) {
        self.past.push(self.marks.clone());
        self.nudged = None;
    }

    fn add(&mut self, page: u32, colour: Colour, rect: Rect, kind: Kind) -> u32 {
        self.remember();
        let key = self.next;
        self.next += 1;
        self.marks.push(Arc::new(Mark {
            key,
            page,
            colour,
            rect,
            kind,
        }));
        key
    }

    fn edit(&mut self, key: u32, change: impl FnOnce(&mut Mark)) {
        if let Some(mark) = self.marks.iter_mut().find(|mark| mark.key == key) {
            change(Arc::make_mut(mark));
        }
    }

    fn undo(&mut self) {
        if let Some(before) = self.past.pop() {
            self.marks = before;
        }
        self.typing = None;
        self.nudged = None;
        if self.picked.is_some_and(|key| self.mark(key).is_none()) {
            self.picked = None;
        }
    }

    /// Closes the words being typed; words left empty were never there.
    fn stop_typing(&mut self) -> bool {
        let Some(typing) = self.typing.take() else {
            return false;
        };
        let empty = self.mark(typing.key).is_some_and(
            |mark| matches!(&mark.kind, Kind::Text { words, .. } if words.trim().is_empty()),
        );
        if empty {
            self.marks.retain(|mark| mark.key != typing.key);
            self.picked = None;
            if typing.new {
                self.past.pop();
            }
        }
        true
    }

    fn type_into(&mut self, ui: &mut Ui, key: u32, new: bool) {
        let words = match self.mark(key).map(|mark| &mark.kind) {
            Some(Kind::Text { words, .. }) => words.clone(),
            _ => return,
        };
        ui.fields.reset(&field(key), words);
        self.picked = Some(key);
        self.typing = Some(Typing { key, new });
    }

    fn typed(&mut self, ui: &Ui, key: u32) {
        let Some(page) = self.mark(key).and_then(|mark| self.size(mark.page)) else {
            return;
        };
        let typed = ui.fields.value(&field(key)).unwrap_or_default().to_owned();
        self.edit(key, |mark| {
            if let Kind::Text { words, size } = &mut mark.kind {
                let [x, y, ..] = mark.rect;
                mark.rect = laid(&typed, *size, [x, y], &page).1;
                *words = typed;
            }
        });
    }

    fn draw(&mut self, drawn: &wire::RoomPdfDrawn) {
        self.stop_typing();
        self.picked = None;
        let Some(page) = self.size(drawn.page) else {
            return;
        };
        match self.tool {
            Tool::Highlight => {
                let washes: Vec<Rect> = drawn
                    .washes
                    .iter()
                    .filter_map(|wash| inside([wash.x, wash.y, wash.w, wash.h], &page))
                    .collect();
                if !washes.is_empty() {
                    let kind = Kind::Highlight {
                        words: drawn.words.clone(),
                        washes: washes.clone(),
                    };
                    self.add(drawn.page, self.colours[0], around(washes), kind);
                }
            }
            Tool::Pen => {
                let width = PEN * scale_of(&page);
                let half = width / 2.0;
                let stroke: Vec<Point> = drawn
                    .stroke
                    .iter()
                    .flat_map(|stroke| &stroke.points)
                    .filter(|point| point.x.is_finite() && point.y.is_finite())
                    .map(|point| {
                        [
                            point.x.clamp(half, page.width - half),
                            point.y.clamp(half, page.height - half),
                        ]
                    })
                    .collect();
                if stroke.len() < 2 {
                    return;
                }
                let stroke = thin(&[stroke], MAX_POINTS).remove(0);
                let rect = around(
                    stroke
                        .iter()
                        .map(|&[x, y]| [x - half, y - half, width, width]),
                );
                self.add(
                    drawn.page,
                    self.colours[1],
                    rect,
                    Kind::Pen { stroke, width },
                );
            }
            Tool::Text | Tool::Sign => {}
        }
    }

    fn tap(&mut self, ui: &mut Ui, at: Point) -> Outcome {
        if self.stop_typing() || self.picked.take().is_some() {
            return Outcome::default();
        }
        let Some(page) = self.size(self.page) else {
            return Outcome::default();
        };
        if !at.iter().all(|side| side.is_finite()) {
            return Outcome::default();
        }
        match self.tool {
            Tool::Text => {
                let size = TEXT * scale_of(&page);
                let (_, rect) = laid("", size, [at[0], at[1] - size * 0.7], &page);
                let kind = Kind::Text {
                    words: String::new(),
                    size,
                };
                let key = self.add(self.page, self.colours[2], rect, kind);
                self.type_into(ui, key, true);
                Outcome::default()
            }
            Tool::Sign => self.ask_signature(Some(at)),
            Tool::Highlight | Tool::Pen => Outcome::default(),
        }
    }

    fn ask_signature(&mut self, at: Option<Point>) -> Outcome {
        self.asked = at;
        Outcome::push(&super::route(&self.id, "signature"))
    }

    fn sign(&mut self, drawing: &Drawing) {
        let Some(page) = self.size(self.page) else {
            return;
        };
        let (drawing, shape) = signature::cut(drawing);
        let wide = (page.width * 0.4).min(page.height * 0.12 * shape);
        let tall = wide / shape;
        let [x, y] = self
            .asked
            .take()
            .unwrap_or([page.width / 2.0, page.height * 0.8]);
        let rect = kept_on([x - wide / 2.0, y - tall / 2.0, wide, tall], &page);
        let kind = Kind::Signature {
            drawing: Arc::new(drawing),
        };
        self.tool = Tool::Sign;
        self.picked = Some(self.add(self.page, Colour::Blue, rect, kind));
    }

    fn nudge(&mut self, key: u32, way: &str) {
        let Some(mark) = self.mark(key).filter(|mark| mark.moves()).cloned() else {
            return;
        };
        let Some(page) = self.size(mark.page) else {
            return;
        };
        if self.nudged != Some(key) {
            self.remember();
        }
        let step = page.width.min(page.height) / 40.0;
        let [x, y, w, h] = mark.rect;
        let to = match way {
            "left" => [x - step, y, w, h],
            "right" => [x + step, y, w, h],
            "up" => [x, y - step, w, h],
            "down" => [x, y + step, w, h],
            "smaller" => [x, y, w / 1.15, h / 1.15],
            _ => [x, y, w * 1.15, h * 1.15],
        };
        self.edit(key, |mark| mark.put(to, &page));
        self.picked = Some(key);
        self.nudged = Some(key);
    }

    fn recolour(&mut self, id: &str) {
        let Some((slot, palette, _)) = self.palette() else {
            return;
        };
        let Some(colour) = palette.into_iter().find(|&colour| name(colour).0 == id) else {
            return;
        };
        self.colours[slot] = colour;
        let same = |mark: &Mark| {
            matches!(
                (&mark.kind, slot),
                (Kind::Highlight { .. }, 0) | (Kind::Pen { .. }, 1) | (Kind::Text { .. }, 2)
            )
        };
        if let Some(key) = self.picked
            && self
                .mark(key)
                .is_some_and(|mark| same(mark) && mark.colour != colour)
        {
            if self.typing.is_none() {
                self.remember();
            }
            self.edit(key, |mark| mark.colour = colour);
        }
    }

    fn save(&mut self, e: &Event<'_>) -> Outcome {
        self.stop_typing();
        let unwritable = self
            .marks
            .iter()
            .find(|mark| matches!(&mark.kind, Kind::Text { words, .. } if !can_write(words)));
        if let Some(mark) = unwritable {
            self.page = mark.page;
            self.picked = Some(mark.key);
            return Outcome::refuse(&words::letters_only(EN));
        }
        let mut changes = Vec::new();
        for mark in &self.marks {
            if let Some(page) = self.size(mark.page) {
                mark.changes(&page, &mut changes);
            }
        }
        match &self.open {
            Some(open) => super::save(e, open, changes),
            None => Outcome::default(),
        }
    }

    fn drawn(&self, b: &mut Build<'_>, mark: &Mark, page: &PageSize) -> wire::RoomPdfMark {
        let key = mark.key;
        let label = mark.label();
        let typing = self.typing.as_ref().is_some_and(|typing| typing.key == key);
        let mut moves = Vec::new();
        let mut move_selector_id = String::new();
        if mark.moves() && !typing {
            move_selector_id = b.sel.on(
                format!("mark/{key}/move"),
                Handler::Tag(format!("moved:{key}")),
            );
            moves = WAYS
                .iter()
                .map(|(way, _, label)| {
                    blocks::action(
                        &mut b.sel,
                        &format!("mark/{key}/{way}"),
                        &label(EN),
                        "",
                        Handler::Tag(format!("nudge:{key}:{way}")),
                    )
                })
                .collect();
        }
        let mut drawn = wire::RoomPdfMark {
            selector_id: b
                .sel
                .on(format!("mark/{key}"), Handler::Tag(format!("mark:{key}"))),
            r#box: Some(super::rect(mark.rect)),
            picked: self.picked == Some(key),
            move_selector_id,
            remove: Some(blocks::action(
                &mut b.sel,
                &format!("mark/{key}/remove"),
                &fill(&words::remove_mark(EN), &[("mark", &label)]),
                "X",
                Handler::Tag(format!("remove:{key}")),
            )),
            moves,
            label,
            ..Default::default()
        };
        let ink = rgb(mark.colour.ink());
        match &mark.kind {
            Kind::Highlight { washes, .. } => {
                drawn.ink = Some(wash_of(mark.colour));
                drawn.washes = washes.iter().copied().map(super::rect).collect();
            }
            Kind::Pen { stroke, width } => {
                drawn.ink = Some(ink_of(ink, 1000, *width));
                drawn.strokes = super::strokes(std::slice::from_ref(stroke));
            }
            Kind::Signature { drawing } => {
                let [x, y, w, h] = mark.rect;
                let placed: Vec<Vec<Point>> = drawing
                    .strokes
                    .iter()
                    .map(|stroke| {
                        stroke
                            .iter()
                            .map(|[across, down]| [x + across * w, y + down * h])
                            .collect()
                    })
                    .collect();
                drawn.ink = Some(ink_of(rgb(SIGNATURE_INK), 1000, signature_width(h)));
                drawn.strokes = super::strokes(&placed);
            }
            Kind::Text { words: typed, size } => {
                let entry = typing.then(|| {
                    let entry = form::text(
                        &mut b.sel,
                        &mut b.ui.fields,
                        &field(key),
                        &words::tool_text(EN),
                        wire::RoomTextKind::Paragraph,
                        typed,
                        MAX_WORDS,
                    )
                    .hint(&words::text_hint(EN))
                    .label_hidden()
                    .focused();
                    if can_write(typed) {
                        entry.build()
                    } else {
                        entry.error(&words::letters_only(EN)).build()
                    }
                });
                if typing {
                    let [x, y, _, h] = mark.rect;
                    let edge = size * 0.3;
                    let wide = (page.width - x - edge).max(size * 8.0);
                    drawn.r#box = Some(super::rect(kept_on([x, y, wide, h], page)));
                }
                drawn.ink = Some(ink_of(ink, 1000, 0.0));
                drawn.text = Some(wire::RoomPdfText {
                    words: laid(typed, *size, [mark.rect[0], mark.rect[1]], page).0,
                    size: *size,
                    entry,
                });
            }
        }
        drawn
    }

    fn bar(&self, sel: &mut Sel) -> Option<wire::RoomFloatBar> {
        let undo = wire::RoomAction {
            enabled: !self.past.is_empty(),
            ..blocks::action(
                sel,
                "marks/undo",
                &shared::undo_label(EN),
                "Undo",
                Handler::Tag("undo".to_owned()),
            )
        };
        let moved = self
            .picked
            .filter(|_| self.typing.is_none())
            .and_then(|key| self.mark(key))
            .filter(|mark| mark.moves());
        if let Some(mark) = moved {
            let mut keys: Vec<_> = WAYS
                .iter()
                .map(|(way, icon, label)| {
                    blocks::action(
                        sel,
                        &format!("marks/{way}"),
                        &label(EN),
                        icon,
                        Handler::Tag(format!("nudge:{}:{way}", mark.key)),
                    )
                })
                .collect();
            let mut after = keys.split_off(4);
            after.push(undo);
            return Some(wire::RoomFloatBar {
                before: keys,
                keys: after,
                ..Default::default()
            });
        }
        let Some((slot, palette, label)) = self.palette() else {
            return (!self.past.is_empty()).then(|| wire::RoomFloatBar {
                keys: vec![undo],
                ..Default::default()
            });
        };
        let options = palette
            .into_iter()
            .map(|colour| {
                let (id, label) = name(colour);
                wire::RoomOption {
                    rgb: if slot == 0 {
                        on_paper(colour)
                    } else {
                        rgb(colour.ink())
                    },
                    ..blocks::option(id, &label, self.colours[slot] == colour)
                }
            })
            .collect();
        Some(wire::RoomFloatBar {
            colours: Some(wire::RoomChoice {
                selector_id: sel.on("marks/colour", Handler::Tag("colour".to_owned())),
                label,
                options,
                ..Default::default()
            }),
            keys: vec![undo],
            ..Default::default()
        })
    }

    fn caption(&self) -> String {
        let picked = self.picked.and_then(|key| self.mark(key));
        if self.typing.is_some() {
            return String::new();
        }
        match (picked.map(|mark| &mark.kind), self.tool) {
            (Some(Kind::Signature { .. }), _) => words::place_hint(EN),
            (None, Tool::Text) => words::text_where(EN),
            (None, Tool::Sign) => words::sign_where(EN),
            _ => String::new(),
        }
    }
}

type Way = (&'static str, &'static str, fn(Locale) -> String);
const WAYS: [Way; 6] = [
    ("left", "ArrowLeft", words::move_left),
    ("right", "ArrowRight", words::move_right),
    ("up", "ArrowUp", words::nudge_up),
    ("down", "ArrowDown", words::nudge_down),
    ("smaller", "Minus", words::smaller),
    ("larger", "Plus", words::larger),
];

impl RoomScreen for Marks {
    fn key(&self) -> String {
        super::route(&self.id, if self.sign { "mark/sign" } else { "mark" })
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let busy = !self.marks.is_empty() || !self.past.is_empty();
        if let Err(shut) = Open::keep(b, &self.id, &mut self.open, busy) {
            return shut_page(b, &self.key(), &self.id, &shut);
        }
        let pages = self.pages();
        self.page = self.page.clamp(1, pages.max(1));
        let size = self.size(self.page).expect("a page of the document");
        let marks = self
            .marks
            .iter()
            .filter(|mark| mark.page == self.page)
            .map(|mark| self.drawn(b, mark, &size))
            .collect();
        let open = self.open.as_ref().expect("the document is open");
        let title = name_of(&open.file);
        let mut page = wire::RoomPdfPage {
            selector_id: b.sel.on("page", Handler::Tag("page".to_owned())),
            file: Some(super::sheet_of(
                &self.id,
                &open.file.blob,
                super::PDF,
                title,
                self.page,
            )),
            page: self.page,
            pages,
            width: size.width,
            height: size.height,
            tool: match self.tool {
                Tool::Highlight => wire::RoomPdfTool::Highlight,
                Tool::Pen => wire::RoomPdfTool::Pen,
                Tool::Text => wire::RoomPdfTool::Text,
                Tool::Sign => wire::RoomPdfTool::Place,
            } as i32,
            ink: match self.tool {
                Tool::Highlight => Some(wash_of(self.colours[0])),
                Tool::Pen => Some(ink_of(
                    rgb(self.colours[1].ink()),
                    1000,
                    PEN * scale_of(&size),
                )),
                Tool::Text | Tool::Sign => None,
            },
            marks,
            caption: self.caption(),
            ..Default::default()
        };
        super::page_keys(&mut b.sel, &mut page);
        let tools = [
            (
                Tool::Highlight,
                "highlight",
                "Highlighter",
                words::tool_highlight(EN),
            ),
            (Tool::Pen, "pen", "PenLine", words::tool_pen(EN)),
            (Tool::Text, "text", "Typeface", words::tool_text(EN)),
            (Tool::Sign, "sign", "Signature", words::menu_sign(EN)),
        ];
        let ids = tools
            .each_ref()
            .map(|(_, id, ..)| format!("marks/tool/{id}"));
        let tools = tools
            .into_iter()
            .zip(&ids)
            .map(|((tool, id, icon, label), selector)| {
                (
                    selector.as_str(),
                    icon,
                    label,
                    self.tool == tool,
                    true,
                    Handler::Tag(format!("tool:{id}")),
                )
            })
            .collect();
        let bar = self.bar(&mut b.sel);
        let mut frame = room(wire::RoomKind::Editor, &self.key())
            .title(title)
            .subtitle(&super::page_of(self.page, pages))
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .verb(
                &mut b.sel,
                &shared::kit_save(EN),
                self.edited(),
                Handler::Tag("save".to_owned()),
            )
            .tool_bar(&mut b.sel, tools)
            .ready(vec![blocks::block(wire::room_block::Kind::PdfPage(page))]);
        if let Some(bar) = bar {
            frame = frame.float_bar(bar);
        }
        frame.build()
    }

    fn unsaved(&self, _: &Ui) -> bool {
        self.edited()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        use wire::room_canvas_event::Kind as Canvas;
        match (tag, input) {
            ("page", Input::Canvas(Canvas::PdfDrawn(drawn))) => self.draw(drawn),
            ("page", Input::Canvas(Canvas::PdfTap(at))) => {
                return self.tap(e.ui, [at.x, at.y]);
            }
            ("colour", Input::Option(id)) => self.recolour(id),
            ("undo", _) => self.undo(),
            ("save", _) => return self.save(e),
            ("tool:sign", _) => {
                self.stop_typing();
                self.picked = None;
                self.tool = Tool::Sign;
                return self.ask_signature(None);
            }
            _ => {
                if let Some(page) = super::turned_to(tag, self.pages()) {
                    self.stop_typing();
                    self.picked = None;
                    self.page = page;
                } else if let Some(tool) = tag.strip_prefix("tool:") {
                    self.stop_typing();
                    self.picked = None;
                    self.tool = match tool {
                        "pen" => Tool::Pen,
                        "text" => Tool::Text,
                        _ => Tool::Highlight,
                    };
                } else if let Some((key, way)) = tag
                    .strip_prefix("nudge:")
                    .and_then(|rest| rest.split_once(':'))
                {
                    if let Ok(key) = key.parse() {
                        self.nudge(key, way);
                    }
                } else if let Some(key) =
                    tag.strip_prefix("words/").and_then(|key| key.parse().ok())
                {
                    self.typed(e.ui, key);
                } else if let Some((verb, key)) = tag.split_once(':')
                    && let Ok(key) = key.parse::<u32>()
                {
                    self.touched(e.ui, verb, key, input);
                }
            }
        }
        Outcome::default()
    }

    fn on_answer(&mut self, _: &dyn super::super::door::Door, answer: &str) {
        if let Some(drawing) = answer
            .strip_prefix(signature::ANSWER)
            .and_then(|drawing| serde_json::from_str::<Drawing>(drawing).ok())
        {
            self.sign(&drawing);
        }
    }
}

impl Marks {
    fn edited(&self) -> bool {
        self.marks
            .iter()
            .any(|mark| !matches!(&mark.kind, Kind::Text { words, .. } if words.trim().is_empty()))
    }

    fn touched(&mut self, ui: &mut Ui, verb: &str, key: u32, input: &Input) {
        use wire::room_canvas_event::Kind as Canvas;
        let typing = self.typing.as_ref().is_some_and(|typing| typing.key == key);
        match (verb, input) {
            ("mark", _) if typing => {}
            ("mark", _) => {
                self.stop_typing();
                let words = self
                    .mark(key)
                    .is_some_and(|mark| matches!(mark.kind, Kind::Text { .. }));
                if self.picked == Some(key) && words {
                    self.remember();
                    self.type_into(ui, key, false);
                } else if self.mark(key).is_some() {
                    self.picked = Some(key);
                }
            }
            ("remove", _) => {
                if typing && self.typing.as_ref().is_some_and(|typing| typing.new) {
                    self.undo();
                } else {
                    self.stop_typing();
                    self.remember();
                    self.marks.retain(|mark| mark.key != key);
                }
                self.picked = None;
            }
            ("moved", Input::Canvas(Canvas::PdfMoved(to))) => {
                let page = self.mark(key).and_then(|mark| self.size(mark.page));
                if let Some(page) = page {
                    self.remember();
                    self.edit(key, |mark| mark.put([to.x, to.y, to.w, to.h], &page));
                    self.picked = Some(key);
                }
            }
            _ => {}
        }
    }
}
