#[path = "support/search.rs"]
mod search_support;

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
                Arc::new(SeededIds::new("room-photos-boards")),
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
        json!({ "id": PLACE, "title": "Cubbon Park" }),
        "place",
    );
    call(
        &handle,
        "photo.add",
        json!({
            "id": PHOTO_A, "title": "Morning walk", "blob": BLOB_A, "size": 3_200_000,
            "media_type": "image/jpeg", "form": "photo", "width": 4032, "height": 3024,
            "taken_at": "2026-11-04T02:18:00.000Z", "offset_min": 330, "place_id": PLACE,
            "exif": { "make": "Apple", "model": "iPhone 16 Pro" },
            "arrived_via": "picker", "arrived_label": "Photos"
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
        wire::response::Kind::Room(response) => response
            .shown
            .into_iter()
            .map(|s| search_support::settle(handle, s))
            .collect(),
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
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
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

fn viewer(shown: &wire::RoomShown) -> &wire::RoomPhotoViewer {
    grid(shown)
        .and_then(|grid| grid.viewer.as_ref())
        .expect("the viewer")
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

#[test]
fn the_library_opens_on_all_and_its_filter_is_all_photos_or_starred() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, "photos");
    let grid = grid(&shown).expect("the library grid");
    assert_eq!(grid.zoom, wire::RoomPhotoZoom::All as i32);
    let filter = room(&shown)
        .header
        .as_ref()
        .and_then(|header| header.filter.as_ref())
        .and_then(|filter| filter.menu.as_ref())
        .expect("the Show menu");
    let labels: Vec<&str> = filter
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(labels, ["All photos", "Starred"]);
}

#[test]
fn the_viewer_toolbar_is_share_then_star_info_edit_then_trash_with_archive_in_the_menu() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    let labels: Vec<String> = viewer(&shown)
        .toolbar
        .iter()
        .filter_map(|verb| verb.action.as_ref().map(|action| action.label.clone()))
        .collect();
    assert_eq!(
        labels,
        ["Send a copy", "Star", "Info", "Edit", "Move to trash"]
    );
    let menu: Vec<String> = viewer(&shown)
        .menu
        .as_ref()
        .expect("the More menu")
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .map(|item| item.label.clone())
        .collect();
    assert!(!menu.iter().any(|label| label == "Slideshow"), "{menu:?}");
    assert!(menu.iter().any(|label| label == "Add to album"), "{menu:?}");
    assert!(menu.iter().any(|label| label == "Archive"), "{menu:?}");
}

#[test]
fn the_viewer_star_key_follows_the_photo() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let star = |shown: &wire::RoomShown| {
        viewer(shown)
            .toolbar
            .iter()
            .find(|verb| {
                verb.action
                    .as_ref()
                    .is_some_and(|action| action.selector_id == "viewer/verb/star")
            })
            .map(|verb| verb.on)
            .expect("the star verb")
    };
    let shown = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    assert!(!star(&shown));
    tap(&handle, shown.instance, "viewer/verb/star");
    let starred = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    assert!(star(&starred));
}

#[test]
fn archive_moves_a_photo_to_the_archived_shelf_and_unarchive_brings_it_back() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let library = open(&handle, "photos");
    assert!(tile_ids(grid(&library).expect("grid")).contains(&PHOTO_A.to_owned()));

    let viewer_room = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    tap(&handle, viewer_room.instance, "viewer/menu/archive");

    let library = open(&handle, "photos");
    assert!(
        !tile_ids(grid(&library).expect("grid")).contains(&PHOTO_A.to_owned()),
        "an archived photo leaves the Library"
    );
    let collections = open(&handle, "photos/collections");
    let pinned: Vec<(String, String)> = blocks(&collections)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoShelves(shelves)) => Some(
                shelves
                    .shelves
                    .iter()
                    .map(|shelf| (shelf.title.clone(), shelf.count_label.clone()))
                    .collect(),
            ),
            _ => None,
        })
        .expect("the pinned shelves");
    assert_eq!(
        pinned,
        [
            ("Starred".to_owned(), "Empty".to_owned()),
            ("Archived".to_owned(), "1".to_owned()),
            ("Videos".to_owned(), "Empty".to_owned()),
            ("Places".to_owned(), "1".to_owned()),
        ]
    );

    let shelf = open(&handle, "photos/shelf/archived");
    assert_eq!(title(&shelf), "Archived");
    assert_eq!(tile_ids(grid(&shelf).expect("grid")), [PHOTO_A.to_owned()]);

    let archived = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    let label = viewer(&archived)
        .menu
        .as_ref()
        .expect("the More menu")
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .find(|item| item.selector_id == "viewer/menu/archive")
        .map(|item| item.label.clone());
    assert_eq!(label.as_deref(), Some("Unarchive"));

    tap(&handle, archived.instance, "viewer/menu/archive");
    let library = open(&handle, "photos");
    assert!(tile_ids(grid(&library).expect("grid")).contains(&PHOTO_A.to_owned()));
}

#[test]
fn an_album_card_is_covered_by_a_photo_it_holds() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let collections = open(&handle, "photos/collections");
    let walks = blocks(&collections)
        .into_iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoShelves(shelves)) => Some(shelves),
            _ => None,
        })
        .flat_map(|shelves| shelves.shelves.iter())
        .find(|shelf| shelf.title == "Walks")
        .expect("the Walks album card");
    assert_eq!(walks.count_label, "1");
    assert_eq!(
        walks.cover.as_ref().map(|cover| cover.r#ref.as_str()),
        Some(PHOTO_A)
    );
}

#[test]
fn details_carry_capture_time_camera_place_actions_albums_and_origin() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    let info = viewer(&shown).info.as_ref().expect("the inline details");
    assert_eq!(info.when_line, "Wednesday · 4 Nov 2026 · 07:48");
    let camera = info.camera.as_ref().expect("the camera card");
    assert_eq!(camera.format, "JPEG");
    assert_eq!(camera.model, "iPhone 16 Pro");
    assert_eq!(camera.size_line, "12 MP · 4032 × 3024 · 3.2 MB");
    let details = format!("{:?}", viewer(&shown).details);
    for expected in ["Cubbon Park", "Change", "Remove", "Walks", "From Photos"] {
        assert!(details.contains(expected), "{expected} in {details}");
    }
}

#[test]
fn removing_a_place_clears_it_from_the_photo() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let shown = open(&handle, &format!("photos/photo/{PHOTO_A}"));
    let after = tap(&handle, shown.instance, "fact/place/remove");
    assert!(
        !format!("{:?}", viewer(&after).details).contains("Cubbon Park"),
        "{}",
        rendered(&after)
    );
}

#[test]
fn library_search_keeps_current_matches_in_the_photo_grid() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let library = open(&handle, "photos");
    let opened = tap(&handle, library.instance, "band/search");
    let field = room(&opened)
        .search
        .as_ref()
        .map(|search| search.selector_id.clone())
        .expect("the search field");
    let found = send(
        &handle,
        opened.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Text("Morning".to_owned())),
        }),
    );
    let matched = grid(&found).expect("current photo matches stay in a grid");
    assert_eq!(tile_ids(matched), vec![PHOTO_A.to_owned()]);
    let hit = &matched.sections[0].tiles[0];
    assert_eq!(hit.thumb.as_ref().expect("thumbnail").r#ref, PHOTO_A);
    assert_eq!(matched.sections[0].heading, "Matched Morning");
    let opened = tap(&handle, found.instance, &hit.selector_id);
    assert_eq!(room(&opened).key, format!("photos/photo/{PHOTO_A}"));
    let key = format!("search.recent.{}", handle.device_vault_id());
    let recent = handle
        .device()
        .expect("device")
        .get(&key)
        .expect("recent terms")
        .expect("opened query");
    let recent: serde_json::Value = serde_json::from_str(&recent).expect("recent JSON");
    assert_eq!(recent["terms"][0], "Morning");
}

#[test]
fn the_picker_chooses_many_and_adds_them_in_one_go() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let picker = open(&handle, &format!("photos/album/{ALBUM}/add"));
    assert_eq!(title(&picker), "Add to “Walks”");
    let grid_ids = tile_ids(grid(&picker).expect("the picker is a grid"));
    assert!(grid_ids.contains(&PHOTO_B.to_owned()));
    let picked = tap(&handle, picker.instance, &format!("tile/{PHOTO_B}"));
    let chosen = blocks(&picked)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) if section.heading == "1 chosen" => {
                section.trailing.clone()
            }
            _ => None,
        })
        .expect("the chosen count heads the sheet with Add");
    assert_eq!(chosen.label, "Add 1");
    let add = chosen.selector_id;
    tap(&handle, picked.instance, &add);
    let album = open(&handle, &format!("photos/album/{ALBUM}"));
    let mut ids = tile_ids(grid(&album).expect("the album grid"));
    ids.sort();
    assert_eq!(ids, [PHOTO_A.to_owned(), PHOTO_B.to_owned()]);
}

#[test]
fn the_band_is_library_and_collections_with_no_more() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    for key in ["photos", "photos/collections"] {
        let shown = open(&handle, key);
        let band = room(&shown).band.as_ref().expect("the band");
        let tabs: Vec<&str> = band.tabs.iter().map(|tab| tab.label.as_str()).collect();
        assert_eq!(tabs, ["Library", "Collections"], "{key}");
        assert!(band.more.is_none(), "{key} has no More");
        assert!(band.more_selector_id.is_empty(), "{key} has no More key");
        assert!(!rendered(&shown).contains("band/more"), "{key}");
    }
}

#[test]
fn collections_ends_with_utilities_in_mores_order() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let collections = open(&handle, "photos/collections");
    let Some(wire::room::State::Ready(ready)) = room(&collections).state.as_ref() else {
        panic!("Collections is ready");
    };
    let Some(wire::room_block::Kind::Section(last)) =
        ready.blocks.last().and_then(|block| block.kind.as_ref())
    else {
        panic!("Collections ends with a section");
    };
    assert_eq!(last.heading, "Utilities");
    let rows: Vec<(&str, &str)> = last
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) => {
                Some((row.selector_id.as_str(), row.title.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("more/follow-camera-roll", "Connect Photos"),
            ("collections/export", "Export"),
            ("collections/trash", "Trash"),
        ]
    );

    let trash = tap(&handle, collections.instance, "collections/trash");
    assert_eq!(room(&trash).key, "photos/trash");
}
