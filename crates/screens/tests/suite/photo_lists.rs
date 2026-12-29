//! Every list of photos runs from the oldest to the newest and keeps a swipe inside it, and the
//! sheets a photo opens say what is chosen, ask before dropping it and take back the whole.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::photo_delete_choice::{open_on, stage_from_library};
use super::photo_info_card::TINY_PNG;
use super::promise_support::{
    clock, command, last, open, phone, push, read, rendered, send, stage_bytes, tap, text_change,
};
use super::search_rows::{searched, searched_from};

const TAKEN: [&str; 4] = [
    "2026-03-01T10:00:00.000Z",
    "2026-03-01T11:00:00.000Z",
    "2026-05-09T10:00:00.000Z",
    "2026-08-20T10:00:00.000Z",
];

fn staged(handle: &Handle, salt: &str) -> wire::StageHandle {
    stage_bytes(handle, "image/png", &[TINY_PNG, salt.as_bytes()].concat())
}

fn photo(handle: &Handle, title: &str, taken: &str, more: Value) -> String {
    let staged = staged(handle, title);
    let mut input = json!({
        "blob": staged.content_hash,
        "size": staged.byte_size,
        "media_type": "image/png",
        "title": title,
        "taken_at": taken,
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        input[key] = value.clone();
    }
    made(handle, "photo.add", input, &format!("photo {title}"))
}

fn made(handle: &Handle, name: &str, input: Value, key: &str) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn four(handle: &Handle) -> Vec<String> {
    TAKEN
        .iter()
        .enumerate()
        .map(|(n, taken)| photo(handle, &format!("Beach {n}"), taken, json!({})))
        .collect()
}

fn blocks(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    match shown.room.as_ref().and_then(|room| room.state.as_ref()) {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("not ready: {other:?}"),
    }
}

pub(super) fn grids(blocks: &[wire::RoomBlock]) -> Vec<&wire::RoomPhotoGrid> {
    blocks
        .iter()
        .flat_map(|block| match &block.kind {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => vec![&**grid],
            Some(wire::room_block::Kind::Section(section)) => grids(&section.blocks),
            _ => Vec::new(),
        })
        .collect()
}

fn tiles(shown: &wire::RoomShown) -> Vec<String> {
    grids(blocks(shown))
        .iter()
        .flat_map(|grid| &grid.sections)
        .flat_map(|section| &section.tiles)
        .filter_map(|tile| tile.thumb.as_ref())
        .map(|thumb| thumb.r#ref.clone())
        .collect()
}

fn viewer(shown: &wire::RoomShown) -> &wire::RoomPhotoViewer {
    grids(blocks(shown))[0].viewer.as_ref().expect("a viewer")
}

fn strip(viewer: &wire::RoomPhotoViewer) -> Vec<String> {
    viewer
        .strip
        .iter()
        .filter_map(|item| item.thumb.as_ref())
        .map(|thumb| thumb.r#ref.clone())
        .collect()
}

fn key_of(shown: &wire::RoomShown) -> &str {
    &shown.room.as_ref().expect("a room").key
}

fn said(shown: &wire::RoomShown) -> (String, bool) {
    let status = shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .unwrap_or_else(|| panic!("no message: {}", rendered(shown)));
    (
        status.sentence.clone(),
        status.action_selector_id == "status/undo",
    )
}

fn picked(name: &str, staged: wire::StageHandle) -> wire::shell_effect_result::Outcome {
    wire::shell_effect_result::Outcome::Picked(wire::ShellPicked {
        items: vec![wire::ShellPickedItem {
            name: name.to_owned(),
            media_type: "image/png".to_owned(),
            size: staged.byte_size,
            stage_handle: Some(staged),
            ..Default::default()
        }],
    })
}

fn answered(
    effect: &wire::ShellEffect,
    outcome: wire::shell_effect_result::Outcome,
) -> wire::room_event::Kind {
    wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
        effect_id: effect.effect_id,
        outcome: Some(outcome),
    })
}

fn turned_to(handle: &Handle, shown: &wire::RoomShown, index: u32) -> wire::RoomShown {
    last(send(
        handle,
        shown,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: viewer(shown).tile_selector_id.clone(),
            kind: Some(wire::room_canvas_event::Kind::PhotoPage(
                wire::RoomPhotoPaged { index },
            )),
        }),
    ))
}

fn selection_count(shown: &wire::RoomShown) -> u32 {
    shown
        .room
        .as_ref()
        .and_then(|room| room.selection.as_ref())
        .expect("select mode")
        .count
}

fn photo_run(selector: &str, ids: &[String], picked: bool) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: selector.to_owned(),
        kind: Some(wire::room_canvas_event::Kind::PhotoRun(
            wire::RoomPhotoRunPicked {
                photo_ids: ids.to_vec(),
                picked,
            },
        )),
    })
}

#[test]
fn library_drags_only_change_shown_tiles_and_keep_live_picks_across_windows() {
    use centraid_domain::apps::photos::{LIBRARY_WINDOW, TILES_AT_ONCE};
    use wire::room_canvas_event::Kind::{PhotoRun, PhotoScrub};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-window-selection");
    let width = LIBRARY_WINDOW.decl.bound;
    let ids = (0..width + TILES_AT_ONCE + 4)
        .map(|i| photo(&handle, &format!("Photo {i}"), TAKEN[0], json!({})))
        .collect::<Vec<_>>();
    let event = |shown, selector: &str, kind| {
        last(send(
            &handle,
            shown,
            wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
                selector_id: selector.to_owned(),
                kind: Some(kind),
            }),
        ))
    };
    let scrub = |position| PhotoScrub(wire::RoomPhotoScrubbed { position });
    let run = |photo_ids, picked| PhotoRun(wire::RoomPhotoRunPicked { photo_ids, picked });
    let library = open(&handle, "photos");
    let newest = event(&library, "photo-grid-scrub", scrub(1));
    let shown = tiles(&newest);
    assert_eq!(shown.len(), width);
    let outside = ids
        .iter()
        .find(|id| !shown.contains(id))
        .expect("older tile");
    let picks = shown[width - TILES_AT_ONCE - 1..].to_vec();
    let selected = u32::try_from(picks.len()).expect("selection fits");
    let selector = &grids(blocks(&newest))[0].select_selector_id;
    assert!(!selector.is_empty());
    for bad in [
        run(vec![outside.clone()], true),
        run(vec!["unknown".to_owned(), outside.clone()], true),
        run(vec![picks[0].clone()], false),
    ] {
        let reply = send(
            &handle,
            &newest,
            wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
                selector_id: selector.clone(),
                kind: Some(bad),
            }),
        );
        assert!(reply.shown.iter().all(|room| selection_count(room) == 0));
    }
    let started = event(
        &newest,
        selector,
        run(vec![picks[0].clone(), outside.clone()], true),
    );
    assert_eq!(selection_count(&started), 1);
    let grid = grids(blocks(&started))[0];
    assert!(grid.selecting && grid.select_selector_id.is_empty() && grid.viewer.is_none());
    let chosen: Vec<_> = grid
        .sections
        .iter()
        .flat_map(|s| &s.tiles)
        .filter(|t| t.selected)
        .map(|t| t.thumb.as_ref().unwrap().r#ref.as_str())
        .collect();
    assert_eq!(chosen, [picks[0].as_str()]);
    let idle = last(send(&handle, &started, tap("selection/done")));
    let idle = event(&idle, "photo-grid-run", run(picks.clone(), true));
    let selecting = last(send(&handle, &idle, tap("filter/select")));
    assert_eq!(selection_count(&selecting), 0);
    let mut mixed = picks.clone();
    mixed.push(outside.clone());
    let picked = event(&selecting, "photo-grid-run", run(mixed, true));
    assert_eq!(selection_count(&picked), selected);
    let older = event(&picked, "photo-grid-scrub", scrub(u32::MAX));
    let visible = tiles(&older);
    assert_eq!(
        super::row_select::select_all_label(&older),
        "Select loaded items"
    );
    assert!(visible.contains(outside));
    assert!(picks.iter().all(|id| !visible.contains(id)));
    assert_eq!(selection_count(&older), selected);
    let stale = event(&older, "photo-grid-run", run(picks.clone(), false));
    assert_eq!(selection_count(&stale), selected);
    command(
        &handle,
        "flag.set",
        json!({ "ids": [picks[0]], "flag": "archived" }),
        "archive",
    );
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [picks[1]] }),
        "trash",
    );
    let updated = event(&stale, "photo-grid-scrub", scrub(u32::MAX));
    assert_eq!(selection_count(&updated), selected - 2);
    let back = event(&updated, "photo-grid-scrub", scrub(1));
    assert_eq!(selection_count(&back), selected - 2);
    let unpicked = event(&back, "photo-grid-run", run(picks[2..].to_vec(), false));
    assert_eq!(selection_count(&unpicked), 0);
}

fn photo_grids(handle: &Handle, ids: &[String]) -> [String; 4] {
    let album = made(
        handle,
        "container.create",
        json!({ "kind": "album", "title": "Holidays" }),
        "album",
    );
    for id in ids {
        command(
            handle,
            "edge.add",
            json!({ "from": album, "rel": "contains", "to": id }),
            &format!("member-{id}"),
        );
    }
    command(
        handle,
        "flag.set",
        json!({"flag":"starred","ids":ids}),
        "star",
    );
    [
        "photos".to_owned(),
        "photos/shelf/starred".to_owned(),
        format!("photos/album/{album}"),
        "search".to_owned(),
    ]
}

fn photo_grid(handle: &Handle, route: &str) -> wire::RoomShown {
    if route == "search" {
        super::search_rows::results_from(handle, &open_on(handle, "photos", true, true), "Beach")
    } else {
        open_on(handle, route, true, true)
    }
}

#[test]
fn a_single_hold_and_drag_selects_the_whole_run_in_every_grid() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photos-press-run");
    let ids = four(&handle);
    for route in photo_grids(&handle, &ids) {
        let page = photo_grid(&handle, &route);
        let selector = &grids(blocks(&page))[0].select_selector_id;
        let selected = last(send(&handle, &page, photo_run(selector, &ids[1..], true)));
        assert_eq!(selection_count(&selected), 3, "{route}");
    }
}

#[test]
fn a_long_press_starts_drag_selection_in_the_library_a_search_an_album_and_a_shelf() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photos-long-press");
    let ids = four(&handle);
    for route in photo_grids(&handle, &ids[1..=2]) {
        let page = photo_grid(&handle, &route);
        let selector = &grids(blocks(&page))[0].select_selector_id;
        assert!(!selector.is_empty(), "{route}");
        let selected = last(send(&handle, &page, photo_run(selector, &ids[2..=2], true)));
        assert_eq!(selection_count(&selected), 1, "{route}");
        let grid = grids(blocks(&selected))[0];
        assert!(
            grid.selecting && grid.select_selector_id.is_empty(),
            "{route}"
        );
        let tile = grid
            .sections
            .iter()
            .flat_map(|s| &s.tiles)
            .find(|t| t.selected)
            .expect("pressed tile");
        assert_eq!(tile.selector_id, format!("tile/{}", ids[2]));
        let run = [ids[1].clone(), ids[2].clone(), "unknown".to_owned()];
        let both = last(send(
            &handle,
            &selected,
            photo_run("photo-grid-run", &run, true),
        ));
        assert_eq!(selection_count(&both), 2, "{route}");
        let cleared = last(send(
            &handle,
            &both,
            photo_run("photo-grid-run", &run, false),
        ));
        assert_eq!(selection_count(&cleared), 0, "{route}");
        let closed = last(send(&handle, &cleared, tap("selection/done")));
        assert!(!grids(blocks(&closed))[0].selecting, "{route}");
    }
}

fn two_roll_and_two_vault_photos(handle: &Handle) -> Vec<String> {
    let ids = four(handle);
    for n in 1..=2 {
        let name = format!("Beach {n}");
        stage_from_library(
            handle,
            &name,
            "image/png",
            &[TINY_PNG, name.as_bytes()].concat(),
        );
    }
    ids
}

#[test]
fn every_selectable_grid_asks_before_trashing_two_camera_roll_photos() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "two-roll-photos");
    let ids = two_roll_and_two_vault_photos(&handle);
    for route in photo_grids(&handle, &ids[1..=2]) {
        let page = photo_grid(&handle, &route);
        let selector = &grids(blocks(&page))[0].select_selector_id;
        let first = last(send(&handle, &page, photo_run(selector, &ids[1..=1], true)));
        let both = last(send(&handle, &first, tap(&format!("tile/{}", ids[2]))));
        assert_eq!(selection_count(&both), 2, "{route}");
        let reply = send(&handle, &both, tap("selection/trash"));
        assert!(reply.effects.is_empty());
        let asked = last(reply);
        let text = rendered(&asked);
        for expected in [
            "Delete 2 photos?",
            "deleting 2 copies from Photos",
            "delete/both",
            "delete/only",
            "delete/cancel",
        ] {
            assert!(text.contains(expected), "{route}: {text}");
        }
        let cancelled = last(send(&handle, &asked, tap("delete/cancel")));
        let visible = tiles(&cancelled);
        assert!(ids[1..=2].iter().all(|id| visible.contains(id)), "{route}");
    }
}

fn trash_all(handle: &Handle) -> wire::RoomShown {
    let page = photo_grid(handle, "photos");
    let selecting = last(send(handle, &page, tap("filter/select")));
    let all = last(send(handle, &selecting, tap("selection/all")));
    last(send(handle, &all, tap("selection/trash")))
}

#[test]
fn deleting_both_never_expands_the_number_of_phone_copies_after_the_question() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "changed-roll-photos");
    let ids = two_roll_and_two_vault_photos(&handle);
    let asked = trash_all(&handle);
    stage_from_library(
        &handle,
        "Beach 3",
        "image/png",
        &[TINY_PNG, b"Beach 3"].concat(),
    );
    let reply = send(&handle, &asked, tap("delete/both"));
    assert!(reply.effects.is_empty());
    let changed = last(reply);
    assert!(rendered(&changed).contains("deleting 3 copies from Photos"));
    let only = send(&handle, &changed, tap("delete/only"));
    assert!(only.effects.is_empty());
    let restored = last(send(&handle, &last(only), tap("status/undo")));
    assert_eq!(tiles(&restored), ids);
}

#[test]
fn mixed_selection_waits_for_every_phone_copy_and_undo_restores_only_centraid() {
    use wire::shell_effect_result::Outcome::PhotoDeleted;
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "mixed-roll-photos");
    let ids = two_roll_and_two_vault_photos(&handle);
    let mut asked = trash_all(&handle);
    let text = rendered(&asked);
    assert!(
        text.contains("Delete 4 photos?") && text.contains("deleting 2 copies from Photos"),
        "{text}"
    );
    for complete in [false, true] {
        let request = send(&handle, &asked, tap("delete/both"));
        let effect = request.effects.first().expect("phone confirmation");
        let Some(wire::shell_effect::Kind::PhotoDelete(delete)) = &effect.kind else {
            panic!("expected a photo deletion request");
        };
        let mut os_refs = delete
            .items
            .iter()
            .map(|item| item.os_ref.clone())
            .collect::<Vec<_>>();
        os_refs.sort();
        assert_eq!(os_refs, ["Beach 1", "Beach 2"]);
        if !complete {
            os_refs.pop();
        }
        let result = answered(effect, PhotoDeleted(wire::ShellPhotoDeleted { os_refs }));
        let reply = last(send(&handle, &asked, result));
        if complete {
            assert!(tiles(&reply).is_empty());
            let (message, undo) = said(&reply);
            assert!(
                undo && message.contains("Undo restores only the copies in Centraid"),
                "{message}"
            );
            let restored = last(send(&handle, &reply, tap("status/undo")));
            assert_eq!(tiles(&restored), ids);
        } else {
            assert_eq!(reply.instance, asked.instance);
            assert_eq!(
                said(&reply).0,
                "Couldn’t finish deleting. Check Photos on this phone."
            );
            let cancelled = last(send(&handle, &reply, tap("delete/cancel")));
            assert_eq!(tiles(&cancelled), ids);
            asked = trash_all(&handle);
        }
    }
}

#[test]
fn two_vault_videos_go_straight_to_trash_with_a_count_and_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "two-videos");
    for title in ["First", "Second"] {
        photo(
            &handle,
            title,
            TAKEN[0],
            json!({"form": "video", "media_type": "video/mp4"}),
        );
    }
    let page = photo_grid(&handle, "photos");
    let trashed = trash_all(&handle);
    assert_eq!(said(&trashed), ("2 videos moved to trash".to_owned(), true));
    let restored = last(send(&handle, &trashed, tap("status/undo")));
    assert_eq!(tiles(&restored), tiles(&page));
}

#[test]
fn a_swipe_stays_in_the_list_a_photo_was_opened_from_and_runs_the_way_the_grid_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-lists");
    let ids = four(&handle);
    let album = made(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Coast" }),
        "album",
    );
    let place = made(&handle, "place.add", json!({ "title": "Goa" }), "place");
    for id in [&ids[3], &ids[0]] {
        command(
            &handle,
            "edge.add",
            json!({ "from": album, "rel": "contains", "to": id }),
            &format!("in-{id}"),
        );
        command(
            &handle,
            "photo.set_place",
            json!({ "id": id, "place_id": place }),
            &format!("at-{id}"),
        );
    }
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [ids[0], ids[3]] }),
        "star",
    );
    command(
        &handle,
        "tag.add",
        json!({ "ids": [ids[0], ids[3]], "label": "trip" }),
        "tag",
    );
    let tag = read(&handle, &centraid_domain::apps::notes::TAGS, &Args::new())
        .into_iter()
        .find(|tag| tag.title == "trip")
        .expect("the tag")
        .id;

    let pair = vec![ids[0].clone(), ids[3].clone()];
    let lists = [
        ("photos".to_owned(), ids.clone()),
        (format!("photos/album/{album}"), pair.clone()),
        (format!("photos/place/{place}"), pair.clone()),
        ("photos/shelf/starred".to_owned(), pair.clone()),
        (
            "photos/places/unplaced".to_owned(),
            vec![ids[1].clone(), ids[2].clone()],
        ),
        (
            "photos/on-this-day/2026-03-01".to_owned(),
            vec![ids[0].clone(), ids[1].clone()],
        ),
        (format!("notes/tag/{tag}/in/photos"), pair),
    ];
    for (route, held) in lists {
        open(&handle, "photos");
        let list = push(&handle, &route);
        assert_eq!(tiles(&list), held, "{route}: {}", rendered(&list));
        let first = last(send(&handle, &list, tap(&format!("tile/{}", held[0]))));
        let shown = viewer(&first);
        assert_eq!(strip(shown), held, "{route}");
        assert_eq!((shown.index, shown.count as usize), (0, held.len()));
        assert_eq!((&*shown.previous_ref, &shown.next_ref), ("", &held[1]));
        let next = turned_to(&handle, &first, 1);
        let shown = viewer(&next);
        assert_eq!(
            (shown.index, shown.count as usize),
            (1, held.len()),
            "{route}"
        );
        assert_eq!(shown.previous_ref, held[0], "{route}");
        let back = last(send(&handle, &next, tap(&shown.close_selector_id)));
        assert_eq!(back.instance, list.instance, "{route}");
    }
}

#[test]
fn a_search_is_one_grid_that_keeps_the_filter_and_a_swipe_goes_through_what_was_found() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-found");
    let ids = four(&handle);
    photo(&handle, "Office", "2026-06-01T10:00:00.000Z", json!({}));
    made(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Beach days" }),
        "album",
    );
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [ids[1]] }),
        "star",
    );
    let text = searched(&handle, "photos", "beach");
    assert_eq!(text.matches("photo_grid").count(), 1, "{text}");
    assert_eq!(text.matches("tile kind").count(), 4, "{text}");
    let (grid, album) = (
        text.find("tile kind").expect("a tile"),
        text.find("\"Beach days\"").expect("the album"),
    );
    assert!(grid < album, "{text}");

    let library = open(&handle, "photos");
    let starred = last(send(&handle, &library, tap("filter/starred")));
    let text = searched_from(&handle, &starred, "beach");
    assert_eq!(text.matches("tile kind").count(), 1, "{text}");
    assert!(text.contains(&format!("#tile/{}", ids[1])), "{text}");
    assert!(text.contains("chip") && text.contains("Starred"), "{text}");
    assert!(!text.contains("\"Beach days\""), "{text}");
}

#[test]
fn trash_receipts_distinguish_an_untitled_video_from_a_still() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-media-receipts");
    for (form, media_type, noun) in [
        ("video", "video/mp4", "Video"),
        ("photo", "image/png", "Photo"),
    ] {
        let input = json!({ "title": "", "form": form, "media_type": media_type });
        let id = photo(&handle, noun, TAKEN[0], input);
        open(&handle, "photos");
        let viewer = push(&handle, &format!("photos/photo/{id}"));
        let moved = last(send(&handle, &viewer, tap("viewer/verb/trash")));
        assert_eq!(said(&moved), (format!("{noun} moved to trash"), true));

        let warning = format!("This {form} isn’t backed up yet");
        let trash = open(&handle, "photos/trash");
        let empty = last(send(&handle, &trash, tap("trash/empty")));
        assert!(rendered(&empty).contains(&warning), "{}", rendered(&empty));
        let trash = open(&handle, "photos/trash");
        let opened = last(send(&handle, &trash, tap(&format!("trash/{id}"))));
        let purge = last(send(&handle, &opened, tap("trash/purge")));
        assert!(rendered(&purge).contains(&warning), "{}", rendered(&purge));
        let opened = last(send(&handle, &purge, tap("confirm/no")));
        let restored = last(send(&handle, &opened, tap("trash/restore")));
        assert_eq!(said(&restored).0, format!("{noun} restored"));
    }
}

#[test]
fn trash_keeps_video_identity_in_the_grid_preview_and_delete_question() {
    use wire::{RoomMediaKind as Media, RoomPhotoTileKind as Tile};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-media");
    let still = photo(&handle, "still", TAKEN[0], json!({ "title": "" }));
    let lagoon = photo(&handle, "Lagoon", TAKEN[1], json!({}));
    let clip = |key: &str, title: &str| {
        let input = json!({ "title": title, "form": "video", "media_type": "video/mp4" });
        photo(&handle, key, TAKEN[2], input)
    };
    let plain = clip("clip", "");
    let waves = clip("Waves", "Waves");
    let batch = json!({ "ids": [&still, &lagoon, &plain, &waves] });
    command(&handle, "entity.trash", batch, "trash-media");

    let header = |page: &wire::RoomShown| {
        let room = page.room.as_ref().expect("room");
        room.header.as_ref().expect("header").title.clone()
    };
    for (id, kind, preview, title, label, question) in [
        (
            still,
            Tile::Photo,
            Media::Image,
            "Photo",
            "Photo",
            "Delete this photo forever?",
        ),
        (
            lagoon,
            Tile::Photo,
            Media::Image,
            "Lagoon",
            "Lagoon",
            "Delete “Lagoon” forever?",
        ),
        (
            plain,
            Tile::Video,
            Media::Video,
            "Video",
            "Video",
            "Delete this video forever?",
        ),
        (
            waves,
            Tile::Video,
            Media::Video,
            "Waves",
            "Waves. Video",
            "Delete “Waves” forever?",
        ),
    ] {
        let trash = open(&handle, "photos/trash");
        let selector = format!("trash/{id}");
        let tile = grids(blocks(&trash))
            .into_iter()
            .flat_map(|grid| &grid.sections)
            .flat_map(|section| &section.tiles)
            .find(|tile| tile.selector_id == selector)
            .expect("trash tile");
        assert_eq!(tile.kind, kind as i32);
        assert_eq!(tile.thumb.as_ref().expect("thumbnail").alt, label);
        assert!(
            tile.a11y_label.starts_with(&format!("{label}. Erases ")),
            "{}",
            tile.a11y_label
        );
        assert_eq!(tile.badge, "30 days");

        let opened = last(send(&handle, &trash, tap(&selector)));
        let media = blocks(&opened)
            .iter()
            .find_map(|block| match &block.kind {
                Some(wire::room_block::Kind::Media(media)) => Some(media),
                _ => None,
            })
            .expect("read-only preview");
        assert_eq!(media.kind, preview as i32);
        assert_eq!(media.thumb.as_ref().expect("preview").alt, label);
        assert_eq!(header(&opened), title);
        let purge = last(send(&handle, &opened, tap("trash/purge")));
        assert_eq!(header(&purge), question);
    }
}

#[test]
fn empty_collections_name_the_shelf_instead_of_suggesting_active_filters() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "empty-shelves");
    for (route, label) in [
        ("photos/shelf/videos", "No videos yet."),
        ("photos/shelf/starred", "No starred items yet."),
        ("photos/shelf/archived", "No archived items yet."),
        ("photos/places/unplaced", "No items without a place."),
    ] {
        let page = rendered(&push(&handle, route));
        assert!(page.contains(label), "{page}");
        assert!(!page.contains("match these filters"), "{page}");
    }
}

#[test]
fn a_list_counts_its_videos_apart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-counts");
    four(&handle);
    photo(
        &handle,
        "Waves",
        "2026-09-01T10:00:00.000Z",
        json!({ "form": "video", "media_type": "video/mp4", "duration_s": 4 }),
    );
    let library = rendered(&open(&handle, "photos"));
    assert!(
        library.contains("subtitle=\"4 photos, 1 video\""),
        "{library}"
    );
    let videos = rendered(&push(&handle, "photos/shelf/videos"));
    assert!(videos.contains("subtitle=\"1 video\""), "{videos}");
}

#[test]
fn a_place_a_day_and_a_tag_give_the_count_under_the_title_and_nowhere_else() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-one-count");
    let ids = four(&handle);
    let place = made(&handle, "place.add", json!({ "title": "Goa" }), "place");
    command(
        &handle,
        "photo.set_place",
        json!({ "id": ids[0], "place_id": place }),
        "at",
    );
    command(
        &handle,
        "tag.add",
        json!({ "ids": [ids[0], ids[3]], "label": "trip" }),
        "tag",
    );
    let tag = read(&handle, &centraid_domain::apps::notes::TAGS, &Args::new())
        .into_iter()
        .find(|tag| tag.title == "trip")
        .expect("the tag")
        .id;
    for (route, count) in [
        (format!("photos/place/{place}"), "1 photo"),
        ("photos/on-this-day/2026-03-01".to_owned(), "2 photos"),
        (format!("notes/tag/{tag}/in/photos"), "2 photos"),
    ] {
        open(&handle, "photos");
        let shown = push(&handle, &route);
        let header = shown.room.as_ref().and_then(|room| room.header.as_ref());
        let line = &header.expect("a header").subtitle;
        assert!(line.ends_with(count), "{route}: {line}");
        let page = rendered(&shown);
        assert_eq!(page.matches(count).count(), 1, "{page}");
        assert!(!page.contains("heading=\"Photos\""), "{page}");
    }
}

#[test]
fn the_photo_on_home_opens_the_day_it_names_or_the_library_and_back_returns_home() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-home");
    let today = centraid_vault::clock::Clock::now_text(&*clock());
    let past = format!("2024{}", &today[4..10]);
    photo(&handle, "Plain", "2026-02-02T10:00:00.000Z", json!({}));
    let opened = |handle: &Handle| {
        let home = open(handle, "home");
        last(send(handle, &home, tap("tile/photos")))
    };
    assert_eq!(key_of(&opened(&handle)), "photos");

    let then = photo(&handle, "Then", &format!("{past}T10:00:00.000Z"), json!({}));
    let tile = super::home_cards::card(&open(&handle, "home"), "photos");
    assert_eq!(tile.a11y_label, "Open Photos, On this day, 2024, 2 photos");
    let day = opened(&handle);
    assert_eq!(key_of(&day), format!("photos/on-this-day/{past}"));
    assert_eq!(tiles(&day), [then]);
    let back = day
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref()?.back.as_ref())
        .expect("a way back");
    let home = last(send(&handle, &day, tap(&back.selector_id)));
    assert_eq!(key_of(&home), "home");

    let day = opened(&handle);
    let all = all_photos(&day).expect("a way to every photo");
    assert_eq!(all.label, "All photos");
    let library = last(send(&handle, &day, tap(&all.selector_id)));
    assert_eq!(key_of(&library), "photos");
}

fn all_photos(shown: &wire::RoomShown) -> Option<wire::RoomKey> {
    shown.room.as_ref()?.header.as_ref()?.lead.clone()
}

#[test]
fn a_day_opened_inside_photos_leaves_the_way_to_every_photo_to_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-day");
    let today = centraid_vault::clock::Clock::now_text(&*clock());
    let past = format!("2024{}", &today[4..10]);
    photo(&handle, "Then", &format!("{past}T10:00:00.000Z"), json!({}));
    let collections = open(&handle, "photos/collections");
    let day = last(send(&handle, &collections, tap("otd/2024")));
    assert_eq!(key_of(&day), format!("photos/on-this-day/{past}"));
    assert_eq!(all_photos(&day), None);
}

#[test]
fn a_photo_s_menu_leaves_out_what_its_bar_holds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-menu");
    let ids = four(&handle);
    open(&handle, "photos");
    let shown = push(&handle, &format!("photos/photo/{}", ids[0]));
    let viewer = viewer(&shown);
    let bar: Vec<&str> = viewer
        .toolbar
        .iter()
        .filter_map(|verb| Some(&*verb.action.as_ref()?.label))
        .collect();
    let menu: Vec<&str> = viewer
        .menu
        .iter()
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
        .map(|item| &*item.label)
        .collect();
    assert_eq!(bar.first(), Some(&"Share"), "{bar:?}");
    assert!(menu.contains(&"Change location"), "{menu:?}");
    for label in ["Share", "Star", "Move to trash", "Trash"] {
        assert!(!menu.contains(&label), "{label} is in {menu:?}");
    }
}

#[test]
fn the_details_give_the_date_once_with_change_beside_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-taken");
    let ids = four(&handle);
    open(&handle, "photos");
    let shown = push(&handle, &format!("photos/photo/{}", ids[2]));
    let shown = last(send(&handle, &shown, tap("viewer/verb/info")));
    let info = viewer(&shown).info.as_ref().expect("details");
    let taken = info.taken.as_ref().expect("a date");
    assert_eq!(taken.label, "Taken");
    assert!(taken.value.starts_with("Saturday 9 May"), "{}", taken.value);
    let [change] = &taken.links[..] else {
        panic!("one way to change it: {:?}", taken.links);
    };
    assert_eq!(change.label, "Change");
    let when = last(send(&handle, &shown, tap(&change.selector_id)));
    assert_eq!(key_of(&when), format!("photos/photo/{}/when", ids[2]));
    assert!(rendered(&when).contains("Change date and time"));
}

#[test]
fn both_keys_at_the_top_of_the_library_open_menus_with_icons() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-top-keys");
    four(&handle);
    let shown = open(&handle, "photos");
    let header = shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("a header");
    let filter = header
        .filter
        .as_ref()
        .and_then(|filter| filter.menu.as_ref());
    let menus: Vec<&wire::RoomMenu> = header
        .keys
        .iter()
        .filter_map(|key| key.menu.as_ref())
        .chain(filter)
        .collect();
    assert_eq!(menus.len(), 2);
    for item in menus
        .iter()
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
    {
        assert!(!item.icon.is_empty(), "{} has no icon", item.label);
    }
}

#[test]
fn utilities_open_from_the_library_and_collection_actions_do_not_duplicate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "library-utilities");
    let library = open(&handle, "photos");
    let utilities = last(send(&handle, &library, tap("header/utilities")));
    assert_eq!(key_of(&utilities), "photos/utilities");
    let text = rendered(&utilities);
    assert!(
        text.contains("#collections/export") && text.contains("#collections/trash"),
        "{text}"
    );
    let back = last(send(&handle, &utilities, tap("back")));
    assert_eq!(back.instance, library.instance);
    let collections = open(&handle, "photos/collections");
    let text = rendered(&collections);
    assert_eq!(text.matches("New album").count(), 1, "{text}");
    assert!(
        text.contains("#empty/add") && text.contains("#collections/trash"),
        "{text}"
    );
    let form = last(send(&handle, &collections, tap("empty/add")));
    assert_eq!(key_of(&form), "photos/albums/new");
    made(
        &handle,
        "container.create",
        json!({"kind": "album", "title": "July"}),
        "july",
    );
    let text = rendered(&open(&handle, "photos/collections"));
    assert_eq!(text.matches("New album").count(), 1, "{text}");
    assert!(
        text.contains("#albums/new") && !text.contains("#empty/add"),
        "{text}"
    );
}

#[test]
fn the_pinned_shelves_show_their_newest_photo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-covers");
    let ids = four(&handle);
    for (flag, of) in [("starred", &ids[0..2]), ("archived", &ids[2..4])] {
        command(
            &handle,
            "flag.set",
            json!({ "flag": flag, "ids": of }),
            flag,
        );
    }
    let page = open(&handle, "photos/collections");
    let shelves: Vec<_> = rendered(&page)
        .lines()
        .filter(|line| line.contains("#shelf/"))
        .map(str::to_owned)
        .collect();
    for (shelf, cover) in [("starred", &ids[1]), ("archived", &ids[3])] {
        let line = shelves
            .iter()
            .find(|line| line.contains(&format!("#shelf/{shelf}")))
            .expect("the shelf");
        assert!(line.contains(cover.as_str()), "{line}");
    }
}

#[test]
fn an_album_is_renamed_from_its_menu() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "album-rename");
    for title in ["Coast", "Hills"] {
        made(
            &handle,
            "container.create",
            json!({ "kind": "album", "title": title }),
            title,
        );
    }
    let collections = open(&handle, "photos/collections");
    let text = rendered(&collections);
    let id = text
        .lines()
        .find(|line| line.contains("\"Coast\""))
        .and_then(|line| line.split("#album/").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("the album")
        .to_owned();
    let album = push(&handle, &format!("photos/album/{id}"));
    let text = rendered(&album);
    assert_eq!(text.matches("\"Add to album\"").count(), 2, "{text}");
    let form = last(send(&handle, &album, tap("header/menu/rename")));
    assert!(rendered(&form).contains("Rename album"));
    let typed = last(send(&handle, &form, text_change("field/name", 1, "Hills")));
    let text = rendered(&typed);
    assert!(!text.contains("already exists"), "{text}");
    let renamed = last(send(&handle, &typed, tap("form/save")));
    assert!(rendered(&renamed).contains("title=\"Hills\""));
}

#[test]
fn a_photo_deleted_forever_leads_back_to_trash_and_is_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-purge");
    for (key, input, said_so) in [
        ("Sunset", json!({}), "“Sunset” deleted"),
        ("", json!({}), "Photo deleted"),
        (
            "clip",
            json!({ "title": "", "form": "video", "media_type": "video/mp4" }),
            "Video deleted",
        ),
    ] {
        let id = photo(&handle, key, TAKEN[0], input);
        command(&handle, "entity.trash", json!({ "ids": [id] }), said_so);
        let trash = open(&handle, "photos/trash");
        let opened = last(send(&handle, &trash, tap(&format!("trash/{id}"))));
        let asked = last(send(&handle, &opened, tap("trash/purge")));
        let after = last(send(&handle, &asked, tap("confirm/yes")));
        assert_eq!(key_of(&after), "photos/trash");
        assert_eq!(said(&after), (said_so.to_owned(), false));
        assert!(!rendered(&after).contains(&id));
    }
}

#[test]
fn an_edit_asks_before_it_is_dropped_and_opens_the_new_photo_once_saved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-edit");
    let id = photo(&handle, "Beach", "2026-03-01T10:00:00.000Z", json!({}));
    open(&handle, "photos");
    let viewer_room = push(&handle, &format!("photos/photo/{id}"));
    let editor = last(send(&handle, &viewer_room, tap("viewer/verb/edit")));
    let away = last(send(&handle, &editor, tap("back")));
    assert_eq!(away.instance, viewer_room.instance, "nothing to lose yet");

    let editor = last(send(&handle, &away, tap("viewer/verb/edit")));
    let turned = last(send(&handle, &editor, tap("edit/rotate")));
    for leave in [
        tap("back"),
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    ] {
        let asked = last(send(&handle, &turned, leave));
        let text = rendered(&asked);
        assert!(text.contains("Discard changes?"), "{text}");
        let kept = last(send(&handle, &asked, tap("confirm/no")));
        assert_eq!(kept.instance, editor.instance);
    }

    let mut asked = send(&handle, &turned, tap("header/save"));
    let effect = asked.effects.pop().expect("the shell draws it");
    let saved = last(send(
        &handle,
        &turned,
        answered(&effect, picked("Beach.jpg", staged(&handle, "turned"))),
    ));
    assert_ne!(key_of(&saved), format!("photos/photo/{id}"));
    assert!(key_of(&saved).starts_with("photos/photo/"));
    assert_eq!(said(&saved), ("Saved as a new photo".to_owned(), true));
    let back = last(send(
        &handle,
        &saved,
        tap(&viewer(&saved).close_selector_id),
    ));
    assert_eq!(back.instance, viewer_room.instance);
}

#[test]
fn photos_put_in_an_album_together_come_out_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "album-pick");
    let ids = four(&handle);
    let album = made(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Coast" }),
        "album",
    );
    open(&handle, "photos");
    let page = push(&handle, &format!("photos/album/{album}"));
    let picker = push(&handle, &format!("photos/album/{album}/add"));
    let foot = |shown: &wire::RoomShown| {
        let room = shown.room.as_ref().expect("a room");
        let key = room.foot.as_ref().expect("the footer stays");
        (key.label.clone(), key.enabled, room.foot_caption.clone())
    };
    assert_eq!(foot(&picker), ("Add".into(), false, "0 chosen".into()));
    let one = last(send(&handle, &picker, tap(&format!("tile/{}", ids[0]))));
    let two = last(send(&handle, &one, tap(&format!("tile/{}", ids[2]))));
    assert_eq!(foot(&two), ("Add 2".into(), true, "2 chosen".into()));

    let asked = last(send(
        &handle,
        &two,
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    ));
    assert!(rendered(&asked).contains("Discard changes?"));
    let kept = last(send(&handle, &asked, tap("confirm/no")));
    let added = last(send(&handle, &kept, tap("picker/add")));
    assert_eq!(added.instance, page.instance);
    assert_eq!(said(&added), ("Added to Coast".to_owned(), true));
    assert_eq!(tiles(&added), [ids[0].clone(), ids[2].clone()]);
    let undone = last(send(&handle, &added, tap("status/undo")));
    assert!(tiles_or_none(&undone).is_empty(), "{}", rendered(&undone));
}

fn tiles_or_none(shown: &wire::RoomShown) -> Vec<String> {
    if grids(blocks(shown)).is_empty() {
        Vec::new()
    } else {
        tiles(shown)
    }
}

#[test]
fn a_new_album_made_for_a_photo_holds_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "album-new");
    let ids = four(&handle);
    open(&handle, "photos");
    let shown = push(&handle, &format!("photos/photo/{}", ids[0]));
    let sheet = last(send(&handle, &shown, tap("viewer/menu/album")));
    let header = sheet.room.as_ref().and_then(|room| room.header.as_ref());
    assert!(header.is_some_and(|header| header.back.is_some()), "its X");
    let form = last(send(&handle, &sheet, tap("albums/new")));
    let typed = last(send(&handle, &form, text_change("field/name", 1, "Coast")));
    let saved = last(send(&handle, &typed, tap("form/save")));
    assert_eq!(saved.instance, shown.instance);
    assert_eq!(said(&saved), ("Added to Coast".to_owned(), true));
    let page = rendered(&open(&handle, "photos/collections"));
    assert!(page.contains("shelf \"Coast\" count=\"1\""), "{page}");
}

#[test]
fn the_place_sheet_marks_where_a_photo_is_and_offers_none_and_a_new_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "place-pick");
    let ids = four(&handle);
    let goa = made(&handle, "place.add", json!({ "title": "Goa" }), "goa");
    command(
        &handle,
        "photo.set_place",
        json!({ "id": ids[0], "place_id": goa }),
        "at",
    );
    open(&handle, "photos");
    let shown = push(&handle, &format!("photos/photo/{}", ids[0]));
    let place = |shown: &wire::RoomShown| {
        let title = &viewer(shown).subtitle;
        title.split(" · ").nth(1).map(str::to_owned)
    };
    assert_eq!(place(&shown).as_deref(), Some("Goa"));
    let sheet = last(send(&handle, &shown, tap("viewer/menu/place")));
    let text = rendered(&sheet);
    let marked: Vec<_> = text
        .lines()
        .filter(|line| line.contains("#place/") && line.contains("selected"))
        .collect();
    assert_eq!(marked.len(), 1, "{text}");
    assert!(marked[0].contains("\"Goa\""), "{text}");
    let none = last(send(&handle, &sheet, tap("place/none")));
    assert_eq!(place(&none), None);
    assert!(said(&none).1, "it can be undone");

    let sheet = last(send(&handle, &none, tap("viewer/menu/place")));
    let form = last(send(&handle, &sheet, tap("places/new")));
    let typed = last(send(&handle, &form, text_change("field/name", 1, "Hampi")));
    let saved = last(send(&handle, &typed, tap("form/save")));
    assert_eq!(place(&saved).as_deref(), Some("Hampi"));
    let undone = last(send(&handle, &saved, tap("status/undo")));
    assert_eq!(place(&undone), None);
    assert!(!rendered(&push(&handle, "photos/places")).contains("Hampi"));
}

#[test]
fn a_copy_leaves_its_location_out_unless_the_member_puts_it_in() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-send");
    let shared = |response: &wire::RoomResponse| {
        response.effects.iter().find_map(|effect| {
            let Some(wire::shell_effect::Kind::Share(share)) = &effect.kind else {
                return None;
            };
            Some((effect.clone(), share.clone()))
        })
    };
    let plain = photo(&handle, "Plain", "2026-03-01T10:00:00.000Z", json!({}));
    let placed = photo(
        &handle,
        "Placed",
        "2026-03-02T10:00:00.000Z",
        json!({ "lat": 15.3, "lon": 73.9 }),
    );
    open(&handle, "photos");
    let shown = push(&handle, &format!("photos/photo/{plain}"));
    let (_, share) = shared(&send(&handle, &shown, tap("viewer/verb/send"))).expect("sent");
    assert!(share.items[0].strip_location);

    let shown = push(&handle, &format!("photos/photo/{placed}"));
    let asked = send(&handle, &shown, tap("viewer/verb/send"));
    assert!(shared(&asked).is_none(), "the choice comes first");
    let sheet = last(asked);
    let line = |shown: &wire::RoomShown| {
        rendered(shown)
            .lines()
            .find(|line| line.contains("Include location"))
            .expect("the choice")
            .to_owned()
    };
    assert!(line(&sheet).contains("toggle=off"), "{}", line(&sheet));
    let (effect, share) = shared(&send(&handle, &sheet, tap("send/go"))).expect("sent");
    assert!(share.items[0].strip_location);
    let stays = last(send(
        &handle,
        &sheet,
        answered(
            &effect,
            wire::shell_effect_result::Outcome::Failed(wire::ShellFailed {
                reason: "location".to_owned(),
                ..Default::default()
            }),
        ),
    ));
    assert_eq!(stays.instance, sheet.instance);
    assert!(said(&stays).0.contains("nothing was sent"));

    let kept = last(send(&handle, &stays, tap("send/location")));
    assert!(line(&kept).contains("toggle=on"), "{}", line(&kept));
    let (effect, share) = shared(&send(&handle, &kept, tap("send/go"))).expect("sent");
    assert!(!share.items[0].strip_location);
    let done = last(send(
        &handle,
        &kept,
        answered(
            &effect,
            wire::shell_effect_result::Outcome::Done(wire::ShellDone::default()),
        ),
    ));
    assert_eq!(done.instance, shown.instance);
}

#[test]
fn an_empty_library_has_nothing_to_filter_or_select_and_one_way_to_add_a_photo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-add");
    let library = open(&handle, "photos");
    let text = rendered(&library);
    for gone in ["header/select", "filter/select", "filter/clear"] {
        assert!(!text.contains(gone), "{text}");
    }
    let key = library
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.keys.last().cloned())
        .expect("the plus");
    assert_eq!(key.role(), wire::RoomKeyRole::Add);
    let choices: Vec<_> = key.menu.expect("its choices").sections[0]
        .items
        .iter()
        .map(|item| (item.label.clone(), item.selector_id.clone()))
        .collect();
    assert_eq!(
        choices
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        ["Take a photo", "Choose a file"]
    );

    let taken = send(&handle, &library, tap(&choices[0].1));
    assert!(matches!(
        &taken.effects[0].kind,
        Some(wire::shell_effect::Kind::PickPhoto(pick)) if pick.camera && !pick.multiple
    ));
    let chosen = send(&handle, &library, tap(&choices[1].1));
    assert!(matches!(
        &chosen.effects[0].kind,
        Some(wire::shell_effect::Kind::PickFile(pick)) if pick.types == ["image/*", "video/*"] && !pick.multiple && !pick.temporary
    ));
    let added = last(send(
        &handle,
        &library,
        answered(
            &chosen.effects[0],
            picked("Old map.png", staged(&handle, "map")),
        ),
    ));
    assert_eq!(said(&added), ("“Old map” added".to_owned(), true));
    assert_eq!(tiles(&added).len(), 1);
    let text = rendered(&added);
    assert!(!text.contains("#header/select"), "{text}");
    let menu = added
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|h| h.filter.as_ref())
        .and_then(|filter| filter.menu.as_ref())
        .expect("Photos menu");
    let items: Vec<_> = menu
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .map(|item| item.selector_id.as_str())
        .collect();
    assert_eq!(items, ["filter/select", "filter/all", "filter/starred"]);
}

#[test]
fn a_photo_pushed_past_the_loaded_edge_stays_selected_only_while_in_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "pushed-photo");
    let album = made(
        &h,
        "container.create",
        json!({"title":"Walk","kind":"album"}),
        "album",
    );
    let add = |minute: usize| {
        let at = format!("2026-11-20T07:{minute:02}:00.000Z");
        let id = photo(&h, &format!("Walk {minute}"), &at, json!({}));
        command(
            &h,
            "flag.set",
            json!({"flag":"starred","ids":[id]}),
            &format!("star-{minute}"),
        );
        command(
            &h,
            "edge.add",
            json!({"from":album,"rel":"contains","to":id}),
            &format!("add-{minute}"),
        );
        id
    };
    for minute in 2..=53 {
        add(minute);
    }
    for (route, filtered, arrival) in [
        ("photos", false, 54),
        ("photos", true, 55),
        ("photos/shelf/starred", false, 1),
        (&format!("photos/album/{album}"), false, 0),
    ] {
        let mut page = open(&h, route);
        if filtered {
            page = last(send(&h, &page, tap("filter/starred")));
        }
        let select = if route == "photos" {
            "filter/select"
        } else {
            "header/select"
        };
        let picking = last(send(&h, &page, tap(select)));
        let shown = tiles(&picking);
        let picked = last(send(&h, &picking, tap("selection/all")));
        assert_eq!(selection_count(&picked), 50);
        let added = add(arrival);
        let toggle = format!("tile/{}", shown[20]);
        let moved = last(send(&h, &picked, tap(&toggle)));
        let visible = tiles(&moved);
        assert_eq!(visible.len(), 50);
        assert!(visible.contains(&added));
        assert_eq!(selection_count(&moved), 49, "{route}");
        let displaced = shown.iter().find(|id| !visible.contains(id)).unwrap();
        command(
            &h,
            "entity.trash",
            json!({"ids":[displaced]}),
            &format!("drop-{arrival}"),
        );
        let repicked = last(send(&h, &moved, tap(&toggle)));
        assert_eq!(selection_count(&repicked), 49, "{route}");
    }
}

#[test]
fn select_all_in_an_album_uses_loaded_tiles_and_retains_picks_when_paging() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "album-select-all");
    let album = made(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Walking" }),
        "album",
    );
    photo(&handle, "Outside the album", TAKEN[0], json!({}));
    for n in 0..51 {
        let id = photo(&handle, &format!("Walk {n}"), TAKEN[0], json!({}));
        command(
            &handle,
            "edge.add",
            json!({ "from": album, "rel": "contains", "to": id }),
            &format!("in-{id}"),
        );
    }
    let page = open(&handle, &format!("photos/album/{album}"));
    let selecting = last(send(&handle, &page, tap("header/select")));
    let first = format!("tile/{}", tiles(&selecting)[0]);
    let one = last(send(&handle, &selecting, tap(&first)));
    assert_eq!(selection_count(&one), 1);
    let all = last(send(&handle, &one, tap("selection/all")));
    assert_eq!(selection_count(&all), 50);
    assert_eq!(
        super::row_select::select_all_label(&all),
        "Select loaded items"
    );
    let next = super::paging::next_page(&all).expect("one more photo");
    let loaded = last(send(&handle, &all, tap(&next)));
    assert_eq!(selection_count(&loaded), 50);
    assert_eq!(super::row_select::select_all_label(&loaded), "Select all");
    let all = last(send(&handle, &loaded, tap("selection/all")));
    assert_eq!(selection_count(&all), 51);
    let fewer = last(send(&handle, &all, tap(&first)));
    assert_eq!(selection_count(&fewer), 50);
}

#[test]
fn a_batch_of_copies_keeps_distinct_portable_names_and_strips_every_location() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "batch-names");
    let long = "東京".repeat(50);
    let titles = [
        "Trip/Harbour",
        "Trip:Harbour",
        "trip-harbour",
        "3 Trip-Harbour",
        &long,
    ];
    let ids: Vec<_> = titles
        .iter()
        .enumerate()
        .map(|(i, title)| {
            let place = if i == 1 {
                json!({"lat": 15.3, "lon": 73.9})
            } else {
                json!({})
            };
            photo(&handle, title, TAKEN[0], place)
        })
        .collect();
    let library = open(&handle, "photos");
    let mut picked = last(send(&handle, &library, tap("filter/select")));
    for id in ids {
        picked = last(send(&handle, &picked, tap(&format!("tile/{id}"))));
    }
    let question = last(send(&handle, &picked, tap("selection/send")));
    assert!(rendered(&question).contains("Include location"));
    let result = send(&handle, &question, tap("send/go"));
    let share = result
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::Share(share)) => Some(share),
            _ => None,
        })
        .expect("copies");
    assert_eq!(share.items.len(), titles.len());
    let mut names = std::collections::BTreeSet::new();
    let mut contents = std::collections::BTreeSet::new();
    for item in &share.items {
        assert!(item.strip_location);
        assert!(item.name.ends_with(".png"));
        assert!(
            item.name.len() <= 255 && !item.name.contains(['/', ':']),
            "{}",
            item.name
        );
        assert!(names.insert(item.name.to_lowercase()), "{}", item.name);
        assert!(contents.insert(std::fs::read(&item.path).expect("original")));
    }
}

fn select_photos(h: &Handle, route: &str, ids: &[String]) -> wire::RoomShown {
    let page = open(h, route);
    let select = if route == "photos" {
        "filter/select"
    } else {
        "header/select"
    };
    let mut picking = last(send(h, &page, tap(select)));
    for id in ids {
        picking = last(send(h, &picking, tap(&format!("tile/{id}"))));
    }
    assert_eq!(
        selection_count(&picking) as usize,
        ids.len(),
        "{}",
        rendered(&picking)
    );
    picking
}

fn stored_photo(h: &Handle, id: &str) -> centraid_domain::apps::photos::PhotoDetail {
    read(
        h,
        &centraid_domain::apps::photos::BY_ID,
        &Args::new().text("id", id),
    )
    .pop()
    .expect("photo")
}

#[test]
fn date_undo_restores_the_next_selections_anchor_intervals_and_grid_order() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photo-when-undo");
    let ids = [
        ("Rose", "2026-12-24T08:00:00.000Z"),
        ("Green", "2026-12-25T09:00:00.000Z"),
        ("Blue", "2026-12-26T07:00:00.000Z"),
        ("Amber", "2026-12-27T10:00:00.000Z"),
    ]
    .map(|(name, at)| photo(&h, name, at, json!({"offset_min":0})));
    let set_date = |sheet: &wire::RoomShown, wall: &str| {
        let change = wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/when".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Moment(wall.to_owned())),
        });
        let changed = last(send(&h, sheet, change));
        last(send(&h, &changed, tap("form/save")))
    };
    let one = select_photos(&h, "photos", &ids[..1]);
    let first = last(send(&h, &one, tap("selection/when")));
    let saved = set_date(&first, "2026-12-23T08:00");
    assert_eq!(
        stored_photo(&h, &ids[0]).taken_at.as_deref(),
        Some("2026-12-23T08:00:00.000Z")
    );
    let undone = last(send(&h, &saved, tap("status/undo")));
    let two = last(send(&h, &undone, tap(&format!("tile/{}", ids[1]))));
    assert_eq!(selection_count(&two), 2);
    let sheet = last(send(&h, &two, tap("selection/when")));
    assert!(
        rendered(&sheet).contains("2026-12-24T08:00"),
        "{}",
        rendered(&sheet)
    );
    let moved = set_date(&sheet, "2026-12-25T08:00");
    assert_eq!(
        stored_photo(&h, &ids[0]).taken_at.as_deref(),
        Some("2026-12-25T08:00:00.000Z")
    );
    assert_eq!(
        stored_photo(&h, &ids[1]).taken_at.as_deref(),
        Some("2026-12-26T09:00:00.000Z")
    );
    assert_eq!(tiles(&moved), [0, 2, 1, 3].map(|index| ids[index].clone()));
    let undone = last(send(&h, &moved, tap("status/undo")));
    assert_eq!(tiles(&undone), ids);
    assert_eq!(tiles(&open(&h, "photos")), ids);
}

#[test]
fn selected_photos_shift_from_the_earliest_local_minute_and_undo_together() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-shift");
    let a = photo(
        &h,
        "Early",
        "2026-03-01T19:32:15.345Z",
        json!({"offset_min": 330}),
    );
    let b = photo(
        &h,
        "Late",
        "2026-03-02T03:34:22.567Z",
        json!({"offset_min": -300}),
    );
    let c = photo(&h, "Leave alone", TAKEN[3], json!({}));
    let picked = select_photos(&h, "photos", &[b.clone(), a.clone(), c.clone()]);
    let picked = last(send(&h, &picked, tap(&format!("tile/{c}"))));
    let sheet = last(send(&h, &picked, tap("selection/when")));
    let shown = rendered(&sheet);
    assert!(
        shown.contains("Earliest photo") && shown.contains("2026-03-02T01:02"),
        "{shown}"
    );
    let change = |seq, value: &str| {
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/when".to_owned(),
            seq,
            value: Some(wire::room_change::Value::Moment(value.to_owned())),
        })
    };
    let changed = last(send(&h, &sheet, change(1, "2026-02-30T01:10")));
    let invalid = last(send(&h, &changed, tap("form/save")));
    assert!(
        rendered(&invalid).contains("Enter a valid date and time."),
        "{}",
        rendered(&invalid)
    );
    let changed = last(send(&h, &invalid, change(2, "2026-03-03T02:12")));
    let saved = last(send(&h, &changed, tap("form/save")));
    assert_eq!(key_of(&saved), "photos", "{}", rendered(&saved));
    assert!(said(&saved).1);
    assert_eq!(
        stored_photo(&h, &a).taken_at.as_deref(),
        Some("2026-03-02T20:42:15.345Z")
    );
    assert_eq!(
        stored_photo(&h, &b).taken_at.as_deref(),
        Some("2026-03-03T04:44:22.567Z")
    );
    assert_eq!(stored_photo(&h, &b).offset_min, Some(-300));
    assert_eq!(stored_photo(&h, &c).taken_at.as_deref(), Some(TAKEN[3]));
    last(send(&h, &saved, tap("status/undo")));
    assert_eq!(
        stored_photo(&h, &a).taken_at.as_deref(),
        Some("2026-03-01T19:32:15.345Z")
    );
    assert_eq!(
        stored_photo(&h, &b).taken_at.as_deref(),
        Some("2026-03-02T03:34:22.567Z")
    );
}

#[test]
fn selected_photos_keep_coordinates_and_restore_mixed_places_with_one_undo() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-locate");
    let goa = made(&h, "place.add", json!({"title":"Goa"}), "goa");
    let a = photo(
        &h,
        "There",
        TAKEN[0],
        json!({"place_id": goa, "lat":15.3,"lon":73.9}),
    );
    let b = photo(&h, "Here", TAKEN[1], json!({}));
    let ids = [a.clone(), b.clone()];
    let pick = || {
        let picked = select_photos(&h, "photos", &ids);
        last(send(&h, &picked, tap("selection/place")))
    };
    let sheet = pick();
    let drawn = rendered(&sheet);
    assert!(
        !drawn
            .lines()
            .any(|line| line.contains("#place/") && line.contains("selected")),
        "{drawn}"
    );
    let saved = last(send(&h, &sheet, tap(&format!("place/{goa}"))));
    assert!(said(&saved).1);
    assert_eq!(stored_photo(&h, &a).place_id.as_ref(), Some(&goa));
    assert_eq!(stored_photo(&h, &b).place_id.as_ref(), Some(&goa));
    last(send(&h, &saved, tap("status/undo")));
    assert_eq!(stored_photo(&h, &b).place_id, None);
    let saved = last(send(&h, &pick(), tap("place/none")));
    assert_eq!(stored_photo(&h, &a).place_id, None);
    assert_eq!(stored_photo(&h, &a).lat, Some(15.3));
    last(send(&h, &saved, tap("status/undo")));
    let form = last(send(&h, &pick(), tap("places/new")));
    let typed = last(send(&h, &form, text_change("field/name", 1, "Hampi")));
    let saved = last(send(&h, &typed, tap("form/save")));
    for id in &ids {
        assert_eq!(stored_photo(&h, id).place_title.as_deref(), Some("Hampi"));
    }
    last(send(&h, &saved, tap("status/undo")));
    assert_eq!(stored_photo(&h, &a).place_id.as_ref(), Some(&goa));
    assert_eq!(stored_photo(&h, &b).place_id, None);
    assert!(!rendered(&open(&h, "photos/places")).contains("Hampi"));
}

#[test]
fn a_mixed_selection_only_changes_the_people_touched_and_undo_restores_each_link() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-depicts");
    let ids = four(&h);
    let people = ["Maya", "Ravi", "Mia", "Omar", "Lin"]
        .map(|name| made(&h, "person.add", json!({"title":name}), name));
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 2), (1, 3)] {
        command(
            &h,
            "edge.add",
            json!({"from":ids[i],"rel":"depicts","to":people[j]}),
            &format!("link-{i}-{j}"),
        );
    }
    let check = |index: usize, expected: &[usize]| {
        let actual = read(
            &h,
            &centraid_domain::apps::entity::PEOPLE_ON,
            &Args::new().text("id", &ids[index]).text("rel", "depicts"),
        );
        assert_eq!(actual.len(), expected.len(), "{actual:?}");
        for j in expected {
            assert!(
                actual.iter().any(|(person, _)| person == &people[*j]),
                "{actual:?}"
            );
        }
    };
    let picked = select_photos(&h, "photos", &ids[..2]);
    let sheet = last(send(&h, &picked, tap("selection/people")));
    assert_eq!(
        rendered(&sheet).matches("On some photos").count(),
        3,
        "{}",
        rendered(&sheet)
    );
    let tick = |page: &wire::RoomShown, index: usize| {
        last(send(&h, page, tap(&format!("pick/{}", people[index]))))
    };
    let changed = tick(&sheet, 0);
    let changed = tick(&changed, 1);
    let changed = tick(&tick(&changed, 2), 2);
    assert!(rendered(&changed).contains("Remove from all"));
    let changed = tick(&tick(&tick(&changed, 3), 3), 3);
    let filtered = last(send(
        &h,
        &changed,
        text_change("field/picker_query", 1, "Lin"),
    ));
    let changed = tick(&filtered, 4);
    let saved = last(send(&h, &changed, tap("form/save")));
    assert!(said(&saved).1);
    check(0, &[1, 4]);
    check(1, &[1, 3, 4]);
    check(2, &[]);
    last(send(&h, &saved, tap("status/undo")));
    check(0, &[0, 1]);
    check(1, &[0, 2, 3]);
}

#[test]
fn archive_and_unarchive_work_from_a_mixed_album_and_the_archived_shelf() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-archive");
    let ids = four(&h);
    let album = made(
        &h,
        "container.create",
        json!({"kind":"album","title":"Trip"}),
        "album",
    );
    for id in &ids[..3] {
        command(
            &h,
            "edge.add",
            json!({"from":album, "rel":"contains", "to":id}),
            &format!("in-{id}"),
        );
    }
    command(
        &h,
        "flag.set",
        json!({"flag":"archived","ids":[ids[0]]}),
        "pre-archive",
    );
    let picked = select_photos(&h, &format!("photos/album/{album}"), &ids[..3]);
    let text = rendered(&picked);
    assert!(
        text.contains("selection/archive") && text.contains("selection/unarchive"),
        "{text}"
    );
    let saved = last(send(&h, &picked, tap("selection/archive")));
    assert!(said(&saved).1);
    let archived = || {
        ids.iter()
            .map(|id| stored_photo(&h, id).archived)
            .collect::<Vec<_>>()
    };
    assert_eq!(archived(), [true, true, true, false]);
    last(send(&h, &saved, tap("status/undo")));
    assert_eq!(archived(), [true, false, false, false]);
    let picked = select_photos(&h, "photos", &ids[1..3]);
    let saved = last(send(&h, &picked, tap("selection/archive")));
    assert!(said(&saved).1);
    let picked = select_photos(&h, "photos/shelf/archived", &ids[..3]);
    assert!(!rendered(&picked).contains("selection/archive"));
    let saved = last(send(&h, &picked, tap("selection/unarchive")));
    assert_eq!(archived(), [false, false, false, false]);
    last(send(&h, &saved, tap("status/undo")));
    assert_eq!(archived(), [true, true, true, false]);
}

#[test]
fn a_stale_batch_date_edit_does_not_overwrite_a_newer_photo_or_leave_half_an_edit() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-stale-shift");
    let ids = four(&h);
    let picked = select_photos(&h, "photos", &ids[..2]);
    let sheet = last(send(&h, &picked, tap("selection/when")));
    let changed = last(send(
        &h,
        &sheet,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/when".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Moment(
                "2026-03-05T01:10".to_owned(),
            )),
        }),
    ));
    command(
        &h,
        "photo.edit",
        json!({"id":ids[1],"taken_at":TAKEN[3]}),
        "newer",
    );
    let saved = last(send(&h, &changed, tap("form/save")));
    assert!(
        saved
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|status| status.refused),
        "{}",
        rendered(&saved)
    );
    assert_eq!(
        stored_photo(&h, &ids[0]).taken_at.as_deref(),
        Some(TAKEN[0])
    );
    assert_eq!(
        stored_photo(&h, &ids[1]).taken_at.as_deref(),
        Some(TAKEN[3])
    );
}

#[test]
fn photo_selection_reads_people_across_pages_and_can_add_a_new_person_in_one_undo() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-many-people");
    let ids = four(&h);
    for n in 0..26 {
        let name = format!("Guest {n}");
        let person = made(&h, "person.add", json!({"title":name}), &name);
        for id in &ids[..2] {
            command(
                &h,
                "edge.add",
                json!({"from":id,"rel":"depicts","to":person}),
                &format!("guest-{n}-{id}"),
            );
        }
    }
    let picked = select_photos(&h, "photos", &ids[..2]);
    let sheet = last(send(&h, &picked, tap("selection/people")));
    let text = rendered(&sheet);
    assert_eq!(text.matches("Guest ").count(), 26, "{text}");
    assert!(!text.contains("On some photos"), "{text}");
    let searched = last(send(
        &h,
        &sheet,
        text_change("field/picker_query", 1, "New guest"),
    ));
    let added = last(send(&h, &searched, tap("pick/new")));
    let saved = last(send(&h, &added, tap("form/save")));
    assert!(said(&saved).1);
    let members = |id: &str| {
        read(
            &h,
            &centraid_domain::apps::entity::PEOPLE_ON,
            &Args::new().text("id", id).text("rel", "depicts"),
        )
    };
    for id in &ids[..2] {
        assert_eq!(members(id).len(), 27);
        assert!(members(id).iter().any(|(_, name)| name == "New guest"));
    }
    last(send(&h, &saved, tap("status/undo")));
    for id in &ids[..2] {
        assert_eq!(members(id).len(), 26);
    }
}

#[test]
fn batch_actions_follow_each_pick_and_one_selected_photo_keeps_the_single_editor() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "photos-selection-options");
    let ids = four(&h);
    let empty = select_photos(&h, "photos", &[]);
    let enabled = |screen: &wire::RoomShown, key: &str| {
        screen
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref())
            .unwrap()
            .keys
            .iter()
            .filter_map(|key| key.menu.as_ref())
            .flat_map(|menu| &menu.sections)
            .flat_map(|section| &section.items)
            .find(|action| action.selector_id == key)
            .map(|action| action.enabled)
    };
    let first = format!("tile/{}", ids[0]);
    let one = last(send(&h, &empty, tap(&first)));
    let none = last(send(&h, &one, tap(&first)));
    for key in [
        "selection/when",
        "selection/place",
        "selection/people",
        "selection/archive",
    ] {
        assert_eq!(enabled(&empty, key), Some(false), "{key}");
        assert_eq!(enabled(&one, key), Some(true), "{key}");
        assert_eq!(enabled(&none, key), Some(false), "{key}");
    }
    let picked = last(send(&h, &none, tap(&first)));
    let editor = last(send(&h, &picked, tap("selection/when")));
    assert_eq!(key_of(&editor), format!("photos/photo/{}/when", ids[0]));
    assert!(!rendered(&editor).contains("Earliest photo"));
    let cancelled = last(send(&h, &editor, tap("form/cancel")));
    assert_eq!(selection_count(&cancelled), 1);
    assert_eq!(
        stored_photo(&h, &ids[0]).taken_at.as_deref(),
        Some(TAKEN[0])
    );
    let saved = last(send(&h, &cancelled, tap("selection/archive")));
    assert!(said(&saved).1);
    assert!(!tiles(&saved).contains(&ids[0]));
    let archived = select_photos(&h, "photos/shelf/archived", &[]);
    assert_eq!(enabled(&archived, "selection/unarchive"), Some(false));
    assert_eq!(enabled(&archived, "selection/archive"), None);
}
