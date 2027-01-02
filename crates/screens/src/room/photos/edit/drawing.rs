//! Lines and words on a photo. A place is a share of the upright original's width and height, and a
//! width or a size a share of its longer side, so a mark stays on what it was drawn on when the crop
//! changes and Save draws it at full size.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;

use super::super::EN;
use super::frame::{Place, Placing};
use crate::strings::{fill, photo_editor as words};

pub(in crate::room::photos) const MOST_MARKS: usize = 200;
/// A longer line keeps its shape in this many points, so no line is ever refused for its length.
pub(in crate::room::photos) const MOST_LINE_POINTS: usize = 500;
/// Over all lines: what every change to the drawing sends to the phone.
pub(in crate::room::photos) const MOST_POINTS: usize = 10_000;
pub(in crate::room::photos) const MOST_WORDS: usize = 200;

const UNITS: f64 = 10_000.0;
const PEN_WIDTH: f64 = 0.008;
const MARKER_WIDTH: f64 = 0.03;
const MARKER_OPACITY: u32 = 45;
const ERASER_REACH: f64 = 0.012;
const WORDS_SIZE: f64 = 0.06;
const LEAST_SIZE: f64 = 0.02;
const MOST_SIZE: f64 = 0.4;
/// Points nearer than this to the one before them are not kept.
const NEAR: f64 = 0.001;
/// About how wide a letter of the bold face is, for finding words under the eraser.
const LETTER: f64 = 0.6;
const LINE_HEIGHT: f64 = 1.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) enum Ink {
    #[default]
    Red,
    Yellow,
    Green,
    Blue,
    White,
    Black,
}

impl Ink {
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::White,
        Self::Black,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::White => "white",
            Self::Black => "black",
        }
    }

    pub fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|ink| ink.id() == id)
    }

    pub fn rgb(self) -> u32 {
        match self {
            Self::Red => 0x00D9_3A2B,
            Self::Yellow => 0x00F2_B01E,
            Self::Green => 0x002C_8A4B,
            Self::Blue => 0x002A_66C8,
            Self::White => 0x00FF_FFFF,
            Self::Black => 0x0014_1414,
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Red => words::draw_red(EN),
            Self::Yellow => words::draw_yellow(EN),
            Self::Green => words::draw_green(EN),
            Self::Blue => words::draw_blue(EN),
            Self::White => words::draw_white(EN),
            Self::Black => words::draw_black(EN),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) enum DrawTool {
    #[default]
    Pen,
    Marker,
    Text,
    Eraser,
}

impl DrawTool {
    pub const ALL: [Self; 4] = [Self::Pen, Self::Marker, Self::Text, Self::Eraser];

    pub fn id(self) -> &'static str {
        match self {
            Self::Pen => "pen",
            Self::Marker => "marker",
            Self::Text => "text",
            Self::Eraser => "eraser",
        }
    }

    pub fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.id() == id)
    }

    fn sent(self) -> wire::RoomPhotoDrawTool {
        match self {
            Self::Pen => wire::RoomPhotoDrawTool::Pen,
            Self::Marker => wire::RoomPhotoDrawTool::Marker,
            Self::Text => wire::RoomPhotoDrawTool::Text,
            Self::Eraser => wire::RoomPhotoDrawTool::Eraser,
        }
    }

    fn width(self) -> f64 {
        if self == Self::Marker {
            MARKER_WIDTH
        } else {
            PEN_WIDTH
        }
    }

    fn opacity(self) -> u32 {
        if self == Self::Marker {
            MARKER_OPACITY
        } else {
            100
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    Line {
        points: Arc<[Place]>,
        width: f64,
        marker: bool,
    },
    Words {
        text: String,
        at: Place,
        size: f64,
        /// The width a line may take, in longer sides of the original.
        across: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Mark {
    id: u32,
    ink: Ink,
    shape: Shape,
}

/// The words in lines no wider than `across`, by the usual width of a letter; a longer word stays whole.
fn folded(text: &str, size: f64, across: f64) -> String {
    let most = (across / (size * LETTER)).floor().max(1.0) as usize;
    let mut out = String::with_capacity(text.len());
    let mut taken = 0;
    for piece in text.split_inclusive([' ', '\n']) {
        let word = piece.trim_end().chars().count();
        if taken > 0 && taken + word > most {
            out.truncate(out.trim_end_matches(' ').len());
            out.push('\n');
            taken = 0;
        }
        out.push_str(piece);
        taken = if piece.ends_with('\n') {
            0
        } else {
            taken + piece.chars().count()
        };
    }
    out
}

/// The drawing would hold more than [`MOST_MARKS`] marks or [`MOST_POINTS`] points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::room::photos) struct Full;

#[derive(Debug, Clone, Default)]
pub(in crate::room::photos) struct Drawing {
    marks: Vec<Mark>,
    last: u32,
}

impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        self.marks == other.marks
    }
}

/// A place the phone sent, on the finished frame or a little outside it.
pub(in crate::room::photos) fn place(x: i32, y: i32) -> Place {
    let share = |units: i32| f64::from(units.clamp(-10_000, 20_000)) / UNITS;
    (share(x), share(y))
}

fn path(points: &[i32]) -> Vec<Place> {
    points
        .chunks_exact(2)
        .map(|pair| place(pair[0], pair[1]))
        .collect()
}

fn apart(a: Place, b: Place) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn thinned(points: Vec<Place>) -> Vec<Place> {
    let mut kept: Vec<Place> = Vec::with_capacity(points.len().min(MOST_LINE_POINTS));
    let last = points.last().copied();
    for point in points {
        if kept
            .last()
            .is_none_or(|before| apart(*before, point) >= NEAR)
        {
            kept.push(point);
        }
    }
    if let (Some(last), Some(end)) = (last, kept.last_mut())
        && *end != last
        && apart(*end, last) < NEAR
    {
        *end = last;
    }
    if kept.len() <= MOST_LINE_POINTS {
        return kept;
    }
    let most = kept.len() - 1;
    (0..MOST_LINE_POINTS)
        .map(|at| kept[at * most / (MOST_LINE_POINTS - 1)])
        .collect()
}

fn from_segment(point: Place, a: Place, b: Place) -> f64 {
    let (across, down) = (b.0 - a.0, b.1 - a.1);
    let length = across * across + down * down;
    let along = if length == 0.0 {
        0.0
    } else {
        (((point.0 - a.0) * across + (point.1 - a.1) * down) / length).clamp(0.0, 1.0)
    };
    apart(point, (a.0 + along * across, a.1 + along * down))
}

fn segments(points: &[Place]) -> impl Iterator<Item = (Place, Place)> + '_ {
    let dot = points.first().filter(|_| points.len() == 1);
    dot.map(|point| (*point, *point))
        .into_iter()
        .chain(points.windows(2).map(|pair| (pair[0], pair[1])))
}

fn cross(a: (Place, Place), b: (Place, Place)) -> bool {
    let side = |(from, to): (Place, Place), point: Place| {
        (to.0 - from.0) * (point.1 - from.1) - (to.1 - from.1) * (point.0 - from.0)
    };
    side(a, b.0) * side(a, b.1) < 0.0 && side(b, a.0) * side(b, a.1) < 0.0
}

fn bounds(points: impl Iterator<Item = Place>, reach: f64) -> [f64; 4] {
    points.fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[left, top, right, foot], (x, y)| {
            [
                left.min(x - reach),
                top.min(y - reach),
                right.max(x + reach),
                foot.max(y + reach),
            ]
        },
    )
}

impl Mark {
    fn points(&self) -> usize {
        match &self.shape {
            Shape::Line { points, .. } => points.len(),
            Shape::Words { .. } => 0,
        }
    }

    fn empty(&self) -> bool {
        matches!(&self.shape, Shape::Words { text, .. } if text.trim().is_empty())
    }

    fn centre(&self) -> Place {
        match &self.shape {
            Shape::Words { at, .. } => *at,
            Shape::Line { points, .. } => {
                let [left, top, right, foot] = bounds(points.iter().copied(), 0.0);
                ((left + right) / 2.0, (top + foot) / 2.0)
            }
        }
    }

    /// Keeps the centre on the photo, so a mark can always be reached again.
    fn put(&mut self, to: Place) {
        let to = (to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0));
        let from = self.centre();
        match &mut self.shape {
            Shape::Words { at, .. } => *at = to,
            Shape::Line { points, .. } => {
                let (across, down) = (to.0 - from.0, to.1 - from.1);
                *points = points.iter().map(|(x, y)| (x + across, y + down)).collect();
            }
        }
    }

    fn grow(&mut self, by: f64) {
        let centre = self.centre();
        match &mut self.shape {
            Shape::Words { size, .. } => *size = (*size * by).clamp(LEAST_SIZE, MOST_SIZE),
            Shape::Line { points, .. } => {
                let [left, top, right, foot] = bounds(points.iter().copied(), 0.0);
                let long = (right - left).max(foot - top);
                if long == 0.0 {
                    return;
                }
                let by = (long * by).clamp(LEAST_SIZE, 1.0) / long;
                *points = points
                    .iter()
                    .map(|(x, y)| {
                        (
                            centre.0 + (x - centre.0) * by,
                            centre.1 + (y - centre.1) * by,
                        )
                    })
                    .collect();
            }
        }
    }

    fn touched(&self, eraser: &[Place], reach: f64, placing: &Placing) -> bool {
        let (line, reach): (Vec<Place>, f64) = match &self.shape {
            Shape::Line { points, width, .. } => (
                points.iter().map(|point| placing.square(*point)).collect(),
                reach + width / 2.0,
            ),
            Shape::Words {
                text,
                at,
                size,
                across,
            } => {
                let text = folded(text, *size, *across);
                let lines = text.lines().count().max(1) as f64;
                let letters = text
                    .lines()
                    .map(|line| line.chars().count())
                    .max()
                    .unwrap_or(0)
                    .max(1) as f64;
                let centre = placing.square(*at);
                let half = letters * LETTER * size / 2.0;
                (
                    vec![(centre.0 - half, centre.1), (centre.0 + half, centre.1)],
                    reach + lines * LINE_HEIGHT * size / 2.0,
                )
            }
        };
        let [left, top, right, foot] = bounds(line.iter().copied(), reach);
        let [e_left, e_top, e_right, e_foot] = bounds(eraser.iter().copied(), 0.0);
        if e_left > right || e_right < left || e_top > foot || e_foot < top {
            return false;
        }
        segments(eraser).any(|wiped| {
            segments(&line).any(|drawn| {
                from_segment(wiped.0, drawn.0, drawn.1) <= reach
                    || from_segment(wiped.1, drawn.0, drawn.1) <= reach
                    || from_segment(drawn.0, wiped.0, wiped.1) <= reach
                    || from_segment(drawn.1, wiped.0, wiped.1) <= reach
                    || cross(wiped, drawn)
            })
        })
    }

    fn name(&self) -> String {
        let colour = self.ink.name();
        match &self.shape {
            Shape::Line { marker: true, .. } => {
                fill(&words::draw_mark_marker(EN), &[("colour", &colour)])
            }
            Shape::Line { .. } => fill(&words::draw_mark_pen(EN), &[("colour", &colour)]),
            Shape::Words { text, .. } if text.trim().is_empty() => {
                fill(&words::draw_mark_text_empty(EN), &[("colour", &colour)])
            }
            Shape::Words { text, .. } => fill(
                &words::draw_mark_text(EN),
                &[("colour", &colour), ("text", text.trim())],
            ),
        }
    }

    fn sent(&self, placing: &Placing, selected: bool) -> wire::RoomPhotoMark {
        let units = |share: f64| (share * UNITS).round() as i32;
        let length = |share: f64| (share * placing.scale() * UNITS).round().max(1.0) as u32;
        let kind = match &self.shape {
            Shape::Line { points, width, .. } => {
                wire::room_photo_mark::Kind::Stroke(wire::RoomPhotoStroke {
                    width: length(*width),
                    points: points
                        .iter()
                        .flat_map(|point| {
                            let (x, y) = placing.finished(*point);
                            [units(x), units(y)]
                        })
                        .collect(),
                })
            }
            Shape::Words {
                text,
                at,
                size,
                across,
            } => {
                let (x, y) = placing.finished(*at);
                wire::room_photo_mark::Kind::Words(Box::new(wire::RoomPhotoWords {
                    text: folded(text, *size, *across),
                    x: units(x),
                    y: units(y),
                    size: length(*size),
                    entry: None,
                }))
            }
        };
        wire::RoomPhotoMark {
            id: self.id.to_string(),
            rgb: self.ink.rgb(),
            opacity_percent: match self.shape {
                Shape::Line { marker: true, .. } => MARKER_OPACITY,
                _ => 100,
            },
            selected,
            a11y_label: self.name(),
            kind: Some(kind),
            ..Default::default()
        }
    }
}

impl Drawing {
    pub fn full(&self) -> bool {
        self.marks.len() >= MOST_MARKS || self.points() >= MOST_POINTS
    }

    fn points(&self) -> usize {
        self.marks.iter().map(Mark::points).sum()
    }

    /// Words nobody wrote are no mark.
    pub fn drawn(&self) -> bool {
        self.marks.iter().any(|mark| !mark.empty())
    }

    pub fn has(&self, id: u32) -> bool {
        self.marks.iter().any(|mark| mark.id == id)
    }

    fn mark(&mut self, id: u32) -> Option<&mut Mark> {
        self.marks.iter_mut().find(|mark| mark.id == id)
    }

    fn add(&mut self, ink: Ink, shape: Shape) -> Result<u32, Full> {
        let mark = Mark {
            id: self.last + 1,
            ink,
            shape,
        };
        if self.marks.len() >= MOST_MARKS || self.points() + mark.points() > MOST_POINTS {
            return Err(Full);
        }
        self.last = mark.id;
        self.marks.push(mark);
        Ok(self.last)
    }

    pub fn line(
        &mut self,
        tool: DrawTool,
        ink: Ink,
        points: &[i32],
        placing: &Placing,
    ) -> Result<Option<u32>, Full> {
        let points = thinned(path(points));
        if points.is_empty() {
            return Ok(None);
        }
        self.add(
            ink,
            Shape::Line {
                points: points
                    .into_iter()
                    .map(|point| placing.original(point))
                    .collect(),
                width: tool.width() / placing.scale(),
                marker: tool == DrawTool::Marker,
            },
        )
        .map(Some)
    }

    pub fn words(&mut self, ink: Ink, at: Place, placing: &Placing) -> Result<u32, Full> {
        let at = (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0));
        let (x, y) = placing.original(at);
        self.add(
            ink,
            Shape::Words {
                text: String::new(),
                at: (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)),
                size: (WORDS_SIZE / placing.scale()).clamp(LEAST_SIZE, MOST_SIZE),
                across: placing.across(),
            },
        )
    }

    pub fn erase(&mut self, points: &[i32], placing: &Placing) {
        let eraser: Vec<Place> = thinned(path(points))
            .into_iter()
            .map(|point| placing.square(placing.original(point)))
            .collect();
        if !eraser.is_empty() {
            let reach = ERASER_REACH / placing.scale();
            self.marks
                .retain(|mark| !mark.touched(&eraser, reach, placing));
        }
    }

    pub fn put(&mut self, id: u32, to: Place, placing: &Placing) {
        let to = placing.original(to);
        if let Some(mark) = self.mark(id) {
            mark.put(to);
        }
    }

    /// Moves a mark by shares of the finished frame.
    pub fn nudge(&mut self, id: u32, by: Place, placing: &Placing) {
        if let Some(mark) = self.mark(id) {
            let (x, y) = placing.finished(mark.centre());
            mark.put(placing.original((x + by.0, y + by.1)));
        }
    }

    pub fn grow(&mut self, id: u32, by: f64) {
        if let Some(mark) = self.mark(id) {
            mark.grow(by);
        }
    }

    pub fn resize(&mut self, id: u32, size: u32, placing: &Placing) {
        if let Some(Mark {
            shape: Shape::Words { size: kept, .. },
            ..
        }) = self.mark(id)
        {
            *kept = (f64::from(size) / UNITS / placing.scale()).clamp(LEAST_SIZE, MOST_SIZE);
        }
    }

    pub fn recolour(&mut self, id: u32, ink: Ink) {
        if let Some(mark) = self.mark(id) {
            mark.ink = ink;
        }
    }

    pub fn write(&mut self, id: u32, to: &str) {
        if let Some(Mark {
            shape: Shape::Words { text, .. },
            ..
        }) = self.mark(id)
        {
            *text = to.chars().take(MOST_WORDS).collect();
        }
    }

    /// What the words say; `None` when the mark is a line.
    pub fn said(&self, id: u32) -> Option<&str> {
        self.marks
            .iter()
            .find(|mark| mark.id == id)
            .and_then(|mark| match &mark.shape {
                Shape::Words { text, .. } => Some(text.as_str()),
                Shape::Line { .. } => None,
            })
    }

    pub fn remove(&mut self, id: u32) {
        self.marks.retain(|mark| mark.id != id);
    }

    /// What the phone draws; `saving` leaves out the words nobody wrote and every handle.
    pub fn sent(
        &self,
        placing: &Placing,
        chosen: Option<u32>,
        saving: bool,
    ) -> wire::RoomPhotoDrawing {
        wire::RoomPhotoDrawing {
            marks: self
                .marks
                .iter()
                .filter(|mark| !saving || !mark.empty())
                .map(|mark| mark.sent(placing, !saving && chosen == Some(mark.id)))
                .collect(),
            ..Default::default()
        }
    }
}

pub(in crate::room::photos) fn pen(tool: DrawTool, ink: Ink) -> Option<wire::RoomPhotoMark> {
    matches!(tool, DrawTool::Pen | DrawTool::Marker).then(|| wire::RoomPhotoMark {
        rgb: ink.rgb(),
        opacity_percent: tool.opacity(),
        kind: Some(wire::room_photo_mark::Kind::Stroke(wire::RoomPhotoStroke {
            width: (tool.width() * UNITS).round() as u32,
            points: Vec::new(),
        })),
        ..Default::default()
    })
}

pub(in crate::room::photos) fn sent_tool(tool: DrawTool) -> i32 {
    tool.sent() as i32
}

#[cfg(test)]
mod tests {
    use super::super::frame::Crop;
    use super::*;

    fn whole() -> Placing {
        Crop::default().placing(Some((4000, 3000)))
    }

    fn stroke(mark: &wire::RoomPhotoMark) -> &wire::RoomPhotoStroke {
        match mark.kind.as_ref() {
            Some(wire::room_photo_mark::Kind::Stroke(stroke)) => stroke,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn long_words_break_between_words_and_never_inside_one() {
        assert_eq!(folded("a day at the sea", 0.1, 0.5), "a day at\nthe sea");
        assert_eq!(folded("one\ntwo three", 0.1, 0.42), "one\ntwo\nthree");
        assert_eq!(folded("photographers", 0.1, 0.3), "photographers");
        assert_eq!(folded("sea ", 0.1, 0.5), "sea ");
    }

    #[test]
    fn a_line_stays_on_the_photo_when_the_crop_changes() {
        let mut drawing = Drawing::default();
        drawing
            .line(DrawTool::Pen, Ink::Red, &[5000, 5000, 7500, 5000], &whole())
            .expect("room")
            .expect("a line");
        let cropped = Crop {
            frame: Some((500, 250, 500, 500)),
            ..Crop::default()
        }
        .placing(Some((4000, 3000)));
        let sent = drawing.sent(&cropped, None, true);
        assert_eq!(stroke(&sent.marks[0]).points, [0, 5000, 5000, 5000]);
        assert_eq!(stroke(&sent.marks[0]).width, 160);
        assert_eq!(
            stroke(&drawing.sent(&whole(), None, true).marks[0]).width,
            80
        );
    }

    #[test]
    fn a_long_line_keeps_its_ends_and_a_bounded_number_of_points() {
        let points: Vec<i32> = (0..6000).flat_map(|at| [at, (at * 7) % 10_000]).collect();
        let kept = thinned(path(&points));
        assert_eq!(kept.len(), MOST_LINE_POINTS);
        assert_eq!(kept.first(), Some(&place(0, 0)));
        assert_eq!(kept.last(), Some(&place(5999, (5999 * 7) % 10_000)));
        assert_eq!(thinned(path(&[4, 4, 5, 5, 6, 6])).len(), 1);
        assert_eq!(thinned(path(&[4])).len(), 0);
    }

    #[test]
    fn a_full_drawing_refuses_a_mark_and_takes_one_again_after_the_eraser() {
        let placing = whole();
        let mut drawing = Drawing::default();
        for at in 0..MOST_MARKS {
            let x = i32::try_from(at * 50).expect("small");
            drawing
                .line(DrawTool::Pen, Ink::Blue, &[x, 100], &placing)
                .expect("room");
        }
        assert!(drawing.full());
        assert_eq!(
            drawing.line(DrawTool::Pen, Ink::Blue, &[1, 1], &placing),
            Err(Full)
        );
        assert_eq!(drawing.words(Ink::Red, (0.5, 0.5), &placing), Err(Full));
        drawing.erase(&[0, 100], &placing);
        assert!(!drawing.full());
        assert!(drawing.words(Ink::Red, (0.5, 0.5), &placing).is_ok());
    }

    #[test]
    fn the_points_of_all_lines_are_bounded_together() {
        let placing = whole();
        let mut drawing = Drawing::default();
        let long: Vec<i32> = (0..500).flat_map(|at| [at * 20, 0]).collect();
        let lines = MOST_POINTS / MOST_LINE_POINTS;
        for _ in 0..lines {
            drawing
                .line(DrawTool::Marker, Ink::Red, &long, &placing)
                .expect("room");
        }
        assert_eq!(drawing.points(), MOST_POINTS);
        assert!(drawing.full());
        assert_eq!(
            drawing.line(DrawTool::Pen, Ink::Red, &[1, 1], &placing),
            Err(Full)
        );
        assert_eq!(drawing.marks.len(), lines);
    }

    #[test]
    fn the_eraser_takes_what_it_crosses_and_nothing_else() {
        let placing = whole();
        let mut drawing = Drawing::default();
        let mut line = |points: &[i32]| {
            drawing
                .line(DrawTool::Pen, Ink::Black, points, &placing)
                .expect("room")
                .expect("a line")
        };
        let crossed = line(&[1000, 5000, 9000, 5000]);
        let far = line(&[1000, 9000, 9000, 9000]);
        let title = drawing
            .words(Ink::White, (0.5, 0.2), &placing)
            .expect("room");
        drawing.write(title, "Harbour at dusk");
        drawing.erase(&[5000, 4000, 5000, 6000], &placing);
        assert!(!drawing.has(crossed) && drawing.has(far) && drawing.has(title));
        drawing.erase(&[6000, 2000], &placing);
        assert!(!drawing.has(title) && drawing.has(far));
    }

    #[test]
    fn words_move_resize_and_are_edited_within_bounds() {
        let placing = whole();
        let mut drawing = Drawing::default();
        let id = drawing.words(Ink::Red, (0.5, 0.5), &placing).expect("room");
        assert!(!drawing.drawn(), "empty words are no edit");
        assert!(drawing.sent(&placing, Some(id), true).marks.is_empty());
        drawing.write(id, &"a".repeat(MOST_WORDS + 50));
        assert_eq!(drawing.said(id).map(str::len), Some(MOST_WORDS));
        assert!(drawing.drawn());
        for _ in 0..100 {
            drawing.nudge(id, (-0.02, 0.0), &placing);
            drawing.grow(id, 1.25);
        }
        let shown = drawing.sent(&placing, Some(id), false);
        let Some(wire::room_photo_mark::Kind::Words(words)) = &shown.marks[0].kind else {
            panic!("words")
        };
        assert_eq!((words.x, words.y, words.size), (0, 5000, 4000));
        assert!(shown.marks[0].selected);
        drawing.resize(id, 1, &placing);
        drawing.put(id, (0.25, 4.0), &placing);
        let shown = drawing.sent(&placing, None, false);
        let Some(wire::room_photo_mark::Kind::Words(words)) = &shown.marks[0].kind else {
            panic!("words")
        };
        assert_eq!((words.x, words.y, words.size), (2500, 10_000, 200));
    }

    #[test]
    fn a_line_moves_and_grows_by_keys_too() {
        let placing = whole();
        let mut drawing = Drawing::default();
        let id = drawing
            .line(
                DrawTool::Pen,
                Ink::Green,
                &[4000, 5000, 6000, 5000],
                &placing,
            )
            .expect("room")
            .expect("a line");
        drawing.nudge(id, (0.1, -0.1), &placing);
        drawing.grow(id, 1.5);
        let sent = drawing.sent(&placing, None, true);
        assert_eq!(stroke(&sent.marks[0]).points, [4500, 4000, 7500, 4000]);
    }
}
