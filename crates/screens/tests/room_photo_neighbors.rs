use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::photos::LIBRARY_GRID;
use centraid_domain::read::{Args, Reader};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const COUNT: usize = 61;

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("photo-neighbors")),
            ),
    )
    .expect("Core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founds");
    centraid_screens::attach(&handle);
    for index in 0..COUNT {
        let outcome = handle
            .command(
                "photo.add",
                &json!({
                    "id": format!("01900000-0000-7000-8000-{index:012x}"),
                    "title": format!("Photo {index:03}"),
                    "blob": format!("{index:064x}"),
                    "size": 1024,
                    "media_type": "image/jpeg",
                    "form": "photo"
                }),
                &format!("seed-photo-{index}"),
            )
            .expect("photo.add answers");
        assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
    }
    handle
}

fn photo_ids(handle: &Handle) -> Vec<String> {
    let reader = Reader::open(handle.path()).expect("photo reader opens");
    let mut args = Args::new();
    let mut ids = Vec::new();
    loop {
        let answer = reader
            .run(&LIBRARY_GRID, &args)
            .expect("registered read answers");
        ids.extend(answer.rows.into_iter().map(|row| row.id));
        let Some(cursor) = answer.next else {
            return ids;
        };
        args = args.after(cursor);
    }
}

fn open_room(handle: &Handle, key: &str) -> wire::RoomShown {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    ..Default::default()
                })),
            })),
        })
        .expect("viewer opens")
        .kind
        .expect("response kind");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected room response: {response:?}")
    };
    response.shown.into_iter().next().expect("viewer is shown")
}

fn page_to(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector: &str,
    index: u32,
) -> wire::RoomShown {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
                            selector_id: selector.to_owned(),
                            kind: Some(wire::room_canvas_event::Kind::PhotoPage(
                                wire::RoomPhotoPaged { index },
                            )),
                        })),
                    }),
                })),
            })),
        })
        .expect("photo page request answers")
        .kind
        .expect("response kind");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected room response: {response:?}")
    };
    assert!(
        !response.shown.is_empty(),
        "photo page response has no shown room: {response:#?}"
    );
    response.shown.into_iter().next().unwrap()
}

#[test]
fn viewer_resolves_neighbors_for_owner_after_first_library_page() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let handle = phone(dir.path());
    let ids = photo_ids(&handle);
    assert_eq!(ids.len(), COUNT);
    let target = 55;
    let shown = open_room(&handle, &format!("photos/photo/{}", ids[target]));
    let room = shown.room.as_ref().expect("viewer room exists");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("viewer is ready")
    };
    let grid = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
            _ => None,
        })
        .expect("photo grid exists");
    let viewer = grid.viewer.as_ref().expect("viewer exists");
    assert_eq!(viewer.index, target as u32);
    assert_eq!(viewer.count, COUNT as u32);
    assert_eq!(viewer.tile_selector_id, format!("tile/{}", ids[target]));
    assert_eq!(
        viewer
            .current
            .as_ref()
            .unwrap()
            .thumb
            .as_ref()
            .unwrap()
            .r#ref,
        ids[target]
    );
    assert_eq!(viewer.previous_ref, ids[target - 1]);
    assert_eq!(viewer.next_ref, ids[target + 1]);

    let selector = format!("tile/{}", ids[target]);
    let paged = page_to(&handle, &shown, &selector, 58);
    assert_eq!(
        paged.room.as_ref().unwrap().key,
        format!("photos/photo/{}", ids[58])
    );
    let paged_grid = paged
        .room
        .as_ref()
        .unwrap()
        .state
        .as_ref()
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => {
                ready
                    .blocks
                    .iter()
                    .find_map(|block| match block.kind.as_ref() {
                        Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
                        _ => None,
                    })
            }
            _ => None,
        })
        .expect("paged viewer is ready");
    assert_eq!(paged_grid.viewer.as_ref().unwrap().index, 58);

    let slideshow = open_room(&handle, &format!("photos/slideshow/{}", ids[2]));
    let slid = page_to(&handle, &slideshow, &format!("tile/{}", ids[2]), 57);
    assert_eq!(
        slid.room.as_ref().unwrap().key,
        format!("photos/slideshow/{}", ids[57])
    );
    let slide_grid = slid
        .room
        .as_ref()
        .unwrap()
        .state
        .as_ref()
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => {
                ready
                    .blocks
                    .iter()
                    .find_map(|block| match block.kind.as_ref() {
                        Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
                        _ => None,
                    })
            }
            _ => None,
        })
        .expect("paged slideshow is ready");
    assert_eq!(slide_grid.viewer.as_ref().unwrap().index, 57);
    assert!(slide_grid.viewer.as_ref().unwrap().slideshow);
}

fn send(handle: &Handle, instance: u64, selector: &str) -> Vec<wire::RoomShown> {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: selector.to_owned(),
                        })),
                    }),
                })),
            })),
        })
        .expect("tap answers")
        .kind
        .expect("response kind");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected room response: {response:?}")
    };
    response.shown
}

#[test]
fn the_viewer_closes_after_download_original_and_add_to_album() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    const ALBUM: &str = "01900000-0000-7000-8000-00000000a1b1";
    handle
        .command(
            "container.create",
            &json!({ "id": ALBUM, "kind": "album", "title": "Walks" }),
            "album",
        )
        .expect("album");
    let ids = photo_ids(&handle);
    open_room(&handle, "photos");
    let viewer = open_room(&handle, &format!("photos/photo/{}", ids[0]));
    let close = viewer
        .room
        .as_ref()
        .unwrap()
        .header
        .as_ref()
        .unwrap()
        .back
        .as_ref()
        .unwrap()
        .selector_id
        .clone();

    send(&handle, viewer.instance, "viewer/menu/download");
    let sheet = send(&handle, viewer.instance, "viewer/menu/album").remove(0);
    assert!(sheet.room.as_ref().unwrap().key.ends_with("/albums"));
    let after = send(&handle, sheet.instance, &format!("album/{ALBUM}"));
    let back_on_viewer = after
        .iter()
        .find(|shown| shown.instance == viewer.instance)
        .expect("the add pops back onto the viewer");
    let close_now = back_on_viewer
        .room
        .as_ref()
        .unwrap()
        .header
        .as_ref()
        .unwrap()
        .back
        .as_ref()
        .unwrap()
        .selector_id
        .clone();
    assert_eq!(close_now, close);

    let closed = send(&handle, viewer.instance, &close);
    assert_eq!(
        closed
            .first()
            .map(|shown| shown.room.as_ref().unwrap().key.as_str()),
        Some("photos"),
        "close returns to the library: {closed:?}"
    );
}
