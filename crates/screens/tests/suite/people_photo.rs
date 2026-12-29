use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::{people as reads, photos};
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, stage_bytes, tap,
};

fn person(handle: &Handle, title: &str) -> String {
    command(handle, "person.add", json!({ "title": title }), title)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn photo(handle: &Handle, name: &str) -> String {
    let staged = stage_bytes(handle, "image/png", name.as_bytes());
    let add = json!({
        "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png",
        "title": name,
    });
    command(handle, "photo.add", add, name)["id"]
        .as_str()
        .expect("a photo")
        .to_owned()
}

fn worn(handle: &Handle, person: &str) -> Option<String> {
    let args = Args::new().text("id", person);
    read(handle, &reads::BY_ID, &args)
        .remove(0)
        .avatar
        .filter(|hash| !hash.is_empty())
}

fn moved(crop: (u32, u32, u32, u32)) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: "photo/circle".to_owned(),
        kind: Some(wire::room_canvas_event::Kind::PhotoCrop(
            wire::RoomPhotoCropped {
                crop_x_milli: crop.0,
                crop_y_milli: crop.1,
                crop_w_milli: crop.2,
                crop_h_milli: crop.3,
                straighten: 0,
            },
        )),
    })
}

fn asked(answer: &wire::RoomResponse) -> (u64, wire::shell_effect::Kind) {
    let effect = answer.effects.first().expect("the phone is asked");
    (effect.effect_id, effect.kind.clone().expect("a kind"))
}

fn answered(handle: &Handle, effect_id: u64, bytes: &[u8]) -> wire::room_event::Kind {
    let handed = wire::ShellPickedItem {
        name: "person.jpg".to_owned(),
        media_type: "image/jpeg".to_owned(),
        size: bytes.len() as u64,
        stage_handle: Some(stage_bytes(handle, "image/jpeg", bytes)),
        ..Default::default()
    };
    wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
        effect_id,
        outcome: Some(wire::shell_effect_result::Outcome::Picked(
            wire::ShellPicked {
                items: vec![handed],
            },
        )),
    })
}

fn faces(shown: &wire::RoomShown) -> Vec<String> {
    shown.room.as_ref().expect("a room").avatars.clone()
}

#[test]
fn a_photo_from_photos_is_cut_to_a_small_picture_worn_everywhere_and_undone_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-photo");
    let ada = person(&handle, "Ada Lindell");
    let sea = photo(&handle, "By the sea");
    let page = open(&handle, &format!("person/{ada}"));
    let drawn = rendered(&page);
    assert!(drawn.contains("Choose from Photos"), "{drawn}");
    assert!(
        !drawn.contains("Remove photo") && !drawn.contains("Photos linked"),
        "{drawn}"
    );

    let grid = last(send(&handle, &page, tap("photo/library")));
    let circle = last(send(&handle, &grid, tap(&format!("tile/{sea}"))));
    let drawn = rendered(&circle);
    assert!(
        drawn.contains("The photo in Photos stays whole."),
        "{drawn}"
    );
    assert!(
        send(&handle, &circle, tap("form/save")).effects.is_empty(),
        "nothing to use before the photo has shown"
    );
    let circle = last(send(&handle, &circle, moved((125, 0, 750, 1000))));
    let tiny = last(send(&handle, &circle, moved((0, 0, 75, 100))));
    assert!(
        rendered(&tiny).contains("125,0,750,1000"),
        "{}",
        rendered(&tiny)
    );
    let circle = last(send(&handle, &tiny, moved((900, 300, 300, 400))));
    let (effect, kind) = asked(&send(&handle, &circle, tap("form/save")));
    let wire::shell_effect::Kind::RenderEdit(plan) = kind else {
        panic!("{kind:?}")
    };
    assert_eq!(
        (
            plan.crop_x_milli,
            plan.crop_y_milli,
            plan.crop_w_milli,
            plan.crop_h_milli
        ),
        (700, 300, 300, 400)
    );
    assert_eq!((plan.out_width, plan.out_height), (512, 512));
    assert!(!plan.path.is_empty());

    let page = last(send(&handle, &circle, answered(&handle, effect, b"a face")));
    assert_eq!(
        page.room.as_ref().expect("a room").key,
        format!("person/{ada}")
    );
    let hash = worn(&handle, &ada).expect("a picture");
    assert_eq!(faces(&page), [hash.as_str()]);
    let drawn = rendered(&page);
    assert!(
        drawn.contains("Photo changed") && drawn.contains("Remove photo"),
        "{drawn}"
    );
    assert_eq!(faces(&push(&handle, "people")), [hash.as_str()]);

    let page = push(&handle, &format!("person/{ada}"));
    let page = last(send(&handle, &page, tap("photo/remove")));
    assert_eq!(worn(&handle, &ada), None);
    assert!(faces(&page).is_empty());
    let page = last(send(&handle, &page, tap("status/undo")));
    assert_eq!(worn(&handle, &ada), Some(hash.clone()));
    assert_eq!(faces(&page), [hash]);
}

#[test]
fn a_shot_is_worn_and_never_added_to_photos() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-shot");
    let ada = person(&handle, "Ada Lindell");
    let page = open(&handle, &format!("person/{ada}"));
    let (effect, kind) = asked(&send(&handle, &page, tap("photo/take")));
    assert!(
        matches!(&kind, wire::shell_effect::Kind::PickPhoto(pick) if pick.camera),
        "{kind:?}"
    );
    let circle = last(send(&handle, &page, answered(&handle, effect, b"a shot")));
    let drawn = rendered(&circle);
    assert!(
        drawn.contains("Only for Ada. It isn’t added to Photos."),
        "{drawn}"
    );
    let circle = last(send(&handle, &circle, moved((0, 125, 1000, 750))));
    let (effect, kind) = asked(&send(&handle, &circle, tap("form/save")));
    assert!(
        matches!(&kind, wire::shell_effect::Kind::RenderEdit(plan) if !plan.path.is_empty()),
        "{kind:?}"
    );
    let page = last(send(&handle, &circle, answered(&handle, effect, b"a face")));
    assert_eq!(faces(&page), [worn(&handle, &ada).expect("a picture")]);
    assert!(read(&handle, &photos::LIBRARY_GRID, &Args::new()).is_empty());
}

#[test]
fn the_photos_linked_to_a_person_are_counted_and_offered_once_each() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-linked");
    let ada = person(&handle, "Ada Lindell");
    let (marked, by_hand, other) = (
        photo(&handle, "Marked"),
        photo(&handle, "By hand"),
        photo(&handle, "Other"),
    );
    let marks = json!({ "from": marked, "rel": "depicts", "to": ada });
    command(&handle, "edge.add", marks, "marked");
    for photo in [&marked, &by_hand] {
        command(&handle, "link.add", json!({ "a": ada, "b": photo }), photo);
    }

    let page = open(&handle, &format!("person/{ada}"));
    let drawn = rendered(&page);
    assert!(
        drawn.contains("Photos linked to Ada") && drawn.contains("2 photos"),
        "{drawn}"
    );
    let drawn = rendered(&last(send(&handle, &page, tap("photo/linked"))));
    assert!(
        drawn.contains(&marked) && drawn.contains(&by_hand) && !drawn.contains(&other),
        "{drawn}"
    );
}

#[test]
fn a_room_of_people_reads_their_pictures_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-roster");
    let mut hashes = Vec::new();
    for at in 0..8 {
        let id = person(&handle, &format!("Person {at}"));
        if at % 2 == 0 {
            let blob = stage_bytes(&handle, "image/jpeg", format!("face {at}").as_bytes());
            let wear = json!({ "id": id, "blob": blob.content_hash });
            command(&handle, "person.set_avatar", wear, &id);
            hashes.push(blob.content_hash);
        }
    }
    let mut shown = faces(&open(&handle, "people"));
    shown.sort_unstable();
    hashes.sort_unstable();
    assert_eq!(shown, hashes);
}
