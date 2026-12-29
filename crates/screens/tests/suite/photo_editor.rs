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
                wire::room_block::Kind::PhotoCrop(crop) if !crop.slider_only => Some(*crop),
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
            .find(|action| action.selector_id == selector)
            .unwrap_or_else(|| panic!("no {selector}: {}", self.text()))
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

        fn say(&mut self, words: &str) {
            let field = self
                .blocks()
                .into_iter()
                .find_map(|block| match block {
                    wire::room_block::Kind::Form(form) => Some(form.fields[0].clone()),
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
                straighten: 0,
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
        assert!(editor.text().contains("Chosen: Red pen line"));
        editor.tap("edit/draw/text");
        editor.tap("edit/draw/add");
        assert!(editor.text().contains("Chosen: Red text, still empty"));
        editor.say("Harbour");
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
        assert!(editor.text().contains("Chosen: Blue text, “Harbour”"));

        editor.tap("edit/draw/next");
        assert!(editor.text().contains("Chosen: Red pen line"));
        editor.tap("edit/draw/right");
        assert_eq!(stroke(&editor.marks()[0]).points, [3700, 5000, 6700, 5000]);
        editor.tap("edit/draw/remove");
        assert_eq!(editor.marks().len(), 1);
        editor.tap("edit/undo");
        assert_eq!(editor.marks().len(), 2);
        editor.tap("edit/draw/next");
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
        editor.drawn(Drawn::Tap(at(&id, 5000, 5000)));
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
        assert_eq!(editor.marks().len(), 1, "the empty ones made room");
        editor.tap("edit/draw/pen");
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
