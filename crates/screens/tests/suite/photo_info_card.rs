//! The details of a photo: Place and Albums and the tags share one card, and the caption is a
//! compact field, both said by Rust so the two shells draw them alike.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{call, command, last, phone, rendered, send, stage_bytes, tap};

pub(super) const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn open_viewer(handle: &Handle, photo: &str) -> wire::RoomShown {
    let open = |key: &str, root: bool| {
        call(
            handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: key.to_owned(),
                tab: "home".to_owned(),
                root,
                platform: "ios".to_owned(),
                ..Default::default()
            }),
        )
        .shown
        .into_iter()
        .last()
        .expect("a room")
    };
    open("photos", true);
    open(&format!("photos/photo/{photo}"), false)
}

fn photo_with(handle: &Handle, place: Option<&str>) -> String {
    let staged = stage_bytes(handle, "image/png", TINY_PNG);
    let mut input = json!({
        "blob": staged.content_hash,
        "size": staged.byte_size,
        "media_type": "image/png",
        "title": "Morning walk",
    });
    if let Some(place) = place {
        input["place_id"] = json!(place);
        input["lat"] = json!(12.9763);
        input["lon"] = json!(77.5929);
    }
    command(handle, "photo.add", input, "photo")["id"]
        .as_str()
        .expect("a photo")
        .to_owned()
}

#[test]
fn place_albums_and_tags_are_one_card_with_the_place_links_inside() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "info-card");
    let place = command(
        &handle,
        "place.add",
        json!({ "title": "Cubbon Park", "lat": 12.9763, "lon": 77.5929 }),
        "place",
    )["id"]
        .as_str()
        .expect("a place")
        .to_owned();
    let photo = photo_with(&handle, Some(&place));
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Walks" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    command(
        &handle,
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": photo }),
        "in-album",
    );
    command(
        &handle,
        "tag.add",
        json!({ "ids": [photo], "label": "park" }),
        "tagged",
    );

    let viewer = open_viewer(&handle, &photo);
    let opened = last(send(&handle, &viewer, tap("viewer/verb/info")));
    let text = rendered(&opened);
    assert!(
        text.contains(r#"label="Place" value="Cubbon Park""#),
        "{text}"
    );
    for link in ["Change", "Remove", "Copy exact location"] {
        assert!(
            text.contains(&format!(r#"link "{link}""#)),
            "{link}: {text}"
        );
    }
    assert!(text.contains(r#"label="Albums" value="Walks""#), "{text}");
    assert!(text.contains("#park"), "{text}");
    assert!(!text.contains("row #fact/place"), "{text}");
    assert!(text.contains("compact"), "the caption is compact: {text}");
}

#[test]
fn a_photo_with_no_place_or_album_draws_only_its_tags_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "info-card-bare");
    let photo = photo_with(&handle, None);
    let viewer = open_viewer(&handle, &photo);
    let opened = last(send(&handle, &viewer, tap("viewer/verb/info")));
    let text = rendered(&opened);
    assert!(!text.contains(r#"label="Place""#), "{text}");
    assert!(!text.contains(r#"label="Albums""#), "{text}");
    assert!(text.contains("Add a tag"), "{text}");
}

#[test]
fn the_card_is_not_read_while_the_details_are_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "info-card-closed");
    let photo = photo_with(&handle, None);
    let closed = open_viewer(&handle, &photo);
    let text = rendered(&closed);
    assert!(!text.contains("Add a tag"), "{text}");
}

pub(super) fn attach(
    handle: &Handle,
    shown: &wire::RoomShown,
    pick: &str,
    name: &str,
    media_type: &str,
    bytes: &[u8],
) -> wire::RoomResponse {
    let asked = send(handle, shown, tap(pick));
    let effect = asked.effects.last().expect("a picker").effect_id;
    send(
        handle,
        shown,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: name.to_owned(),
                        media_type: media_type.to_owned(),
                        size: bytes.len() as u64,
                        stage_handle: Some(stage_bytes(handle, media_type, bytes)),
                        ..Default::default()
                    }],
                },
            )),
        }),
    )
}

#[test]
fn importing_a_saved_photo_reports_its_location_even_when_it_is_in_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "duplicate-photo");
    let photo = photo_with(&handle, None);
    let repeat = || {
        let library = super::promise_support::open(&handle, "photos");
        let result = attach(
            &handle,
            &library,
            "add/picture",
            "Amber.png",
            "image/png",
            TINY_PNG,
        );
        result
            .shown
            .iter()
            .filter_map(|shown| Some(shown.room.as_ref()?.status_line.as_ref()?.sentence.as_str()))
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(repeat(), "This photo is already in Photos.");
    command(&handle, "entity.trash", json!({"id":photo}), "trash");
    assert_eq!(
        repeat(),
        "This photo is in Trash. Restore it from Trash to keep it."
    );
}

#[test]
fn a_photo_and_a_document_take_picked_files_and_say_why_one_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "info-card-attach");
    let photo = photo_with(&handle, None);
    let viewer = open_viewer(&handle, &photo);
    let info = last(send(&handle, &viewer, tap("viewer/verb/info")));
    let held = |item: &str| {
        super::promise_support::read(
            &handle,
            &centraid_domain::apps::entity::ATTACHMENTS,
            &centraid_domain::read::Args::new().text("id", item),
        )
        .into_iter()
        .map(|row| row.title)
        .collect::<Vec<_>>()
    };

    let answered = attach(
        &handle,
        &info,
        "attach/add/file",
        "ticket.pdf",
        "application/pdf",
        b"%PDF-1.4 ticket",
    );
    assert!(rendered(&last(answered)).contains("ticket.pdf"));
    assert_eq!(held(&photo), ["ticket.pdf"]);

    let document = super::promise_support::read(
        &handle,
        &centraid_domain::apps::entity::ATTACHMENTS,
        &centraid_domain::read::Args::new().text("id", &photo),
    )
    .remove(0)
    .id;
    let page = super::promise_support::push(&handle, &format!("docs/doc/{document}"));
    attach(
        &handle,
        &page,
        "attach/add/photo",
        "walk.png",
        "image/png",
        TINY_PNG,
    );
    assert_eq!(held(&document), ["Morning walk"]);

    command(
        &handle,
        "entity.trash",
        json!({ "ids": [photo] }),
        "trash-photo",
    );
    let refused = attach(
        &handle,
        &page,
        "attach/add/photo",
        "walk.png",
        "image/png",
        TINY_PNG,
    );
    assert!(rendered(&last(refused)).contains("This photo is in the trash."));
}

#[test]
fn a_photo_is_filed_and_titled_by_the_day_it_was_where_it_was_taken() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-local-day");
    let staged = stage_bytes(&handle, "image/png", TINY_PNG);
    let photo = command(
        &handle,
        "photo.add",
        json!({
            "blob": staged.content_hash,
            "size": staged.byte_size,
            "media_type": "image/png",
            "taken_at": "2026-10-31T20:00:00.000Z",
            "offset_min": 330,
        }),
        "photo",
    )["id"]
        .as_str()
        .expect("a photo")
        .to_owned();
    let viewer = rendered(&open_viewer(&handle, &photo));
    assert!(viewer.contains("Sunday 1 November"), "{viewer}");
    let library = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "photos".to_owned(),
            tab: "home".to_owned(),
            root: true,
            platform: "ios".to_owned(),
            ..Default::default()
        }),
    );
    let library = rendered(library.shown.last().expect("the library"));
    assert!(
        library.contains("November 2026") && !library.contains("October 2026"),
        "{library}"
    );
}
