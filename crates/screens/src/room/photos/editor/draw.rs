//! Draw: lines, words and the eraser, each also by keys for whoever can't drag.

use centraid_api_proto::core_v1 as wire;

use super::super::super::blocks;
use super::super::super::form;
use super::super::super::screen::{Build, Input, Outcome};
use super::super::super::selector::{Handler, Sel};
use super::super::EN;
use super::super::edit::drawing::{self, DrawTool, Drawing, Full, Ink};
use super::super::edit::frame::{Place, Placing};
use super::super::edit::steps::Steps;
use crate::strings::{Locale, fill, photo_editor as words, shared};

/// Adding words and typing them is one step.
const WRITING: &str = "words";
/// How far a key moves a mark, as a share of the finished frame.
const STEP: f64 = 0.02;
const GROWTH: f64 = 1.25;

const MOVES: [(&str, Place); 4] = [
    ("left", (-STEP, 0.0)),
    ("right", (STEP, 0.0)),
    ("up", (0.0, -STEP)),
    ("down", (0.0, STEP)),
];

#[derive(Default)]
pub(super) struct Draw {
    tool: DrawTool,
    ink: Ink,
    chosen: Option<u32>,
    /// The chosen words are being typed.
    typing: bool,
}

fn tool_name(tool: DrawTool) -> String {
    match tool {
        DrawTool::Pen => words::draw_pen(EN),
        DrawTool::Marker => words::draw_marker(EN),
        DrawTool::Text => words::draw_text(EN),
        DrawTool::Eraser => words::draw_eraser(EN),
    }
}

fn tool_icon(tool: DrawTool) -> &'static str {
    match tool {
        DrawTool::Pen => "PenLine",
        DrawTool::Marker => "Highlighter",
        DrawTool::Text => "TextStyle",
        DrawTool::Eraser => "Eraser",
    }
}

type Way = (&'static str, &'static str, fn(Locale) -> String);

const KEYS: [Way; 6] = [
    ("left", "ArrowLeft", words::draw_left),
    ("right", "ArrowRight", words::draw_right),
    ("up", "ArrowUp", words::draw_up),
    ("down", "ArrowDown", words::draw_down),
    ("smaller", "Minus", words::draw_smaller),
    ("bigger", "Plus", words::draw_bigger),
];

fn field(id: u32) -> String {
    format!("{WRITING}-{id}")
}

fn key(sel: &mut Sel, id: &str, label: &str, icon: &str) -> wire::RoomAction {
    blocks::action(
        sel,
        &format!("edit/draw/{id}"),
        label,
        icon,
        Handler::Tag(format!("draw:{id}")),
    )
}

impl Draw {
    fn chosen(&self, drawing: &Drawing) -> Option<u32> {
        self.chosen.filter(|id| drawing.has(*id))
    }

    fn typed(&self, drawing: &Drawing) -> Option<u32> {
        self.chosen(drawing).filter(|_| self.typing)
    }

    pub(super) fn hint(&self, drawing: &Drawing) -> String {
        match (self.chosen(drawing), self.tool) {
            (Some(_), _) if self.typing => String::new(),
            (Some(id), _) if drawing.said(id).is_some() => words::draw_hint_words(EN),
            (Some(_), _) => words::draw_hint_chosen(EN),
            (None, DrawTool::Pen | DrawTool::Marker) => words::draw_hint_line(EN),
            (None, DrawTool::Text) => words::draw_hint_text(EN),
            (None, DrawTool::Eraser) => words::draw_hint_eraser(EN),
        }
    }

    pub(super) fn stage(
        &self,
        b: &mut Build<'_>,
        drawing: &Drawing,
        placing: &Placing,
    ) -> wire::RoomPhotoDrawing {
        let mut sent = wire::RoomPhotoDrawing {
            tool: drawing::sent_tool(self.tool),
            pen: (!drawing.full())
                .then(|| drawing::pen(self.tool, self.ink))
                .flatten(),
            ..drawing.sent(placing, self.chosen(drawing), false)
        };
        for mark in &mut sent.marks {
            mark.selector_id = b.sel.on(
                format!("edit/draw/mark/{}", mark.id),
                Handler::Tag(format!("draw:mark:{}", mark.id)),
            );
            if !mark.selected {
                continue;
            }
            mark.remove = Some(key(
                &mut b.sel,
                "remove",
                &fill(&words::draw_remove(EN), &[("mark", &mark.a11y_label)]),
                "X",
            ));
            if let Some(wire::room_photo_mark::Kind::Words(written)) = &mut mark.kind
                && let Some(id) = self.typed(drawing)
            {
                written.entry = Some(entry(b, id, drawing.said(id).unwrap_or_default()));
            }
        }
        sent
    }

    pub(super) fn blocks(&self, sel: &mut Sel, drawing: &Drawing) -> Vec<wire::RoomBlock> {
        let inks = Ink::ALL
            .into_iter()
            .map(|ink| wire::RoomOption {
                rgb: Some(ink.rgb()),
                ..blocks::option(ink.id(), &ink.name(), ink == self.ink)
            })
            .collect();
        let inks = blocks::choice_block(wire::RoomChoice {
            label_hidden: true,
            ..blocks::choice(
                sel,
                "edit/draw/ink",
                &words::draw_colour(EN),
                wire::RoomChoiceStyle::Swatches,
                false,
                inks,
                "draw:ink",
            )
        });
        if self.typed(drawing).is_some() {
            return vec![inks];
        }
        let tools = DrawTool::ALL
            .into_iter()
            .map(|tool| wire::RoomAction {
                primary: tool == self.tool,
                ..key(sel, tool.id(), &tool_name(tool), tool_icon(tool))
            })
            .collect();
        vec![blocks::round_picks(tools), inks]
    }

    /// The bar of the chosen mark, or of the words being typed.
    pub(super) fn bar(
        &self,
        sel: &mut Sel,
        drawing: &Drawing,
        undo: &wire::RoomAction,
    ) -> Option<wire::RoomFloatBar> {
        if self.typed(drawing).is_some() {
            return Some(wire::RoomFloatBar {
                keys: vec![key(sel, "done", &shared::kit_done(EN), "Check")],
                ..Default::default()
            });
        }
        self.chosen(drawing)?;
        let mut before: Vec<_> = KEYS
            .iter()
            .map(|(id, icon, label)| key(sel, id, &label(EN), icon))
            .collect();
        let mut keys = before.split_off(MOVES.len());
        keys.push(undo.clone());
        Some(wire::RoomFloatBar {
            before,
            keys,
            ..Default::default()
        })
    }

    /// What a finger does on the photo, for whoever has none on it.
    pub(super) fn add(&self, sel: &mut Sel) -> Option<wire::RoomAction> {
        let label = match self.tool {
            DrawTool::Pen | DrawTool::Marker => words::draw_add_line(EN),
            DrawTool::Text => words::draw_add_text(EN),
            DrawTool::Eraser => return None,
        };
        Some(key(sel, "add", &label, "Plus"))
    }

    /// Lets go of the chosen mark; words nobody wrote go with it.
    pub(super) fn leave(&mut self, steps: &mut Steps<Drawing>) {
        self.typing = false;
        if let Some(id) = self.chosen.take()
            && steps
                .now()
                .said(id)
                .is_some_and(|said| said.trim().is_empty())
        {
            steps.moving(WRITING, |drawing| drawing.remove(id));
        }
        steps.settle();
    }

    fn choose(&mut self, steps: &mut Steps<Drawing>, id: u32) {
        if self.chosen != Some(id) {
            self.leave(steps);
            self.chosen = Some(id).filter(|id| steps.now().has(*id));
        }
    }

    /// A tap on a mark chooses it, one on the chosen words types them, and one beside it lets it go.
    fn tap(
        &mut self,
        steps: &mut Steps<Drawing>,
        mark: Option<u32>,
        at: Place,
        placing: &Placing,
    ) -> Outcome {
        match mark {
            Some(id) if self.chosen == Some(id) => self.typing = steps.now().said(id).is_some(),
            Some(id) => self.choose(steps, id),
            None if self.chosen.is_some() => self.leave(steps),
            None if self.tool == DrawTool::Text => return self.write_at(steps, at, placing),
            None => {}
        }
        Outcome::default()
    }

    fn write_at(&mut self, steps: &mut Steps<Drawing>, at: Place, placing: &Placing) -> Outcome {
        self.leave(steps);
        let mut made = Err(Full);
        steps.moving(WRITING, |drawing| {
            made = drawing.words(self.ink, at, placing);
        });
        self.chosen = made.ok();
        self.typing = self.chosen.is_some();
        refused(made.is_err())
    }

    fn line(
        &mut self,
        steps: &mut Steps<Drawing>,
        points: &[i32],
        placing: &Placing,
    ) -> Result<Option<u32>, Full> {
        self.leave(steps);
        let mut made = Ok(None);
        steps.change(|drawing| made = drawing.line(self.tool, self.ink, points, placing));
        made
    }

    pub(super) fn on(
        &mut self,
        steps: &mut Steps<Drawing>,
        placing: &Placing,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        use wire::room_canvas_event::Kind as Canvas;
        self.chosen = self.chosen(steps.now());
        self.typing &= self.chosen.is_some();
        if let Input::Canvas(Canvas::PhotoDrawn(sent)) = input {
            return Some(self.drawn(steps, placing, sent.kind.as_ref()?));
        }
        if let (Some(id), Input::Text(text)) = (self.chosen, input)
            && tag == field(id)
        {
            steps.moving(WRITING, |drawing| drawing.write(id, text));
            return Some(Outcome::default());
        }
        let tag = tag.strip_prefix("draw:")?;
        if let Some(tool) = DrawTool::of(tag) {
            self.leave(steps);
            self.tool = tool;
            return Some(Outcome::default());
        }
        match (tag, input) {
            ("ink", Input::Option(id)) => {
                self.ink = Ink::of(id).unwrap_or(self.ink);
                if let Some(id) = self.chosen {
                    steps.change(|drawing| drawing.recolour(id, self.ink));
                }
            }
            ("add", _) if self.tool == DrawTool::Text => {
                return Some(self.write_at(steps, (0.5, 0.5), placing));
            }
            ("add", _) => {
                let made = self.line(steps, &[3500, 5000, 6500, 5000], placing);
                self.chosen = made.unwrap_or_default();
                return Some(refused(made.is_err()));
            }
            ("done", _) => {
                let written = self.chosen.filter(|id| {
                    let said = steps.now().said(*id);
                    said.is_some_and(|said| !said.trim().is_empty())
                });
                self.leave(steps);
                self.chosen = written;
            }
            _ => match tag.strip_prefix("mark:").and_then(|id| id.parse().ok()) {
                Some(id) => return Some(self.tap(steps, Some(id), (0.5, 0.5), placing)),
                None => self.press(steps, placing, tag),
            },
        }
        Some(Outcome::default())
    }

    fn press(&mut self, steps: &mut Steps<Drawing>, placing: &Placing, tag: &str) {
        let Some(id) = self.chosen else {
            return;
        };
        steps.change(|drawing| match tag {
            "smaller" => drawing.grow(id, 1.0 / GROWTH),
            "bigger" => drawing.grow(id, GROWTH),
            "remove" => drawing.remove(id),
            _ => {
                if let Some((_, by)) = MOVES.iter().find(|(key, _)| *key == tag) {
                    drawing.nudge(id, *by, placing);
                }
            }
        });
    }

    fn drawn(
        &mut self,
        steps: &mut Steps<Drawing>,
        placing: &Placing,
        sent: &wire::room_photo_drawn::Kind,
    ) -> Outcome {
        use wire::room_photo_drawn::Kind as Drawn;
        let marked = |steps: &Steps<Drawing>, id: &str| {
            id.parse().ok().filter(|id: &u32| steps.now().has(*id))
        };
        match (sent, self.tool) {
            (Drawn::Draw(path), DrawTool::Pen | DrawTool::Marker) => {
                return refused(self.line(steps, &path.points, placing).is_err());
            }
            (Drawn::Erase(path), DrawTool::Eraser) => {
                self.leave(steps);
                steps.change(|drawing| drawing.erase(&path.points, placing));
            }
            (Drawn::Tap(point), _) => {
                let mark = marked(steps, &point.mark_id);
                return self.tap(steps, mark, drawing::place(point.x, point.y), placing);
            }
            (Drawn::Move(point), _) => {
                if let Some(id) = marked(steps, &point.mark_id) {
                    self.choose(steps, id);
                    let to = drawing::place(point.x, point.y);
                    steps.change(|drawing| drawing.put(id, to, placing));
                }
            }
            (Drawn::Resize(resized), _) => {
                if let Some(id) = marked(steps, &resized.mark_id) {
                    self.choose(steps, id);
                    steps.change(|drawing| drawing.resize(id, resized.size, placing));
                }
            }
            _ => {}
        }
        Outcome::default()
    }
}

fn entry(b: &mut Build<'_>, id: u32, said: &str) -> wire::RoomField {
    let name = field(id);
    if b.ui.fields.value(&name).is_some_and(|typed| typed != said) {
        b.ui.fields.reset(&name, said);
    }
    form::text(
        &mut b.sel,
        &mut b.ui.fields,
        &name,
        &words::draw_text(EN),
        wire::RoomTextKind::Paragraph,
        said,
        drawing::MOST_WORDS,
    )
    .hint(&words::draw_text_placeholder(EN))
    .label_hidden()
    .focused()
    .build()
}

fn refused(full: bool) -> Outcome {
    if full {
        Outcome::refuse(&words::draw_full(EN))
    } else {
        Outcome::default()
    }
}
