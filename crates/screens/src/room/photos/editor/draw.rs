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
use crate::strings::{fill, photo_editor as words};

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
    /// The words that were just added, whose field opens ready to type.
    added: Option<u32>,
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

fn move_key(id: &str) -> (String, &'static str) {
    match id {
        "left" => (words::draw_left(EN), "ArrowLeft"),
        "right" => (words::draw_right(EN), "ArrowRight"),
        "up" => (words::draw_up(EN), "ArrowUp"),
        _ => (words::draw_down(EN), "ArrowDown"),
    }
}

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

    pub(super) fn hint(&self) -> String {
        match self.tool {
            DrawTool::Pen | DrawTool::Marker => words::draw_hint_line(EN),
            DrawTool::Text => words::draw_hint_text(EN),
            DrawTool::Eraser => words::draw_hint_eraser(EN),
        }
    }

    pub(super) fn stage(&self, drawing: &Drawing, placing: &Placing) -> wire::RoomPhotoDrawing {
        wire::RoomPhotoDrawing {
            tool: drawing::sent_tool(self.tool),
            pen: (!drawing.full())
                .then(|| drawing::pen(self.tool, self.ink))
                .flatten(),
            ..drawing.sent(placing, self.chosen(drawing), false)
        }
    }

    pub(super) fn blocks(&self, b: &mut Build<'_>, drawing: &Drawing) -> Vec<wire::RoomBlock> {
        let tools = DrawTool::ALL
            .into_iter()
            .map(|tool| wire::RoomAction {
                primary: tool == self.tool,
                ..key(&mut b.sel, tool.id(), &tool_name(tool), tool_icon(tool))
            })
            .collect();
        let inks = Ink::ALL
            .into_iter()
            .map(|ink| wire::RoomOption {
                rgb: Some(ink.rgb()),
                ..blocks::option(ink.id(), &ink.name(), ink == self.ink)
            })
            .collect();
        let mut out = vec![
            blocks::round_actions(tools),
            blocks::choice_block(wire::RoomChoice {
                label_hidden: true,
                ..blocks::choice(
                    &mut b.sel,
                    "edit/draw/ink",
                    &words::draw_colour(EN),
                    wire::RoomChoiceStyle::Swatches,
                    false,
                    inks,
                    "draw:ink",
                )
            }),
        ];
        let mut keys = Vec::new();
        match self.tool {
            DrawTool::Pen | DrawTool::Marker => {
                keys.push(key(&mut b.sel, "add", &words::draw_add_line(EN), "Plus"));
            }
            DrawTool::Text => {
                keys.push(key(&mut b.sel, "add", &words::draw_add_text(EN), "Plus"));
            }
            DrawTool::Eraser => {}
        }
        if drawing.before(None).is_some() {
            keys.push(key(&mut b.sel, "next", &words::draw_choose(EN), "Layers"));
        }
        if !keys.is_empty() {
            out.push(blocks::key_row(keys));
        }
        if let Some(id) = self.chosen(drawing) {
            out.extend(self.mark(b, drawing, id));
        }
        out
    }

    fn mark(&self, b: &mut Build<'_>, drawing: &Drawing, id: u32) -> Vec<wire::RoomBlock> {
        let name = drawing.name(id).unwrap_or_default();
        let mut out = vec![blocks::footer(&fill(
            &words::draw_chosen(EN),
            &[("mark", &name)],
        ))];
        if let Some(said) = drawing.said(id) {
            let name = field(id);
            if b.ui.fields.value(&name).is_some_and(|typed| typed != said) {
                b.ui.fields.reset(&name, said);
            }
            let mut text = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                &name,
                &words::draw_text(EN),
                wire::RoomTextKind::Paragraph,
                said,
                drawing::MOST_WORDS,
            )
            .hint(&words::draw_text_placeholder(EN));
            if self.added == Some(id) {
                text = text.focused();
            }
            out.push(form::form(vec![text.build()], Vec::new(), form::Save::None));
        }
        let moves = MOVES
            .iter()
            .map(|(id, _)| {
                let (label, icon) = move_key(id);
                key(&mut b.sel, id, &label, icon)
            })
            .collect();
        let mut remove = key(&mut b.sel, "remove", &words::draw_remove(EN), "Trash");
        remove.destructive = true;
        out.push(blocks::round_actions(moves));
        out.push(blocks::round_actions(vec![
            key(&mut b.sel, "smaller", &words::draw_smaller(EN), "Minus"),
            key(&mut b.sel, "bigger", &words::draw_bigger(EN), "Plus"),
            remove,
        ]));
        out
    }

    /// Lets go of the chosen mark; words nobody wrote go with it.
    pub(super) fn leave(&mut self, steps: &mut Steps<Drawing>) {
        self.added = None;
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

    fn choose(&mut self, steps: &mut Steps<Drawing>, id: Option<u32>) {
        if id != self.chosen {
            self.leave(steps);
            self.chosen = id.filter(|id| steps.now().has(*id));
        }
    }

    fn write_at(&mut self, steps: &mut Steps<Drawing>, at: Place, placing: &Placing) -> Outcome {
        self.leave(steps);
        let mut made = Err(Full);
        steps.moving(WRITING, |drawing| {
            made = drawing.words(self.ink, at, placing);
        });
        self.chosen = made.ok();
        self.added = self.chosen;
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
            if tool != self.tool {
                self.leave(steps);
                self.tool = tool;
            }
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
            ("next", _) => {
                let next = steps.now().before(self.chosen);
                self.choose(steps, next);
            }
            _ => self.press(steps, placing, tag),
        }
        Some(Outcome::default())
    }

    fn press(&self, steps: &mut Steps<Drawing>, placing: &Placing, tag: &str) {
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
            (Drawn::Tap(point), DrawTool::Text) => match marked(steps, &point.mark_id) {
                Some(id) => self.choose(steps, Some(id)),
                None => return self.write_at(steps, drawing::place(point.x, point.y), placing),
            },
            (Drawn::Move(point), _) => {
                if let Some(id) = marked(steps, &point.mark_id) {
                    self.choose(steps, Some(id));
                    let to = drawing::place(point.x, point.y);
                    steps.change(|drawing| drawing.put(id, to, placing));
                }
            }
            (Drawn::Resize(resized), _) => {
                if let Some(id) = marked(steps, &resized.mark_id) {
                    self.choose(steps, Some(id));
                    steps.change(|drawing| drawing.resize(id, resized.size, placing));
                }
            }
            _ => {}
        }
        Outcome::default()
    }
}

fn refused(full: bool) -> Outcome {
    if full {
        Outcome::refuse(&words::draw_full(EN))
    } else {
        Outcome::default()
    }
}
