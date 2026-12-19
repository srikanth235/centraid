//! Crop and rotate (PhotoEditor): a plan of ratio, crop, quarter turns, straighten and a flip, held
//! here until Save new photo, which asks the shell to draw the edit from the original and adds what it drew as a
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

enum EditSource {
    Store(String),
    OsLibrary(String),
}

fn edit_source(url: &wire::ContentUrl) -> Option<EditSource> {
    match wire::ContentSource::try_from(url.source).ok()? {
        wire::ContentSource::Store
            if url.path.as_deref().is_some_and(|path| !path.is_empty())
                && url.os_ref.is_empty() =>
        {
            Some(EditSource::Store(url.path.clone()?))
        }
        wire::ContentSource::OsLibrary
            if url.path.as_deref().is_none_or(str::is_empty) && !url.os_ref.is_empty() =>
        {
            Some(EditSource::OsLibrary(url.os_ref.clone()))
        }
        _ => None,
    }
}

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

/// The smallest side a crop keeps, in thousandths of the turned frame.
const MIN_CROP_MILLI: u32 = 50;
const MAX_STRAIGHTEN: i32 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Plan {
    ratio: Ratio,
    quarters: u32,
    flip: bool,
    /// The frame the member dragged or pinched to, in thousandths: left, top, width, height.
    crop: Option<(u32, u32, u32, u32)>,
    straighten: i32,
}

impl Plan {
    fn edited(self) -> bool {
        self != Self::default()
    }

    /// A crop the canvas sent, kept inside the turned frame and no smaller than the least side.
    fn accept(&mut self, crop: &wire::RoomPhotoCropped) {
        let side = |value: u32| value.clamp(MIN_CROP_MILLI, 1000);
        let (w, h) = (side(crop.crop_w_milli), side(crop.crop_h_milli));
        let x = crop.crop_x_milli.min(1000 - w);
        let y = crop.crop_y_milli.min(1000 - h);
        self.crop = Some((x, y, w, h));
        self.straighten = crop.straighten.clamp(-MAX_STRAIGHTEN, MAX_STRAIGHTEN);
    }

    /// The crop in the turned frame, in thousandths of it: the member's own frame, else the
    /// centred rectangle of the chosen ratio.
    fn crop_milli(self, width: Option<i64>, height: Option<i64>) -> (u32, u32, u32, u32) {
        if let Some(crop) = self.crop {
            return crop;
        }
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

    /// What the plan changes, as one sentence: "Cropped to 1 : 1, rotated +93°". Nothing changed
    /// says nothing.
    fn status(self) -> String {
        let mut parts = Vec::new();
        if self.ratio != Ratio::Original {
            parts.push(fill(
                &words::edit_status_crop(EN),
                &[("ratio", &self.ratio.name())],
            ));
        } else if self.crop.is_some() {
            parts.push(words::edit_status_cropped(EN));
        }
        let turned = i64::from(self.quarters % 4) * 90 + i64::from(self.straighten);
        if turned != 0 {
            let degrees = signed_degrees(turned);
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
        if u64::try_from(photo.size).unwrap_or(u64::MAX) > SEND_COPY_MAX_BYTES {
            return Outcome::refuse(&shared::original_unavailable(EN));
        }
        let located = e.door.call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs: vec![wire::ContentRef {
                    content_id: photo.blob.clone(),
                    owner_type: "photo".to_owned(),
                    owner_id: photo.id.clone(),
                    picture: false,
                    tile: false,
                }],
            })),
        });
        let source = match located.map(|response| response.kind) {
            Ok(Some(wire::response::Kind::ContentUrls(urls))) => urls
                .urls
                .into_iter()
                .find(|url| url.content_id == photo.blob)
                .as_ref()
                .and_then(edit_source),
            _ => None,
        };
        let Some(source) = source else {
            return Outcome::refuse(&shared::original_unavailable(EN));
        };
        let (path, os_ref) = match source {
            EditSource::Store(path) => (path, String::new()),
            EditSource::OsLibrary(os_ref) => (String::new(), os_ref),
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
                os_ref,
                name: format!("{stem}.jpg"),
                quarters: self.plan.quarters % 4,
                straighten: self.plan.straighten,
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

        let aspect = super::aspect_milli(photo.width, photo.height);
        let turned_aspect = if self.plan.quarters % 2 == 1 && aspect > 0 {
            1_000_000 / aspect
        } else {
            aspect
        };
        let (crop_x_milli, crop_y_milli, crop_w_milli, crop_h_milli) =
            self.plan.crop_milli(photo.width, photo.height);
        let crop = blocks::photo_crop(wire::RoomPhotoCrop {
            selector_id: blocks::canvas(&mut b.sel, "edit/crop", "crop"),
            photo: Some(wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: photo.title.clone(),
                hue_key: "photos".to_owned(),
                ..Default::default()
            }),
            aspect_milli: turned_aspect,
            quarters: self.plan.quarters % 4,
            flip_horizontal: self.plan.flip,
            crop_x_milli,
            crop_y_milli,
            crop_w_milli,
            crop_h_milli,
            straighten: self.plan.straighten,
            hint: words::edit_crop_hint(EN),
            straighten_label: String::new(),
            slider_only: false,
        });
        let slider = blocks::photo_crop(wire::RoomPhotoCrop {
            selector_id: blocks::canvas(&mut b.sel, "edit/straighten", "crop"),
            aspect_milli: turned_aspect,
            quarters: self.plan.quarters % 4,
            flip_horizontal: self.plan.flip,
            crop_x_milli,
            crop_y_milli,
            crop_w_milli,
            crop_h_milli,
            straighten: self.plan.straighten,
            straighten_label: fill(
                &words::edit_straighten(EN),
                &[("degrees", &signed_degrees(i64::from(self.plan.straighten)))],
            ),
            slider_only: true,
            ..Default::default()
        });
        let mut content = vec![
            crop,
            blocks::choice_block(wire::RoomChoice {
                tinted: true,
                ..blocks::choice(
                    &mut b.sel,
                    "edit/ratio",
                    "",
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
                )
            }),
        ];
        let status = self.plan.status();
        if !status.is_empty() {
            content.push(blocks::strong(&status));
        }
        content.push(slider);
        let tools = vec![
            blocks::action(
                &mut b.sel,
                "edit/rotate",
                &words::edit_rotate(EN),
                "Refresh",
                Handler::Tag("rotate".to_owned()),
            ),
            blocks::action(
                &mut b.sel,
                "edit/flip",
                &words::edit_flip(EN),
                "Flip",
                Handler::Tag("flip".to_owned()),
            ),
            blocks::action(
                &mut b.sel,
                "edit/reset",
                &words::edit_reset(EN),
                "Reset",
                Handler::Tag("reset".to_owned()),
            ),
        ];
        content.push(blocks::key_row(tools));
        content.push(blocks::prose(&words::edit_explanation(EN)));
        let local = capture_local(b.door, &photo);
        if !local.stamp.is_empty() {
            content.push(blocks::prose(&fill(
                &words::edit_from_dated(EN),
                &[("date", &stamp_date(short_day(&local.stamp)))],
            )));
        }

        let mut built = room(wire::RoomKind::Editor, &self.key())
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
            .build();
        if let Some(header) = built.header.as_mut() {
            for key in &mut header.keys {
                key.enabled = self.plan.edited();
            }
        }
        built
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
            ("crop", Input::Canvas(wire::room_canvas_event::Kind::PhotoCrop(crop))) => {
                self.plan.accept(crop);
            }
            ("ratio", Input::Option(id)) => {
                self.plan.ratio = Ratio::of(id);
                self.plan.crop = None;
            }
            ("rotate", _) => {
                self.plan.quarters = (self.plan.quarters + 1) % 4;
                self.plan.crop = None;
            }
            ("flip", _) => self.plan.flip = !self.plan.flip,
            ("reset", _) => self.plan = Plan::default(),
            ("save", _) => return self.save(e),
            _ => {}
        }
        Outcome::default()
    }
}

/// "+3°", "−12°", "0°": the sign shown when there is one, a true minus.
fn signed_degrees(degrees: i64) -> String {
    if degrees == 0 {
        "0°".to_owned()
    } else if degrees < 0 {
        format!("\u{2212}{}°", degrees.unsigned_abs())
    } else {
        format!("+{degrees}°")
    }
}

#[cfg(test)]
mod tests {
    use super::{EditSource, Plan, Ratio, edit_source};
    use centraid_api_proto::core_v1 as wire;

    #[test]
    fn edit_source_keeps_store_paths_and_opaque_library_refs_separate() {
        assert!(matches!(
            edit_source(&wire::ContentUrl {
                source: wire::ContentSource::Store as i32,
                path: Some("/vault/held/original".to_owned()),
                ..Default::default()
            }),
            Some(EditSource::Store(path)) if path == "/vault/held/original"
        ));
        assert!(matches!(
            edit_source(&wire::ContentUrl {
                source: wire::ContentSource::OsLibrary as i32,
                os_ref: "opaque-asset#r1700000000000".to_owned(),
                ..Default::default()
            }),
            Some(EditSource::OsLibrary(reference)) if reference == "opaque-asset#r1700000000000"
        ));
        assert!(
            edit_source(&wire::ContentUrl {
                source: wire::ContentSource::OsLibrary as i32,
                path: Some("/untrusted/path".to_owned()),
                os_ref: "opaque-asset".to_owned(),
                ..Default::default()
            })
            .is_none()
        );
    }

    #[test]
    fn a_dragged_crop_stays_inside_the_frame_and_wins_over_the_ratio() {
        let mut plan = Plan {
            ratio: Ratio::Square,
            ..Plan::default()
        };
        plan.accept(&centraid_api_proto::core_v1::RoomPhotoCropped {
            crop_x_milli: 900,
            crop_y_milli: 0,
            crop_w_milli: 400,
            crop_h_milli: 10,
            straighten: 40,
        });
        assert_eq!(plan.crop, Some((600, 0, 400, 50)));
        assert_eq!(plan.straighten, 15);
        assert_eq!(plan.crop_milli(Some(4000), Some(3000)), (600, 0, 400, 50));
        assert_eq!(plan.status(), "Cropped to 1 : 1, rotated +15°");
    }

    #[test]
    fn a_free_crop_and_a_tilt_say_so() {
        let mut plan = Plan::default();
        plan.accept(&centraid_api_proto::core_v1::RoomPhotoCropped {
            crop_x_milli: 100,
            crop_y_milli: 100,
            crop_w_milli: 800,
            crop_h_milli: 800,
            straighten: -3,
        });
        assert_eq!(plan.status(), "Cropped, rotated \u{2212}3°");
    }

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
            ..Plan::default()
        };
        assert_eq!(
            plan.status(),
            "Cropped to 1 : 1, rotated +90°, flipped left to right"
        );
    }
}
