use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::health as health_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, open, phone, read, send, tap};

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
            "Afternoon run\n\nThu 26 November 2026\nDistance: 5.3 km\nTime: 34:00",
            "Afternoon yoga\n\nWed 25 November 2026\nTime: 20:00",
        ]
    );
}
