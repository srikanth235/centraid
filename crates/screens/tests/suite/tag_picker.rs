//! The inline tag field: the add chip opens it in the item's own row, existing tags are suggested,
//! Return or a pick adds and keeps it open, and `#` in a note's text suggests the same tags.

use serde_json::json;

use super::promise_support::{command, last, open, phone, rendered, send, tap, text_change};

#[test]
fn the_add_chip_opens_an_inline_field_whose_return_and_picks_tag_the_note_and_keep_it_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-picker");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Trip", "body": "Packing\n\n#Café", "format": "plain" }),
        "note",
    )["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    command(
        &handle,
        "note.create",
        json!({ "title": "Other", "body": "#work", "format": "plain" }),
        "other",
    );

    let shown = open(&handle, &format!("notes/note/{note}"));
    let text = rendered(&shown);
    assert!(text.contains("Café"), "{text}");
    assert!(
        !text.contains("#field/tag-field"),
        "closed until asked: {text}"
    );
    let shown = last(send(&handle, &shown, tap("tag-field/open")));
    let text = rendered(&shown);
    assert!(text.contains("#field/tag-field"), "{text}");
    assert!(
        text.contains("candidate \"work\"") && !text.contains("candidate \"Café\""),
        "existing tags are suggested, worn ones are not: {text}"
    );
    assert!(!text.contains("Create “"), "{text}");

    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-field", 1, "  Road trip "),
    ));
    let text = rendered(&shown);
    assert!(text.contains("Create “Road trip”"), "{text}");
    let shown = last(send(&handle, &shown, tap("tag-field/return")));
    let text = rendered(&shown);
    assert!(text.contains("#field/tag-field"), "stays open: {text}");
    assert!(
        text.contains("#field/tag-field  rev=2") && !text.contains("Road trip\"\n"),
        "the field is emptied for the next tag: {text}"
    );
    assert!(
        text.contains("Road-trip") || text.contains("Road trip"),
        "{text}"
    );

    let shown = last(send(&handle, &shown, tap("tag-field:add:work")));
    let _ = rendered(&shown);
    let body = super::promise_support::read(
        &handle,
        &centraid_domain::apps::notes::BY_ID,
        &centraid_domain::read::Args::new().text("id", &note),
    )
    .remove(0)
    .body;
    assert!(
        body.contains("#Road-trip") && body.contains("#work") && body.contains("#Café"),
        "{body}"
    );

    let shown = open(&handle, &format!("organize/{note}"));
    let text = rendered(&shown);
    assert!(text.contains("#field/tag-field"), "{text}");
    assert!(
        !text.contains("organize/tag/"),
        "no separate picker rows: {text}"
    );
}

fn trigger(trigger: &str, query: &str) -> centraid_api_proto::core_v1::room_event::Kind {
    centraid_api_proto::core_v1::room_event::Kind::Canvas(
        centraid_api_proto::core_v1::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(
                centraid_api_proto::core_v1::room_canvas_event::Kind::NoteTrigger(
                    centraid_api_proto::core_v1::RoomNoteTriggered {
                        trigger: trigger.to_owned(),
                        query: query.to_owned(),
                    },
                ),
            ),
        },
    )
}

#[test]
fn typing_a_hash_in_a_note_suggests_tags_and_a_pick_writes_the_hash_tag() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "hash-suggest");
    command(
        &handle,
        "note.create",
        json!({ "title": "Other", "body": "#Café #work", "format": "plain" }),
        "other",
    );
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Trip", "body": "Packing #ca", "format": "plain" }),
        "note",
    )["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    let shown = open(&handle, &format!("notes/note/{note}"));
    let shown = last(send(&handle, &shown, trigger("#", "cafe")));
    let text = rendered(&shown);
    assert!(text.contains("\"Café\""), "{text}");
    assert!(!text.contains("Create “"), "{text}");

    let shown = last(send(&handle, &shown, trigger("#", "ca f")));
    let text = rendered(&shown);
    assert!(text.contains("Create “ca f”"), "{text}");

    let shown = last(send(&handle, &shown, trigger("#", "ca")));
    let shown = last(send(&handle, &shown, tap("suggest-tag:Café")));
    let _ = rendered(&shown);
    let body = super::promise_support::read(
        &handle,
        &centraid_domain::apps::notes::BY_ID,
        &centraid_domain::read::Args::new().text("id", &note),
    )
    .remove(0)
    .body;
    assert_eq!(body, "Packing #Café ", "{body}");
}
