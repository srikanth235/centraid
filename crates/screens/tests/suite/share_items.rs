use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::health as health_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, open, phone, read, send, stage_bytes, tap};

fn shared(response: &wire::RoomResponse) -> wire::ShellShare {
    response
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::Share(share)) => Some(share.clone()),
            _ => None,
        })
        .expect("the share sheet is asked for")
}

#[test]
fn a_person_is_shared_as_a_contact_card_without_the_notes_about_them() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "share-person");
    let ada = command(
        &handle,
        "person.add",
        json!({ "title": "Ada Lovelace", "notes": "Owes me a book" }),
        "ada",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let page = open(&handle, &format!("person/{ada}"));
    let share = shared(&send(&handle, &page, tap("menu/share")));
    let item = &share.items[0];
    assert_eq!(
        (item.name.as_str(), item.media_type.as_str()),
        ("Ada Lovelace.vcf", "text/vcard")
    );
    let card = std::fs::read_to_string(&item.path).expect("the staged card");
    assert!(card.contains("FN:Ada Lovelace"), "{card}");
    assert!(!card.contains("Owes me a book"), "{card}");
    assert!(item.text.is_empty());
}

#[test]
fn a_workout_is_shared_as_its_name_its_date_and_the_figures_it_has() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "share-workout");
    command(
        &handle,
        "follow.health",
        json!({
            "origin": {"ref": "store:seed", "label": "Health"},
            "records": [
                {"external_id": "store:run", "fields": {
                    "kind": "run",
                    "starts": "2026-11-26T14:00:00.000Z",
                    "ends": "2026-11-26T14:34:00.000Z",
                    "moving_s": 2040,
                    "distance_m": 5300.0,
                }},
                {"external_id": "store:yoga", "fields": {
                    "kind": "yoga",
                    "starts": "2026-11-25T14:00:00.000Z",
                    "moving_s": 1200,
                }},
            ],
        }),
        "follow-workouts",
    );
    let texts: Vec<String> = read(&handle, &health_reads::WORKOUTS, &Args::new())
        .iter()
        .map(|workout| {
            let page = open(&handle, &format!("health/workout/{}", workout.id));
            shared(&send(&handle, &page, tap("menu/share"))).items[0]
                .text
                .clone()
        })
        .collect();
    assert_eq!(
        texts,
        [
            "Afternoon run\n\n26 Nov 2026\nDistance: 5.3 km\nTime: 34:00",
            "Afternoon yoga\n\n25 Nov 2026\nTime: 20:00",
        ]
    );
}

#[test]
fn sharing_a_doc_after_cancel_sends_the_original_file_instead_of_the_indexed_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "share-doc");
    let original = b"%PDF-1.4\n%\xff\x00\x10\n%%EOF\n";
    let staged = stage_bytes(&handle, "application/pdf", original);
    let doc = command(
        &handle,
        "document.add",
        json!({
            "title": "Renamed",
            "original_name": "Page052.pdf",
            "media_type": "application/pdf",
            "size": staged.byte_size,
            "blob": staged.content_hash,
            "extracted_text": "Private OCR text"
        }),
        "doc",
    );
    let id = doc["id"].as_str().expect("document id");
    let page = open(&handle, &format!("docs/doc/{id}"));
    let check = |response: &wire::RoomResponse| {
        let share = shared(response);
        assert_eq!(share.subject, "Renamed");
        assert_eq!(share.items.len(), 1);
        let item = &share.items[0];
        assert_eq!(item.media_type, "application/pdf");
        assert_eq!(item.name, "Page052.pdf");
        assert!(item.text.is_empty() && item.os_ref.is_empty());
        assert_eq!(std::fs::read(&item.path).expect("read the PDF"), original);
    };
    let first = send(&handle, &page, tap("bar/share"));
    check(&first);
    send(
        &handle,
        &page,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: first.effects[0].effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                wire::ShellFailed {
                    cancelled: true,
                    ..Default::default()
                },
            )),
        }),
    );
    for selector in ["bar/share", "header/menu/share"] {
        check(&send(&handle, &page, tap(selector)));
    }
    let docs = open(&handle, "docs");
    let row = format!("doc/{id}/menu/share");
    let request = send(&handle, &docs, tap(&row));
    check(&request);

    let path = std::path::PathBuf::from(&shared(&request).items[0].path);
    assert!(path.starts_with(dir.path()));
    std::fs::remove_file(path).expect("simulate an unavailable original");
    let missing = send(&handle, &docs, tap(&row));
    assert!(
        missing
            .effects
            .iter()
            .all(|effect| !matches!(effect.kind, Some(wire::shell_effect::Kind::Share(_))))
    );
}

#[test]
fn a_doc_written_here_shares_the_exact_text_as_a_plain_text_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "share-written-doc");
    let text = "Café\n\n£20.00\n";
    let doc = command(
        &handle,
        "document.create_text",
        json!({"title": "Budget", "body_text": text}),
        "written",
    );
    let id = doc["id"].as_str().expect("document id");
    let page = open(&handle, &format!("docs/doc/{id}"));
    let share = shared(&send(&handle, &page, tap("bar/share")));
    assert_eq!(share.items.len(), 1);
    let item = &share.items[0];
    assert_eq!(item.name, "Budget.txt");
    assert_eq!(item.media_type, "text/plain");
    assert!(item.text.is_empty());
    assert_eq!(
        std::fs::read(&item.path).expect("shared file"),
        text.as_bytes()
    );
}
