//! Crop and rotate (PhotoEditor): a plan of ratio, quarter turns and a flip, held here until Save
//! new photo, which asks the shell to draw the edit from the original and adds what it drew as a
//! new photo edited from this one. Nothing is written before that, and the original never is.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;

use super::super::blocks::{self, glyph};
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::Handler;
use super::{EN, SEND_COPY_MAX_BYTES, capture_local, short_day, stamp_date};
use crate::strings::{fill, photos as words, shared};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Ratio {
    #[default]
    Original,
    Square,
    ThreeTwo,
}

impl Ratio {
    fn of(id: &str) -> Self {
        match id {
            "square" => Self::Square,
            "three-two" => Self::ThreeTwo,
            _ => Self::Original,
        }
    }

    fn value(self) -> Option<f64> {
        match self {
            Self::Original => None,
            Self::Square => Some(1.0),
            Self::ThreeTwo => Some(1.5),
        }
    }

    fn name(self) -> String {
        match self {
            Self::Original => words::edit_ratio_original(EN),
            Self::Square => words::edit_ratio_square(EN),
            Self::ThreeTwo => words::edit_ratio_three_two(EN),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Plan {
    ratio: Ratio,
    quarters: u32,
    flip: bool,
}

impl Plan {
    fn edited(self) -> bool {
        self != Self::default()
    }

    /// The centred rectangle of the chosen ratio in the turned frame, in thousandths of it.
    fn crop_milli(self, width: Option<i64>, height: Option<i64>) -> (u32, u32, u32, u32) {
        let (Some(ratio), Some(w), Some(h)) = (self.ratio.value(), width, height) else {
            return (0, 0, 1000, 1000);
        };
        if w <= 0 || h <= 0 {
            return (0, 0, 1000, 1000);
        }
        let (w, h) = if self.quarters % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        };
        let frame = w as f64 / h as f64;
        let milli = |fraction: f64| (fraction * 1000.0).round() as u32;
        if ratio >= frame {
            let side = frame / ratio;
            (0, milli((1.0 - side) / 2.0), 1000, milli(side))
        } else {
            let side = ratio / frame;
            (milli((1.0 - side) / 2.0), 0, milli(side), 1000)
        }
    }

    /// What the plan changes, as one sentence: "Cropped to 1 : 1, rotated +90°". Nothing changed
    /// says nothing.
    fn status(self) -> String {
        let mut parts = Vec::new();
        if self.ratio != Ratio::Original {
            parts.push(fill(
                &words::edit_status_crop(EN),
                &[("ratio", &self.ratio.name())],
            ));
        }
        if !self.quarters.is_multiple_of(4) {
            let degrees = format!("+{}°", (self.quarters % 4) * 90);
            parts.push(fill(
                &words::edit_status_rotate(EN),
                &[("degrees", &degrees)],
            ));
        }
        if self.flip {
            parts.push(words::edit_status_flip(EN));
        }
        let mut sentence = String::new();
        for (at, part) in parts.iter().enumerate() {
            if at == 0 {
                sentence.push_str(part);
                continue;
            }
            sentence.push_str(", ");
            let mut letters = part.chars();
            if let Some(first) = letters.next() {
                sentence.extend(first.to_lowercase());
                sentence.push_str(letters.as_str());
            }
        }
        sentence
    }
}

pub(super) struct PhotoEditor {
    id: String,
    plan: Plan,
}

impl PhotoEditor {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            plan: Plan::default(),
        }
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        if !self.plan.edited() {
            return Outcome::refuse(&words::edit_nothing(EN));
        }
        let reader = match e.door.reader() {
            Ok(reader) => reader,
            Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
        };
        let photo = match reader.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
        };
        let Some(photo) = photo else {
            return Outcome::refuse(&words::not_found(EN));
        };
        let Ok(bytes) = e.door.held_bytes(&photo.blob, SEND_COPY_MAX_BYTES) else {
            return Outcome::refuse(&shared::original_unavailable(EN));
        };
        let Ok(path) = e.door.stage_export(&bytes) else {
            return Outcome::refuse(&shared::export_prepare_failed(EN));
        };
        let (crop_x_milli, crop_y_milli, crop_w_milli, crop_h_milli) =
            self.plan.crop_milli(photo.width, photo.height);
        let stem = photo.title.trim();
        let stem = if stem.is_empty() {
            words::kind_photo(EN)
        } else {
            stem.to_owned()
        };
        Outcome::effect(
            &super::super::attachments::edited_tag(&self.id),
            wire::shell_effect::Kind::RenderEdit(wire::ShellRenderEdit {
                path,
                name: format!("{stem}.jpg"),
                quarters: self.plan.quarters % 4,
                straighten: 0,
                flip_horizontal: self.plan.flip,
                crop_x_milli,
                crop_y_milli,
                crop_w_milli,
                crop_h_milli,
            }),
        )
    }
}

impl RoomScreen for PhotoEditor {
    fn key(&self) -> String {
        format!("photos/photo/{}/edit", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = words::editor_title(EN);
        let photo = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&title)
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = photo.filter(|photo| photo.form == "photo") else {
            return room(wire::RoomKind::Editor, &self.key())
                .title(&title)
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &words::edit_not_a_photo(EN),
                    "",
                    None,
                )])
                .build();
        };

        let mut picture = blocks::media(
            &mut b.sel,
            "edit/photo",
            wire::RoomMediaKind::Image,
            wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: photo.title.clone(),
                hue_key: "photos".to_owned(),
            },
            Handler::Tag("photo".to_owned()),
        );
        picture.aspect_milli = super::aspect_milli(photo.width, photo.height);
        let mut content = vec![
            blocks::media_block(picture),
            blocks::choice_block(blocks::choice(
                &mut b.sel,
                "edit/ratio",
                &words::edit_crop(EN),
                wire::RoomChoiceStyle::Segmented,
                false,
                [
                    ("original", Ratio::Original),
                    ("square", Ratio::Square),
                    ("three-two", Ratio::ThreeTwo),
                ]
                .into_iter()
                .map(|(id, ratio)| blocks::option(id, &ratio.name(), self.plan.ratio == ratio))
                .collect(),
                "ratio",
            )),
        ];
        let status = self.plan.status();
        if !status.is_empty() {
            content.push(blocks::prose(&status));
        }
        let mut tools = vec![
            blocks::row(
                &mut b.sel,
                "edit/rotate",
                &words::edit_rotate(EN),
                Handler::Tag("rotate".to_owned()),
            )
            .mark(blocks::glyph_mark("Refresh", "photos"))
            .into_block(),
            blocks::row(
                &mut b.sel,
                "edit/flip",
                &words::edit_flip(EN),
                Handler::Tag("flip".to_owned()),
            )
            .into_block(),
        ];
        if self.plan.edited() {
            tools.push(
                blocks::row(
                    &mut b.sel,
                    "edit/reset",
                    &words::edit_reset(EN),
                    Handler::Tag("reset".to_owned()),
                )
                .mark(blocks::glyph_mark("Reset", "photos"))
                .into_block(),
            );
        }
        content.push(
            blocks::section(&mut b.sel, "edit/tools", "")
                .blocks(tools)
                .into_block(),
        );
        content.push(blocks::prose(&words::edit_explanation(EN)));
        let local = capture_local(b.door, &photo);
        if !local.stamp.is_empty() {
            content.push(blocks::prose(&fill(
                &words::edit_from_dated(EN),
                &[("date", &stamp_date(short_day(&local.stamp)))],
            )));
        }

        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "header/save",
                wire::RoomKeyRole::Verb,
                "",
                &words::edit_save(EN),
                Handler::Tag("save".to_owned()),
            )
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(mut outcome) = super::super::attachments::handle(e, tag, input) {
            if let Some(status) = outcome.status.as_mut()
                && !status.refused
            {
                status.sentence = words::edit_saved(EN);
                outcome.nav = super::super::screen::Nav::Pop;
            }
            return outcome;
        }
        match (tag, input) {
            ("ratio", Input::Option(id)) => self.plan.ratio = Ratio::of(id),
            ("rotate", _) => self.plan.quarters = (self.plan.quarters + 1) % 4,
            ("flip", _) => self.plan.flip = !self.plan.flip,
            ("reset", _) => self.plan = Plan::default(),
            ("save", _) => return self.save(e),
            _ => {}
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, Ratio};

    #[test]
    fn a_ratio_crops_the_middle_of_the_turned_frame() {
        let square = Plan {
            ratio: Ratio::Square,
            ..Plan::default()
        };
        assert_eq!(
            square.crop_milli(Some(4000), Some(3000)),
            (125, 0, 750, 1000)
        );
        let turned = Plan {
            quarters: 1,
            ..square
        };
        assert_eq!(
            turned.crop_milli(Some(4000), Some(3000)),
            (0, 125, 1000, 750)
        );
        let wide = Plan {
            ratio: Ratio::ThreeTwo,
            ..Plan::default()
        };
        assert_eq!(wide.crop_milli(Some(4000), Some(3000)), (0, 56, 1000, 889));
        assert_eq!(
            Plan::default().crop_milli(Some(4000), Some(3000)),
            (0, 0, 1000, 1000)
        );
        assert_eq!(square.crop_milli(None, None), (0, 0, 1000, 1000));
    }

    #[test]
    fn the_status_says_what_changed_in_one_sentence() {
        assert_eq!(Plan::default().status(), "");
        let plan = Plan {
            ratio: Ratio::Square,
            quarters: 1,
            flip: true,
        };
        assert_eq!(
            plan.status(),
            "Cropped to 1 : 1, rotated +90°, flipped left to right"
        );
    }
}
