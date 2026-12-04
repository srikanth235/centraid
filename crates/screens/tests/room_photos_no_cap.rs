use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::{Args, Reader};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const COUNT: usize = 501;

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("photos-no-cap")),
            ),
    )
    .expect("Core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founds");
    centraid_screens::attach(&handle);
    for index in 0..COUNT {
        let id = format!("01900000-0000-7000-8000-{index:012x}");
        let blob = format!("{index:064x}");
        let outcome = handle
            .command(
                "photo.add",
                &json!({
                    "id": id,
                    "title": format!("Photo {index:03}"),
                    "blob": blob,
                    "size": 1024,
                    "media_type": "image/jpeg",
                    "form": "photo"
                }),
                &format!("seed-photo-{index}"),
            )
            .expect("photo.add answers");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "photo {index}: {:?}",
            outcome.reason
        );
    }
    handle
}

fn library_count(handle: &Handle) -> usize {
    let reader = Reader::open(handle.path()).expect("photo reader opens");
    let mut args = Args::new();
    let mut count = 0;
    loop {
        let answer = reader
            .run(&centraid_domain::apps::photos::LIBRARY_GRID, &args)
            .expect("registered Photos read answers");
        count += answer.rows.len();
        let Some(next) = answer.next else {
            return count;
        };
        args = args.after(next);
    }
}

fn open(handle: &Handle) -> wire::RoomShown {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: "photos".to_owned(),
                    root: true,
                    ..Default::default()
                })),
            })),
        })
        .expect("Photos opens")
        .kind
        .expect("response kind");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected room response: {response:?}")
    };
    response
        .shown
        .into_iter()
        .next()
        .expect("Photos screen shown")
}

fn tap(handle: &Handle, instance: u64, selector_id: &str) -> wire::RoomShown {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: selector_id.to_owned(),
                        })),
                    }),
                })),
            })),
        })
        .expect("continuation tap answers")
        .kind
        .expect("response kind");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected room response: {response:?}")
    };
    response
        .shown
        .into_iter()
        .next()
        .expect("Photos screen refreshed")
}

fn photo_grid(shown: &wire::RoomShown) -> &wire::RoomPhotoGrid {
    shown
        .room
        .as_ref()
        .and_then(|room| match room.state.as_ref() {
            Some(wire::room::State::Ready(ready)) => {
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
        .expect("the ready Photos room has a grid")
}

#[test]
fn library_continuations_reach_photo_501_without_a_total_row_cap() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let handle = phone(dir.path());
    assert_eq!(
        library_count(&handle),
        COUNT,
        "all seeded rows are readable"
    );
    let mut shown = open(&handle);
    let mut page_count = 1;
    loop {
        let grid = photo_grid(&shown);
        let visible = grid
            .sections
            .iter()
            .map(|section| section.tiles.len())
            .sum::<usize>();
        eprintln!(
            "page={page_count} revision={} visible={visible} next={}",
            shown.revision, grid.next_page_selector_id
        );
        assert!(
            visible >= page_count * 50 || visible == COUNT,
            "visible={visible}, page={page_count}, next_page={}",
            grid.next_page_selector_id
        );
        if grid.next_page_selector_id.is_empty() {
            assert_eq!(
                visible, COUNT,
                "the final continuation must include every photo"
            );
            break;
        }
        let next = grid.next_page_selector_id.clone();
        let prior_revision = shown.revision;
        shown = tap(&handle, shown.instance, &next);
        page_count += 1;
        eprintln!(
            "tap={next} prior_revision={prior_revision} returned_revision={} instance={}",
            shown.revision, shown.instance
        );
        assert!(
            page_count <= 12,
            "continuations terminate without a hidden cap"
        );
    }
    assert_eq!(page_count, 11, "501 photos require eleven 50-row pages");
}
