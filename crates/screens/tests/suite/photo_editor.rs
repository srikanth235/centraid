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
