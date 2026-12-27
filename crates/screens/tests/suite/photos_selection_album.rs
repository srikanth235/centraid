//! Photos album selection and the return path from an edited copy.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::promise_support::{command, last, open, phone, push, rendered, send, stage_bytes, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn photo(handle: &centraid_core::Handle, key: &str) -> String {
    let mut bytes = TINY_PNG.to_vec();
    bytes.extend_from_slice(key.as_bytes());
    let staged = stage_bytes(handle, "image/png", &bytes);
    command(
        handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
        key,
    )["id"]
        .as_str()
        .expect("a photo")
        .to_owned()
}

fn album_members(handle: &centraid_core::Handle, album: &str) -> usize {
    let page = push(handle, &format!("photos/album/{album}"));
    rendered(&page).matches("tile kind").count()
}

#[test]
fn several_selected_photos_go_to_an_album_in_one_pick() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "selection-album");
    let first = photo(&handle, "one");
    let second = photo(&handle, "two");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Lisbon" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();

    let library = open(&handle, "photos");
    let selecting = last(send(&handle, &library, tap("filter/select")));
    let picked = last(send(&handle, &selecting, tap(&format!("tile/{first}"))));
    let picked = last(send(&handle, &picked, tap(&format!("tile/{second}"))));
    let text = rendered(&picked);
    assert!(text.contains("selection/album"), "{text}");

    let sheet = last(send(&handle, &picked, tap("selection/album")));
    let text = rendered(&sheet);
    assert!(text.contains(&format!("album/{album}")), "{text}");
    let done = last(send(&handle, &sheet, tap(&format!("album/{album}"))));
    assert_eq!(done.room.as_ref().expect("a room").key, "photos");
    assert_eq!(album_members(&handle, &album), 2);
}

#[test]
fn the_album_picker_says_its_sentence_once_whether_or_not_something_is_chosen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-sentence");
    let first = photo(&handle, "one");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Coorg trip" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    open(&handle, "photos");
    let picker = push(&handle, &format!("photos/album/{album}/add"));
    let sentence = "Photos stay in your library too.";
    let note = |shown: &centraid_api_proto::core_v1::RoomShown| {
        shown.room.as_ref().expect("a room").foot_note.clone()
    };
    assert_eq!(note(&picker), sentence);
    assert_eq!(rendered(&picker).matches(sentence).count(), 0);
    let chosen = last(send(&handle, &picker, tap(&format!("tile/{first}"))));
    assert_eq!(rendered(&chosen).matches(sentence).count(), 0);
    let room = chosen.room.as_ref().expect("a room");
    assert_eq!(room.foot_note, sentence);
    assert_eq!(room.foot_caption, "1 chosen");
}

#[test]
fn the_album_picker_draws_every_tile_with_its_ring() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-rings");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Rings" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    photo(&handle, "ring-a");
    let picker = open(&handle, &format!("photos/album/{album}/add"));
    assert!(
        rendered(&picker).contains("photo_grid unspecified selecting"),
        "{}",
        rendered(&picker)
    );
}

fn viewer(shown: &wire::RoomShown) -> &wire::RoomPhotoViewer {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("viewer is not ready")
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => grid.viewer.as_ref(),
            _ => None,
        })
        .expect("the viewer contains a photo")
}

fn edit_copy(
    handle: &centraid_core::Handle,
) -> (wire::RoomShown, wire::RoomShown, wire::RoomShown) {
    let id = photo(handle, "original");
    let grid = open(handle, "photos");
    let original = last(send(handle, &grid, tap(&format!("tile/{id}"))));
    let copy = save_the_same_crop(handle, &original);
    assert_ne!(
        viewer(&copy).tile_selector_id,
        viewer(&original).tile_selector_id
    );
    assert_eq!(viewer(&copy).count, 2);
    (grid, original, copy)
}

fn save_the_same_crop(
    handle: &centraid_core::Handle,
    original: &wire::RoomShown,
) -> wire::RoomShown {
    let editor = last(send(handle, original, tap("viewer/verb/edit")));
    let ratio = wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: "edit/ratio".into(),
        seq: 1,
        value: Some(wire::room_change::Value::Option("three-two".into())),
    });
    let editor = last(send(handle, &editor, ratio));
    let editor = last(send(handle, &editor, tap("edit/rotate")));
    let save = send(handle, &editor, tap("header/save"));
    let effect = save
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::RenderEdit(plan)) if plan.quarters == 1 => {
                Some(effect.effect_id)
            }
            _ => None,
        })
        .expect("the editor requests the rotated copy");
    let result = wire::ShellEffectResult {
        effect_id: effect,
        outcome: Some(wire::shell_effect_result::Outcome::Picked(
            wire::ShellPicked {
                items: vec![wire::ShellPickedItem {
                    name: "copy.png".into(),
                    media_type: "image/png".into(),
                    size: TINY_PNG.len() as u64,
                    stage_handle: Some(stage_bytes(handle, "image/png", TINY_PNG)),
                    ..Default::default()
                }],
            },
        )),
    };
    last(send(
        handle,
        &editor,
        wire::room_event::Kind::EffectResult(result),
    ))
}

#[test]
fn repeating_a_crop_keeps_the_editor_when_the_copy_is_live_or_in_trash() {
    use centraid_screens::strings::{Locale, photos};
    for undone in [true, false] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "repeat-edit");
        let (_, original, copy) = edit_copy(&handle);
        let (back, expected, count) = if undone {
            ("status/undo", photos::already_trashed(Locale::En), 1)
        } else {
            (
                viewer(&copy).close_selector_id.as_str(),
                photos::already_saved(Locale::En),
                2,
            )
        };
        let returned = last(send(&handle, &copy, tap(back)));
        assert_eq!(returned.instance, original.instance);
        let repeated = save_the_same_crop(&handle, &returned);
        let room = repeated.room.as_ref().expect("repeat result");
        let status = room.status_line.as_ref().expect("actual duplicate result");
        assert_eq!(status.sentence, expected);
        assert!(status.action_selector_id.is_empty());
        assert_eq!(room.kind(), wire::RoomKind::Editor);
        assert!(
            room.header
                .as_ref()
                .expect("editor header")
                .keys
                .iter()
                .any(|key| key.selector_id == "header/save" && key.enabled)
        );
        assert_eq!(
            rendered(&open(&handle, "photos"))
                .matches("tile kind")
                .count(),
            count
        );
    }
}

#[test]
fn undoing_a_saved_edit_returns_to_the_original_viewer_and_refreshes_the_library() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "undo-saved-edit");
    let (grid, original, copy) = edit_copy(&handle);
    let restored = last(send(&handle, &copy, tap("status/undo")));
    assert_eq!(restored.transition, wire::RoomTransition::Pop as i32);
    assert_eq!(restored.instance, original.instance);
    assert_eq!(
        viewer(&restored).tile_selector_id,
        viewer(&original).tile_selector_id
    );
    assert_eq!(viewer(&restored).count, 1);
    let library = last(send(
        &handle,
        &restored,
        tap(&viewer(&restored).close_selector_id),
    ));
    assert_eq!(library.instance, grid.instance);
    assert_eq!(rendered(&library).matches("tile kind").count(), 1);
}

#[test]
fn undoing_a_later_star_keeps_the_edited_copy_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "undo-copy-star");
    let (_, _, copy) = edit_copy(&handle);
    let is_starred = |shown: &wire::RoomShown| {
        viewer(shown)
            .toolbar
            .iter()
            .find(|verb| {
                verb.action
                    .as_ref()
                    .is_some_and(|action| action.selector_id == "viewer/verb/star")
            })
            .expect("star action")
            .on
    };
    let starred = last(send(&handle, &copy, tap("viewer/verb/star")));
    assert!(is_starred(&starred));
    let unstarred = last(send(&handle, &starred, tap("status/undo")));
    assert!(!is_starred(&unstarred));
    assert_eq!(unstarred.instance, copy.instance);
    assert_eq!(
        viewer(&unstarred).tile_selector_id,
        viewer(&copy).tile_selector_id
    );
    assert_eq!(viewer(&unstarred).count, 2);
}
