//! The inline tag field: the add chip opens it in the item's own row, existing tags are suggested,
//! Return or a pick adds and keeps it open, and `#` in a note's text suggests the same tags.

use serde_json::json;

use super::promise_support::{command, last, open, phone, push, rendered, send, tap, text_change};

#[test]
fn the_add_chip_opens_an_inline_field_whose_return_keeps_it_open_and_a_pick_closes_it() {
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
        text.contains("candidate \"#work\"") && !text.contains("candidate \"#Café\""),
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
    let text = rendered(&shown);
    assert!(
        text.contains("Tag added") && !text.contains("candidate"),
        "a chosen tag closes the list: {text}"
    );
    assert!(!text.contains("#field/tag-field"), "{text}");
    let args = centraid_domain::read::Args::new().text("id", &note);
    let body = super::promise_support::read(&handle, &centraid_domain::apps::notes::BY_ID, &args)
        .remove(0)
        .body;
    let worn: Vec<String> =
        super::promise_support::read(&handle, &centraid_domain::apps::notes::NOTE_TAGS, &args)
            .into_iter()
            .map(|tag| tag.title)
            .collect();
    assert_eq!(worn, ["Road trip", "work", "Café"]);
    assert_eq!(
        body, "Packing\n\n#Café",
        "a tag added by hand is a chip and never a word in the note"
    );

    let shown = open(&handle, &format!("organize/{note}"));
    let text = rendered(&shown);
    assert!(text.contains("#field/tag-field"), "{text}");
    assert!(
        !text.contains("organize/tag/"),
        "no separate picker rows: {text}"
    );
}

#[test]
fn a_typed_tag_is_kept_by_done_and_by_leaving_the_field_and_a_worn_or_empty_word_adds_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-kept");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Trip", "body": "Packing", "format": "plain" }),
        "note",
    )["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    let worn = || {
        super::promise_support::read(
            &handle,
            &centraid_domain::apps::notes::NOTE_TAGS,
            &centraid_domain::read::Args::new().text("id", &note),
        )
        .into_iter()
        .map(|tag| tag.title)
        .collect::<Vec<_>>()
    };
    let sheet = |typed: &str| {
        open(&handle, &format!("notes/note/{note}"));
        let shown = push(&handle, &format!("organize/{note}"));
        let shown = last(send(
            &handle,
            &shown,
            text_change("field/tag-field", 1, typed),
        ));
        rendered(&last(send(&handle, &shown, tap("form/save"))))
    };

    assert!(sheet("family").contains("Tagged 1 note"));
    assert_eq!(worn(), ["family"]);
    assert!(!sheet("Family").contains("Tagged"));
    assert!(!sheet("  ").contains("Tagged"));
    assert!(!sheet(" #  ＃ # ").contains("Tagged"));
    assert!(!sheet(" # #FAMILY ").contains("Tagged"));
    assert_eq!(worn(), ["family"]);

    let shown = open(&handle, &format!("notes/note/{note}"));
    let shown = last(send(&handle, &shown, tap("tag-field/open")));
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-field", 1, "travel"),
    ));
    let text = rendered(&last(send(&handle, &shown, tap("tag-field/close"))));
    assert!(!text.contains("#field/tag-field"), "{text}");
    assert_eq!(worn(), ["family", "travel"]);
    assert!(sheet("﹟C#").contains("Tagged 1 note"));
    assert!(worn().iter().any(|name| name == "C#"));
}

#[test]
fn a_hash_typed_in_the_tag_field_finds_the_tag_and_never_makes_a_second_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-hash");
    command(
        &handle,
        "note.create",
        json!({ "title": "Other", "body": "#travel", "format": "plain" }),
        "other",
    );
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Trip", "body": "Packing", "format": "plain" }),
        "note",
    )["id"]
        .as_str()
        .expect("a note")
        .to_owned();
    let shown = open(&handle, &format!("notes/note/{note}"));
    let shown = last(send(&handle, &shown, tap("tag-field/open")));
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-field", 1, "#tr"),
    ));
    let text = rendered(&shown);
    assert!(text.contains("candidate \"#travel\""), "{text}");
    assert!(text.contains("Create “tr”"), "{text}");
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-field", 2, "  # #Tr"),
    ));
    let text = rendered(&shown);
    assert!(text.contains("candidate \"#travel\""), "{text}");
    assert!(text.contains("Create “Tr”"), "{text}");
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-field", 3, "＃TRAVEL "),
    ));
    let text = rendered(&shown);
    assert!(text.contains("candidate \"#travel\""), "{text}");
    assert!(!text.contains("Create “"), "{text}");
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/tag-field", 4, "#travel"),
    ));
    let text = rendered(&shown);
    assert!(text.contains("candidate \"#travel\""), "{text}");
    assert!(!text.contains("Create “"), "{text}");
    send(&handle, &shown, tap("tag-field/return"));
    let titles: Vec<String> = tag_ids(&handle)
        .into_iter()
        .map(|(_, title)| title)
        .collect();
    assert_eq!(titles, ["travel"]);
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
    assert!(text.contains("\"#Café\""), "{text}");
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

fn body_of(handle: &centraid_core::Handle, note: &str) -> String {
    super::promise_support::read(
        handle,
        &centraid_domain::apps::notes::BY_ID,
        &centraid_domain::read::Args::new().text("id", note),
    )
    .remove(0)
    .body
}

fn tag_ids(handle: &centraid_core::Handle) -> Vec<(String, String)> {
    super::promise_support::read(
        handle,
        &centraid_domain::apps::notes::TAGS,
        &centraid_domain::read::Args::new(),
    )
    .into_iter()
    .map(|tag| (tag.id, tag.title))
    .collect()
}

#[test]
fn a_chip_remove_and_a_tag_delete_act_at_once_and_one_undo_puts_each_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-undo");
    let make = |title: &str, body: &str| {
        command(
            &handle,
            "note.create",
            json!({ "title": title, "body": body, "format": "plain" }),
            title,
        )["id"]
            .as_str()
            .expect("a note")
            .to_owned()
    };
    let one = make("One", "trip #travel");
    let two = make("Two", "again #travel #work");

    let wears = |note: &str| {
        super::promise_support::read(
            &handle,
            &centraid_domain::apps::notes::NOTE_TAGS,
            &centraid_domain::read::Args::new().text("id", note),
        )
        .len()
    };
    assert_eq!(wears(&one), 1, "created");
    let shown = open(&handle, &format!("notes/note/{one}"));
    let text = rendered(&shown);
    let remove = text
        .lines()
        .find_map(|line| {
            line.split_whitespace()
                .find(|word| word.contains("/remove"))
        })
        .expect("a chip remove")
        .trim_start_matches(['x', '#'])
        .to_owned();
    let shown = last(send(&handle, &shown, tap(&remove)));
    let text = rendered(&shown);
    assert!(text.contains("status \"#travel removed\""), "{text}");
    assert!(!body_of(&handle, &one).contains("#travel"));
    assert_eq!(wears(&one), 0, "removed");
    let undo = text
        .lines()
        .find_map(|line| {
            line.split_whitespace()
                .find(|word| word.starts_with("#undo") || word.contains("status/undo"))
        })
        .map(|word| word.trim_start_matches('#').to_owned());
    assert!(undo.is_some(), "an Undo on the status line: {text}");
    let _ = last(send(&handle, &shown, tap(&undo.expect("undo"))));
    assert!(
        body_of(&handle, &one).contains("#travel"),
        "{}",
        body_of(&handle, &one)
    );

    let tags = tag_ids(&handle);
    let travel = tags
        .iter()
        .find(|(_, title)| title == "travel")
        .expect("travel")
        .0
        .clone();
    for note in [&one, &two] {
        let worn = super::promise_support::read(
            &handle,
            &centraid_domain::apps::notes::NOTE_TAGS,
            &centraid_domain::read::Args::new().text("id", note),
        );
        assert!(
            worn.iter().any(|tag| tag.title == "travel"),
            "{note}: {worn:?}"
        );
    }
    let shown = open(&handle, "notes/tags");
    let text = rendered(&shown);
    assert!(
        text.contains("2 items"),
        "each tag says how many wear it: {text}"
    );
    let shown = last(send(
        &handle,
        &shown,
        tap(&format!("tag/{travel}/menu/remove")),
    ));
    let text = rendered(&shown);
    assert!(text.contains("#travel removed"), "{text}");
    assert!(!body_of(&handle, &one).contains("#travel"));
    assert!(!body_of(&handle, &two).contains("#travel"));
    assert!(body_of(&handle, &two).contains("#work"));
    assert!(tag_ids(&handle).iter().all(|(_, title)| title != "travel"));
    let undo = text
        .lines()
        .find_map(|line| {
            line.split_whitespace()
                .find(|word| word.contains("status/undo"))
        })
        .map(|word| word.trim_start_matches('#').to_owned())
        .expect("an Undo on the status line");
    let _ = last(send(&handle, &shown, tap(&undo)));
    assert!(
        body_of(&handle, &one).contains("#travel"),
        "{}",
        body_of(&handle, &one)
    );
    assert!(body_of(&handle, &two).contains("#travel"));
    assert_eq!(wears(&one), 1);
    assert_eq!(wears(&two), 2);
    assert!(tag_ids(&handle).iter().any(|(_, title)| title == "travel"));
}

#[test]
fn undo_restores_a_tag_added_by_hand_even_when_the_note_also_says_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-undo-source");
    let make = |title: &str| {
        command(
            &handle,
            "note.create",
            json!({"title": title, "body": "Pack #travel", "format": "plain"}),
            title,
        )["id"]
            .as_str()
            .expect("a note")
            .to_owned()
    };
    let automatic = make("Automatic");
    let both = make("Both");
    let added = command(
        &handle,
        "tag.add",
        json!({"id": both, "label": "travel"}),
        "manual",
    );
    let tag = added["tag"].as_str().expect("tag");
    let page = open(&handle, &format!("notes/tag/{tag}"));
    let removed = last(send(&handle, &page, tap("header/menu/remove")));
    let text = rendered(&removed);
    let undo = text
        .split_whitespace()
        .find(|word| word.contains("status/undo"))
        .expect("Undo")
        .trim_start_matches('#');
    let _ = last(send(&handle, &removed, tap(undo)));
    for id in [&automatic, &both] {
        assert_eq!(body_of(&handle, id), "Pack #travel");
        command(&handle, "note.edit", json!({"id": id, "body": "Pack"}), id);
        let tags = super::promise_support::read(
            &handle,
            &centraid_domain::apps::notes::NOTE_TAGS,
            &centraid_domain::read::Args::new().text("id", id),
        );
        assert_eq!(tags.iter().any(|tag| tag.title == "travel"), id == &both);
    }
}

#[test]
fn renaming_a_tag_onto_an_existing_one_offers_the_merge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-merge");
    for (title, body) in [
        ("One", "a #trip"),
        ("Two", "b #travel"),
        ("Three", "c #travel"),
    ] {
        command(
            &handle,
            "note.create",
            json!({ "title": title, "body": body, "format": "plain" }),
            title,
        );
    }
    let trip = tag_ids(&handle)
        .into_iter()
        .find(|(_, title)| title == "trip")
        .expect("trip")
        .0;
    let shown = open(&handle, &format!("rename/{trip}"));
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/name", 1, "Travel"),
    ));
    assert!(
        rendered(&shown).contains("“travel” already exists."),
        "{}",
        rendered(&shown)
    );
    let shown = last(send(&handle, &shown, tap("name/exists")));
    let text = rendered(&shown);
    assert!(text.contains("\"Merge #trip into #travel?\""), "{text}");
    assert!(
        text.contains("#trip becomes #travel on 1 note. This can’t be undone."),
        "{text}"
    );
}

#[test]
fn bulk_tagging_is_a_sheet_whose_shared_tags_are_chips_and_a_partial_tag_adds_to_all() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-bulk");
    let make = |title: &str, body: &str| {
        command(
            &handle,
            "note.create",
            json!({ "title": title, "body": body, "format": "plain" }),
            title,
        )["id"]
            .as_str()
            .expect("a note")
            .to_owned()
    };
    let one = make("One", "a #both #only-one");
    let two = make("Two", "b #both");
    let _ = open(&handle, "notes");
    let shown = push(&handle, &format!("organize/{one},{two}"));
    let text = rendered(&shown);
    assert!(text.starts_with("room sheet"), "{text}");
    assert!(text.contains("Done"), "{text}");
    assert!(text.contains("#field/tag-field"), "{text}");
    assert!(text.contains("Tag 2 notes"), "{text}");
    assert!(
        !text.contains("Move to") && !text.contains("Top level"),
        "{text}"
    );
    let all = text
        .lines()
        .find(|line| line.contains("only-one\" key"))
        .expect("a partial chip");
    let selector = all
        .split_whitespace()
        .find(|word| word.starts_with("key#") && word.contains("/all"))
        .expect("its key")
        .trim_start_matches("key#")
        .trim_end_matches(',')
        .to_owned();
    let after = last(send(&handle, &shown, tap(&selector)));
    assert!(
        !rendered(&after).contains("status"),
        "no status inside the sheet"
    );
    assert_eq!(body_of(&handle, &two), "b #both");
    assert!(
        super::promise_support::read(
            &handle,
            &centraid_domain::apps::notes::NOTE_TAGS,
            &centraid_domain::read::Args::new().text("id", &two),
        )
        .iter()
        .any(|tag| tag.title == "only-one")
    );
    let closed = last(send(&handle, &after, tap("back")));
    assert!(
        rendered(&closed).contains("Tagged 2 notes") && rendered(&closed).contains("Undo"),
        "{}",
        rendered(&closed)
    );
}

fn typed(body: &str) -> centraid_api_proto::core_v1::room_event::Kind {
    centraid_api_proto::core_v1::room_event::Kind::Canvas(
        centraid_api_proto::core_v1::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(
                centraid_api_proto::core_v1::room_canvas_event::Kind::NoteEdit(
                    centraid_api_proto::core_v1::RoomNoteEdited {
                        title: String::new(),
                        body: body.to_owned(),
                        seq: body.len() as u64,
                        rev: 0,
                        caret: u32::try_from(body.encode_utf16().count()).expect("short"),
                    },
                ),
            ),
        },
    )
}

#[test]
fn a_hash_word_becomes_a_chip_only_once_it_is_finished() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "hash-finished");
    command(
        &handle,
        "note.create",
        json!({ "title": "Other", "body": "#travel", "format": "plain" }),
        "other",
    );
    let shown = open(&handle, "notes/new");
    let shown = last(send(&handle, &shown, typed("Trip #tr")));
    let text = rendered(&shown);
    assert!(!text.contains("\"#tr\""), "no chip while typing: {text}");
    let note = shown
        .room
        .as_ref()
        .expect("room")
        .key
        .trim_start_matches("notes/note/")
        .to_owned();
    let shown = last(send(&handle, &shown, trigger("#", "tr")));
    let text = rendered(&shown);
    assert!(text.contains("\"#travel\""), "{text}");
    assert!(
        text.contains("Create “tr”"),
        "the half-typed word is not an existing tag: {text}"
    );

    let shown = last(send(&handle, &shown, typed("Trip #tr ")));
    let text = rendered(&shown);
    assert!(
        text.contains("\"#tr\""),
        "a space finishes the word: {text}"
    );

    let shown = last(send(&handle, &shown, typed("Trip #tr #trip")));
    let text = rendered(&shown);
    assert!(!text.contains("\"#trip\""), "{text}");
    let left = last(send(&handle, &shown, tap("back")));
    let _ = rendered(&left);
    let worn = super::promise_support::read(
        &handle,
        &centraid_domain::apps::notes::NOTE_TAGS,
        &centraid_domain::read::Args::new().text("id", &note),
    );
    assert!(
        worn.iter().any(|tag| tag.title == "trip"),
        "leaving keeps it: {worn:?}"
    );
    let reopened = open(&handle, &format!("notes/note/{note}"));
    assert!(rendered(&reopened).contains("\"#trip\""));
}

#[test]
fn people_workouts_and_transactions_show_worn_tags_that_open_the_shared_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "detail-tags");
    let make = |name: &str, input| {
        command(&handle, name, input, name)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let person = make("person.add", json!({"title": "Ana Lima"}));
    let workout = make(
        "workout.log",
        json!({"type":"run", "title":"Morning run", "starts":"2026-11-26T10:00:00.000Z"}),
    );
    let account = make(
        "account.add",
        json!({"title":"Budget","type":"checking","currency":"USD"}),
    );
    let payment = make(
        "txn.add",
        json!({"account_id":account,"title":"Steps","amount_minor":-500,"posted_on":"2026-11-26"}),
    );
    let tag = command(
        &handle,
        "tag.add",
        json!({"ids":[person, workout, payment], "label":"Training day"}),
        "manual",
    );
    let chip = format!("tag-field/{}", tag["tag"].as_str().expect("tag"));
    for route in [
        format!("person/{person}"),
        format!("health/workout/{workout}"),
        format!("money/txn/{payment}"),
    ] {
        let detail = open(&handle, &route);
        let shown = rendered(&detail);
        assert!(shown.contains("#Training day"), "{route}: {shown}");
        assert!(!shown.contains("tag-field/open"), "{shown}");
        let opened = last(send(&handle, &detail, tap(&chip)));
        assert!(
            rendered(&opened).contains("3 items in 3 apps"),
            "{route}: {}",
            rendered(&opened)
        );
    }
}

#[test]
fn the_note_detail_and_picker_keep_all_tags_when_one_item_has_more_than_fifty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "many-tags");
    let note = command(
        &handle,
        "note.create",
        json!({"title":"Trip", "body":"Packing", "format":"plain"}),
        "note",
    )["id"]
        .as_str()
        .expect("note")
        .to_owned();
    let person = command(&handle, "person.add", json!({"title":"Ana Lima"}), "person")["id"]
        .as_str()
        .expect("person")
        .to_owned();
    let mut ids = (0..101)
        .map(|n| {
            let label = format!("Route {n:03}");
            command(
                &handle,
                "tag.add",
                json!({"ids":[note,person],"label":label}),
                &label,
            )["tag"]
                .as_str()
                .expect("tag")
                .to_owned()
        })
        .collect::<Vec<_>>();
    ids.sort();
    let mut partial = String::new();
    for n in 1..=9 {
        let label = format!("Spare {n}");
        partial = command(
            &handle,
            "tag.add",
            json!({"ids":[person],"label":label}),
            &label,
        )["tag"]
            .as_str()
            .expect("partial tag")
            .to_owned();
    }
    let route = format!("notes/note/{note}");
    let editor = open(&handle, &route);
    let note_body = rendered(&editor);
    assert!(note_body.contains("Packing"), "{note_body}");
    let suggestions = rendered(&last(send(&handle, &editor, tap("tag-field/open"))));
    assert!(!suggestions.contains("candidate \"#Route"));
    assert_eq!(suggestions.matches("candidate \"#Spare").count(), 8);
    let detail = rendered(&open(&handle, &format!("person/{person}")));
    let picker = open(&handle, &format!("organize/{note},{person}"));
    let sheet = rendered(&picker);
    for view in [&note_body, &detail, &sheet] {
        let mut tail = view.as_str();
        for id in &ids {
            tail = tail
                .split_once(id)
                .expect("a chip for each tag in id order")
                .1;
        }
    }
    let give_to_all = format!("tag-field/{partial}/all");
    let picker = last(send(&handle, &picker, tap(&give_to_all)));
    assert!(rendered(&picker).contains(&format!("tag-field/{partial}/remove")));
    let last_id = ids.pop().expect("one tag on page three");
    let remove = format!("tag-field/{last_id}/remove");
    let changed = last(send(&handle, &picker, tap(&remove)));
    for shown in [
        changed,
        open(&handle, &route),
        open(&handle, &format!("person/{person}")),
    ] {
        let text = rendered(&shown);
        assert!(!text.contains(&last_id));
        assert!(text.contains(&partial));
        assert!(ids.iter().all(|id| text.contains(id)));
    }
}
