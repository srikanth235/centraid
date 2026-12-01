//! Photos as its boards draw it (#1214, P18b): crop and rotate, Places as cards or a map, copying a
//! photo's exact location, its labels, and deleting several photos forever.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const PHOTO_A: &str = "01900000-0000-7000-8000-000000009201";
const PHOTO_B: &str = "01900000-0000-7000-8000-000000009202";
const ALBUM: &str = "01900000-0000-7000-8000-000000009203";
const PLACE: &str = "01900000-0000-7000-8000-000000009204";
const BLOB_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BLOB_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("room-photos-boards-places")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    call(
        &handle,
        "place.add",
        json!({ "id": PLACE, "title": "Cubbon Park", "lat": 12.9763, "lon": 77.5929 }),
        "place",
    );
    call(
        &handle,
        "photo.add",
        json!({
            "id": PHOTO_A, "title": "Morning walk", "blob": BLOB_A, "size": 3_200_000,
            "media_type": "image/jpeg", "form": "photo", "width": 4032, "height": 3024,
            "taken_at": "2026-11-04T02:18:00.000Z", "offset_min": 330, "place_id": PLACE,
            "lat": 12.976_42, "lon": 77.592_88,
            "exif": { "make": "Apple", "model": "iPhone 16 Pro" },
            "arrived_via": "picker", "arrived_label": "Camera roll"
        }),
        "photo-a",
    );
    call(
        &handle,
        "photo.add",
        json!({
            "id": PHOTO_B, "title": "Evening", "blob": BLOB_B, "size": 1024,
            "media_type": "image/jpeg", "form": "photo",
            "taken_at": "2026-11-03T12:00:00.000Z"
        }),
        "photo-b",
    );
    call(
        &handle,
        "container.create",
        json!({ "id": ALBUM, "kind": "album", "title": "Walks" }),
        "album",
    );
    call(
        &handle,
        "edge.add",
        json!({ "from": ALBUM, "rel": "contains", "to": PHOTO_A }),
        "album-a",
    );
    handle
}

fn call(handle: &Handle, command: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(command, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{command}: {:?}",
        outcome.reason
    );
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request answers");
    match response.kind.expect("response kind") {
        wire::response::Kind::Room(response) => response.shown,
        _ => panic!("expected a room response"),
    }
}

fn effects(handle: &Handle, instance: u64, selector_id: &str) -> Vec<wire::ShellEffect> {
    event_effects(
        handle,
        instance,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector_id.to_owned(),
        }),
    )
}

fn event_effects(
    handle: &Handle,
    instance: u64,
    kind: wire::room_event::Kind,
) -> Vec<wire::ShellEffect> {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent { kind: Some(kind) }),
                })),
            })),
        })
        .expect("room request answers");
    match response.kind.expect("response kind") {
        wire::response::Kind::Room(response) => response.effects,
        _ => panic!("expected a room response"),
    }
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
    .pop()
    .expect("the event shows a room")
}

fn tap(handle: &Handle, instance: u64, selector_id: &str) -> wire::RoomShown {
    send(
        handle,
        instance,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector_id.to_owned(),
        }),
    )
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn room(shown: &wire::RoomShown) -> &wire::Room {
    shown.room.as_ref().expect("a room")
}

fn blocks(shown: &wire::RoomShown) -> Vec<&wire::RoomBlock> {
    fn walk<'a>(blocks: &'a [wire::RoomBlock], out: &mut Vec<&'a wire::RoomBlock>) {
        for block in blocks {
            out.push(block);
            if let Some(wire::room_block::Kind::Section(section)) = block.kind.as_ref() {
                walk(&section.blocks, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(wire::room::State::Ready(ready)) = room(shown).state.as_ref() {
        walk(&ready.blocks, &mut out);
    }
    out
}

fn grid(shown: &wire::RoomShown) -> Option<&wire::RoomPhotoGrid> {
    blocks(shown)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid),
            _ => None,
        })
}

fn tile_ids(grid: &wire::RoomPhotoGrid) -> Vec<String> {
    grid.sections
        .iter()
        .flat_map(|section| section.tiles.iter())
        .filter_map(|tile| tile.thumb.as_ref().map(|thumb| thumb.r#ref.clone()))
        .collect()
}

fn title(shown: &wire::RoomShown) -> &str {
    room(shown)
        .header
        .as_ref()
        .map_or("", |header| header.title.as_str())
}

fn rendered(shown: &wire::RoomShown) -> String {
    format!("{:?}", room(shown))
}

fn shelves(shown: &wire::RoomShown) -> &wire::RoomPhotoShelves {
    blocks(shown)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoShelves(shelves)) => Some(shelves),
            _ => None,
        })
        .expect("the place shelves")
}

fn confirm(shown: &wire::RoomShown) -> &wire::RoomConfirm {
    blocks(shown)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Confirm(confirm)) => Some(confirm),
            _ => None,
        })
        .expect("the confirm")
}

fn details_rows(shown: &wire::RoomShown) -> Vec<&wire::RoomRow> {
    grid(shown)
        .and_then(|grid| grid.viewer.as_ref())
        .expect("the viewer")
        .details
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) => Some(row),
            _ => None,
        })
        .collect()
}

#[test]
fn emptying_trash_names_the_photos_and_how_many_are_not_backed_up() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    call(
        &handle,
        "entity.trash",
        json!({ "ids": [PHOTO_A, PHOTO_B] }),
        "trash-both",
    );
    let shown = open(&handle, "photos/trash/empty");
    let sheet = confirm(&shown);
    assert_eq!(sheet.title, "Delete 2 photos forever?");
    assert_eq!(
        sheet.warning,
        "2 of these photos aren't backed up yet. No backup device can bring them back."
    );
    assert_eq!(
        sheet.body,
        "Captions, tags and album entries go too. This cannot be undone."
    );
    assert_eq!(sheet.confirm_label, "Delete forever");
}

#[test]
fn an_empty_trash_of_albums_alone_keeps_the_plain_question() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    call(
        &handle,
        "entity.trash",
        json!({ "ids": [ALBUM] }),
        "trash-album",
    );
    let shown = open(&handle, "photos/trash/empty");
    assert_eq!(confirm(&shown).title, "Empty trash?");
}

#[test]
fn details_copy_the_exact_location_only_on_the_members_tap() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    assert!(
        !rendered(&shown).contains("12.97642"),
        "no digits on the page"
    );
    let place = details_rows(&shown)
        .into_iter()
        .find(|row| row.title == "Cubbon Park")
        .expect("the place row");
    let menu: Vec<&str> = place
        .menu
        .as_ref()
        .expect("the place menu")
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(menu, ["Change", "Remove", "Copy exact location"]);

    let asked = effects(&handle, shown.instance, "fact/place/copy");
    let copied = asked
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::ClipboardCopy(copy)) => Some(copy),
            _ => None,
        })
        .expect("a clipboard copy");
    assert_eq!(copied.text, "12.97642, 77.59288");
    assert!(!copied.sealed);

    let without = open(&handle, &format!("photos/photo/{PHOTO_B}"));
    assert!(!rendered(&without).contains("Copy exact location"));
}

#[test]
fn details_list_the_labels_and_offer_to_add_one() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let bare = open(&handle, &format!("photos/photo/{PHOTO_B}"));
    let tags = details_tags(&bare);
    assert!(tags.chips.is_empty());
    assert_eq!(
        tags.add.as_ref().expect("the add chip").label,
        "Add a label"
    );

    call(
        &handle,
        "tag.add",
        json!({ "ids": [PHOTO_A], "label": "park" }),
        "tag-park",
    );
    let shown = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    let tags = details_tags(&shown);
    let labels: Vec<&str> = tags.chips.iter().map(|chip| chip.label.as_str()).collect();
    assert_eq!(labels, ["park"]);
    let add = tags.add.as_ref().expect("the add chip");
    let organize = tap(&handle, shown.instance, &add.selector_id);
    assert!(
        room(&organize).key.starts_with("organize/"),
        "{}",
        room(&organize).key
    );
}

fn details_tags(shown: &wire::RoomShown) -> &wire::RoomTags {
    grid(shown)
        .and_then(|grid| grid.viewer.as_ref())
        .expect("the viewer")
        .details
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Tags(tags)) => Some(tags),
            _ => None,
        })
        .expect("the tags block")
}

#[test]
fn places_are_cards_that_name_their_place_then_a_map_of_areas() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, "photos/places");
    assert_eq!(title(&shown), "Places");
    let cards = shelves(&shown);
    assert_eq!(cards.layout, wire::RoomPhotoShelvesLayout::Grid as i32);
    let card = &cards.shelves[0];
    assert_eq!(card.title, "Cubbon Park");
    assert_eq!(card.count_label, "1 photo");
    assert_eq!(
        card.cover.as_ref().map(|cover| cover.r#ref.as_str()),
        Some(PHOTO_A)
    );
    assert_eq!(
        card.action.as_ref().map(|action| action.label.as_str()),
        Some("Name this place")
    );
    let text = rendered(&shown);
    assert!(text.contains("1 photo has no place."), "{text}");
    assert!(text.contains("Open them."), "{text}");

    let choice = blocks(&shown)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Choice(choice)) => Some(choice.clone()),
            _ => None,
        })
        .expect("the Cards and Map choice");
    let options: Vec<&str> = choice
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(options, ["Cards", "Map"]);
    let map = send(
        &handle,
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: choice.selector_id.clone(),
            seq: 1,
            value: Some(wire::room_change::Value::Option("map".to_owned())),
        }),
    );
    let plate = shelves(&map);
    assert_eq!(plate.layout, wire::RoomPhotoShelvesLayout::Map as i32);
    assert_eq!(plate.north_label, "N");
    assert_eq!(plate.shelves.len(), 1);
    assert_eq!(plate.shelves[0].count_label, "1");
    assert_eq!(
        (plate.shelves[0].spot_x_milli, plate.shelves[0].spot_y_milli),
        (500, 500)
    );
    let text = rendered(&map);
    assert!(
        text.contains("Places are grouped by area from your own coordinates."),
        "{text}"
    );
    assert!(text.contains("Cubbon Park, 1 photo"), "{text}");
}

#[test]
fn the_photos_with_no_place_open_as_their_own_grid() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, "photos/places/unplaced");
    assert_eq!(title(&shown), "No place");
    assert_eq!(tile_ids(grid(&shown).expect("grid")), [PHOTO_B]);
}

fn header_key<'a>(shown: &'a wire::RoomShown, label: &str) -> &'a wire::RoomKey {
    room(shown)
        .header
        .as_ref()
        .and_then(|header| header.keys.iter().find(|key| key.label == label))
        .expect("the header key")
}

#[test]
fn the_edit_verb_opens_crop_and_rotate_and_save_draws_a_new_photo() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let viewer = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    let editor = tap(&handle, viewer.instance, "viewer/verb/edit");
    assert_eq!(room(&editor).key, format!("photos/photo/{PHOTO_A}/edit"));
    assert_eq!(title(&editor), "Crop and rotate");
    let save = header_key(&editor, "Save new photo").selector_id.clone();
    let text = rendered(&editor);
    assert!(
        text.contains("from a photo taken 4 November 2026"),
        "{text}"
    );
    assert!(!text.contains("Reset"), "nothing to reset yet");

    let unchanged = send(
        &handle,
        editor.instance,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: save.clone(),
        }),
    );
    assert!(rendered(&unchanged).contains("Crop, turn or flip the photo first."));

    let ratio = blocks(&editor)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Choice(choice)) => Some(choice.clone()),
            _ => None,
        })
        .expect("the ratio choice");
    let labels: Vec<&str> = ratio
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["Original", "1 : 1", "3 : 2"]);
    send(
        &handle,
        editor.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: ratio.selector_id.clone(),
            seq: 1,
            value: Some(wire::room_change::Value::Option("square".to_owned())),
        }),
    );
    let turned = tap(&handle, editor.instance, "edit/rotate");
    let text = rendered(&turned);
    assert!(text.contains("Cropped to 1 : 1, rotated +90°"), "{text}");
    assert!(text.contains("Reset"), "{text}");

    let after = send(
        &handle,
        editor.instance,
        wire::room_event::Kind::Tap(wire::RoomTap { selector_id: save }),
    );
    let text = rendered(&after);
    assert!(
        text.contains("original"),
        "a photo whose file is not on this phone refuses in a sentence: {text}"
    );
}
