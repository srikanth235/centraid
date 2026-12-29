//! Every row under "Linked" and "Around this" opens the item it names.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_vault::model::Kind;
use serde_json::{Value, json};

use super::promise_support::{command, last, open, phone, push, rendered, send, stage_bytes, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const DAY: &str = "2026-11-26";

fn made(handle: &Handle, name: &str, input: Value) -> String {
    let key = format!("{name}-{input}");
    let made = command(handle, name, input, &key);
    ["id", "item_id"]
        .iter()
        .find_map(|name| made[name].as_str())
        .expect("an id")
        .to_owned()
}

/// One item of every kind a link may end at, all dated on one day where the kind has a date.
fn one_of_each(handle: &Handle) -> Vec<(Kind, String, &'static str)> {
    let make = |name: &str, input: Value| made(handle, name, input);
    let person = make("person.add", json!({ "title": "Ada Lindell" }));
    let account = make(
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "EUR" }),
    );
    let staged = stage_bytes(handle, "image/png", TINY_PNG);
    vec![
        (
            Kind::Touch,
            make(
                "touch.log",
                json!({ "people": [person], "kind": "call", "starts": format!("{DAY}T09:00:00.000Z") }),
            ),
            "Ada Lindell",
        ),
        (Kind::Person, person, "Ada Lindell"),
        (
            Kind::Txn,
            make(
                "txn.add",
                json!({ "account_id": account, "posted_on": DAY, "amount_minor": -1250, "title": "Espresso" }),
            ),
            "Espresso",
        ),
        (Kind::Account, account, "Everyday"),
        (
            Kind::Place,
            make(
                "place.add",
                json!({ "title": "Cubbon Park", "lat": 12.9, "lon": 77.5 }),
            ),
            "Cubbon Park",
        ),
        (
            Kind::Event,
            make(
                "event.propose",
                json!({ "title": "Dinner", "starts": format!("{DAY}T19:00"), "ends": format!("{DAY}T20:00"), "timing": "floating" }),
            ),
            "Dinner",
        ),
        (
            Kind::Task,
            make(
                "task.add",
                json!({ "title": "Pay rent", "due": DAY, "scheduled_on": DAY }),
            ),
            "Pay rent",
        ),
        (
            Kind::Workout,
            make(
                "workout.log",
                json!({ "type": "run", "title": "Long run", "starts": format!("{DAY}T07:00:00.000Z") }),
            ),
            "Long run",
        ),
        (
            Kind::Note,
            make(
                "note.create",
                json!({ "title": "Packing", "body": "Boots" }),
            ),
            "Packing",
        ),
        (
            Kind::Document,
            make("document.create_text", json!({ "title": "Lease" })),
            "Lease",
        ),
        (
            Kind::Photo,
            make(
                "photo.add",
                json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png",
                        "title": "Morning walk", "taken_at": format!("{DAY}T08:00:00.000Z") }),
            ),
            "Morning walk",
        ),
        (
            Kind::LockerItem,
            make(
                "locker.add_item",
                json!({ "item_id": "018f0000-0000-7000-8000-000000000001", "title": "Router", "type": "login" }),
            ),
            "Router",
        ),
    ]
}

#[test]
fn every_linked_row_opens_the_item_it_names() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "linked-rows");
    let items = one_of_each(&handle);
    for kind in Kind::ALL.into_iter().filter(|kind| kind.is_link_end()) {
        assert!(
            items.iter().any(|(made, ..)| *made == kind),
            "{} may be linked and is not tried here",
            kind.as_str()
        );
    }
    let hub = made(
        &handle,
        "event.propose",
        json!({
            "title": "Hub", "starts": format!("{DAY}T12:00"), "ends": format!("{DAY}T13:00"), "timing": "floating"
        }),
    );
    for (kind, id, title) in &items {
        command(
            &handle,
            "link.add",
            json!({ "a": hub, "b": id }),
            &format!("link-{}-{id}", kind.as_str()),
        );
        let page = open(&handle, &format!("calendar/event/{hub}"));
        if *kind == Kind::LockerItem {
            assert!(
                !rendered(&page).contains(&format!("linked/{id}")),
                "a Locker item shows its links on its own page only"
            );
            continue;
        }
        let opened = last(send(&handle, &page, tap(&format!("linked/{id}"))));
        let room = opened.room.as_ref().expect("a room");
        let drawn = rendered(&opened);
        assert_ne!(room.key, "home", "{}", kind.as_str());
        assert!(drawn.contains(title), "{}: {drawn}", kind.as_str());
    }
}

#[test]
fn every_row_around_a_day_opens_its_own_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-rows");
    let items = one_of_each(&handle);
    let hub = made(
        &handle,
        "event.propose",
        json!({
            "title": "Hub", "starts": format!("{DAY}T12:00"), "ends": format!("{DAY}T13:00"), "timing": "floating"
        }),
    );
    let mut tried = 0;
    let page = open(&handle, &format!("calendar/event/{hub}"));
    let mut page = last(send(&handle, &page, tap("around:all")));
    assert!(!rendered(&page).contains("Router"), "{}", rendered(&page));
    for (kind, id, title) in &items {
        if !rendered(&page).contains(&format!("#around/{id} ")) {
            continue;
        }
        let opened = last(send(&handle, &page, tap(&format!("around/{id}"))));
        let drawn = rendered(&opened);
        assert_ne!(opened.room.as_ref().expect("a room").key, "home");
        assert!(drawn.contains(title), "{}: {drawn}", kind.as_str());
        page = last(send(&handle, &opened, tap("back")));
        tried += 1;
    }
    assert!(tried >= 5, "{tried}: {}", rendered(&page));
}

#[test]
fn a_mention_opens_the_item_whose_words_hold_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "mention-rows");
    let ada = made(&handle, "person.add", json!({ "title": "Ada Lindell" }));
    let words = "[[Ada Lindell]]";
    let dinner = made(
        &handle,
        "event.propose",
        json!({ "title": "Dinner", "starts": format!("{DAY}T19:00"), "ends": format!("{DAY}T20:00"),
                "timing": "floating", "description": words }),
    );
    let rent = made(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "description": words }),
    );
    let touch = made(
        &handle,
        "touch.log",
        json!({ "people": [ada], "kind": "call", "notes": words }),
    );
    for (id, key) in [
        (&dinner, format!("calendar/event/{dinner}")),
        (&rent, format!("reminders/task/{rent}")),
        (&touch, format!("people/touch/{touch}")),
    ] {
        let page = push(&handle, &format!("person/{ada}"));
        let opened = last(send(&handle, &page, tap(&format!("backlink/{id}"))));
        assert_eq!(
            opened.room.as_ref().expect("a room").key,
            key,
            "{}",
            rendered(&page)
        );
    }
}

#[test]
fn a_persons_attached_files_open_their_own_document_or_photo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-media");
    let person = made(&handle, "person.add", json!({"title":"Ada"}));
    for (command, media, title, target) in [
        ("document.add", "audio/wav", "Meeting.wav", "docs/doc"),
        ("photo.add", "video/mp4", "Walk.mp4", "photos/photo"),
    ] {
        let staged = stage_bytes(&handle, media, title.as_bytes());
        let mut fields = json!({
            "home":person, "title":title, "media_type":media,
            "blob":staged.content_hash, "size":staged.byte_size,
        });
        if command == "photo.add" {
            fields["form"] = json!("video");
        }
        let id = made(&handle, command, fields);
        let contact = open(&handle, &format!("person/{person}"));
        let selector = format!("att/{id}");
        assert!(rendered(&contact).contains(&selector));
        let detail = last(send(&handle, &contact, tap(&selector)));
        assert_eq!(
            detail.room.as_ref().expect("attachment detail").key,
            format!("{target}/{id}")
        );
    }
}

#[test]
fn docs_linked_files_and_both_note_rows_preview_the_saved_media() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "media-files");
    let note = made(
        &handle,
        "note.create",
        json!({"title":"Walk","body":"Morning"}),
    );
    let event = made(
        &handle,
        "event.propose",
        json!({
            "title":"Meet", "starts":format!("{DAY}T12:00"), "ends":format!("{DAY}T13:00"),
            "timing":"floating",
        }),
    );
    for (name, media) in [("Meeting.wav", "audio/wav"), ("Walk.mp4", "video/mp4")] {
        let bytes = name.as_bytes();
        let staged = stage_bytes(&handle, media, bytes);
        let doc = made(
            &handle,
            "document.add",
            json!({"title":name,"media_type":media,"blob":staged.content_hash,"size":staged.byte_size}),
        );
        command(
            &handle,
            "link.add",
            json!({"a":event,"b":doc}),
            &format!("link-{doc}"),
        );
        let added = command(
            &handle,
            "note.asset_add",
            json!({"id":note,"name":name,"media_type":media,"blob":staged.content_hash}),
            name,
        );
        let asset = added["asset_id"].as_str().expect("asset");
        let check = |page: wire::RoomShown, selector: &str| {
            let reply = send(&handle, &page, tap(selector));
            let [effect] = reply.effects.as_slice() else {
                panic!("one effect for {selector}")
            };
            let Some(wire::shell_effect::Kind::PreviewFile(preview)) = &effect.kind else {
                panic!("a preview for {selector}")
            };
            assert_eq!(preview.name, name);
            assert!(!preview.play_on_open);
            assert_eq!(preview.media_type, media);
            assert_eq!(
                preview.kind(),
                if media == "audio/wav" {
                    wire::ShellPreviewKind::Audio
                } else {
                    wire::ShellPreviewKind::Video
                }
            );
            assert_eq!(std::fs::read(&preview.path).expect("local bytes"), bytes);
        };
        check(open(&handle, &format!("docs/doc/{doc}")), "doc/open");
        let page = open(&handle, &format!("calendar/event/{event}"));
        check(
            last(send(&handle, &page, tap(&format!("linked/{doc}")))),
            "doc/open",
        );
        check(
            open(&handle, &format!("notes/note/{note}")),
            &format!("asset/{asset}"),
        );
        check(
            open(&handle, &format!("notes/note/{note}/attachments")),
            &format!("att/{asset}"),
        );
    }
}

#[test]
fn an_events_media_opens_alone_while_the_file_and_its_owner_are_visible() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "event-playback");
    let event = made(
        &handle,
        "event.propose",
        json!({
            "title":"Meet", "starts":format!("{DAY}T12:00"), "ends":format!("{DAY}T13:00"),
            "timing":"floating",
        }),
    );
    let media = "video/mp4";
    let bytes = b"a short clip";
    let staged = stage_bytes(&handle, media, bytes);
    let id = made(
        &handle,
        "photo.add",
        json!({
            "title":"Walk", "home":event, "form":"video","media_type":media,
            "blob":staged.content_hash, "size":staged.byte_size,
        }),
    );
    assert!(!rendered(&open(&handle, "photos")).contains(&id));
    let route = format!("calendar/event/{event}");
    let page = open(&handle, &route);
    let selector = format!("att/{id}");
    assert!(
        rendered(&page)
            .lines()
            .any(|line| line.contains(&selector) && line.contains("Video"))
    );
    let opened = last(send(&handle, &page, tap(&selector)));
    let room = opened.room.as_ref().expect("opened attachment");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("ready")
    };
    let viewer = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => grid.viewer.as_ref(),
            _ => None,
        })
        .expect("video viewer");
    assert_eq!(viewer.count, 1);
    assert!(
        viewer.strip.is_empty() && viewer.previous_ref.is_empty() && viewer.next_ref.is_empty()
    );
    assert!(viewer.toolbar.is_empty() && viewer.menu.is_none() && viewer.info.is_none());
    let current = viewer.current.as_ref().expect("attached clip");
    assert_eq!(current.kind, wire::RoomMediaKind::Video as i32);
    let reference = &current.thumb.as_ref().expect("media reference").r#ref;
    assert_eq!(reference, &id);
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs: vec![wire::ContentRef {
                    content_id: reference.clone(),
                    owner_type: "photo".to_owned(),
                    owner_id: reference.clone(),
                    ..Default::default()
                }],
            })),
        })
        .expect("resolve original");
    let Some(wire::response::Kind::ContentUrls(urls)) = response.kind else {
        panic!("lookup")
    };
    let [url] = urls.urls.as_slice() else {
        panic!("one original")
    };
    assert!(url.embeddable);
    assert_eq!(url.media_type, media);
    assert_eq!(
        std::fs::read(url.path.as_ref().expect("vault path")).unwrap(),
        bytes
    );
    let back = last(send(&handle, &opened, tap(&viewer.close_selector_id)));
    assert_eq!(back.room.as_ref().expect("back").key, route);

    let unavailable = || {
        let page = open(&handle, &format!("photos/photo/{id}"));
        assert!(rendered(&page).contains("This photo isn’t here."));
    };
    let toggle = || {
        let list = open(&handle, "calendar/calendars");
        send(&handle, &list, tap("section/calendars/all"));
    };
    toggle();
    unavailable();
    toggle();
    command(&handle, "entity.trash", json!({"ids":[id]}), "trash-file");
    unavailable();
    command(&handle, "entity.restore", json!({"id":id}), "restore-file");
    assert!(rendered(&open(&handle, &format!("photos/photo/{id}"))).contains("Walk"));
    command(
        &handle,
        "entity.trash",
        json!({"ids":[event]}),
        "trash-owner",
    );
    unavailable();
}
