//! The member's signature: drawn here, or the one kept sealed in the vault. The page under it is
//! told which.

use centraid_api_proto::core_v1 as wire;
use centraid_vault::pdf::{Drawing, MAX_POINTS, Point, SIGNATURE_INK, SavedSignature};
use serde_json::json;

use super::super::blocks;
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::super::ui::Ui;
use super::{rgb, thin, words};
use crate::strings::{Locale, shared};

const EN: Locale = Locale::En;
pub(super) const ANSWER: &str = "signature:";
/// The pad's width over its height, which gives a drawing back its shape.
const PAD: f64 = 1.556;

pub(super) struct Signature {
    id: String,
    strokes: Vec<Vec<Point>>,
    keep: bool,
    saved: Option<Result<SavedSignature, String>>,
}

impl Signature {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            strokes: Vec::new(),
            keep: true,
            saved: None,
        }
    }

    fn kept(&self) -> Option<&SavedSignature> {
        self.saved.as_ref()?.as_ref().ok()
    }

    fn drawing(&self) -> Drawing {
        Drawing {
            strokes: thin(&self.strokes, MAX_POINTS),
        }
    }

    fn take(&self, e: &Event<'_>) -> Outcome {
        let drawing = self.drawing();
        if let Err(why) = drawing.validate() {
            return Outcome::refuse(&why.to_string());
        }
        let answer = Outcome::answer(&answer(&drawing));
        let Some(saved) = self.kept().filter(|_| self.keep) else {
            return answer;
        };
        let kept = e.door.seal_pdf_signature(&drawing).and_then(|sealed| {
            e.door.act(&Act::new(
                "document.set_signature",
                json!({ "expected_rev": saved.rev, "sealed": sealed }),
            ))
        });
        match kept {
            Ok(done) => Outcome {
                nav: answer.nav,
                ..Outcome::done(&done.sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn answer(drawing: &Drawing) -> String {
    format!(
        "{ANSWER}{}",
        serde_json::to_string(drawing).unwrap_or_default()
    )
}

/// A drawing cut to what was drawn, and its width over its height.
pub(super) fn cut(drawing: &Drawing) -> (Drawing, f64) {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for point in drawing.strokes.iter().flatten() {
        for side in 0..2 {
            low[side] = low[side].min(point[side]);
            high[side] = high[side].max(point[side]);
        }
    }
    let drawn = [(high[0] - low[0]) * PAD, high[1] - low[1]];
    let size = [
        drawn[0].max(drawn[1] * 0.25).max(0.02),
        drawn[1].max(drawn[0] * 0.1).max(0.02),
    ];
    let scale = [PAD, 1.0];
    let strokes = drawing
        .strokes
        .iter()
        .map(|stroke| {
            stroke
                .iter()
                .map(|point| {
                    [0, 1].map(|side| {
                        let inset = (size[side] - drawn[side]) / 2.0;
                        (((point[side] - low[side]) * scale[side] + inset) / size[side])
                            .clamp(0.0, 1.0)
                    })
                })
                .collect()
        })
        .collect();
    (Drawing { strokes }, size[0] / size[1])
}

fn milli(ratio: f64) -> u32 {
    (ratio * 1000.0).round() as u32
}

impl RoomScreen for Signature {
    fn key(&self) -> String {
        super::route(&self.id, "signature")
    }

    fn invalidate_reads(&mut self) {
        self.saved = None;
    }

    fn clear_ephemeral(&mut self) {
        self.strokes.clear();
        self.saved = None;
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.watch(&["pdf_signature"]);
        let saved = self
            .saved
            .get_or_insert_with(|| b.door.pdf_signature().map_err(|refused| refused.0));
        let ink = rgb(SIGNATURE_INK);
        let pad = blocks::block(wire::room_block::Kind::Signature(wire::RoomSignature {
            selector_id: b.sel.on("pad", Handler::Tag("pad".to_owned())),
            pad: true,
            strokes: super::strokes(&self.strokes),
            aspect_milli: milli(PAD),
            rgb: ink,
            hint: words::signature_pad(EN),
            remove: Some(wire::RoomAction {
                enabled: !self.strokes.is_empty(),
                ..blocks::action(
                    &mut b.sel,
                    "pad/clear",
                    &words::signature_clear(EN),
                    "",
                    Handler::Tag("clear".to_owned()),
                )
            }),
            a11y_label: words::signature_pad(EN),
        }));
        let mut content = vec![pad];
        match saved {
            Err(sentence) => content.push(blocks::quiet(sentence)),
            Ok(saved) => {
                let keep = blocks::row(
                    &mut b.sel,
                    "keep",
                    &words::signature_keep(EN),
                    Handler::Tag("keep".to_owned()),
                )
                .meta(&words::signature_keep_note(EN))
                .toggle(self.keep)
                .into_block();
                content.push(
                    blocks::section(&mut b.sel, "section/keep", "")
                        .style(wire::RoomSectionStyle::Card)
                        .block(keep)
                        .into_block(),
                );
                if let Some(drawing) = &saved.drawing {
                    let (drawing, ratio) = cut(drawing);
                    let kept =
                        blocks::block(wire::room_block::Kind::Signature(wire::RoomSignature {
                            selector_id: b.sel.on("saved", Handler::Tag("saved".to_owned())),
                            pad: false,
                            strokes: super::strokes(&drawing.strokes),
                            aspect_milli: milli(ratio),
                            rgb: ink,
                            hint: String::new(),
                            remove: Some(blocks::action(
                                &mut b.sel,
                                "saved/remove",
                                &words::signature_remove(EN),
                                "X",
                                Handler::Tag("forget".to_owned()),
                            )),
                            a11y_label: words::signature_saved_use(EN),
                        }));
                    content.push(
                        blocks::section(&mut b.sel, "section/saved", &words::signature_saved(EN))
                            .style(wire::RoomSectionStyle::Card)
                            .block(kept)
                            .into_block(),
                    );
                }
            }
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::signature(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .verb(
                &mut b.sel,
                &words::signature_use(EN),
                self.drawing().validate().is_ok(),
                Handler::Tag("use".to_owned()),
            )
            .ready(content)
            .build()
    }

    fn unsaved(&self, _: &Ui) -> bool {
        false
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("pad", Input::Canvas(wire::room_canvas_event::Kind::PdfDrawn(drawn))) => {
                let stroke: Vec<Point> = drawn
                    .stroke
                    .iter()
                    .flat_map(|stroke| &stroke.points)
                    .filter(|point| point.x.is_finite() && point.y.is_finite())
                    .map(|point| [point.x.clamp(0.0, 1.0), point.y.clamp(0.0, 1.0)])
                    .collect();
                if stroke.len() > 1 {
                    self.strokes.push(stroke);
                }
            }
            ("clear", _) => self.strokes.clear(),
            ("keep", _) => self.keep = !self.keep,
            ("use", _) => return self.take(e),
            ("saved", _) => {
                if let Some(drawing) = self.kept().and_then(|saved| saved.drawing.as_ref()) {
                    return Outcome::answer(&answer(drawing));
                }
            }
            ("forget", _) => {
                if let Some(saved) = self.kept() {
                    let act = Act::new(
                        "document.set_signature",
                        json!({ "expected_rev": saved.rev, "sealed": null }),
                    );
                    let outcome = match e.door.act(&act) {
                        Ok(done) => Outcome::done(&done.sentence, done.undo),
                        Err(refused) => Outcome::refuse(&refused.0),
                    };
                    self.saved = None;
                    return outcome;
                }
            }
            _ => {}
        }
        Outcome::default()
    }
}
