//! The editor (PhotoEditor, PhotoEditAdjust, PhotoEditFilters, PhotoEditDraw, VideoTrim,
//! VideoEditCrop, VideoEditAdjust, VideoEditFilters, VideoEditSaving): one plan the tools share, held
//! here until Save, which asks the phone to draw it from the original and adds what it drew as a new
//! photo or video edited from this one. Nothing is written before that, and the original never is.

mod draw;
mod film;
mod looks;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;

use super::super::attachments::{self, Made};
use super::super::blocks::{self, glyph};
use super::super::door::Door;
use super::super::frame::room;
use super::super::mint_uuid_v7;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Handler, Sel};
use super::edit::frame::{Crop, MAX_STRAIGHTEN, Placing, Ratio};
use super::edit::steps::Steps;
use super::edit::{Original, Plan};
use super::{EN, draft_key, original_at, send::MAX_BYTES, stored};
use crate::effect_reason;
use crate::strings::{photo_editor as words, photos as library, shared};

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
    Trim,
    Crop,
    Adjust,
    Filters,
    Draw,
}

impl Tool {
    const PHOTO: [Self; 4] = [Self::Crop, Self::Adjust, Self::Filters, Self::Draw];
    const VIDEO: [Self; 4] = [Self::Trim, Self::Crop, Self::Adjust, Self::Filters];

    fn of(video: bool) -> [Self; 4] {
        if video { Self::VIDEO } else { Self::PHOTO }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Trim => "trim",
            Self::Crop => "crop",
            Self::Adjust => "adjust",
            Self::Filters => "filters",
            Self::Draw => "draw",
        }
    }

    fn name(self) -> String {
        match self {
            Self::Trim => words::edit_trim(EN),
            Self::Crop => words::edit_crop(EN),
            Self::Adjust => words::edit_adjust(EN),
            Self::Filters => words::edit_filters(EN),
            Self::Draw => words::edit_draw(EN),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Trim => "Scissors",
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
    permille: u32,
}

pub(super) struct PhotoEditor {
    id: String,
    plan: Plan,
    /// `None` until the member picks one: a photo opens on Crop and a video on Trim.
    tool: Option<Tool>,
    looks: looks::Looks,
    draw: draw::Draw,
    /// The original without its colours, for as long as the member asks to see it.
    comparing: bool,
    /// What the vault and the phone say of the original; `None` before the first drawing.
    original: Option<Original>,
    measured: Option<wire::RoomPhotoMeasured>,
    read: Option<reads::PhotoDetail>,
    saving: Option<Saving>,
    /// The app was closed while this video was being saved, and its plan was kept.
    interrupted: bool,
}

impl PhotoEditor {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            plan: Plan::default(),
            tool: None,
            looks: looks::Looks::default(),
            draw: draw::Draw::default(),
            comparing: false,
            original: None,
            measured: None,
            read: None,
            saving: None,
            interrupted: false,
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
            video: (photo.form == "video").then(|| {
                let stored = photo.duration_s.unwrap_or_default().max(0.0) * 1000.0;
                Some(measured.length_ms)
                    .filter(|length| *length > 0)
                    .unwrap_or(stored.round() as u64)
            }),
            high_dynamic_range: measured.high_dynamic_range,
            standard_range_only: measured.standard_range_only,
            silent: measured.silent,
            live: photo.motion_blob.is_some(),
        }
    }

    fn now(&self) -> Original {
        self.original.unwrap_or_default()
    }

    fn video(&self) -> bool {
        self.now().video.is_some()
    }

    fn tool(&self) -> Tool {
        self.tool.unwrap_or(Tool::of(self.video())[0])
    }

    fn changed(&self) -> bool {
        self.plan.changes(&self.now())
    }

    fn placing(&self, crop: Crop) -> Placing {
        crop.placing(self.now().size)
    }

    fn draft(&self, door: &dyn Door) -> Option<String> {
        draft_key(door, &format!("edit-video.{}", self.id))
    }

    fn drop_draft(&self, door: &dyn Door) {
        if let Some(key) = self
            .draft(door)
            .filter(|key| door.device_get(key).is_some())
        {
            let _ = door.device_delete(&key);
        }
    }

    /// What was being saved when the app was closed.
    fn take_up(&mut self, door: &dyn Door) {
        let Some(plan) = self
            .draft(door)
            .and_then(|key| door.device_get(&key))
            .and_then(|kept| serde_json::from_str(&kept).ok())
            .and_then(|kept| Plan::of(&kept))
        else {
            return;
        };
        self.plan = plan;
        self.interrupted = true;
        self.drop_draft(door);
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        self.draw.leave(&mut self.plan.drawing);
        let photo = match stored(e.door, &self.id) {
            Ok(photo) => photo,
            Err(why) => return Outcome::refuse(&why),
        };
        let original = self.original_of(&photo);
        let video = original.video.is_some();
        if !self.plan.changes(&original) {
            return Outcome::refuse(&words::edit_nothing(EN));
        }
        if !video && u64::try_from(photo.size).unwrap_or(u64::MAX) > MAX_BYTES {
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
        let copy_frames =
            video && !self.plan.redraws(&original) && !self.plan.leaves_range(&original);
        let drawn = original.size.map(|size| crop.saved(size, video));
        let (out_width, out_height) = drawn.filter(|_| !copy_frames).unwrap_or_default();
        let cut = film::sent(*self.plan.cut.now(), &original);
        let job = mint_uuid_v7(e.door.now_ms());
        self.saving = Some(Saving {
            job: job.clone(),
            made: Made {
                size: if copy_frames { original.size } else { drawn },
                length_ms: cut
                    .map(|cut| cut.end_ms - cut.start_ms)
                    .filter(|length| *length > 0),
            },
            permille: 0,
        });
        self.interrupted = false;
        if video && let Some(key) = self.draft(e.door) {
            let _ = e.door.device_put(&key, &self.plan.kept().to_string());
        }
        Outcome::effect(
            &format!("{RENDERED}{job}"),
            wire::shell_effect::Kind::RenderEdit(Box::new(wire::ShellRenderEdit {
                path,
                os_ref,
                name: made_name(&photo, copy_frames),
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
                progress_selector_id: if video {
                    STAGE.to_owned()
                } else {
                    String::new()
                },
                cut,
                copy_frames,
                out_width,
                out_height,
                standard_range: self.plan.leaves_range(&original),
                media_type: photo.media_type.clone(),
                ..Default::default()
            })),
        )
    }

    fn stop(&mut self, e: &mut Event<'_>) -> Outcome {
        let Some(saving) = self.saving.take() else {
            return Outcome::default();
        };
        self.drop_draft(e.door);
        Outcome::say(&words::edit_save_stopped(EN)).and_effect(
            &format!("{RENDERED}{}", saving.job),
            wire::shell_effect::Kind::RenderEdit(Box::new(wire::ShellRenderEdit {
                job_id: saving.job,
                cancel: true,
                ..Default::default()
            })),
        )
    }

    fn unsaved_because(&self, reason: &str) -> Outcome {
        Outcome::refuse(&match (reason, self.video()) {
            (effect_reason::STORAGE_FULL, true) => words::edit_save_full_video(EN),
            (effect_reason::STORAGE_FULL, false) => words::edit_save_full(EN),
            (effect_reason::TOO_LARGE, true) => words::edit_save_too_large(EN),
            (_, true) => words::edit_save_failed_video(EN),
            (_, false) => words::edit_save_failed(EN),
        })
    }

    fn rendered(&mut self, e: &mut Event<'_>, job: &str, input: &Input) -> Outcome {
        let Some(saving) = self.saving.take_if(|saving| saving.job == job) else {
            return Outcome::default();
        };
        self.drop_draft(e.door);
        if let Some(wire::shell_effect_result::Outcome::Failed(failed)) =
            super::super::export::effect_outcome(input)
            && !failed.cancelled
        {
            return self.unsaved_because(&failed.reason);
        }
        let form = if self.video() { "video/" } else { "image/" };
        let file = match attachments::picked("edited", input) {
            Ok(None) => return Outcome::default(),
            Ok(Some(file)) if file.media_type.starts_with(form) => file,
            _ => return self.unsaved_because(effect_reason::FAILED),
        };
        let mut outcome = attachments::add_edited(e, &self.id, file, saving.made);
        if let Some(status) = outcome.status.as_mut()
            && !status.refused
        {
            status.sentence = if self.video() {
                words::edit_saved_video(EN)
            } else {
                words::edit_saved(EN)
            };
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
            u64::from(w) * 1000 / u64::from(h)
        });
        let finished = turned * u64::from(crop_w_milli) / u64::from(crop_h_milli.max(1));
        let aspect = |value: u64| value.clamp(1, i32::MAX as u64) as u32;
        let mut stage = wire::RoomPhotoCrop {
            selector_id: blocks::canvas(&mut b.sel, STAGE, "stage"),
            photo: Some(wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: called(photo),
                hue_key: "photos".to_owned(),
                ..Default::default()
            }),
            aspect_milli: aspect(turned),
            quarters: crop.quarters % 4,
            flip_horizontal: crop.flip,
            crop_x_milli,
            crop_y_milli,
            crop_w_milli,
            crop_h_milli,
            straighten: crop.straighten,
            finished_aspect_milli: aspect(finished),
            cut: film::sent(*self.plan.cut.now(), original),
            play_label: if self.video() && self.tool() != Tool::Crop && self.saving.is_none() {
                words::trim_play(EN)
            } else {
                String::new()
            },
            ..Default::default()
        };
        if self.tool() == Tool::Crop {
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
        if self.tool() == Tool::Draw {
            stage.stage = wire::RoomPhotoStage::Draw as i32;
            let drawing = self.plan.drawing.now();
            stage.hint = self.draw.hint(drawing);
            stage.colours = Some(self.plan.colours());
            stage.drawing = Some(self.draw.stage(b, drawing, &self.placing(crop)));
            return blocks::photo_crop(stage);
        }
        stage.stage = wire::RoomPhotoStage::Finished as i32;
        if self.tool() == Tool::Trim || self.saving.is_some() {
            stage.colours = Some(self.plan.colours());
            stage.drawing = self.drawn(crop);
            return blocks::photo_crop(stage);
        }
        if !self.video() {
            stage.hint = words::edit_compare_hint(EN);
        }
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
        let ratios: &[Ratio] = if self.video() {
            &Ratio::VIDEO
        } else {
            &Ratio::PHOTO
        };
        let ratio = blocks::choice_block(wire::RoomChoice {
            tinted: true,
            ..blocks::choice(
                &mut b.sel,
                "edit/ratio",
                "",
                wire::RoomChoiceStyle::Segmented,
                false,
                ratios
                    .iter()
                    .copied()
                    .map(|ratio| blocks::option(ratio.id(), &ratio.name(), crop.ratio == ratio))
                    .collect(),
                "ratio",
            )
        });
        let straighten = slider(
            &mut b.sel,
            "edit/straighten",
            "straighten",
            wire::RoomPhotoSlider {
                label: words::edit_straighten(EN),
                value_label: format!("{}°", signed(crop.straighten.into())),
                value: crop.straighten,
                least: -MAX_STRAIGHTEN,
                most: MAX_STRAIGHTEN,
                neutral: 0,
            },
        );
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
    fn bar(&self, sel: &mut Sel) -> wire::RoomFloatBar {
        let (can_undo, can_redo) = match self.tool() {
            Tool::Trim => able(&self.plan.cut),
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
        if self.tool() == Tool::Draw
            && let Some(bar) = self.draw.bar(sel, self.plan.drawing.now(), &undo)
        {
            return bar;
        }
        let mut keys = vec![undo, redo];
        if self.tool() != Tool::Crop {
            keys.push(self.reset(sel));
        }
        if self.tool() == Tool::Draw {
            keys.extend(self.draw.add(sel));
        }
        wire::RoomFloatBar {
            keys,
            ..Default::default()
        }
    }

    fn promise(&self) -> String {
        if self.plan.loses_range(&self.now()) {
            words::edit_loses_range(EN)
        } else if self.plan.leaves_range(&self.now()) {
            words::edit_leaves_range(EN)
        } else if self.video() {
            words::edit_saves_video(EN)
        } else if self.saving.is_some() {
            words::edit_saving_photo(EN)
        } else if self.now().live {
            words::edit_saves_still(EN)
        } else {
            words::edit_saves_photo(EN)
        }
    }

    fn step(&mut self, back: bool) {
        fn go<T: Clone + PartialEq>(steps: &mut Steps<T>, back: bool) {
            if back {
                steps.undo();
            } else {
                steps.redo();
            }
        }
        match self.tool() {
            Tool::Trim => go(&mut self.plan.cut, back),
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

    fn invalidate_reads(&mut self) {
        self.read = None;
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.read(&reads::BY_ID.decl);
        let read = match self.read.take() {
            Some(photo) => Ok(Some(photo)),
            None => b
                .run(&reads::BY_ID, &Args::new().text("id", &self.id))
                .map(|answer| answer.rows.into_iter().next()),
        };
        let photo = match read {
            Ok(photo) => photo,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::editor_title(EN))
                    .back(&mut b.sel, &library::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = photo.filter(|photo| ["photo", "video"].contains(&photo.form.as_str()))
        else {
            return room(wire::RoomKind::Editor, &self.key())
                .title(&words::editor_title(EN))
                .back(&mut b.sel, &library::title(EN))
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &words::edit_not_supported(EN),
                    None,
                )])
                .build();
        };
        let original = self.original_of(&photo);
        if self.original.replace(original).is_none() && original.video.is_some() {
            self.take_up(b.door);
        }
        let title = if self.video() {
            words::editor_title_video(EN)
        } else {
            words::editor_title(EN)
        };

        let mut content = Vec::new();
        if self.interrupted {
            content.push(blocks::line(&words::edit_save_interrupted(EN), None));
        }
        content.push(self.stage(b, &photo, &original));
        if let Some(saving) = self.saving.as_ref().filter(|_| self.video()) {
            content.extend(film::saving(&mut b.sel, saving.permille));
            self.read = Some(photo);
            return room(wire::RoomKind::Editor, &self.key())
                .title(&title)
                .ready(content)
                .build();
        }
        content.extend(match self.tool() {
            Tool::Trim => film::blocks(&mut b.sel, *self.plan.cut.now(), &original),
            Tool::Crop => self.crop_blocks(b),
            Tool::Adjust => self.looks.adjust(&mut b.sel, &self.plan, !self.video()),
            Tool::Filters => self.looks.filters(&mut b.sel, &self.plan, &photo),
            Tool::Draw => self.draw.blocks(&mut b.sel, self.plan.drawing.now()),
        });
        content.push(blocks::footer(&self.promise()));
        let bar = self.bar(&mut b.sel);
        let tools = Tool::of(self.video());
        let ids = tools.map(|tool| format!("edit/tool/{}", tool.id()));
        let tools = tools
            .into_iter()
            .zip(&ids)
            .map(|(tool, id)| {
                (
                    id.as_str(),
                    tool.icon(),
                    tool.name(),
                    tool == self.tool(),
                    true,
                    Handler::Tag(format!("tool:{}", tool.id())),
                )
            })
            .collect();
        self.read = Some(photo);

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
            .tool_bar(&mut b.sel, tools)
            .float_bar(bar)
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

    fn discarded(&mut self, door: &dyn Door) {
        self.drop_draft(door);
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
        if let Some(saving) = self.saving.as_mut() {
            if tag == "stop" {
                return self.stop(e);
            }
            if let Input::Canvas(Canvas::PhotoRendering(sent)) = input
                && sent.job_id == saving.job
            {
                saving.permille = saving.permille.max(sent.done_permille.min(1000));
            }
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
        if self.tool() == Tool::Draw {
            let placing = self.placing(*self.plan.crop.now());
            if let Some(outcome) = self.draw.on(&mut self.plan.drawing, &placing, tag, input) {
                return outcome;
            }
        }
        let original = self.now();
        if film::on(&mut self.plan.cut, &original, tag, input) {
            return Outcome::default();
        }
        let size = original.size;
        match (tag, input) {
            ("stage", Input::Canvas(Canvas::PhotoCrop(sent))) => {
                self.plan
                    .crop
                    .change(|crop| crop.accept(sent, size, original.video.is_some()));
            }
            ("straighten", Input::Canvas(Canvas::PhotoSlid(slid))) => {
                self.plan.crop.moving(tag, |crop| {
                    crop.straighten = slid.value.clamp(-MAX_STRAIGHTEN, MAX_STRAIGHTEN);
                });
                if !slid.moving {
                    self.plan.crop.settle();
                }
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
            ("reset", _) => {
                self.plan.reset();
                self.interrupted = false;
            }
            ("undo" | "redo", _) => self.step(tag == "undo"),
            ("save", _) => return self.save(e),
            _ => {
                if let Some(tool) = tag.strip_prefix("tool:").and_then(|id| {
                    Tool::of(self.video())
                        .into_iter()
                        .find(|tool| tool.id() == id)
                }) {
                    self.draw.leave(&mut self.plan.drawing);
                    self.tool = Some(tool);
                }
            }
        }
        Outcome::default()
    }
}

fn called(photo: &reads::PhotoDetail) -> String {
    match photo.title.trim() {
        "" if photo.form == "video" => library::kind_video(EN),
        "" => library::kind_photo(EN),
        title => title.to_owned(),
    }
}

fn made_name(photo: &reads::PhotoDetail, copy_frames: bool) -> String {
    let video = photo.form == "video";
    let stem = called(photo);
    let end = match (video, copy_frames, photo.media_type.as_str()) {
        (false, ..) => "jpg",
        (true, true, "video/quicktime") => "mov",
        (true, ..) => "mp4",
    };
    format!("{stem}.{end}")
}

fn slider(sel: &mut Sel, id: &str, tag: &str, slider: wire::RoomPhotoSlider) -> wire::RoomBlock {
    blocks::photo_crop(wire::RoomPhotoCrop {
        selector_id: blocks::canvas(sel, id, tag),
        slider: Some(slider),
        ..Default::default()
    })
}

/// "+3", "−12", "0": the sign shown when there is one, a true minus.
fn signed(value: i64) -> String {
    match value {
        0 => "0".to_owned(),
        1.. => format!("+{value}"),
        _ => format!("\u{2212}{}", value.unsigned_abs()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::super::around::tests::{Reading, made, vault};
    use super::super::super::ui::Ui;
    use super::*;

    #[test]
    fn a_finger_that_moves_reads_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = vault(dir.path(), "edit-reads");
        let id = made(
            &handle,
            "photo.add",
            json!({ "title": "Lake", "blob": "ab".repeat(32), "size": 9,
                    "media_type": "image/jpeg", "width": 400, "height": 300 }),
        );
        let door = Reading {
            path: handle
                .with_vault(|vault| Ok(vault.path().to_owned()))
                .expect("path"),
            naming: Vec::new(),
        };
        let mut ui = Ui::default();
        let mut editor = PhotoEditor::new(id);
        let mut build = Build::new(&mut ui, &door, 1);
        editor.build(&mut build);
        assert_eq!(build.reader().expect("reader").answered(), 1);
        for value in 1..=15 {
            editor.on(
                &mut Event {
                    ui: &mut ui,
                    door: &door,
                },
                "straighten",
                &Input::Canvas(wire::room_canvas_event::Kind::PhotoSlid(
                    wire::RoomPhotoSlid {
                        value,
                        moving: value < 15,
                    },
                )),
            );
            let mut build = Build::new(&mut ui, &door, 1);
            editor.build(&mut build);
            assert_eq!(build.reader().expect("reader").answered(), 0);
        }
        assert_eq!(editor.plan.crop.now().straighten, 15);
        editor.plan.crop.undo();
        assert!(!editor.changed(), "the whole drag is one step");
    }
}
