//! What an app's search draws for its results: Photos shows every photo found as a tile, whatever
//! matched, and an earlier version as a line; Chats lists the chats found as the chats list does.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, rendered, send, stage_bytes, tap, text_change,
};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub fn add_photo(handle: &Handle, title: &str, salt: u8) -> (String, String) {
    let mut bytes = PNG.to_vec();
    bytes.push(salt);
    let staged = stage_bytes(handle, "image/png", &bytes);
    let id = command(
        handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png", "title": title }),
        &format!("photo-{salt}"),
    )["id"]
        .as_str()
        .expect("a photo id")
        .to_owned();
    (id, staged.content_hash)
}

fn made(handle: &Handle, name: &str, input: serde_json::Value) -> String {
    command(handle, name, input, name)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

pub fn searched(handle: &Handle, key: &str, term: &str) -> String {
    searched_from(handle, &open(handle, key), term)
}

pub fn searched_from(handle: &Handle, root: &wire::RoomShown, term: &str) -> String {
    rendered(&results_from(handle, root, term))
}

pub(super) fn results_from(handle: &Handle, root: &wire::RoomShown, term: &str) -> wire::RoomShown {
    let field = |shown: &wire::RoomShown| {
        shown
            .room
            .as_ref()
            .and_then(|room| room.search.as_ref())
            .expect("the search field")
            .selector_id
            .clone()
    };
    let opened = last(send(handle, root, tap(&field(root))));
    let input = opened.room.as_ref().unwrap().search.as_ref().unwrap();
    let mut shown = last(send(
        handle,
        &opened,
        text_change(&input.selector_id, input.accepted_seq + 1, term),
    ));
    for _ in 0..200 {
        let text = rendered(&shown);
        if text.contains("tile kind")
            || text.contains("row #search/hit")
            || text.contains("row #search/top/")
            || text.contains("empty")
        {
            break;
        }
        match handle.next_event(std::time::Duration::from_secs(10)) {
            Ok(Some(wire::Event {
                kind: Some(wire::event::Kind::Room(next)),
            })) if next.instance == shown.instance => shown = *next,
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    shown
}

fn row_of<'a>(text: &'a str, title: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(&format!("\"{title}\"")))
        .unwrap_or_else(|| panic!("no row {title} in {text}"))
}

#[test]
fn a_photo_found_by_its_album_tag_or_note_is_a_tile_and_an_earlier_version_is_a_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-search");
    let (sunset, _) = add_photo(&handle, "Sunset", 1);
    let (dusk, _) = add_photo(&handle, "Dusk", 2);
    let (noted, _) = add_photo(&handle, "IMG_0043", 3);
    let (renamed, _) = add_photo(&handle, "Lisbon dusk", 4);

    let album = made(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Lisbon" }),
    );
    command(
        &handle,
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": sunset }),
        "in-album",
    );
    command(
        &handle,
        "tag.add",
        json!({ "ids": [dusk], "label": "lisbon" }),
        "tag",
    );
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "body": "We booked flights for Lisbon in May and the hotel by the river.", "format": "plain" }),
    );
    command(
        &handle,
        "edge.add",
        json!({ "from": note, "rel": "attached", "to": noted }),
        "attach",
    );
    command(
        &handle,
        "entity.retitle",
        json!({ "id": renamed, "title": "Harbour" }),
        "rename",
    );

    let text = searched(&handle, "photos", "lisbon");
    for found in [&sunset, &dusk, &noted] {
        assert!(text.contains(&format!("#tile/{found}")), "{text}");
    }
    let earlier = row_of(&text, "Harbour");
    assert!(
        earlier.contains("meta=\"In an earlier version\""),
        "{earlier}"
    );
    assert!(!earlier.contains("Photo"), "{earlier}");
}

#[test]
fn a_caption_only_match_stays_a_tile_with_no_note_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-search");
    let (captioned, blob) = add_photo(&handle, "IMG_0042", 1);
    command(
        &handle,
        "derivative.write",
        json!({ "blob": blob, "variant": "caption", "text": "Lisbon harbour at dusk" }),
        "caption",
    );

    let text = searched(&handle, "photos", "lisbon");
    assert!(
        text.contains(&format!("tile kind=photo #tile/{captioned}")),
        "{text}"
    );
    assert!(
        !text.contains("Note:") && !text.contains("row #search/hit"),
        "{text}"
    );
}

#[test]
fn a_chat_search_lists_the_chats_as_the_list_does_and_a_miss_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-search");
    let mut thread = String::new();
    for (key, question) in [("one", "gym membership question"), ("two", "plan the trip")] {
        thread = command(
            &handle,
            "thread.save_turn",
            json!({ "turn": { "question": { "text": question }, "answer": { "outcome": "answered", "text": "ok" } } }),
            key,
        )["thread_id"]
            .as_str()
            .expect("the chat's id")
            .to_owned();
    }

    let found = searched(&handle, "chat/threads", "gym");
    let row = row_of(&found, "gym membership question");
    assert!(row.contains("meta=\"Just now\""), "{found}");
    assert!(!row.contains("snippet"), "{found}");
    assert!(
        !found.contains("section \"Chat\"") && !found.contains("plan the trip"),
        "{found}"
    );
    assert!(found.contains("Ask about “gym”"), "{found}");
    assert!(found.contains("Chat settings"), "{found}");

    command(
        &handle,
        "thread.save_turn",
        json!({ "thread_id": thread, "turn": { "question": { "text": "and a hotel near Belém" }, "answer": { "outcome": "answered", "text": "ok" } } }),
        "later",
    );
    let found = searched(&handle, "chat/threads", "hotel");
    let row = row_of(&found, "plan the trip");
    assert!(
        row.contains("and a ⟦hotel⟧ near Belém"),
        "the words that were found are shown: {found}"
    );

    let missed = searched(&handle, "chat/threads", "tax");
    assert!(missed.contains("Nothing matches “tax”."), "{missed}");
    assert!(missed.contains("Ask about “tax”"), "{missed}");
    assert!(missed.contains("Chat settings"), "{missed}");
    assert!(!missed.contains("row #search/hit"), "{missed}");
}

#[test]
fn tag_prefixes_find_manually_tagged_notes_even_when_ordinary_titles_fill_the_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-prefix");
    let mut ids = Vec::new();
    for title in ["Packing", "Tickets"] {
        ids.push(made(
            &handle,
            "note.create",
            json!({"title":title,"body":"Weekend"}),
        ));
    }
    command(
        &handle,
        "tag.add",
        json!({"ids":ids,"label":"Travel"}),
        "manual",
    );
    command(
        &handle,
        "tag.add",
        json!({"ids":[ids[0]],"label":"Trail"}),
        "overlap",
    );
    for i in 0..24 {
        command(
            &handle,
            "note.create",
            json!({"title":format!("Train {i}"),"body":"Trail travel"}),
            &format!("other-{i}"),
        );
    }
    for key in ["notes", "home"] {
        let mut terms = vec!["#tr", "#Tra", "#travel", "#t"];
        if key == "home" {
            terms.extend(["notes #tr", "#tr notes"]);
        }
        for term in terms {
            let shown = searched(&handle, key, term);
            for title in ["Packing", "Tickets"] {
                assert_eq!(
                    shown.matches(&format!("\"{title}\"")).count(),
                    1,
                    "{key} {term}: {shown}"
                );
            }
            assert!(!shown.contains("Train "), "{shown}");
        }
    }
}

#[test]
fn searching_a_hash_tag_finds_the_notes_with_that_tag_and_a_heading_is_not_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-tag-search");
    made(
        &handle,
        "note.create",
        json!({ "title": "Packing", "body": "Passports and chargers\n\n#lisbon", "format": "plain" }),
    );
    made(
        &handle,
        "note.create",
        json!({ "title": "Heading only", "body": "# Lisbon\nnothing else", "format": "plain" }),
    );
    let text = searched(&handle, "notes", "#lisbon");
    assert!(
        row_of(&text, "Packing").contains("snippet=\"Tagged ⟦lisbon⟧\""),
        "{text}"
    );
    assert!(!text.contains("Heading only"), "{text}");
}

#[test]
fn select_all_in_search_only_selects_rows_with_a_selection_control() {
    for (app, kind, create, input) in [
        (
            "people",
            "list",
            "person.add",
            json!({ "title": "Harbour Ada" }),
        ),
        (
            "notes",
            "notebook",
            "note.create",
            json!({ "title": "Harbour walk", "body": "A quiet street" }),
        ),
        (
            "docs",
            "folder",
            "document.create_text",
            json!({ "title": "Harbour map.txt", "body_text": "Bayside", "media_type": "text/plain" }),
        ),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "mixed-search-selection");
        let container = made(
            &handle,
            "container.create",
            json!({ "kind": kind, "title": "Harbour group" }),
        );
        let item = made(&handle, create, input);
        let root = open(&handle, app);
        let found = searched_from(&handle, &root, "harbour");
        let row = format!("search/hit/{item}");
        assert!(
            found.contains(&format!("#search/container/{container}")),
            "{found}"
        );
        assert!(
            found.contains(&row) && found.contains("#filter/select"),
            "{found}"
        );

        let selecting = last(send(&handle, &root, tap("filter/select")));
        let controls = rendered(&selecting);
        assert!(controls.contains("#selection/all"), "{controls}");
        let selected = last(send(&handle, &selecting, tap("selection/all")));
        let count = |shown: &wire::RoomShown| {
            shown
                .room
                .as_ref()
                .and_then(|room| room.selection.as_ref())
                .expect("selection mode")
                .count
        };
        assert_eq!(count(&selected), 1, "{app}: {}", rendered(&selected));
        let cleared = last(send(&handle, &selected, tap(&row)));
        assert_eq!(count(&cleared), 0, "{app}: {}", rendered(&cleared));
    }
}

#[test]
fn a_search_from_any_tab_of_an_app_finds_the_same_things_and_a_miss_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tab-search");
    add_photo(&handle, "Harbour", 1);
    made(
        &handle,
        "note.create",
        json!({ "title": "Harbour walk", "body": "Low tide", "format": "plain" }),
    );
    command(
        &handle,
        "container.create",
        json!({ "kind": "calendar", "title": "Harbour club" }),
        "calendar",
    );
    made(&handle, "person.add", json!({ "title": "Harbour master" }));
    made(
        &handle,
        "account.add",
        json!({ "title": "Harbour bank", "type": "checking", "currency": "USD" }),
    );
    for key in [
        "photos/collections",
        "notes/journal",
        "notes/notebooks",
        "calendar/calendars",
        "people/touch",
        "money/spending",
        "money/cashflow",
    ] {
        let found = searched(&handle, key, "harbour");
        assert!(
            found.contains(&format!("key=\"{key}\"")) && found.contains("Harbour"),
            "{key}: {found}"
        );
        assert!(!found.contains("Nothing matches"), "{key}: {found}");
        let missed = searched(&handle, key, "zzyzx");
        assert!(missed.contains("Nothing matches"), "{key}: {missed}");
    }
}

#[test]
fn a_workout_is_found_by_the_name_on_screen_its_kind_and_its_own_title() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "workout-search");
    command(
        &handle,
        "workout.log",
        json!({ "type": "run", "starts": "2026-11-25T23:10:00.000Z", "offset_min": 840 }),
        "unnamed",
    );
    command(
        &handle,
        "workout.log",
        json!({ "type": "ride", "starts": "2026-11-24T07:00:00.000Z", "title": "Race day" }),
        "named",
    );
    command(
        &handle,
        "workout.log",
        json!({ "type": "walk", "starts": "2026-11-22T12:00:00.000Z", "offset_min": -300 }),
        "abroad",
    );
    let list = rendered(&open(&handle, "health/workouts"));
    assert!(list.contains("Morning walk"), "{list}");
    for (term, day, other) in [
        ("after", "Today", "Race day"),
        ("run", "Today", "Race day"),
        ("26 Nov", "Today", "Race day"),
        ("race", "24 Nov", "Afternoon run"),
        ("morning", "22 Nov", "Afternoon run"),
    ] {
        let found = searched(&handle, "health/workouts", term);
        let found = found.replace(['⟦', '⟧'], "");
        let row = found
            .lines()
            .find(|line| line.contains("row #search/hit"))
            .unwrap_or_else(|| panic!("{term}: {found}"));
        assert!(row.contains(day), "{term}: {row}");
        assert!(!found.contains(other), "{term}: {found}");
    }
}

#[test]
fn a_corrected_search_says_so_under_the_title_and_nowhere_else() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "corrected-search");
    made(
        &handle,
        "note.create",
        json!({ "title": "Dentist on Tuesday", "body": "Ask about the crown", "format": "plain" }),
    );
    for key in ["notes", "home"] {
        let found = searched(&handle, key, "dentsit");
        assert!(
            found.contains("subtitle=\"Including results for “dentist”\""),
            "{key}: {found}"
        );
        assert_eq!(found.matches("Including results").count(), 1, "{key}");
        let exact = searched(&handle, key, "crown");
        assert!(!exact.contains("Including results"), "{key}: {exact}");
    }
}

#[test]
fn a_rare_reminder_word_is_not_replaced_by_another_titles_prefix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "exact-reminder-search");
    for name in ["Hill", "Tree", "Bell", "Lane", "Aqua"] {
        command(
            &handle,
            "task.add",
            json!({ "title": format!("Willowfield {name}") }),
            name,
        );
    }
    for key in ["reminders", "home"] {
        for query in ["Willowfield Hill", "Hill"] {
            let found = searched(&handle, key, query).replace(['⟦', '⟧'], "");
            assert!(found.contains("Willowfield Hill"), "{key}: {found}");
            assert!(!found.contains("Including results"), "{key}: {found}");
            assert!(!found.contains("Willowfield Tree"), "{key}: {found}");
        }
    }
}

#[test]
fn a_search_takes_the_filter_and_the_plus_away_in_every_app() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "search-keys");
    made(
        &handle,
        "note.create",
        json!({ "title": "Alfama", "body": "" }),
    );
    for key in [
        "notes",
        "people",
        "docs",
        "money",
        "reminders",
        "calendar",
        "health",
        "health/trends",
    ] {
        let page = searched(&handle, key, "alfama");
        let keys: Vec<&str> = page
            .lines()
            .filter(|line| line.trim_start().starts_with("key "))
            .collect();
        assert!(keys.is_empty(), "{key}: {keys:?}");
    }
}

#[test]
fn searching_an_app_sets_aside_list_filters_and_restores_them_on_close() {
    for (app, create) in [
        ("people", "person.add"),
        ("notes", "note.create"),
        ("docs", "document.create_text"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "search-filters");
        let ids = ["Quartz A", "Quartz B"].map(|title| {
            let mut input = json!({"title": title});
            if app == "notes" {
                input["body"] = json!("Trip");
            }
            made(&handle, create, input)
        });
        command(
            &handle,
            "tag.add",
            json!({"ids":ids,"label":"Skyloop"}),
            "both",
        );
        let filter = if app == "docs" {
            let tagged = command(
                &handle,
                "tag.add",
                json!({"id":ids[0],"label":"Blue"}),
                "one",
            );
            format!("label/{}", tagged["tag"].as_str().unwrap())
        } else {
            command(
                &handle,
                "flag.set",
                json!({"ids":[ids[0]], "flag":"starred"}),
                "one",
            );
            "filter/starred".to_owned()
        };
        let start = open(&handle, app);
        let mut page = last(send(&handle, &start, tap(&filter)));
        let menu = |page: &wire::RoomShown| {
            page.room
                .as_ref()
                .unwrap()
                .header
                .as_ref()
                .unwrap()
                .filter
                .clone()
                .unwrap()
        };
        let original = menu(&page).chip.expect("the active list filter");
        for query in ["Quartz", "#sky"] {
            let results = results_from(&handle, &page, query);
            let text = rendered(&results);
            for id in &ids {
                assert!(
                    text.contains(&format!("search/hit/{id}")),
                    "{app} {query}: {text}"
                );
            }
            let active = menu(&results);
            assert!(
                !active.filtering && active.chip.is_none() && active.filters.is_none(),
                "{app}: {text}"
            );
            assert!(
                text.contains("Searching without list filters") && text.contains("#filter/select"),
                "{text}"
            );
            page = last(send(&handle, &results, tap("search/close")));
            assert_eq!(menu(&page).chip.as_ref(), Some(&original));
            let text = rendered(&page);
            assert!(
                text.contains(&ids[0]) && !text.contains(&ids[1]),
                "{app}: {text}"
            );
        }
    }
}
