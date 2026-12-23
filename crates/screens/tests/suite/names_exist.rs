//! A name that exists already says so while it is typed, and leads to the item that has it: "Use it"
//! while adding, "Merge" while renaming.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::entity as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

fn made(handle: &Handle, name: &str, input: Value) -> String {
    command(handle, name, input.clone(), &input.to_string())["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn named(handle: &Handle, kind: &str, title: &str) -> Vec<String> {
    read(
        handle,
        &reads::SAME_NAME,
        &Args::new()
            .text("kind", kind)
            .text("title", title)
            .text("own", ""),
    )
    .into_iter()
    .map(|row| row.id)
    .collect()
}

fn typed(handle: &Handle, form: &wire::RoomShown, field: &str, value: &str) -> wire::RoomShown {
    last(send(handle, form, text_change(field, 1, value)))
}

fn saves(shown: &wire::RoomShown) -> bool {
    let Some(wire::room::State::Ready(ready)) = shown.room.as_ref().and_then(|r| r.state.as_ref())
    else {
        panic!("the form is ready");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => match &form.save {
                Some(wire::room_form::Save::Explicit(save)) => Some(save.save_enabled),
                _ => None,
            },
            _ => None,
        })
        .expect("a form that saves")
}

#[test]
fn a_new_item_with_a_name_that_exists_offers_the_one_there_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "names-add");
    let container = |kind: &str| {
        made(
            &handle,
            "container.create",
            json!({ "kind": kind, "title": "Travel" }),
        )
    };
    let place = made(&handle, "place.add", json!({ "title": "Hampi" }));
    let notebook = container("notebook");
    let task_list = container("task_list");
    let list = container("list");
    for (route, field, name, shown, opens) in [
        (
            "photos/places/new",
            "field/name",
            " hampi ",
            "“Hampi” already exists.",
            format!("photos/place/{place}"),
        ),
        (
            "notes/notebooks/new",
            "field/name",
            "travel",
            "“Travel” already exists.",
            format!("notes/notebook/{notebook}"),
        ),
        (
            "reminders/lists/new",
            "field/title",
            "TRAVEL",
            "“Travel” already exists.",
            format!("reminders/list/{task_list}"),
        ),
        (
            "people/lists/new",
            "field/title",
            "Travel",
            "“Travel” already exists.",
            format!("people/list/{list}"),
        ),
    ] {
        let form = open(&handle, route);
        let form = typed(&handle, &form, field, name);
        let text = rendered(&form);
        assert!(text.contains(shown), "{route}: {text}");
        assert!(text.contains("Use it"), "{route}: {text}");
        assert!(!saves(&form), "{route}: Save waits for another name");
        let used = rendered(&last(send(&handle, &form, tap("name/exists"))));
        assert!(
            used.contains(&format!("key=\"{opens}\"")),
            "{route}: {used}"
        );
    }
    let form = open(&handle, "notes/notebooks/new");
    let free = typed(&handle, &form, "field/name", "Travels");
    assert!(saves(&free) && !rendered(&free).contains("already exists"));
}

#[test]
fn renaming_to_a_name_that_exists_offers_to_merge_the_two() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "names-rename");
    let notebook = |title: &str| {
        made(
            &handle,
            "container.create",
            json!({ "kind": "notebook", "title": title }),
        )
    };
    let (trips, travel) = (notebook("Trips"), notebook("Travel"));
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Lisbon", "body": "Pack", "notebook_id": trips }),
    );
    let form = open(&handle, &format!("rename/{trips}"));
    assert!(!rendered(&form).contains("already exists"));
    let form = typed(&handle, &form, "field/name", "travel");
    let text = rendered(&form);
    assert!(text.contains("“Travel” already exists."), "{text}");
    assert!(!saves(&form));
    let sure = last(send(&handle, &form, tap("name/exists")));
    let text = rendered(&sure);
    assert!(text.contains("Merge “Trips” into “Travel”?"), "{text}");
    let done = rendered(&last(send(&handle, &sure, tap("confirm/yes"))));
    assert!(done.contains("Merged into “Travel”"), "{done}");
    assert!(named(&handle, "notebook", "Trips").is_empty());
    let moved = read(&handle, &reads::META_BY_ID, &Args::new().text("id", &note));
    assert_eq!(moved[0].parent_id.as_deref(), Some(travel.as_str()));
}

#[test]
fn every_kind_picked_by_name_is_merged_from_its_rename_sheet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "names-kinds");
    let ana = made(&handle, "person.add", json!({ "title": "Ana" }));
    let one = |kind: &str, title: &str| match kind {
        "place" => made(&handle, "place.add", json!({ "title": title })),
        "category" => made(&handle, "category.add", json!({ "title": title })),
        "workout_kind" => {
            made(
                &handle,
                "workout.log",
                json!({ "type": title, "starts": "2026-11-24T10:00:00.000Z" }),
            );
            named(&handle, kind, title).remove(0)
        }
        "touch_kind" => {
            made(
                &handle,
                "touch.log",
                json!({ "people": [ana], "kind": title }),
            );
            named(&handle, kind, title).remove(0)
        }
        _ => made(
            &handle,
            "container.create",
            json!({ "kind": kind, "title": title }),
        ),
    };
    for (kind, route, field) in [
        ("place", "rename/{id}", "field/name"),
        ("workout_kind", "rename/{id}", "field/name"),
        ("touch_kind", "rename/{id}", "field/name"),
        ("task_list", "reminders/list/{id}/style", "field/title"),
        ("list", "people/list/{id}/rename", "field/title"),
        (
            "category",
            "money/category/{id}/edit",
            "field/category-name",
        ),
    ] {
        let (alpha, beta) = (one(kind, "Alpha"), one(kind, "Beta"));
        let form = open(&handle, &route.replace("{id}", &alpha));
        let form = typed(&handle, &form, field, "beta");
        let text = rendered(&form);
        assert!(text.contains("“Beta” already exists."), "{kind}: {text}");
        let sure = last(send(&handle, &form, tap("name/exists")));
        let done = rendered(&last(send(&handle, &sure, tap("confirm/yes"))));
        assert!(named(&handle, kind, "Alpha").is_empty(), "{kind}: {done}");
        assert_eq!(named(&handle, kind, "beta"), [beta], "{kind}");
    }
}
