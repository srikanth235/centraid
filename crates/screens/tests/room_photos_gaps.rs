//! The Photos gaps the owner approved: the scroll indicator, dragging a run in Select, the viewer's
//! strip, On this day (on Collections), and the camera and date facts in the viewer's details.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
// 2026-11-26 10:00 UTC.
const NOW: i64 = 1_795_687_200_000;

fn id(n: usize) -> String {
    format!("01900000-0000-7000-8000-{n:012x}")
}

fn open_phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("room-photos-gaps")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    handle
}

fn add(handle: &Handle, n: usize, taken_at: &str, extra: serde_json::Value) {
    let mut input = json!({
        "id": id(n),
        "title": format!("Photo {n}"),
        "blob": format!("{n:064x}"),
        "size": 2048,
        "media_type": "image/jpeg",
        "form": "photo",
        "taken_at": taken_at,
    });
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default());
    let outcome = handle
        .command("photo.add", &input, &format!("photo-{n}"))
        .expect("photo.add answers");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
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

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn tap(handle: &Handle, instance: u64, selector: &str) -> Vec<wire::RoomShown> {
    send(
        handle,
        instance,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector.to_owned(),
        }),
    )
}

fn canvas(
    handle: &Handle,
    instance: u64,
    selector: &str,
    kind: wire::room_canvas_event::Kind,
) -> wire::RoomShown {
    send(
        handle,
        instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: selector.to_owned(),
            kind: Some(kind),
        }),
    )
    .pop()
    .expect("the canvas event shows a room")
}

fn room(shown: &wire::RoomShown) -> &wire::Room {
    shown.room.as_ref().expect("a room")
}

fn blocks(shown: &wire::RoomShown) -> Vec<&wire::RoomBlock> {
    let mut out = Vec::new();
    if let Some(wire::room::State::Ready(ready)) = room(shown).state.as_ref() {
        out.extend(ready.blocks.iter());
    }
    out
}

fn grid(shown: &wire::RoomShown) -> &wire::RoomPhotoGrid {
    blocks(shown)
        .into_iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
            _ => None,
        })
        .expect("a photo grid")
}

fn tile_ids(grid: &wire::RoomPhotoGrid) -> Vec<String> {
    grid.sections
        .iter()
        .flat_map(|section| section.tiles.iter())
        .filter_map(|tile| tile.thumb.as_ref().map(|thumb| thumb.r#ref.clone()))
        .collect()
}

fn sections(shown: &wire::RoomShown) -> Vec<&wire::RoomSection> {
    blocks(shown)
        .into_iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => Some(section),
            _ => None,
        })
        .collect()
}

/// The On this day shelf, which leads Collections when it is drawn at all.
fn on_this_day(collections: &wire::RoomShown) -> Option<&wire::RoomSection> {
    sections(collections)
        .into_iter()
        .next()
        .filter(|section| section.heading == "On this day")
}

fn cards(section: &wire::RoomSection) -> Vec<&wire::RoomPhotoShelf> {
    section
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoShelves(shelves)) => Some(shelves),
            _ => None,
        })
        .flat_map(|shelves| shelves.shelves.iter())
        .collect()
}

#[test]
fn on_this_day_offers_each_past_year_and_hides_on_a_day_with_none() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2025-11-26T09:00:00Z", json!({}));
    add(&handle, 2, "2025-11-26T18:30:00Z", json!({}));
    add(&handle, 3, "2023-11-26T08:00:00Z", json!({}));
    add(&handle, 4, "2025-11-25T08:00:00Z", json!({}));

    let shown = open(&handle, "photos/collections");
    let section = on_this_day(&shown).expect("the row leads Collections");
    assert_eq!(section.heading, "On this day");
    assert_eq!(section.count_label, "26 November");
    let cards = cards(section);
    let titles: Vec<(&str, &str)> = cards
        .iter()
        .map(|card| (card.title.as_str(), card.count_label.as_str()))
        .collect();
    assert_eq!(
        titles,
        [("A year ago", "2 photos"), ("3 years ago", "1 photo")]
    );

    let day = tap(&handle, shown.instance, &cards[0].selector_id).remove(0);
    assert_eq!(room(&day).key, "photos/on-this-day/2025-11-26");
    assert_eq!(tile_ids(grid(&day)).len(), 2);
}

#[test]
fn on_this_day_is_not_drawn_when_no_past_year_holds_the_date() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2025-11-25T09:00:00Z", json!({}));
    add(&handle, 2, "2026-11-26T08:00:00Z", json!({}));

    let shown = open(&handle, "photos/collections");
    assert!(on_this_day(&shown).is_none());
    assert_eq!(sections(&shown)[0].heading, "Pinned");
}

#[test]
fn an_archived_photo_does_not_resurface_on_its_day() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2025-11-26T09:00:00Z", json!({}));
    add(&handle, 2, "2025-06-01T09:00:00Z", json!({}));
    handle
        .command(
            "flag.set",
            &json!({ "id": id(1), "flag": "archived" }),
            "archive",
        )
        .expect("archives");
    let shown = open(&handle, "photos/collections");
    assert!(on_this_day(&shown).is_none());
}

#[test]
fn the_library_draws_no_on_this_day_shelf() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2025-11-26T09:00:00Z", json!({}));
    add(&handle, 2, "2023-11-26T08:00:00Z", json!({}));

    let library = open(&handle, "photos");
    assert!(sections(&library).is_empty());
    assert!(!format!("{:?}", room(&library)).contains("otd/"));
    assert_eq!(tile_ids(grid(&library)).len(), 2);
    assert!(on_this_day(&open(&handle, "photos/collections")).is_some());
}

fn month_photos(handle: &Handle) {
    let mut n = 0;
    for (month, count) in [
        ("2026-11", 3),
        ("2026-08", 2),
        ("2025-08", 4),
        ("2024-02", 1),
    ] {
        for day in 0..count {
            n += 1;
            add(
                handle,
                n,
                &format!("{month}-{:02}T09:00:00Z", day + 10),
                json!({}),
            );
        }
    }
}

#[test]
fn the_grid_runs_oldest_first_with_a_date_per_day_and_no_headings_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    month_photos(&handle);

    let shown = open(&handle, "photos");
    let sections = &grid(&shown).sections;
    let dates: Vec<&str> = sections.iter().map(|s| s.date.as_str()).collect();
    assert_eq!(
        dates.first(),
        Some(&"10 Feb 2024"),
        "the oldest is at the top"
    );
    assert_eq!(
        dates.last(),
        Some(&"12 Nov 2026"),
        "the newest is at the foot"
    );
    assert_eq!(dates.len(), 10, "one run per day");
    assert!(
        sections.iter().all(|s| s.heading.is_empty()),
        "the All grid has no month or day headings"
    );
    assert_eq!(
        tile_ids(grid(&shown)).last(),
        Some(&id(3)),
        "the newest tile is last"
    );
}

#[test]
fn the_months_and_years_levels_keep_their_headings_and_dates() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    month_photos(&handle);
    let shown = open(&handle, "photos");
    let months = canvas(
        &handle,
        shown.instance,
        "photo-grid-zoom",
        wire::room_canvas_event::Kind::PhotoZoom(wire::RoomPhotoZoomed {
            zoom: wire::RoomPhotoZoom::Months as i32,
        }),
    );
    let pairs: Vec<(&str, &str)> = grid(&months)
        .sections
        .iter()
        .map(|s| (s.heading.as_str(), s.date.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("February 2024", "February 2024"),
            ("August 2025", "August 2025"),
            ("August 2026", "August 2026"),
            ("November 2026", "November 2026"),
        ]
    );
}

#[test]
fn the_subtitle_counts_the_library_and_the_indicator_spans_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    month_photos(&handle);
    let shown = open(&handle, "photos");
    assert_eq!(room(&shown).header.as_ref().unwrap().subtitle, "10 photos");
    let rail = grid(&shown).scrubber.as_ref().expect("the indicator");
    assert_eq!(rail.total, 10);
    assert_eq!(rail.a11y_label, "Scrub by date");
}

#[test]
fn a_library_of_one_photo_says_so_and_draws_no_indicator() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2026-11-10T09:00:00Z", json!({}));
    let shown = open(&handle, "photos");
    assert_eq!(room(&shown).header.as_ref().unwrap().subtitle, "1 photo");
    assert!(grid(&shown).scrubber.is_none());
}

#[test]
fn a_big_library_counts_once_and_a_drag_of_the_indicator_loads_through_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    let mut n = 0;
    for (month, count) in [("2026-10", 40), ("2025-03", 30), ("2022-06", 2)] {
        for day in 0..count {
            n += 1;
            add(
                &handle,
                n,
                &format!("{month}-{:02}T{:02}:00:00Z", day % 28 + 1, day / 28),
                json!({}),
            );
        }
    }
    let shown = open(&handle, "photos");
    let first = grid(&shown);
    assert_eq!(tile_ids(first).len(), 50);
    assert_eq!(first.scrubber.as_ref().expect("the indicator").total, 72);
    assert_eq!(room(&shown).header.as_ref().unwrap().subtitle, "72 photos");
    assert!(!first.next_page_selector_id.is_empty());

    let jumped = canvas(
        &handle,
        shown.instance,
        "photo-grid-scrub",
        wire::room_canvas_event::Kind::PhotoScrub(wire::RoomPhotoScrubbed { position: 60 }),
    );
    assert_eq!(
        tile_ids(grid(&jumped)).len(),
        72,
        "the drag loads through its place"
    );
    let oldest = grid(&jumped).sections.first().expect("a run");
    assert_eq!(oldest.date, "1 Jun 2022");
}

#[test]
fn dragging_across_tiles_picks_a_run_and_back_unpicks_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    month_photos(&handle);
    let shown = open(&handle, "photos");
    let key = room(&shown)
        .header
        .as_ref()
        .unwrap()
        .keys
        .iter()
        .find(|key| key.label == "Select")
        .expect("the Select key")
        .selector_id
        .clone();
    let selecting = tap(&handle, shown.instance, &key).remove(0);
    assert!(grid(&selecting).selecting);
    assert!(grid(&selecting).scrubber.is_none(), "no rail while picking");
    let ids = tile_ids(grid(&selecting));

    let run = canvas(
        &handle,
        shown.instance,
        "photo-grid-run",
        wire::room_canvas_event::Kind::PhotoRun(wire::RoomPhotoRunPicked {
            photo_ids: ids[1..5].to_vec(),
            picked: true,
        }),
    );
    let picked: Vec<bool> = grid(&run)
        .sections
        .iter()
        .flat_map(|section| section.tiles.iter())
        .map(|tile| tile.selected)
        .collect();
    assert_eq!(picked.iter().filter(|on| **on).count(), 4);
    assert_eq!(room(&run).selection.as_ref().unwrap().label, "4 selected");
    let header = room(&run).header.as_ref().expect("a header");
    assert!(
        header.subtitle.is_empty(),
        "the count is said once, in the bar"
    );
    let bar = room(&run).selection.as_ref().unwrap();
    assert!(bar.icon_bar);
    let ends: Vec<&str> = bar.actions.iter().map(|a| a.icon.as_str()).collect();
    assert_eq!(ends, ["Share", "Trash"]);
    let more: Vec<&str> = bar
        .more
        .as_ref()
        .unwrap()
        .sections
        .iter()
        .flat_map(|s| s.items.iter())
        .map(|i| i.label.as_str())
        .collect();
    assert_eq!(more, ["Select all", "Move or tag", "Star"]);

    let back = canvas(
        &handle,
        shown.instance,
        "photo-grid-run",
        wire::room_canvas_event::Kind::PhotoRun(wire::RoomPhotoRunPicked {
            photo_ids: ids[3..5].to_vec(),
            picked: false,
        }),
    );
    assert_eq!(room(&back).selection.as_ref().unwrap().label, "2 selected");
}

#[test]
fn send_copies_lives_in_the_selection_menu_and_refuses_over_the_byte_cap() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(
        &handle,
        1,
        "2026-11-10T09:00:00Z",
        json!({ "size": 300 * 1024 * 1024 }),
    );
    add(
        &handle,
        2,
        "2026-11-11T09:00:00Z",
        json!({ "size": 300 * 1024 * 1024 }),
    );
    let shown = open(&handle, "photos");
    let select = room(&shown)
        .header
        .as_ref()
        .unwrap()
        .keys
        .iter()
        .find(|key| key.label == "Select")
        .unwrap()
        .selector_id
        .clone();
    let selecting = tap(&handle, shown.instance, &select).remove(0);
    let share = &room(&selecting).selection.as_ref().unwrap().actions[0];
    assert_eq!(
        (share.label.as_str(), share.icon.as_str()),
        ("Send copies", "Share")
    );
    assert!(!share.enabled, "nothing is picked yet");
    let send_copies = share.selector_id.clone();

    let ids = tile_ids(grid(&selecting));
    canvas(
        &handle,
        shown.instance,
        "photo-grid-run",
        wire::room_canvas_event::Kind::PhotoRun(wire::RoomPhotoRunPicked {
            photo_ids: ids.clone(),
            picked: true,
        }),
    );
    let refused = tap(&handle, shown.instance, &send_copies).remove(0);
    let status = room(&refused).status_line.as_ref().expect("a status line");
    assert!(status.refused);
    assert_eq!(
        status.sentence,
        "A send carries up to 500 MB. Choose fewer photos."
    );
}

fn viewer(shown: &wire::RoomShown) -> &wire::RoomPhotoViewer {
    grid(shown).viewer.as_ref().expect("the viewer")
}

#[test]
fn the_viewer_strip_holds_the_neighbours_with_the_current_one_marked() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    for n in 1..=20 {
        add(&handle, n, &format!("2026-11-{n:02}T09:00:00Z"), json!({}));
    }
    // Newest first: photo 20 is index 0, photo 10 is index 10.
    let shown = open(&handle, &format!("photos/photo/{}", id(10)));
    let strip = &viewer(&shown).strip;
    assert_eq!(strip.len(), 15, "seven each side and the current one");
    let current: Vec<u32> = strip
        .iter()
        .filter(|item| item.current)
        .map(|item| item.index)
        .collect();
    assert_eq!(current, [10]);
    assert_eq!(strip.first().unwrap().index, 3);
    assert_eq!(strip.last().unwrap().index, 17);

    let edge = open(&handle, &format!("photos/photo/{}", id(20)));
    let strip = &viewer(&edge).strip;
    assert_eq!(strip.first().unwrap().index, 0);
    assert_eq!(strip.len(), 8, "no photos before the newest");

    let alone = {
        let lone = tempfile::tempdir().unwrap();
        let phone = open_phone(lone.path());
        add(&phone, 1, "2026-11-01T09:00:00Z", json!({}));
        let shown = open(&phone, &format!("photos/photo/{}", id(1)));
        viewer(&shown).strip.len()
    };
    assert_eq!(alone, 0, "a lone photo has nothing to scrub");
}

#[test]
fn the_viewer_names_its_date_and_time_and_place_in_its_bar() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(
        &handle,
        1,
        "2026-11-04T02:18:00Z",
        json!({ "offset_min": 330 }),
    );
    let shown = open(&handle, &format!("photos/photo/{}", id(1)));
    assert_eq!(viewer(&shown).title, "4 November 2026");
    assert_eq!(viewer(&shown).subtitle, "07:48");
}

fn info(viewer: &wire::RoomPhotoViewer) -> &wire::RoomPhotoInfo {
    viewer.info.as_ref().expect("the inline details")
}

fn camera(viewer: &wire::RoomPhotoViewer) -> &wire::RoomPhotoCamera {
    info(viewer).camera.as_ref().expect("the camera card")
}

#[test]
fn details_carry_the_caption_when_file_and_the_camera_card_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(
        &handle,
        1,
        "2026-11-04T02:18:00Z",
        json!({
            "offset_min": 330,
            "width": 4032,
            "height": 3024,
            "size": 3_200_000,
            "exif": {
                "file_name": "IMG_4821.HEIC",
                "model": "iPhone 16 Pro",
                "lens": "Main camera",
                "focal_length_mm": 24,
                "f_number": 1.8,
                "exposure_s": 0.008333,
                "iso": 64,
                "exposure_bias_ev": 0
            }
        }),
    );
    let shown = open(&handle, &format!("photos/photo/{}", id(1)));
    let viewer = viewer(&shown);
    let info = info(viewer);
    assert_eq!(info.when_line, "Wednesday · 4 Nov 2026 · 07:48");
    assert_eq!(info.file_name, "IMG_4821.HEIC");
    let caption = info.caption.as_ref().expect("the caption field");
    assert!(caption.label.is_empty());
    assert_eq!(caption.hint, "Add a caption");
    assert_eq!(info.adjust.as_ref().expect("adjust").label, "Adjust");
    let camera = camera(viewer);
    assert_eq!(camera.model, "iPhone 16 Pro");
    assert_eq!(camera.lens, "Main camera");
    assert_eq!(camera.size_line, "12 MP · 4032 × 3024 · 3.2 MB");
    assert_eq!(
        camera.exposure,
        ["ISO 64", "24 mm", "0 ev", "ƒ/1.8", "1/120 s"]
    );
    assert!(
        !format!("{:?}", viewer.details).contains("Adjust date and time"),
        "the details hold no Captured, File or Camera facts"
    );
}

#[test]
fn a_heic_file_wears_the_heif_badge() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(
        &handle,
        1,
        "2026-11-04T02:18:00Z",
        json!({ "media_type": "image/heic" }),
    );
    let shown = open(&handle, &format!("photos/photo/{}", id(1)));
    assert_eq!(camera(viewer(&shown)).format, "HEIF");
}

#[test]
fn a_file_with_no_camera_facts_draws_no_model_lens_or_exposure() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2026-11-04T02:18:00Z", json!({}));
    let shown = open(&handle, &format!("photos/photo/{}", id(1)));
    let camera = camera(viewer(&shown));
    assert!(camera.model.is_empty());
    assert!(camera.lens.is_empty());
    assert!(camera.exposure.is_empty());
    assert!(!camera.size_line.is_empty());
}

#[test]
fn editing_the_caption_renames_the_photo() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(&handle, 1, "2026-11-04T02:18:00Z", json!({}));
    let shown = open(&handle, &format!("photos/photo/{}", id(1)));
    let field = info(viewer(&shown))
        .caption
        .as_ref()
        .expect("the caption field")
        .selector_id
        .clone();
    send(
        &handle,
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Text("Lalbagh at dawn".to_owned())),
        }),
    );
    let reader = centraid_domain::read::Reader::open(handle.path()).expect("reader opens");
    let photo = reader
        .run(
            &centraid_domain::apps::photos::BY_ID,
            &centraid_domain::read::Args::new().text("id", id(1)),
        )
        .expect("by_id answers")
        .rows
        .remove(0);
    assert_eq!(photo.title, "Lalbagh at dawn");
}

#[test]
fn adjusting_the_date_and_time_writes_the_capture_moment_through_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(
        &handle,
        1,
        "2026-11-04T02:18:00Z",
        json!({ "offset_min": 330 }),
    );
    let viewer_room = open(&handle, &format!("photos/photo/{}", id(1)));
    let adjust = info(viewer(&viewer_room))
        .adjust
        .as_ref()
        .expect("the adjust link")
        .selector_id
        .clone();
    let sheet = tap(&handle, viewer_room.instance, &adjust).remove(0);
    assert_eq!(room(&sheet).key, format!("photos/photo/{}/when", id(1)));
    let Some(wire::room::State::Ready(ready)) = room(&sheet).state.as_ref() else {
        panic!("the sheet is ready")
    };
    let Some(wire::room_block::Kind::Form(form)) = ready.blocks[0].kind.as_ref() else {
        panic!("a form")
    };
    let Some(wire::room_field::Input::Moment(moment)) = form.fields[0].input.as_ref() else {
        panic!("a moment field")
    };
    assert_eq!(
        moment.value, "2026-11-04T07:48",
        "the photo's own wall clock"
    );
    let field = form.fields[0].selector_id.clone();
    let Some(wire::room_form::Save::Explicit(save)) = form.save.as_ref() else {
        panic!("explicit save")
    };
    let save = save.save_selector_id.clone();

    send(
        &handle,
        sheet.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Moment(
                "2024-03-09T21:05".to_owned(),
            )),
        }),
    );
    let saved = tap(&handle, sheet.instance, &save);
    assert!(
        saved
            .iter()
            .any(|shown| room(shown).key == format!("photos/photo/{}", id(1))),
        "the sheet closes onto the viewer: {saved:?}"
    );

    let reader = centraid_domain::read::Reader::open(handle.path()).expect("reader opens");
    let photo = reader
        .run(
            &centraid_domain::apps::photos::BY_ID,
            &centraid_domain::read::Args::new().text("id", id(1)),
        )
        .expect("by_id answers")
        .rows
        .remove(0);
    assert_eq!(
        photo.taken_at.as_deref().map(|at| &at[..16]),
        Some("2024-03-09T15:35"),
        "21:05 at +05:30 is 15:35 UTC"
    );

    let after = open(&handle, &format!("photos/photo/{}", id(1)));
    assert_eq!(viewer(&after).title, "9 March 2024");
    assert_eq!(viewer(&after).subtitle, "21:05");
}

#[test]
fn a_wall_clock_that_is_not_one_is_refused_in_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open_phone(dir.path());
    add(
        &handle,
        1,
        "2026-11-04T02:18:00Z",
        json!({ "offset_min": 330 }),
    );
    let sheet = open(&handle, &format!("photos/photo/{}/when", id(1)));
    let Some(wire::room::State::Ready(ready)) = room(&sheet).state.as_ref() else {
        panic!("ready")
    };
    let Some(wire::room_block::Kind::Form(form)) = ready.blocks[0].kind.as_ref() else {
        panic!("form")
    };
    let field = form.fields[0].selector_id.clone();
    let Some(wire::room_form::Save::Explicit(save)) = form.save.as_ref() else {
        panic!("explicit")
    };
    let save = save.save_selector_id.clone();
    send(
        &handle,
        sheet.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Moment(
                "2024-13-99T99:99".to_owned(),
            )),
        }),
    );
    let after = tap(&handle, sheet.instance, &save).remove(0);
    assert_eq!(room(&after).key, format!("photos/photo/{}/when", id(1)));
    assert!(format!("{:?}", room(&after)).contains("Enter a valid date and time."));
}
