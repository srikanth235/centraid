#[path = "support/search.rs"]
mod search_support;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("search-fts")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is founded");
    centraid_screens::attach(&handle);
    handle
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the room call answers")
        .kind
    {
        Some(wire::response::Kind::Room(response)) => response
            .shown
            .into_iter()
            .map(|s| search_support::settle(handle, s))
            .collect(),
        other => panic!("unexpected response {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, event: wire::room_event::Kind) -> wire::RoomShown {
    let event_detail = format!("{event:?}");
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent { kind: Some(event) }),
                })),
            })),
        })
        .expect("the room send answers");
    match response.kind {
        Some(wire::response::Kind::Room(response)) => {
            let detail = format!("{response:?}");
            response
                .shown
                .into_iter()
                .map(|s| search_support::settle(handle, s))
                .next()
                .unwrap_or_else(|| panic!("send {event_detail} returned no shown room: {detail}"))
        }
        other => panic!("unexpected response {other:?}"),
    }
}

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

fn command(handle: &Handle, title: &str, body: &str, key: &str) {
    let outcome = handle
        .command("note.create", &json!({"title": title, "body": body}), key)
        .expect("the note is created");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
}

fn drain_events(handle: &Handle) {
    while handle
        .next_event(std::time::Duration::ZERO)
        .expect("the event read answers")
        .is_some()
    {}
}

fn band_search_key(shown: &wire::RoomShown) -> String {
    shown
        .room
        .as_ref()
        .and_then(|room| room.band.as_ref())
        .map(|band| band.search_selector_id.clone())
        .filter(|id| !id.is_empty())
        .expect("Home has a search key in its band")
}

fn search_start(handle: &Handle, term: &str) -> wire::RoomShown {
    let mut home = open(handle, "home");
    if home.room.as_ref().is_some_and(|room| room.key == "welcome") {
        home = send(handle, home.instance, tap("welcome/start"));
    }
    let opened = send(handle, home.instance, tap(&band_search_key(&home)));
    change_search(handle, &opened, term)
}

fn change_search(handle: &Handle, opened: &wire::RoomShown, term: &str) -> wire::RoomShown {
    let field = opened
        .room
        .as_ref()
        .and_then(|room| room.search.as_ref())
        .expect("the search field is open");
    send(
        handle,
        opened.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field.selector_id.clone(),
            seq: field.accepted_seq + 1,
            value: Some(wire::room_change::Value::Text(term.to_owned())),
        }),
    )
}

fn search(handle: &Handle, term: &str) -> String {
    let shown = search_start(handle, term);
    snapshot::render(shown.room.as_ref().expect("Home is shown"))
}

#[test]
fn home_header_has_settings_alone_and_the_band_has_the_search_key() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    command(&handle, "A note", "body", "first-note");
    let home = open(&handle, "home");
    let room = home.room.as_ref().expect("Home is shown");
    let keys: Vec<&str> = room
        .header
        .as_ref()
        .expect("Home has a header")
        .keys
        .iter()
        .map(|key| key.icon.as_str())
        .collect();
    assert_eq!(keys, ["Settings"]);
    assert!(!band_search_key(&home).is_empty());
}

#[test]
fn home_search_uses_fts_across_pages_non_ascii_and_note_bodies() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    command(
        &handle,
        "Zzz Archive target",
        "lighthouseindex",
        "archive-old-target",
    );
    for index in 0..120 {
        command(
            &handle,
            &format!("Archive {index:03}"),
            "archive body",
            &format!("archive-{index}"),
        );
    }
    command(
        &handle,
        "Façade",
        "A note body has a unique searchable word.",
        "body-only",
    );

    let first = search_start(&handle, "Archive");
    let mut rendered = snapshot::render(first.room.as_ref().expect("Home is shown"));
    assert!(
        !rendered.contains("Zzz Archive target"),
        "the old target fit in page one: {rendered}"
    );
    let app = send(&handle, first.instance, tap("search/all/notes"));
    let instance = app.instance;
    for _ in 0..20 {
        let shown = send(&handle, instance, tap("search/more"));
        rendered = snapshot::render(shown.room.as_ref().expect("Home is shown"));
        if rendered.contains("Zzz Archive target") {
            break;
        }
    }
    assert!(
        rendered.contains("Zzz Archive target"),
        "the created-first title hit is missing after paging: {rendered}"
    );

    let unicode = search(&handle, "façade");
    assert!(
        unicode.contains("Façade"),
        "the non-ASCII hit is missing: {unicode}"
    );

    handle
        .command(
            "workout.log",
            &json!({
                "type": "run",
                "title": "Cardio session",
                "starts": "2026-03-04T07:00:00Z",
                "notes": "strideonlyneedle"
            }),
            "workout-search-fixture",
        )
        .expect("the workout is logged");
    let workout = search(&handle, "strideonlyneedle");
    assert!(
        workout.contains("Cardio session"),
        "the workout hit is missing: {workout}"
    );

    let first_body = search_start(&handle, "lighthouseindex");
    let body = snapshot::render(first_body.room.as_ref().expect("Home is shown"));
    assert!(
        body.contains("Zzz Archive target"),
        "the created-first body-only hit is missing: {body}"
    );
}

#[test]
fn reopening_search_uses_a_new_input_selector_and_rejects_old_edits() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let opened = search_start(&handle, "first query");
    let old_selector = opened
        .room
        .as_ref()
        .and_then(|room| room.search.as_ref())
        .expect("search is open")
        .selector_id
        .clone();
    let closed = send(&handle, opened.instance, tap("search/close"));
    let reopened = send(&handle, closed.instance, tap(&band_search_key(&closed)));
    let new_selector = reopened
        .room
        .as_ref()
        .and_then(|room| room.search.as_ref())
        .expect("search reopened")
        .selector_id
        .clone();
    assert_ne!(old_selector, new_selector);

    let stale = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: reopened.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: old_selector,
                    seq: 1,
                    value: Some(wire::room_change::Value::Text("stale term".to_owned())),
                })),
            }),
        }),
    );
    assert!(
        stale.is_empty(),
        "the old input address is no longer active"
    );
    let current = send(
        &handle,
        reopened.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: new_selector,
            seq: 1,
            value: Some(wire::room_change::Value::Text("current term".to_owned())),
        }),
    );
    assert_eq!(
        current.room.as_ref().unwrap().search.as_ref().unwrap().term,
        "current term"
    );
    assert_eq!(
        current
            .room
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .accepted_seq,
        1
    );
    assert!(current.revision > reopened.revision);
}

#[test]
fn home_search_finds_unindexed_containers_past_a_page_with_unicode_folding() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    for index in 0..105 {
        handle
            .command(
                "container.create",
                &json!({
                    "kind": "list",
                    "title": format!("List {index:03}")
                }),
                &format!("search-list-{index:03}"),
            )
            .expect("a list is created");
    }
    let made = handle
        .command(
            "container.create",
            &json!({ "kind": "list", "title": "ZZZ Café" }),
            "search-list-cafe",
        )
        .expect("the accent-bearing list is created");

    let shown = search_start(&handle, "cafe");
    let rendered = snapshot::render(shown.room.as_ref().expect("Home is shown"));
    assert!(
        rendered.contains("ZZZ Café"),
        "the paged, Unicode-folded list suggestion is missing: {rendered}"
    );
    assert!(
        !rendered.contains("No results"),
        "Home showed the no-result block despite a list suggestion: {rendered}"
    );
    let app = send(&handle, shown.instance, tap("search/all/people"));
    let room = app.room.as_ref().expect("People opens");
    assert_eq!(room.key, "people");
    let id = made.output["id"].as_str().expect("the list id");
    let lists = &room.search.as_ref().expect("the search field").containers;
    assert!(lists.iter().any(|row| row.title == "ZZZ Café"));
    let detail = send(
        &handle,
        app.instance,
        tap(&format!("search/container/{id}")),
    );
    assert_eq!(
        detail.room.expect("the list opens").key,
        format!("people/list/{id}")
    );
}

#[test]
fn a_raw_deep_link_is_resolved_to_the_registered_item_room() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let shown = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            deep_link: "centraid://open/event/event-1".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0);
    assert_eq!(
        shown.room.expect("the item room is shown").key,
        "calendar/event/event-1"
    );
}

#[test]
fn home_search_opens_the_exact_item_room_for_a_result() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let outcome = handle
        .command(
            "note.create",
            &json!({"title": "Exact route note", "body": ""}),
            "exact-route",
        )
        .expect("the note is created");
    let id = outcome.output["id"].as_str().expect("the note id");
    let home = search_start(&handle, "Exact route");
    let detail = send(&handle, home.instance, tap(&format!("search/hit/{id}")));
    assert_eq!(
        detail.room.expect("the item room opens").key,
        format!("notes/note/{id}")
    );
}

#[test]
fn home_search_finds_only_plain_locker_text_while_locked_and_opens_the_wall() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let item = "01900000-0000-7000-8000-000000000801";
    let password_field = centraid_vault::commands::locker::field_id_of(item, "password");
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let key = centraid_identity::derive::restore_vault_keys(&seed, 0)
        .expect("the vault keys derive")
        .locker;
    let key_id = handle
        .with_vault(|vault| {
            vault
                .locker_generation()
                .map_err(|error| centraid_core::CoreError::InvalidRequest {
                    detail: error.to_string(),
                })
        })
        .expect("the key generation is available");
    let cipher = centraid_vault::custody::locker_key::encrypt_under_locker_key(
        key.as_bytes(),
        &key_id,
        &password_field,
        "neverindexedsecretword",
    )
    .expect("the secret is sealed");
    let created = handle
        .command(
            "locker.add_item",
            &json!({
                "item_id": item,
                "type": "login",
                "title": "Public Locker Target",
                "fields": [
                    { "field_key": "username", "value": "plainlockerneedle" },
                    { "field_key": "password", "value": cipher, "key_id": key_id }
                ]
            }),
            "search-locker-fixture",
        )
        .expect("the Locker fixture is created");
    assert_eq!(created.status, centraid_vault::CommandStatus::Executed);

    let shown = search_start(&handle, "plainlockerneedle");
    let rendered = snapshot::render(shown.room.as_ref().expect("Home is shown"));
    assert!(rendered.contains("Public Locker Target"), "{rendered}");
    let wall = send(&handle, shown.instance, tap(&format!("search/hit/{item}")));
    assert_eq!(wall.room.as_ref().unwrap().key, "locker");
    assert!(wall.room.as_ref().unwrap().secure);
    assert!(!snapshot::render(wall.room.as_ref().unwrap()).contains("Public Locker Target"));

    let secret = search(&handle, "neverindexedsecretword");
    assert!(!secret.contains("Public Locker Target"), "{secret}");

    let scoped = search_start(&handle, "locker plainlockerneedle");
    assert!(
        scoped
            .room
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .ask
            .is_none()
    );
    send(&handle, scoped.instance, tap(&format!("search/hit/{item}")));
    let empty = search_start(&handle, "");
    let recent = &empty.room.as_ref().unwrap().search.as_ref().unwrap().recent;
    assert!(!recent.iter().any(|r| r.title == "plainlockerneedle"));
    assert!(!recent.iter().any(|r| r.title == "locker plainlockerneedle"));
}

#[test]
fn ask_from_home_keeps_the_typed_search_term_in_the_new_chat() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let home = search_start(&handle, "question about these notes");
    let chat = send(&handle, home.instance, tap("search/ask"));
    assert_eq!(chat.room.as_ref().unwrap().key, "chat");
    assert!(
        snapshot::render(chat.room.as_ref().unwrap())
            .contains("Question: question about these notes"),
        "the typed term should travel into the new chat context"
    );
}

#[test]
fn a_commit_refreshes_an_open_fts_query_so_purged_rows_disappear() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let created = handle
        .command(
            "note.create",
            &json!({ "title": "Purgeable search row", "body": "" }),
            "purgeable-search-row",
        )
        .expect("the note is created");
    let id = created.output["id"].as_str().unwrap();
    drain_events(&handle);
    let first = search_start(&handle, "Purgeable");
    assert!(snapshot::render(first.room.as_ref().unwrap()).contains("Purgeable search row"));

    handle
        .command("entity.trash", &json!({ "ids": [id] }), "trash-search-row")
        .expect("the note is trashed");
    handle
        .command("entity.purge", &json!({ "id": id }), "purge-search-row")
        .expect("the note is purged");
    let mut refreshed = None;
    loop {
        let event = match handle.next_event(std::time::Duration::ZERO) {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(error) => panic!("the core event queue stays open: {error}"),
        };
        if let Some(wire::event::Kind::Room(shown)) = event.kind
            && shown.instance == first.instance
        {
            refreshed = shown.room;
        }
    }
    let refreshed = refreshed.expect("the changed Home search is pushed");
    let rendered = snapshot::render(&refreshed);
    assert!(
        !rendered.contains("Purgeable search row"),
        "stale result survived: {rendered}"
    );
}

#[test]
fn search_reads_as_top_hits_then_bounded_app_groups_with_see_all() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    command(&handle, "Lisbon restaurants", "Tascas", "lisbon-1");
    command(&handle, "Packing list", "Lisbon in December", "lisbon-2");
    let shown = search_start(&handle, "lisbon");
    let room = shown.room.expect("Home is shown");
    let header = room.header.as_ref().expect("a header");
    assert_eq!(header.title, "Search");
    assert_eq!(header.subtitle, "All apps");
    let search = room.search.as_ref().expect("the search slot");
    assert_eq!(
        search.ask.as_ref().map(|ask| ask.title.as_str()),
        Some("Ask about “lisbon”")
    );
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the results are ready: {:?}", room.state);
    };
    let section = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) if section.heading == "Notes" => {
                Some(section)
            }
            _ => None,
        })
        .expect("an app section");
    assert_eq!(section.heading, "Notes");
    assert!(section.blocks.len() <= 5);
    assert!(section.blocks.iter().any(
        |b| matches!(b.kind.as_ref(),Some(wire::room_block::Kind::Row(r)) if r.title=="See all")
    ));
    assert_eq!(section.hue_key, "notes");
    let row = section
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) => Some(row),
            _ => None,
        })
        .expect("a result row");
    assert_eq!(row.meta, "Note");
    assert!(matches!(
        row.mark.as_ref().and_then(|mark| mark.kind.as_ref()),
        Some(wire::room_mark::Kind::Glyph(glyph)) if glyph.hue_key == "notes"
    ));
}

#[test]
fn home_scoped_see_all_opens_the_app_with_the_searchable_words() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    command(&handle, "Lisbon restaurants", "Tascas", "scoped-lisbon");
    let shown = search_start(&handle, "notes lisbon");
    assert_eq!(
        shown
            .room
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .scope_label,
        "Notes"
    );
    let app = send(&handle, shown.instance, tap("search/all/notes"));
    let room = app.room.expect("Notes opens");
    assert_eq!(room.search.as_ref().unwrap().term, "lisbon");
    assert!(snapshot::render(&room).contains("Lisbon restaurants"));
}

#[test]
fn recent_searches_keep_ten_opened_terms_and_can_be_cleared() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let body = (0..12)
        .map(|n| format!("recollection{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    let made = handle
        .command(
            "note.create",
            &json!({"title":"Clear travel log","body":body}),
            "recent-log",
        )
        .expect("the note is created");
    let id = made.output["id"].as_str().expect("note id");
    for n in 0..12 {
        let found = search_start(&handle, &format!("recollection{n}"));
        send(&handle, found.instance, tap(&format!("search/hit/{id}")));
    }
    let empty = search_start(&handle, "");
    let recent = &empty.room.as_ref().unwrap().search.as_ref().unwrap().recent;
    assert_eq!(recent.len(), 11);
    assert_eq!(recent[1].title, "recollection11");
    assert_eq!(recent.last().unwrap().title, "recollection2");
    let clear = search_start(&handle, "clear");
    send(&handle, clear.instance, tap(&format!("search/hit/{id}")));
    for key in [
        "calendar",
        "reminders",
        "money",
        "health",
        "health/workouts",
        "chat/threads",
    ] {
        let app = open(&handle, key);
        let opened = send(&handle, app.instance, tap("search"));
        let field = opened.room.as_ref().unwrap().search.as_ref().unwrap();
        assert_eq!(field.recent[1].title, "clear", "{key}");
        assert_ne!(field.recent[0].selector_id, field.recent[1].selector_id);
        let selected = send(&handle, app.instance, tap(&field.recent[1].selector_id));
        assert_eq!(
            selected.room.unwrap().search.unwrap().term,
            "clear",
            "{key}"
        );
    }
    let empty = search_start(&handle, "");
    let cleared = send(&handle, empty.instance, tap("search/recent/clear"));
    assert!(cleared.room.unwrap().search.unwrap().recent.is_empty());
}

#[test]
fn search_all_chat_opens_existing_threads_with_the_term() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let saved = handle
        .command(
            "thread.save_turn",
            &json!({"turn":{
                "question":{"text":"Mountain itinerary"},
                "answer":{"outcome":"answered","text":"The route follows the ridge."}
            }}),
            "itinerary-thread",
        )
        .expect("the conversation is saved");
    let id = saved.output["thread_id"].as_str().expect("thread id");
    let found = search_start(&handle, "itinerary");
    let all = send(&handle, found.instance, tap("search/all/chat"));
    let room = all.room.as_ref().expect("the thread list opens");
    assert_eq!(room.key, "chat/threads");
    assert_eq!(room.search.as_ref().unwrap().term, "itinerary");
    let detail = send(&handle, all.instance, tap(&format!("search/hit/{id}")));
    assert_eq!(detail.room.unwrap().key, format!("chat/{id}"));
}

#[test]
fn health_summary_pages_through_matching_workouts() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    for index in 0..13 {
        handle
            .command(
                "workout.log",
                &json!({
                    "type":"run",
                    "title":format!("Lakeside loop {index:02}"),
                    "starts":"2026-03-04T07:00:00Z"
                }),
                &format!("loop-{index}"),
            )
            .expect("the workout is logged");
    }
    let app = open(&handle, "health");
    let opened = send(&handle, app.instance, tap("search"));
    let first = change_search(&handle, &opened, "lakeside");
    let page = snapshot::render(first.room.as_ref().unwrap());
    assert_eq!(page.matches("#search/hit/").count(), 10, "{page}");
    let more = send(&handle, first.instance, tap("search/more"));
    let page = snapshot::render(more.room.as_ref().unwrap());
    assert_eq!(page.matches("#search/hit/").count(), 13, "{page}");
    assert!(!page.contains("search/more"), "{page}");
}

#[test]
fn a_container_only_search_pages_through_all_matching_accounts() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    for index in 0..13 {
        handle
            .command(
                "account.add",
                &json!({
                    "id":format!("01900000-0000-7000-8000-{index:012x}"),
                    "title":format!("Reserves {index:02}"),
                    "type":"checking",
                    "currency":"USD",
                    "opening_minor":0,
                    "opening_on":"2026-01-01"
                }),
                &format!("reserve-{index}"),
            )
            .expect("the account is created");
    }
    let money = open(&handle, "money");
    let opened = send(&handle, money.instance, tap("search"));
    let first = change_search(&handle, &opened, "reserves");
    assert_eq!(
        first
            .room
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .containers
            .len(),
        10
    );
    let more = send(&handle, first.instance, tap("search/more"));
    let room = more.room.as_ref().unwrap();
    assert_eq!(room.search.as_ref().unwrap().containers.len(), 13);
    let rendered = snapshot::render(room);
    assert!(!rendered.contains("search/more"), "{rendered}");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the final search page is ready");
    };
    assert!(
        !ready
            .blocks
            .iter()
            .any(|block| matches!(block.kind, Some(wire::room_block::Kind::Empty(_))))
    );
}

#[test]
fn corrected_search_keeps_its_query_identity_after_the_second_page() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    for n in 0..25 {
        command(
            &handle,
            &format!("Accommodation {n:02}"),
            "Travel",
            &format!("stay-{n}"),
        );
    }
    let home = search_start(&handle, "notes accomodation");
    let first = send(&handle, home.instance, tap("search/all/notes"));
    let first_text = snapshot::render(first.room.as_ref().unwrap());
    assert!(
        first_text.contains("search/more"),
        "first page: {first_text}"
    );
    let second = send(&handle, first.instance, tap("search/more"));
    let second_text = snapshot::render(second.room.as_ref().unwrap());
    assert!(
        second_text.contains("search/more"),
        "second page: {second_text}"
    );
    let third = send(&handle, second.instance, tap("search/more"));
    let room = third.room.expect("Notes remains open");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the third page remains available: {:?}", room.state);
    };
    let rows = ready
        .blocks
        .iter()
        .filter_map(|b| match b.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => Some(section.blocks.iter()),
            _ => None,
        })
        .flatten()
        .filter(|b| matches!(b.kind, Some(wire::room_block::Kind::Row(_))))
        .count();
    assert_eq!(rows, 25);
    assert_eq!(
        room.search.as_ref().unwrap().corrected,
        "Including results for “accommodation”"
    );
}
