//! The editor, driven as a phone drives it: one plan the tools share, and one new photo from it.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};
use wire::room_canvas_event::Kind as Canvas;
use wire::shell_effect_result::Outcome as Answer;

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, stage_bytes, tap,
};

struct Editor {
    handle: Handle,
    shown: wire::RoomShown,
    id: String,
    seq: u64,
    _dir: tempfile::TempDir,
}

fn add(handle: &Handle, bytes: &[u8], mut input: Value) -> String {
    let staged = stage_bytes(handle, "image/jpeg", bytes);
    input["blob"] = json!(staged.content_hash);
    input["size"] = json!(staged.byte_size);
    input["media_type"] = json!("image/jpeg");
    id_of(&command(handle, "photo.add", input, "add"))
}

fn id_of(output: &Value) -> String {
    output["id"].as_str().expect("an id").to_owned()
}

impl Editor {
    fn new(name: &str) -> Self {
        Self::of(
            name,
            |_| json!({ "title": "Lake", "width": 4000, "height": 3000 }),
        )
    }

    fn of(name: &str, input: impl FnOnce(&Handle) -> Value) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), name);
        let input = input(&handle);
        let id = add(&handle, b"the original", input);
        open(&handle, "photos");
        let shown = push(&handle, &format!("photos/photo/{id}/edit"));
        Self {
            handle,
            shown,
            id,
            seq: 0,
            _dir: dir,
        }
    }

    fn send(&mut self, kind: wire::room_event::Kind) -> wire::RoomResponse {
        let answer = send(&self.handle, &self.shown, kind);
        if let Some(shown) = answer
            .shown
            .iter()
            .rev()
            .find(|shown| shown.instance == self.shown.instance)
        {
            self.shown = shown.clone();
        }
        answer
    }

    fn tap(&mut self, selector: &str) -> wire::RoomResponse {
        self.send(tap(selector))
    }

    fn choose(&mut self, selector: &str, id: &str) {
        self.seq += 1;
        self.send(wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector.to_owned(),
            seq: self.seq,
            value: Some(wire::room_change::Value::Option(id.to_owned())),
        }));
    }

    fn canvas(&mut self, selector: &str, kind: Canvas) -> wire::RoomResponse {
        self.send(wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: selector.to_owned(),
            kind: Some(kind),
        }))
    }

    fn slide(&mut self, selector: &str, values: &[i32]) {
        for (at, value) in values.iter().enumerate() {
            self.canvas(
                selector,
                Canvas::PhotoSlid(wire::RoomPhotoSlid {
                    value: *value,
                    moving: at + 1 < values.len(),
                }),
            );
        }
    }

    fn histogram(&mut self, counts: Vec<u32>) -> wire::RoomResponse {
        self.canvas(
            "edit/crop",
            Canvas::PhotoHistogram(wire::RoomPhotoHistogram { counts }),
        )
    }

    fn blocks(&self) -> Vec<wire::room_block::Kind> {
        let room = self.shown.room.as_ref().expect("a room");
        let Some(wire::room::State::Ready(ready)) = &room.state else {
            panic!("the editor is not ready: {}", self.text());
        };
        ready
            .blocks
            .iter()
            .filter_map(|block| block.kind.clone())
            .collect()
    }

    fn text(&self) -> String {
        rendered(&self.shown)
    }

    fn stage(&self) -> wire::RoomPhotoCrop {
        self.blocks()
            .into_iter()
            .find_map(|block| match block {
                wire::room_block::Kind::PhotoCrop(crop) if crop.photo.is_some() => Some(*crop),
                _ => None,
            })
            .expect("a stage")
    }

    fn slider(&self) -> wire::RoomPhotoSlider {
        self.blocks()
            .into_iter()
            .find_map(|block| match block {
                wire::room_block::Kind::PhotoCrop(crop) => crop.slider,
                _ => None,
            })
            .expect("a slider")
    }

    fn action(&self, selector: &str) -> wire::RoomAction {
        self.blocks()
            .into_iter()
            .filter_map(|block| match block {
                wire::room_block::Kind::Actions(actions) => Some(actions.actions),
                _ => None,
            })
            .flatten()
            .chain(self.bar().keys)
            .find(|action| action.selector_id == selector)
            .unwrap_or_else(|| panic!("no {selector}: {}", self.text()))
    }

    fn bar(&self) -> wire::RoomFloatBar {
        let room = self.shown.room.as_ref().expect("a room");
        room.float_bar.clone().unwrap_or_default()
    }

    fn can_save(&self) -> bool {
        let header = self
            .shown
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref());
        header
            .and_then(|header| {
                header
                    .keys
                    .iter()
                    .find(|key| key.selector_id == "header/save")
            })
            .is_some_and(|key| key.enabled)
    }

    fn save(&mut self) -> Asked {
        let answer = self.tap("header/save");
        asked(&answer).expect("the phone is asked to draw the copy")
    }

    fn answer(&mut self, asked: &Asked, outcome: Answer) -> wire::RoomResponse {
        self.send(wire::room_event::Kind::EffectResult(
            wire::ShellEffectResult {
                effect_id: asked.effect_id,
                outcome: Some(outcome),
            },
        ))
    }

    fn drew(&self, name: &str, media_type: &str, bytes: &[u8]) -> Answer {
        Answer::Picked(wire::ShellPicked {
            items: vec![wire::ShellPickedItem {
                name: name.to_owned(),
                media_type: media_type.to_owned(),
                size: bytes.len() as u64,
                stage_handle: Some(stage_bytes(&self.handle, media_type, bytes)),
                ..Default::default()
            }],
        })
    }

    fn photos(&self) -> Vec<reads::PhotoTile> {
        read(&self.handle, &reads::LIBRARY_GRID, &Args::new())
    }

    fn detail(&self, id: &str) -> reads::PhotoDetail {
        read(&self.handle, &reads::BY_ID, &Args::new().text("id", id))
            .into_iter()
            .next()
            .expect("the photo")
    }
}

struct Asked {
    effect_id: u64,
    plan: wire::ShellRenderEdit,
}

fn asked(answer: &wire::RoomResponse) -> Option<Asked> {
    answer.effects.iter().find_map(|effect| match &effect.kind {
        Some(wire::shell_effect::Kind::RenderEdit(plan)) => Some(Asked {
            effect_id: effect.effect_id,
            plan: (**plan).clone(),
        }),
        _ => None,
    })
}

fn failed(reason: &str, cancelled: bool) -> Answer {
    Answer::Failed(wire::ShellFailed {
        reason: reason.to_owned(),
        cancelled,
        ..Default::default()
    })
}

fn said(answer: &wire::RoomResponse) -> String {
    format!("{answer:?}")
}

fn night() -> Vec<u32> {
    let mut counts = vec![0; 256];
    for (step, count) in counts.iter_mut().enumerate().take(90) {
        *count = 900 - 10 * u32::try_from(step).expect("a step");
    }
    counts
}

#[test]
fn every_tool_keeps_what_the_others_did_and_one_save_writes_one_new_photo() {
    let mut editor = Editor::of("editor-one-plan", |handle| {
        let cabin = id_of(&command(
            handle,
            "place.add",
            json!({ "title": "Cabin", "lat": 61.0, "lon": 7.0 }),
            "place",
        ));
        json!({
            "title": "Lake", "width": 4000, "height": 3000,
            "taken_at": "2025-07-01T10:00:00.000Z", "offset_min": 120,
            "place_id": cabin, "lat": 61.001, "lon": 7.002,
        })
    });
    let ada = id_of(&command(
        &editor.handle,
        "person.add",
        json!({ "title": "Ada" }),
        "ada",
    ));
    command(
        &editor.handle,
        "edge.add",
        json!({ "from": editor.id, "rel": "depicts", "to": ada }),
        "shows",
    );
    let before = editor.detail(&editor.id);

    editor.choose("edit/ratio", "square");
    editor.tap("edit/rotate");
    editor.tap("edit/tool/adjust");
    editor.slide("edit/slider", &[10, 30]);
    editor.tap("edit/tool/filters");
    editor.choose("edit/filter", "mono");
    editor.slide("edit/strength", &[60]);
    editor.tap("edit/tool/crop");
    editor.tap("edit/tool/adjust");
    assert_eq!(editor.slider().value, 30);

    let asked = editor.save();
    let plan = &asked.plan;
    assert_eq!(plan.quarters, 1);
    assert_eq!(
        (
            plan.crop_x_milli,
            plan.crop_y_milli,
            plan.crop_w_milli,
            plan.crop_h_milli
        ),
        (0, 125, 1000, 750)
    );
    assert_eq!((plan.out_width, plan.out_height), (3000, 3000));
    let colours = plan.colours.as_ref().expect("the colours");
    assert_eq!((colours.matrix.len(), colours.curve.len()), (20, 256));
    assert!(!colours.unchanged);
    assert_eq!(
        plan.colours,
        editor.stage().colours,
        "the preview is the plan"
    );
    assert_eq!(plan.name, "Lake.jpg");
    assert!(plan.cut.is_none());

    assert!(!editor.can_save());
    assert!(
        editor.tap("header/save").effects.is_empty(),
        "one save at a time"
    );
    let answer = editor.drew("Lake.jpg", "image/jpeg", b"the edited copy");
    let answer = editor.answer(&asked, answer);
    assert!(said(&answer).contains("Saved as a new photo"), "{answer:?}");

    let photos = editor.photos();
    assert_eq!(photos.len(), 2);
    let copy = photos
        .iter()
        .find(|photo| photo.id != editor.id)
        .expect("the copy");
    let copy = editor.detail(&copy.id);
    assert_eq!(copy.edited_from.as_deref(), Some(editor.id.as_str()));
    assert_eq!((copy.width, copy.height), (Some(3000), Some(3000)));
    assert_eq!(
        (
            &copy.taken_at,
            &copy.place_id,
            copy.lat,
            copy.lon,
            &copy.title
        ),
        (
            &before.taken_at,
            &before.place_id,
            before.lat,
            before.lon,
            &before.title
        )
    );
    let people = read(
        &editor.handle,
        &reads::SELECTION_PEOPLE,
        &reads::tiles_of(std::slice::from_ref(&copy.id)),
    );
    assert_eq!(people, [(copy.id.clone(), ada)]);
    assert_eq!(
        editor.detail(&editor.id),
        before,
        "the original is untouched"
    );
}

#[test]
fn each_tool_undoes_its_own_steps_and_a_reset_is_a_step_too() {
    let mut editor = Editor::new("editor-undo");
    assert!(!editor.action("edit/undo").enabled);
    assert!(!editor.action("edit/reset").enabled);
    editor.tap("edit/flip");
    editor.tap("edit/tool/adjust");
    assert!(
        !editor.action("edit/undo").enabled,
        "Adjust has no step yet"
    );
    editor.slide("edit/slider", &[5, 20, 45]);
    editor.tap("edit/adjust/warmth");
    editor.slide("edit/slider", &[-12]);
    editor.tap("edit/undo");
    assert_eq!(editor.slider().value, 0);
    assert_eq!(editor.action("edit/adjust/brightness").value, "+45");
    assert_eq!(editor.action("edit/adjust/warmth").value, "");
    editor.tap("edit/undo");
    assert_eq!(
        editor.action("edit/adjust/brightness").value,
        "",
        "a whole drag is one step"
    );
    assert!(!editor.action("edit/undo").enabled);
    assert!(editor.stage().flip_horizontal, "the crop is another tool's");
    editor.tap("edit/redo");
    editor.tap("edit/redo");
    assert_eq!(editor.slider().value_label, "\u{2212}12");

    editor.tap("edit/reset");
    assert!(!editor.can_save());
    assert!(!editor.stage().flip_horizontal);
    editor.tap("edit/undo");
    assert_eq!(editor.action("edit/adjust/brightness").value, "+45");
    assert!(editor.can_save());
}

#[test]
fn leaving_asks_only_when_something_would_be_lost() {
    let mut editor = Editor::new("editor-leave");
    editor.tap("edit/tool/filters");
    editor.choose("edit/filter", "cool");
    let asked = last(editor.tap("back"));
    assert!(rendered(&asked).contains("Discard"), "{}", rendered(&asked));
    editor.shown = last(send(&editor.handle, &asked, tap("confirm/no")));
    assert_eq!(editor.slider().value, 100, "the plan is still there");
    editor.slide("edit/strength", &[0]);
    let left = last(editor.tap("back"));
    assert!(!rendered(&left).contains("Discard"), "{}", rendered(&left));
    assert_eq!(editor.photos().len(), 1);
}

#[test]
fn a_copy_that_could_not_be_drawn_keeps_the_plan_and_says_why() {
    let mut editor = Editor::new("editor-failure");
    editor.tap("edit/rotate");
    for (reason, cancelled, words) in [
        ("storage_full", false, "this phone is full"),
        ("anything else", false, "Couldn’t save the new photo"),
        ("", true, ""),
    ] {
        let asked = editor.save();
        assert!(editor.text().contains("Saving a new photo"));
        editor.tap("edit/flip");
        assert!(
            !editor.stage().flip_horizontal,
            "nothing moves while saving"
        );
        let answer = editor.answer(&asked, failed(reason, cancelled));
        assert!(said(&answer).contains(words), "{answer:?}");
        assert!(editor.can_save());
        assert_eq!(editor.stage().quarters, 1);
    }
    let old = editor.save();
    editor.answer(&old, failed("", true));
    let new = editor.save();
    assert_ne!(old.plan.job_id, new.plan.job_id);
    let late = editor.drew("Lake.jpg", "image/jpeg", b"late");
    editor.answer(&old, late);
    assert_eq!(editor.photos().len(), 1, "an ended job adds nothing");
}

#[test]
fn auto_fix_sets_the_ordinary_sliders_and_can_be_turned_off() {
    let mut editor = Editor::new("editor-auto");
    editor.tap("edit/tool/adjust");
    editor.tap("edit/adjust/warmth");
    editor.slide("edit/slider", &[25]);
    assert!(!editor.stage().histogram_wanted);
    editor.tap("edit/adjust/auto");
    assert!(editor.stage().histogram_wanted);
    let answer = editor.histogram(vec![0; 256]);
    assert!(said(&answer).contains("Couldn’t read"), "{answer:?}");
    assert!(!editor.stage().histogram_wanted);

    editor.tap("edit/adjust/auto");
    editor.histogram(night());
    assert_eq!(editor.stage().badge, "Fixed");
    let bright = editor.action("edit/adjust/brightness").value;
    assert!(bright.starts_with('+'), "{bright}");
    editor.tap("edit/adjust/brightness");
    editor.slide("edit/slider", &[7]);
    assert_eq!(editor.action("edit/adjust/brightness").value, "+7");
    let shadows = editor.action("edit/adjust/shadows").value;
    assert!(shadows.starts_with('+'), "the others stay: {shadows}");
    editor.histogram(night());
    assert_eq!(
        editor.action("edit/adjust/brightness").value,
        "+7",
        "an answer nobody waits for changes nothing"
    );

    editor.tap("edit/adjust/auto");
    editor.tap("edit/auto-off");
    assert_eq!(editor.stage().badge, "");
    assert_eq!(editor.action("edit/adjust/brightness").value, "");
    assert_eq!(editor.action("edit/adjust/warmth").value, "+25");
}

#[test]
fn a_photo_that_needs_no_fix_is_left_alone() {
    let mut editor = Editor::new("editor-auto-good");
    editor.tap("edit/tool/adjust");
    editor.tap("edit/adjust/auto");
    let answer = editor.histogram(vec![40; 256]);
    assert!(said(&answer).contains("nothing to change"), "{answer:?}");
    assert!(!editor.can_save());
}

#[test]
fn the_original_can_be_seen_without_holding_the_photo() {
    let mut editor = Editor::new("editor-compare");
    editor.tap("edit/flip");
    editor.tap("edit/tool/filters");
    editor.choose("edit/filter", "vivid");
    let edited = editor.stage().colours;
    assert!(edited.as_ref().is_some_and(|colours| !colours.unchanged));
    editor.tap("edit/compare");
    let original = editor.stage();
    assert!(original.colours.is_some_and(|colours| colours.unchanged));
    assert!(original.flip_horizontal, "the crop stays");
    editor.tap("edit/compare");
    assert_eq!(editor.stage().colours, edited);
}

#[test]
fn a_photo_with_no_title_is_still_named_aloud() {
    let named = |editor: &Editor| editor.stage().photo.expect("a photo").alt;
    assert_eq!(named(&Editor::new("editor-titled")), "Lake");
    let bare = Editor::of("editor-bare", |_| json!({ "width": 4000, "height": 3000 }));
    assert_eq!(named(&bare), "Photo");
}

#[test]
fn panoramas_keep_their_shape_while_cropping_rotating_and_drawing() {
    let mut editor = Editor::of(
        "editor-wide",
        |_| json!({ "title": "Sky", "width": 4000, "height": 480 }),
    );
    let shapes = |stage: wire::RoomPhotoCrop| (stage.aspect_milli, stage.finished_aspect_milli);
    assert_eq!(shapes(editor.stage()), (8333, 8333));
    editor.tap("edit/rotate");
    assert_eq!(shapes(editor.stage()), (120, 120));
    editor.tap("edit/tool/draw");
    assert_eq!(shapes(editor.stage()), (120, 120));
    editor.tap("edit/tool/crop");
    editor.choose("edit/ratio", "square");
    assert_eq!(shapes(editor.stage()), (120, 1000));
    editor.tap("edit/tool/draw");
    assert_eq!(shapes(editor.stage()), (120, 1000));
}

#[test]
fn what_the_phone_measured_wins_over_what_was_written_down() {
    let mut editor = Editor::of("editor-measured", |_| json!({ "title": "Lake" }));
    editor.choose("edit/ratio", "square");
    assert_eq!(editor.stage().crop_w_milli, 1000, "no size is known yet");
    editor.canvas(
        "edit/crop",
        Canvas::PhotoMeasured(wire::RoomPhotoMeasured {
            width: 400,
            height: 300,
            ..Default::default()
        }),
    );
    let stage = editor.stage();
    assert_eq!(
        (stage.aspect_milli, stage.finished_aspect_milli),
        (1333, 999)
    );
    assert_eq!((stage.crop_x_milli, stage.crop_w_milli), (125, 750));
    let plan = editor.save().plan;
    assert_eq!((plan.out_width, plan.out_height), (300, 300));
}

#[test]
fn a_filter_shows_every_other_filter_over_the_adjusted_photo() {
    let mut editor = Editor::new("editor-filters");
    editor.tap("edit/tool/filters");
    let looks = |editor: &Editor| {
        editor
            .blocks()
            .into_iter()
            .find_map(|block| match block {
                wire::room_block::Kind::Choice(choice) => Some(choice),
                _ => None,
            })
            .expect("the filters")
    };
    let plain = looks(&editor);
    let names: Vec<_> = plain.options.iter().map(|it| it.label.as_str()).collect();
    assert_eq!(names, ["Original", "Vivid", "Warm", "Cool", "Soft", "Mono"]);
    assert_eq!(plain.style, wire::RoomChoiceStyle::Looks as i32);
    assert!(
        !editor.text().contains("edit/strength"),
        "Original has none"
    );
    editor.tap("edit/tool/adjust");
    editor.slide("edit/slider", &[50]);
    editor.tap("edit/tool/filters");
    for (before, after) in plain.options.iter().zip(looks(&editor).options) {
        assert_ne!(before.colours, after.colours, "{}", after.label);
    }
}

mod draw {
    use wire::room_photo_drawn::Kind as Drawn;
    use wire::room_photo_mark::Kind as Mark;

    use super::*;
    use crate::promise_support::text_change;

    impl Editor {
        fn drawing(name: &str) -> Self {
            let mut editor = Self::new(name);
            editor.tap("edit/tool/draw");
            editor
        }

        fn drawn(&mut self, kind: Drawn) -> wire::RoomResponse {
            self.canvas(
                "edit/crop",
                Canvas::PhotoDrawn(wire::RoomPhotoDrawn { kind: Some(kind) }),
            )
        }

        fn line(&mut self, points: &[i32]) -> wire::RoomResponse {
            self.drawn(Drawn::Draw(wire::RoomPhotoPath {
                points: points.to_vec(),
            }))
        }

        fn marks(&self) -> Vec<wire::RoomPhotoMark> {
            self.stage()
                .drawing
                .map(|drawing| drawing.marks)
                .unwrap_or_default()
        }

        fn chosen(&self) -> String {
            let marks = self.marks().into_iter();
            let chosen: Vec<_> = marks.filter(|mark| mark.selected).collect();
            assert_eq!(chosen.len(), 1);
            chosen[0].a11y_label.clone()
        }

        fn say(&mut self, words: &str) {
            let field = self
                .marks()
                .into_iter()
                .find_map(|mark| match mark.kind {
                    Some(Mark::Words(words)) => words.entry,
                    _ => None,
                })
                .expect("a field for the words");
            self.seq += 1;
            self.send(text_change(&field.selector_id, self.seq, words));
        }
    }

    fn stroke(mark: &wire::RoomPhotoMark) -> &wire::RoomPhotoStroke {
        match &mark.kind {
            Some(Mark::Stroke(stroke)) => stroke,
            other => panic!("not a line: {other:?}"),
        }
    }

    fn words(mark: &wire::RoomPhotoMark) -> &wire::RoomPhotoWords {
        match &mark.kind {
            Some(Mark::Words(words)) => words,
            other => panic!("not words: {other:?}"),
        }
    }

    fn at(mark_id: &str, x: i32, y: i32) -> wire::RoomPhotoPoint {
        wire::RoomPhotoPoint {
            mark_id: mark_id.to_owned(),
            x,
            y,
        }
    }

    #[test]
    fn a_line_and_words_are_saved_where_they_were_put() {
        let mut editor = Editor::drawing("draw-save");
        let pen = editor.stage().drawing.and_then(|drawing| drawing.pen);
        assert_eq!(pen.as_ref().map(|pen| pen.rgb), Some(0x00d9_3a2b));
        editor.line(&[1000, 1000, 9000, 1000]);
        editor.tap("edit/draw/marker");
        editor.choose("edit/draw/ink", "yellow");
        editor.line(&[1000, 5000, 9000, 5000]);
        editor.tap("edit/draw/text");
        assert!(editor.stage().drawing.is_some_and(|it| it.pen.is_none()));
        editor.drawn(Drawn::Tap(at("", 2500, 2500)));
        editor.say("First sun!");
        assert!(editor.marks()[2].selected);

        editor.tap("edit/tool/crop");
        editor.canvas(
            "edit/crop",
            Canvas::PhotoCrop(wire::RoomPhotoCropped {
                crop_x_milli: 0,
                crop_y_milli: 0,
                crop_w_milli: 500,
                crop_h_milli: 500,
            }),
        );
        let whole = editor.marks();
        assert_eq!(stroke(&whole[0]).points, [1000, 1000, 9000, 1000]);
        let plan = editor.save().plan;
        let marks = plan.drawing.expect("the drawing").marks;
        assert_eq!(marks.len(), 3);
        assert_eq!(stroke(&marks[0]).points, [2000, 2000, 18_000, 2000]);
        assert_eq!(marks[1].rgb, 0x00f2_b01e);
        assert!(marks[1].opacity_percent < 100);
        let title = words(&marks[2]);
        assert_eq!(
            (title.text.as_str(), title.x, title.y),
            ("First sun!", 5000, 5000)
        );
        assert!(marks.iter().all(|mark| !mark.selected));
    }

    #[test]
    fn everything_can_be_done_without_a_finger_on_the_photo() {
        let mut editor = Editor::drawing("draw-keys");
        editor.tap("edit/draw/add");
        assert_eq!(editor.chosen(), "Red pen line");
        editor.tap("edit/draw/text");
        editor.tap("edit/draw/add");
        assert_eq!(editor.chosen(), "Red text, still empty");
        editor.say("Harbour");
        let done = editor.bar().keys;
        assert_eq!(done.len(), 1, "typing leaves one key: {done:?}");
        editor.tap(&done[0].selector_id);
        editor.choose("edit/draw/ink", "blue");
        let before = words(&editor.marks()[1]).clone();
        for key in ["left", "up", "up", "bigger"] {
            editor.tap(&format!("edit/draw/{key}"));
        }
        let after = words(&editor.marks()[1]).clone();
        assert_eq!((after.x, after.y), (before.x - 200, before.y - 400));
        assert!(after.size > before.size);
        editor.tap("edit/draw/smaller");
        assert_eq!(words(&editor.marks()[1]).size, before.size);
        assert_eq!(editor.chosen(), "Blue text, “Harbour”");

        let line = editor.marks()[0].selector_id.clone();
        editor.tap(&line);
        assert_eq!(editor.chosen(), "Red pen line");
        editor.tap("edit/draw/right");
        assert_eq!(stroke(&editor.marks()[0]).points, [3700, 5000, 6700, 5000]);
        let remove = editor.marks()[0].remove.clone().expect("a remove key");
        assert_eq!(remove.label, "Remove Red pen line");
        editor.tap(&remove.selector_id);
        assert_eq!(editor.marks().len(), 1);
        editor.tap("edit/undo");
        assert_eq!(editor.marks().len(), 2);
        let words_key = editor.marks()[1].selector_id.clone();
        editor.tap(&words_key);
        editor.tap(&words_key);
        editor.say("Harbour at dusk");
        assert_eq!(words(&editor.marks()[1]).text, "Harbour at dusk");
    }

    #[test]
    fn words_are_moved_resized_and_edited_until_save_and_undone_one_step_at_a_time() {
        let mut editor = Editor::drawing("draw-words");
        editor.tap("edit/draw/text");
        editor.drawn(Drawn::Tap(at("", 5000, 5000)));
        editor.say("Fir");
        editor.say("First sun");
        let id = editor.marks()[0].id.clone();
        editor.drawn(Drawn::Move(at(&id, 3000, 4000)));
        editor.drawn(Drawn::Resize(wire::RoomPhotoResized {
            mark_id: id.clone(),
            size: 1500,
        }));
        editor.say("First sun!");
        let now = words(&editor.marks()[0]).clone();
        assert_eq!(
            (now.text.as_str(), now.x, now.y, now.size),
            ("First sun!", 3000, 4000, 1500)
        );
        editor.tap("edit/undo");
        assert_eq!(words(&editor.marks()[0]).text, "First sun");
        editor.tap("edit/undo");
        editor.tap("edit/undo");
        let now = words(&editor.marks()[0]).clone();
        assert_eq!((now.x, now.y), (5000, 5000));
        editor.tap("edit/undo");
        assert!(editor.marks().is_empty(), "adding and typing is one step");
        editor.tap("edit/redo");
        assert_eq!(words(&editor.marks()[0]).text, "First sun");
        for _ in ["to choose it", "to type in it"] {
            editor.drawn(Drawn::Tap(at(&id, 5000, 5000)));
        }
        editor.say("Last sun");
        assert_eq!(editor.marks().len(), 1);
        assert_eq!(words(&editor.marks()[0]).text, "Last sun");
    }

    #[test]
    fn words_nobody_wrote_are_never_kept() {
        let mut editor = Editor::drawing("draw-empty");
        editor.tap("edit/draw/text");
        editor.tap("edit/draw/add");
        assert_eq!(editor.marks().len(), 1);
        assert!(!editor.can_save());
        editor.drawn(Drawn::Tap(at("", 1000, 1000)));
        assert!(editor.marks().is_empty(), "a tap beside them lets them go");
        editor.drawn(Drawn::Tap(at("", 1000, 1000)));
        assert_eq!(editor.marks().len(), 1);
        editor.tap("edit/draw/done");
        assert!(editor.marks().is_empty());
        assert!(!editor.action("edit/undo").enabled);
        editor.tap("edit/draw/text");
        editor.tap("edit/draw/add");
        editor.tap("edit/tool/crop");
        editor.tap("edit/flip");
        assert!(editor.save().plan.drawing.is_none());
    }

    #[test]
    fn a_full_drawing_says_so_and_offers_no_pen() {
        let mut editor = Editor::drawing("draw-full");
        for step in 0..200 {
            let answer = editor.line(&[step * 40, 1000, step * 40, 2000]);
            assert!(!said(&answer).contains("The drawing is full"), "{step}");
        }
        assert!(editor.stage().drawing.is_some_and(|it| it.pen.is_none()));
        let answer = editor.line(&[0, 0, 100, 100]);
        assert!(said(&answer).contains("The drawing is full"), "{answer:?}");
        let answer = editor.tap("edit/draw/add");
        assert!(said(&answer).contains("The drawing is full"), "{answer:?}");
        assert_eq!(editor.marks().len(), 200);
        editor.tap("edit/draw/eraser");
        editor.drawn(Drawn::Erase(wire::RoomPhotoPath {
            points: vec![0, 1500, 60, 1500],
        }));
        assert!(editor.marks().len() < 200);
        editor.tap("edit/draw/pen");
        assert!(editor.stage().drawing.is_some_and(|it| it.pen.is_some()));
        editor.line(&[0, 0, 100, 100]);
        assert!(editor.marks().len() < 200);
    }

    #[test]
    fn the_original_is_seen_without_the_drawing() {
        let mut editor = Editor::drawing("draw-compare");
        editor.line(&[1000, 1000, 9000, 1000]);
        editor.tap("edit/tool/adjust");
        assert_eq!(editor.marks().len(), 1);
        editor.tap("edit/compare");
        assert!(editor.marks().is_empty());
        editor.tap("edit/compare");
        assert_eq!(editor.marks().len(), 1);
        assert!(editor.can_save(), "a drawing alone is a change");
    }
}

mod video {
    use super::*;

    const MINUTE: u64 = 60_000;

    impl Editor {
        fn video(name: &str) -> Self {
            Self::video_like(name, MINUTE, wire::RoomPhotoMeasured::default())
        }

        fn video_like(name: &str, length_ms: u64, measured: wire::RoomPhotoMeasured) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let handle = phone(dir.path(), name);
            let staged = stage_bytes(&handle, "video/quicktime", b"the original film");
            let id = id_of(&command(
                &handle,
                "photo.add",
                json!({
                    "blob": staged.content_hash, "size": staged.byte_size,
                    "media_type": "video/quicktime", "title": "Waves",
                    "width": 1920, "height": 1080, "duration_s": length_ms as f64 / 1000.0,
                }),
                "add",
            ));
            open(&handle, "photos");
            let shown = push(&handle, &format!("photos/photo/{id}/edit"));
            let mut editor = Self {
                handle,
                shown,
                id,
                seq: 0,
                _dir: dir,
            };
            editor.canvas("edit/crop", Canvas::PhotoMeasured(measured));
            editor
        }

        fn trim(&self) -> wire::RoomVideoTrim {
            self.blocks()
                .into_iter()
                .find_map(|block| match block {
                    wire::room_block::Kind::PhotoCrop(crop) => crop.trim,
                    _ => None,
                })
                .expect("the filmstrip")
        }

        fn drag(&mut self, start_ms: u64, end_ms: u64, moving: bool) {
            self.canvas(
                "edit/trim",
                Canvas::VideoTrimmed(wire::RoomVideoTrimmed {
                    start_ms,
                    end_ms,
                    moving,
                }),
            );
        }

        fn tabs(&self) -> Vec<String> {
            let room = self.shown.room.as_ref().expect("a room");
            let tools = room.action_bar.clone().expect("the tools");
            tools.keys.into_iter().map(|key| key.label).collect()
        }

        fn progress(&self) -> Option<wire::RoomProgress> {
            self.blocks().into_iter().find_map(|block| match block {
                wire::room_block::Kind::Progress(progress) => Some(progress),
                _ => None,
            })
        }

        fn rendering(&mut self, job_id: &str, done_permille: u32) {
            self.canvas(
                "edit/crop",
                Canvas::PhotoRendering(wire::RoomPhotoRendering {
                    job_id: job_id.to_owned(),
                    done_permille,
                }),
            );
        }

        fn film(&self) -> Answer {
            self.drew("Waves.mp4", "video/mp4", b"the new film")
        }
    }

    #[test]
    fn a_video_opens_on_trim_and_has_no_draw_and_no_auto_fix() {
        let mut editor = Editor::video("video-tools");
        assert!(editor.text().contains("Edit video"));
        assert_eq!(editor.tabs(), ["Trim", "Crop", "Adjust", "Filters"]);
        assert_eq!(editor.trim().kept_label, "Keeps 1:00 of 1:00");
        editor.tap("edit/tool/adjust");
        assert!(!editor.text().contains("edit/adjust/auto"));
        assert_eq!(editor.stage().play_label, "Play the kept part");
        editor.tap("edit/tool/crop");
        for ratio in ["Original", "1 : 1", "16 : 9", "9 : 16"] {
            assert!(editor.text().contains(ratio), "{ratio}");
        }
        assert!(!editor.text().contains("3 : 2"));
        editor.tap("edit/tool/draw");
        assert!(
            editor.text().contains("edit/ratio"),
            "there is no such tool"
        );
    }

    #[test]
    fn trimming_alone_asks_for_a_cut_and_nothing_to_be_drawn_again() {
        let mut editor = Editor::video("video-trim");
        assert!(!editor.can_save());
        editor.drag(5_000, MINUTE, true);
        editor.drag(11_000, MINUTE, false);
        editor.drag(11_000, 43_000, false);
        let trim = editor.trim();
        assert_eq!(
            (
                trim.start_label.as_str(),
                trim.end_label.as_str(),
                trim.kept_label.as_str()
            ),
            ("0:11", "0:43", "Keeps 0:32 of 1:00")
        );
        assert_eq!(
            (trim.start_spoken.as_str(), trim.end_spoken.as_str()),
            ("11 seconds", "43 seconds")
        );
        editor.tap("edit/undo");
        assert_eq!(
            (editor.trim().start_ms, editor.trim().end_ms),
            (11_000, MINUTE)
        );
        editor.tap("edit/redo");
        editor.tap("edit/sound");
        let asked = editor.save();
        let plan = &asked.plan;
        assert_eq!(
            plan.cut,
            Some(wire::RoomVideoCut {
                start_ms: 11_000,
                end_ms: 43_000,
                keep_sound: false,
            })
        );
        assert!(plan.copy_frames && !plan.standard_range);
        assert_eq!((plan.out_width, plan.out_height), (0, 0));
        assert_eq!(plan.name, "Waves.mov");
        assert_eq!(plan.media_type, "video/quicktime");
        let before = editor.detail(&editor.id);
        let film = editor.film();
        let answer = editor.answer(&asked, film);
        assert!(said(&answer).contains("Saved as a new video"), "{answer:?}");
        let copy = editor
            .photos()
            .into_iter()
            .find(|photo| photo.id != editor.id)
            .expect("the new video");
        let copy = editor.detail(&copy.id);
        assert_eq!(copy.form, "video");
        assert_eq!(copy.duration_s, Some(32.0));
        assert_eq!((copy.width, copy.height), (Some(1920), Some(1080)));
        assert_eq!(copy.edited_from.as_deref(), Some(editor.id.as_str()));
        assert_eq!(
            editor.detail(&editor.id),
            before,
            "the original is untouched"
        );
    }

    #[test]
    fn the_whole_plan_is_drawn_once_and_in_even_numbers() {
        let mut editor = Editor::video("video-plan");
        editor.drag(0, 30_000, false);
        editor.tap("edit/tool/crop");
        editor.choose("edit/ratio", "tall");
        editor.tap("edit/tool/adjust");
        editor.slide("edit/slider", &[20]);
        editor.tap("edit/tool/filters");
        editor.choose("edit/filter", "warm");
        editor.tap("edit/tool/trim");
        assert_eq!(editor.trim().end_ms, 30_000);
        let plan = editor.save().plan;
        assert!(!plan.copy_frames);
        assert_eq!((plan.out_width, plan.out_height), (606, 1080));
        assert_eq!(plan.cut.map(|cut| cut.end_ms), Some(30_000));
        assert!(plan.colours.is_some_and(|colours| !colours.unchanged));
        assert_eq!(plan.name, "Waves.mp4");
        assert_eq!(plan.progress_selector_id, "edit/crop");
    }

    #[test]
    fn a_handle_moves_a_second_at_a_time_and_stops() {
        let mut editor = Editor::video_like("video-steps", 3_000, Default::default());
        let step = |editor: &Editor, which: usize| {
            let trim = editor.trim();
            [
                trim.start_earlier,
                trim.start_later,
                trim.end_earlier,
                trim.end_later,
            ][which]
                .clone()
                .expect("a step")
        };
        assert!(!step(&editor, 0).enabled && !step(&editor, 3).enabled);
        editor.tap("edit/trim/start-later");
        editor.tap("edit/trim/start-later");
        assert_eq!(editor.trim().start_ms, 2_000);
        assert!(!step(&editor, 1).enabled && !step(&editor, 2).enabled);
        editor.tap("edit/trim/start-earlier");
        editor.tap("edit/trim/end-earlier");
        let trim = editor.trim();
        assert_eq!(
            (trim.start_ms, trim.end_ms, trim.shortest_ms),
            (1_000, 2_000, 1_000)
        );
        editor.drag(1_900, 2_000, false);
        assert_eq!(editor.trim().start_ms, 1_000);
    }

    #[test]
    fn a_video_with_no_sound_offers_none_to_keep() {
        let silent = wire::RoomPhotoMeasured {
            silent: true,
            ..Default::default()
        };
        let editor = Editor::video_like("video-silent", 800, silent);
        assert!(!editor.text().contains("Keep the sound"));
        assert!(editor.text().contains("too short to trim"));
        assert!(!editor.can_save());
    }

    #[test]
    fn only_new_colours_take_a_video_out_of_hdr_and_the_page_says_so() {
        let hdr = wire::RoomPhotoMeasured {
            high_dynamic_range: true,
            ..Default::default()
        };
        let mut editor = Editor::video_like("video-hdr", MINUTE, hdr);
        editor.drag(0, 30_000, false);
        editor.tap("edit/tool/crop");
        editor.tap("edit/rotate");
        assert!(!editor.text().contains("HDR"), "{}", editor.text());
        let asked = editor.save();
        assert!(!asked.plan.standard_range && !asked.plan.copy_frames);
        editor.tap("edit/stop");
        editor.tap("edit/tool/filters");
        editor.choose("edit/filter", "mono");
        assert!(editor.text().contains("saved without HDR"));
        assert!(editor.save().plan.standard_range);
    }

    #[test]
    fn a_phone_that_cannot_write_hdr_says_so_before_any_frame_is_written_again() {
        let hdr = wire::RoomPhotoMeasured {
            high_dynamic_range: true,
            standard_range_only: true,
            ..Default::default()
        };
        let mut editor = Editor::video_like("video-plain-phone", MINUTE, hdr);
        editor.tap("edit/sound");
        assert!(!editor.text().contains("HDR"), "{}", editor.text());
        let asked = editor.save();
        assert!(asked.plan.copy_frames && !asked.plan.standard_range);
        editor.tap("edit/stop");
        editor.drag(0, 30_000, false);
        assert!(editor.text().contains("this phone can’t write"));
        let asked = editor.save();
        assert!(!asked.plan.copy_frames && asked.plan.standard_range);
    }

    #[test]
    fn saving_shows_how_far_it_is_and_can_be_stopped() {
        let mut editor = Editor::video("video-stop");
        editor.drag(0, 30_000, false);
        let asked = editor.save();
        let job = asked.plan.job_id.clone();
        let header = editor
            .shown
            .room
            .as_ref()
            .and_then(|room| room.header.clone());
        assert!(header.is_some_and(|header| header.back.is_none() && header.keys.is_empty()));
        assert!(editor.text().contains("Keep Centraid open"));
        editor.rendering(&job, 452);
        editor.rendering("another", 900);
        editor.rendering(&job, 300);
        let progress = editor.progress().expect("how far it is");
        assert_eq!((progress.done, progress.total), (452, 1000));
        assert_eq!(progress.count_label, "45%");

        let answer = editor.tap("edit/stop");
        let stop = super::asked(&answer).expect("the phone is told to stop");
        assert!(stop.plan.cancel && stop.plan.job_id == job);
        assert!(
            said(&answer).contains("No new video was saved"),
            "{answer:?}"
        );
        assert_eq!(editor.trim().end_ms, 30_000, "the plan is kept");
        let film = editor.film();
        editor.answer(&asked, film);
        assert_eq!(editor.photos().len(), 1, "a stopped video is never added");
        assert!(editor.can_save());
    }

    #[test]
    fn a_video_that_could_not_be_written_keeps_the_plan_and_says_why() {
        let mut editor = Editor::video("video-failure");
        editor.drag(0, 30_000, false);
        for (reason, words) in [
            ("storage_full", "this phone is full"),
            ("too_large", "it is too large"),
            ("failed", "Couldn’t save the new video"),
        ] {
            let asked = editor.save();
            let answer = editor.answer(&asked, failed(reason, false));
            assert!(said(&answer).contains(words), "{answer:?}");
            assert_eq!(editor.trim().end_ms, 30_000);
        }
        let asked = editor.save();
        let still = editor.drew("Waves.jpg", "image/jpeg", b"not a film");
        editor.answer(&asked, still);
        assert_eq!(editor.photos().len(), 1);
    }

    #[test]
    fn a_plan_is_taken_up_again_when_the_app_closed_while_saving() {
        let mut editor = Editor::video("video-closed");
        editor.drag(2_000, 30_000, false);
        editor.tap("edit/tool/crop");
        editor.tap("edit/flip");
        let asked = editor.save();
        let key = format!("photos/photo/{}/edit", editor.id);
        open(&editor.handle, "photos");
        editor.shown = push(&editor.handle, &key);
        assert!(
            editor
                .text()
                .contains("Centraid closed before the new video was saved"),
            "{}",
            editor.text()
        );
        assert_eq!(
            (editor.trim().start_ms, editor.trim().end_ms),
            (2_000, 30_000)
        );
        assert!(editor.stage().flip_horizontal);
        let film = editor.film();
        editor.answer(&asked, film);
        assert_eq!(editor.photos().len(), 1);

        open(&editor.handle, "photos");
        editor.shown = push(&editor.handle, &key);
        assert!(
            !editor.text().contains("Centraid closed"),
            "it is said once"
        );
        assert_eq!(editor.trim().end_ms, MINUTE);
    }

    #[test]
    fn leaving_while_a_video_is_saved_asks_and_forgets_the_plan() {
        let mut editor = Editor::video("video-leave");
        editor.drag(0, 30_000, false);
        editor.save();
        let asked = last(editor.send(wire::room_event::Kind::Dismissed(wire::RoomDismissed {})));
        assert!(rendered(&asked).contains("Discard"), "{}", rendered(&asked));
        send(&editor.handle, &asked, tap("confirm/yes"));
        editor.shown = push(&editor.handle, &format!("photos/photo/{}/edit", editor.id));
        assert!(!editor.text().contains("Centraid closed"));
        assert_eq!(editor.trim().end_ms, MINUTE);
    }
}
