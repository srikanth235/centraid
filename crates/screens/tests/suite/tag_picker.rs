//! The one tag picker (`organize/{ids}`): a search field, the existing tags with a check mark where
//! the item wears them, and `Create “…”` last when nothing matches the typed words (case, accents
//! and spaces ignored).

use serde_json::json;

use super::promise_support::{command, last, open, phone, rendered, send, tap, text_change};

#[test]
fn typing_filters_the_tags_and_offers_create_only_when_no_tag_is_the_word() {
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

    let shown = open(&handle, &format!("organize/{note}"));
    let text = rendered(&shown);
    assert!(text.contains("Café") && text.contains("work"), "{text}");
    assert!(!text.contains("Create “"), "{text}");
    assert!(!text.contains("organize/tag/new"), "{text}");

    let field = "#field/tag-search";
    assert!(text.contains(field), "{text}");
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-search", 1, "  CAFE "),
    ));
    let text = rendered(&shown);
    assert!(text.contains("Café") && !text.contains("work"), "{text}");
    assert!(
        !text.contains("Create “"),
        "one tag, however it is spelt: {text}"
    );

    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-search", 2, "Road trip"),
    ));
    let text = rendered(&shown);
    assert!(text.contains("Create “Road trip”"), "{text}");
    let create = "organize/tag/create";
    let shown = last(send(&handle, &shown, tap(create)));
    let _ = rendered(&shown);
    let tags = super::promise_support::read(
        &handle,
        &centraid_domain::apps::notes::NOTE_TAGS,
        &centraid_domain::read::Args::new().text("id", &note),
    );
    let titles: Vec<String> = tags.into_iter().map(|tag| tag.title).collect();
    assert!(titles.contains(&"Road trip".to_owned()), "{titles:?}");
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
    let shown = last(send(&handle, &shown, tap("suggest-tag/Café")));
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
