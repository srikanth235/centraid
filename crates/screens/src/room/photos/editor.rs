//! The editor (PhotoEditor, PhotoEditAdjust, PhotoEditFilters, PhotoEditDraw): one plan the tools share, held here
//! until Save, which asks the phone to draw it from the original and adds what it drew as a new photo
//! edited from this one. Nothing is written before that, and the original never is.

mod draw;
mod looks;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;

use super::super::attachments::{self, Made};
use super::super::blocks::{self, glyph};
use super::super::frame::room;
use super::super::mint_uuid_v7;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Handler, Sel};
use super::edit::frame::{Crop, Placing, Ratio};
use super::edit::steps::Steps;
use super::edit::{Original, Plan};
use super::{EN, original_at, send::MAX_BYTES, stored};
use crate::effect_reason;
use crate::strings::{fill, photo_editor as words, photos as library, shared};

const STAGE: &str = "edit/crop";
const RENDERED: &str = "rendered:";

enum EditSource {
    Store(String),
    OsLibrary(String),
}

fn edit_source(url: wire::ContentUrl) -> Option<EditSource> {
    match url.source() {
        wire::ContentSource::Store => url.path.map(EditSource::Store),
        wire::ContentSource::OsLibrary => Some(EditSource::OsLibrary(url.os_ref)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Crop,
    Adjust,
    Filters,
    Draw,
}

impl Tool {
    const PHOTO: [Self; 4] = [Self::Crop, Self::Adjust, Self::Filters, Self::Draw];

    fn id(self) -> &'static str {
        match self {
            Self::Crop => "crop",
            Self::Adjust => "adjust",
            Self::Filters => "filters",
            Self::Draw => "draw",
        }
    }

    fn name(self) -> String {
        match self {
            Self::Crop => words::edit_crop(EN),
            Self::Adjust => words::edit_adjust(EN),
            Self::Filters => words::edit_filters(EN),
            Self::Draw => words::edit_draw(EN),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Crop => "Crop",
            Self::Adjust => "Sliders",
            Self::Filters => "Filters",
            Self::Draw => "Pencil",
        }
    }
}

/// A render the phone was asked for and has not answered.
struct Saving {
    job: String,
    made: Made,
}

pub(super) struct PhotoEditor {
    id: String,
    plan: Plan,
    tool: Tool,
    looks: looks::Looks,
    draw: draw::Draw,
    /// The original without its colours, for as long as the member asks to see it.
    comparing: bool,
    /// What the vault and the phone say of the original; `None` before the first drawing.
    original: Option<Original>,
    measured: Option<wire::RoomPhotoMeasured>,
    saving: Option<Saving>,
}

impl PhotoEditor {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            plan: Plan::default(),
            tool: Tool::Crop,
            looks: looks::Looks::default(),
            draw: draw::Draw::default(),
            comparing: false,
            original: None,
            measured: None,
            saving: None,
        }
    }

    /// What the phone measured wins over what was written down when the photo was added.
    fn original_of(&self, photo: &reads::PhotoDetail) -> Original {
        let measured = self.measured.unwrap_or_default();
        let side = |measured: u32, stored: Option<i64>| {
            Some(measured)
                .filter(|side| *side > 0)
                .or_else(|| stored.and_then(|side| u32::try_from(side).ok()))
                .filter(|side| *side > 0)
        };
        Original {
            size: side(measured.width, photo.width).zip(side(measured.height, photo.height)),
        }
    }

    fn changed(&self) -> bool {
        self.plan.changes(&self.original.unwrap_or_default())
    }

    fn placing(&self, crop: Crop) -> Placing {
        crop.placing(self.original.and_then(|original| original.size))
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        self.draw.leave(&mut self.plan.drawing);
        let photo = match stored(e.door, &self.id) {
            Ok(photo) => photo,
            Err(why) => return Outcome::refuse(&why),
        };
        let original = self.original_of(&photo);
        if !self.plan.changes(&original) {
            return Outcome::refuse(&words::edit_nothing(EN));
        }
        if u64::try_from(photo.size).unwrap_or(u64::MAX) > MAX_BYTES {
            return Outcome::refuse(&shared::original_unavailable(EN));
        }
        let Some(source) = original_at(e.door, &photo).and_then(edit_source) else {
            return Outcome::refuse(&shared::original_unavailable(EN));
        };
        let (path, os_ref) = match source {
            EditSource::Store(path) => (path, String::new()),
            EditSource::OsLibrary(os_ref) => (String::new(), os_ref),
        };
        let crop = *self.plan.crop.now();
        let (crop_x_milli, crop_y_milli, crop_w_milli, crop_h_milli) = crop.milli(original.size);
        let size = original.size.map(|size| crop.saved(size, false));
        let stem = photo.title.trim();
        let stem = if stem.is_empty() {
            library::kind_photo(EN)
        } else {
            stem.to_owned()
        };
        let job = mint_uuid_v7(e.door.now_ms());
        self.saving = Some(Saving {
            job: job.clone(),
            made: Made { size },
        });
        let (out_width, out_height) = size.unwrap_or_default();
        Outcome::effect(
            &format!("{RENDERED}{job}"),
            wire::shell_effect::Kind::RenderEdit(Box::new(wire::ShellRenderEdit {
                path,
                os_ref,
                name: format!("{stem}.jpg"),
                quarters: crop.quarters % 4,
                straighten: crop.straighten,
                flip_horizontal: crop.flip,
                crop_x_milli,
                crop_y_milli,
                crop_w_milli,
                crop_h_milli,
                colours: Some(self.plan.colours()),
                drawing: self.drawn(crop),
                job_id: job,
                out_width,
                out_height,
                ..Default::default()
            })),
        )
    }

    fn rendered(&mut self, e: &mut Event<'_>, job: &str, input: &Input) -> Outcome {
        let Some(saving) = self.saving.take_if(|saving| saving.job == job) else {
            return Outcome::default();
        };
        if let Some(wire::shell_effect_result::Outcome::Failed(failed)) =
            super::super::export::effect_outcome(input)
            && !failed.cancelled
        {
            return Outcome::refuse(&if failed.reason == effect_reason::STORAGE_FULL {
                words::edit_save_full(EN)
            } else {
                words::edit_save_failed(EN)
            });
        }
        let Ok(file) = attachments::picked("edited", input) else {
            return Outcome::refuse(&words::edit_save_failed(EN));
        };
        let Some(file) = file else {
            return Outcome::default();
        };
        let mut outcome = attachments::add_edited(e, &self.id, file, saving.made);
        if let Some(status) = outcome.status.as_mut()
            && !status.refused
        {
            status.sentence = words::edit_saved(EN);
        }
        outcome
    }

    fn stage(
        &self,
        b: &mut Build<'_>,
        photo: &reads::PhotoDetail,
        original: &Original,
    ) -> wire::RoomBlock {
        let crop = *self.plan.crop.now();
        let (crop_x_milli, crop_y_milli, crop_w_milli, crop_h_milli) = crop.milli(original.size);
        let turned = original.size.map_or(1000, |size| {
            let (w, h) = crop.turned(size);
            super::aspect_milli(Some(w.into()), Some(h.into()))
        });
        let mut stage = wire::RoomPhotoCrop {
            selector_id: blocks::canvas(&mut b.sel, STAGE, "stage"),
            photo: Some(wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: photo.title.clone(),
                hue_key: "photos".to_owned(),
                ..Default::default()
            }),
            aspect_milli: turned,
            quarters: crop.quarters % 4,
            flip_horizontal: crop.flip,
            crop_x_milli,
            crop_y_milli,
            crop_w_milli,
            crop_h_milli,
            straighten: crop.straighten,
            finished_aspect_milli: (turned * crop_w_milli / crop_h_milli.max(1)).max(1),
            ..Default::default()
        };
        if self.tool == Tool::Crop {
            stage.stage = wire::RoomPhotoStage::Crop as i32;
            stage.hint = words::edit_crop_hint(EN);
            stage.colours = Some(self.plan.colours());
            let whole = Crop {
                frame: Some((0, 0, 1000, 1000)),
                ..crop
            };
            stage.drawing = self.drawn(whole);
            return blocks::photo_crop(stage);
        }
        if self.tool == Tool::Draw {
            stage.stage = wire::RoomPhotoStage::Draw as i32;
            stage.hint = self.draw.hint();
            stage.colours = Some(self.plan.colours());
            stage.drawing = Some(
                self.draw
                    .stage(self.plan.drawing.now(), &self.placing(crop)),
            );
            return blocks::photo_crop(stage);
        }
        stage.stage = wire::RoomPhotoStage::Finished as i32;
        stage.hint = words::edit_compare_hint(EN);
        stage.colours = Some(if self.comparing {
            Plan::default().colours()
        } else {
            self.plan.colours()
        });
        stage.drawing = (!self.comparing).then(|| self.drawn(crop)).flatten();
        let compare = if self.comparing {
            words::edit_compare_back(EN)
        } else {
            words::edit_compare_show(EN)
        };
        stage.compare = Some(blocks::action(
            &mut b.sel,
            "edit/compare",
            &compare,
            "Eye",
            Handler::Tag("compare".to_owned()),
        ));
        self.looks.dress(&mut stage, &self.plan, self.comparing);
        blocks::photo_crop(stage)
    }

    fn drawn(&self, crop: Crop) -> Option<wire::RoomPhotoDrawing> {
        let drawing = self.plan.drawing.now();
        drawing
            .drawn()
            .then(|| drawing.sent(&self.placing(crop), None, true))
    }

    fn crop_blocks(&self, b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
        let crop = self.plan.crop.now();
        let ratio = blocks::choice_block(wire::RoomChoice {
            tinted: true,
            ..blocks::choice(
                &mut b.sel,
                "edit/ratio",
                "",
                wire::RoomChoiceStyle::Segmented,
                false,
                Ratio::ALL
                    .into_iter()
                    .map(|ratio| blocks::option(ratio.id(), &ratio.name(), crop.ratio == ratio))
                    .collect(),
                "ratio",
            )
        });
        let straighten = blocks::photo_crop(wire::RoomPhotoCrop {
            selector_id: blocks::canvas(&mut b.sel, "edit/straighten", "stage"),
            straighten: crop.straighten,
            straighten_label: fill(
                &words::edit_straighten(EN),
                &[("degrees", &signed_degrees(i64::from(crop.straighten)))],
            ),
            slider_only: true,
            ..self.crop_now()
        });
        let keys = blocks::key_row(vec![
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
            self.reset(&mut b.sel),
        ]);
        vec![ratio, straighten, keys]
    }

    fn crop_now(&self) -> wire::RoomPhotoCrop {
        let crop = self.plan.crop.now();
        let size = self.original.and_then(|original| original.size);
        let (crop_x_milli, crop_y_milli, crop_w_milli, crop_h_milli) = crop.milli(size);
        wire::RoomPhotoCrop {
            quarters: crop.quarters % 4,
            flip_horizontal: crop.flip,
            crop_x_milli,
            crop_y_milli,
            crop_w_milli,
            crop_h_milli,
            ..Default::default()
        }
    }

    fn reset(&self, sel: &mut Sel) -> wire::RoomAction {
        let mut reset = blocks::action(
            sel,
            "edit/reset",
            &words::edit_reset(EN),
            "Reset",
            Handler::Tag("reset".to_owned()),
        );
        reset.enabled = self.plan.is_set();
        reset
    }

    /// The open tool's own steps, and the whole plan's Reset where the tool draws none.
    fn history(&self, sel: &mut Sel) -> wire::RoomBlock {
        let (can_undo, can_redo) = match self.tool {
            Tool::Crop => able(&self.plan.crop),
            Tool::Adjust => able(&self.plan.adjust),
            Tool::Filters => able(&self.plan.look),
            Tool::Draw => able(&self.plan.drawing),
        };
        let mut undo = blocks::action(
            sel,
            "edit/undo",
            &shared::undo_label(EN),
            "Undo",
            Handler::Tag("undo".to_owned()),
        );
        undo.enabled = can_undo;
        let mut redo = blocks::action(
            sel,
            "edit/redo",
            &shared::redo_label(EN),
            "Redo",
            Handler::Tag("redo".to_owned()),
        );
        redo.enabled = can_redo;
        let mut keys = vec![undo, redo];
        if self.tool != Tool::Crop {
            keys.push(self.reset(sel));
        }
        blocks::toolbar(keys)
    }

    fn tabs(&self, sel: &mut Sel) -> wire::RoomBlock {
        let tabs = Tool::PHOTO
            .into_iter()
            .map(|tool| wire::RoomAction {
                primary: tool == self.tool,
                ..blocks::action(
                    sel,
                    &format!("edit/tool/{}", tool.id()),
                    &tool.name(),
                    tool.icon(),
                    Handler::Tag(format!("tool:{}", tool.id())),
                )
            })
            .collect();
        blocks::tabs(&words::edit_tools(EN), tabs)
    }

    fn step(&mut self, back: bool) {
        fn go<T: Clone + PartialEq>(steps: &mut Steps<T>, back: bool) {
            if back {
                steps.undo();
            } else {
                steps.redo();
            }
        }
        match self.tool {
            Tool::Crop => go(&mut self.plan.crop, back),
            Tool::Adjust => go(&mut self.plan.adjust, back),
            Tool::Filters => go(&mut self.plan.look, back),
            Tool::Draw => go(&mut self.plan.drawing, back),
        }
    }
}

fn able<T: Clone + PartialEq>(steps: &Steps<T>) -> (bool, bool) {
    (steps.can_undo(), steps.can_redo())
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
                    .back(&mut b.sel, &library::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = photo.filter(|photo| photo.form == "photo") else {
            return room(wire::RoomKind::Editor, &self.key())
                .title(&title)
                .back(&mut b.sel, &library::title(EN))
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &words::edit_not_supported(EN),
                    None,
                )])
                .build();
        };
        let original = self.original_of(&photo);
        self.original = Some(original);

        let mut content = vec![self.stage(b, &photo, &original)];
        content.extend(match self.tool {
            Tool::Crop => self.crop_blocks(b),
            Tool::Adjust => self.looks.adjust(&mut b.sel, &self.plan),
            Tool::Filters => self.looks.filters(&mut b.sel, &self.plan, &photo),
            Tool::Draw => self.draw.blocks(b, self.plan.drawing.now()),
        });
        content.push(self.history(&mut b.sel));
        content.push(blocks::footer(&if self.saving.is_some() {
            words::edit_saving_photo(EN)
        } else {
            words::edit_saves_photo(EN)
        }));
        content.push(self.tabs(&mut b.sel));

        let mut built = room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .back(&mut b.sel, &shared::kit_cancel(EN))
            .key(
                &mut b.sel,
                "header/save",
                wire::RoomKeyRole::Verb,
                "",
                &shared::kit_save(EN),
                Handler::Tag("save".to_owned()),
            )
            .ready(content)
            .build();
        if let Some(header) = built.header.as_mut() {
            for key in &mut header.keys {
                key.enabled = self.changed() && self.saving.is_none();
            }
        }
        built
    }

    fn unsaved(&self, _: &super::super::ui::Ui) -> bool {
        self.changed()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        use wire::room_canvas_event::Kind as Canvas;
        if let Some(job) = tag.strip_prefix(RENDERED) {
            return self.rendered(e, job, input);
        }
        if let Input::Canvas(Canvas::PhotoMeasured(measured)) = input {
            self.measured = Some(*measured);
            return Outcome::default();
        }
        if self.saving.is_some() {
            return Outcome::default();
        }
        if tag == "compare" {
            self.comparing = !self.comparing;
            return Outcome::default();
        }
        self.comparing = false;
        if let Some(outcome) = self.looks.on(&mut self.plan, tag, input) {
            return outcome;
        }
        if self.tool == Tool::Draw {
            let placing = self.placing(*self.plan.crop.now());
            if let Some(outcome) = self.draw.on(&mut self.plan.drawing, &placing, tag, input) {
                return outcome;
            }
        }
        let size = self.original.and_then(|original| original.size);
        match (tag, input) {
            ("stage", Input::Canvas(Canvas::PhotoCrop(sent))) => {
                self.plan.crop.change(|crop| crop.accept(sent, size, false));
            }
            ("ratio", Input::Option(id)) => self.plan.crop.change(|crop| {
                crop.ratio = Ratio::of(id);
                crop.frame = None;
            }),
            ("rotate", _) => self.plan.crop.change(|crop| {
                crop.quarters = (crop.quarters + 1) % 4;
                crop.frame = None;
            }),
            ("flip", _) => self.plan.crop.change(|crop| crop.flip = !crop.flip),
            ("reset", _) => self.plan.reset(),
            ("undo" | "redo", _) => self.step(tag == "undo"),
            ("save", _) => return self.save(e),
            _ => {
                if let Some(tool) = tag
                    .strip_prefix("tool:")
                    .and_then(|id| Tool::PHOTO.into_iter().find(|tool| tool.id() == id))
                {
                    self.draw.leave(&mut self.plan.drawing);
                    self.tool = tool;
                }
            }
        }
        Outcome::default()
    }
}

/// "+3°", "−12°", "0°": the sign shown when there is one, a true minus.
fn signed_degrees(degrees: i64) -> String {
    format!("{}°", signed(degrees))
}

fn signed(value: i64) -> String {
    match value {
        0 => "0".to_owned(),
        1.. => format!("+{value}"),
        _ => format!("\u{2212}{}", value.unsigned_abs()),
    }
}
