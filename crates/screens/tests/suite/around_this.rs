//! "Around this": what happened near an item, one row for each app, the closest reason first.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::{Value, json};

use super::promise_support::{command, last, open, phone, rendered, send, stage_bytes, tap};

const DAY: &str = "2026-11-26";

fn made(handle: &Handle, name: &str, input: Value) -> String {
    let key = format!("{name}-{input}");
    command(handle, name, input, &key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn person(handle: &Handle, name: &str) -> String {
    made(handle, "person.add", json!({ "title": name }))
}

fn event(handle: &Handle, title: &str, starts: &str, ends: &str) -> String {
    made(
        handle,
        "event.propose",
        json!({ "title": title, "starts": format!("{DAY}T{starts}"),
                "ends": format!("{DAY}T{ends}"), "timing": "floating" }),
    )
}

fn event_with(handle: &Handle, title: &str, starts: &str, guest: &str) -> String {
    made(
        handle,
        "event.propose",
        json!({ "title": title, "starts": format!("{DAY}T{starts}"),
                "ends": format!("{DAY}T23:30"), "timing": "floating", "guests": [{ "person_id": guest }] }),
    )
}

fn account(handle: &Handle) -> String {
    made(
        handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    )
}

fn payment(handle: &Handle, account: &str, title: &str) -> String {
    made(
        handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": DAY, "amount_minor": -500, "title": title }),
    )
}

fn workout(handle: &Handle, title: &str, at: &str) -> String {
    made(
        handle,
        "workout.log",
        json!({ "type": "run", "title": title, "starts": format!("{DAY}T{at}:00.000Z") }),
    )
}

fn call(handle: &Handle, person: &str, at: &str) -> String {
    made(
        handle,
        "touch.log",
        json!({ "people": [person], "kind": "call", "starts": format!("{DAY}T{at}:00.000Z") }),
    )
}

fn photo(handle: &Handle, index: usize, at: &str) -> String {
    let bytes = format!("photo {index}");
    let staged = stage_bytes(handle, "image/png", bytes.as_bytes());
    made(
        handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png",
                "title": format!("Photo {index}"), "taken_at": format!("{DAY}T{at}:00.000Z") }),
    )
}

/// Each row under "Around this" as its title and its reason.
fn around(shown: &wire::RoomShown) -> Vec<(String, String)> {
    rows(shown, "row #around/")
}

fn rows(shown: &wire::RoomShown, prefix: &str) -> Vec<(String, String)> {
    rendered(shown)
        .lines()
        .filter(|line| line.trim_start().starts_with(prefix))
        .map(|line| {
            let reason = line
                .split_once(" meta=\"")
                .and_then(|(_, rest)| rest.split('"').next())
                .unwrap_or_default();
            (
                line.split('"').nth(1).unwrap_or_default().to_owned(),
                reason.to_owned(),
            )
        })
        .collect()
}

fn said(rows: &[(String, String)]) -> Vec<(&str, &str)> {
    rows.iter()
        .map(|(title, reason)| (title.as_str(), reason.as_str()))
        .collect()
}

fn page(handle: &Handle, id: &str) -> wire::RoomShown {
    open(handle, &format!("calendar/event/{id}"))
}

#[test]
fn a_shared_person_leads_then_a_name_then_the_closest_in_time_and_each_app_has_one_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-order");
    let ana = person(&handle, "Ana Lima");
    let ben = person(&handle, "Ben Okafor");
    let money = account(&handle);
    workout(&handle, "Evening run", "10:35");
    payment(&handle, &money, "Coffee");
    made(
        &handle,
        "note.create",
        json!({ "title": "Plans", "body": "After Board review we eat." }),
    );
    call(&handle, &ana, "20:00");
    call(&handle, &ben, "10:40");
    let here = event_with(&handle, "Board review", "10:30", &ana);

    let shown = page(&handle, &here);
    assert_eq!(
        said(&around(&shown)),
        [
            ("2 touches", "1 with Ana Lima"),
            ("Plans", "Names this"),
            ("Evening run", "10:35"),
        ],
        "{}",
        rendered(&shown)
    );
    assert!(
        rendered(&shown).contains("\"Around this\" count=\"Today\""),
        "the section says its day: {}",
        rendered(&shown)
    );
    let all = last(send(&handle, &shown, tap("around:all")));
    assert_eq!(
        said(&around(&all))[3],
        ("Coffee · $5.00", "Same day"),
        "{}",
        rendered(&all)
    );
}

#[test]
fn several_of_a_kind_are_one_row_that_opens_them_and_a_link_from_it_joins_them_all_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-fold");
    for index in 0..12 {
        photo(&handle, index, &format!("10:{:02}", index * 4));
    }
    let here = event(&handle, "Here", "10:00", "10:30");

    let shown = page(&handle, &here);
    assert_eq!(
        said(&around(&shown)),
        [("12 photos", "10:00 – 10:44")],
        "{}",
        rendered(&shown)
    );
    let folded = last(send(&handle, &shown, tap("around/photos")));
    assert_eq!(
        rendered(&folded).matches("tile/").count(),
        12,
        "{}",
        rendered(&folded)
    );

    let linked = last(send(
        &handle,
        &page(&handle, &here),
        tap("around/photos/link"),
    ));
    assert!(around(&linked).is_empty(), "{}", rendered(&linked));
    assert_eq!(
        said(&rows(&linked, "row #linked/")),
        [("12 photos", "")],
        "{}",
        rendered(&linked)
    );
    let undo = rendered(&linked)
        .split_whitespace()
        .find(|word| word.contains("status/undo"))
        .expect("an Undo")
        .trim_start_matches('#')
        .to_owned();
    let undone = last(send(&handle, &linked, tap(&undo)));
    assert_eq!(
        said(&around(&undone)),
        [("12 photos", "10:00 – 10:44")],
        "one Undo takes the whole row back: {}",
        rendered(&undone)
    );
}

#[test]
fn a_thing_without_a_moment_of_its_own_never_counts_by_the_day_it_was_made() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-timeless");
    made(
        &handle,
        "note.create",
        json!({ "title": "Groceries", "body": "milk" }),
    );
    made(&handle, "document.create_text", json!({ "title": "Lease" }));
    made(&handle, "task.add", json!({ "title": "Someday" }));
    let here = event(&handle, "Here", "10:00", "10:30");
    let shown = page(&handle, &here);
    assert!(around(&shown).is_empty(), "{}", rendered(&shown));

    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Packing", "body": "boots" }),
    );
    let shown = open(&handle, &format!("notes/note/{note}/linked"));
    assert!(
        !rendered(&shown).contains("Around this"),
        "an undated note has no day: {}",
        rendered(&shown)
    );
}

#[test]
fn an_undated_note_shows_what_shares_its_person() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-shared");
    let ana = person(&handle, "Ana Lima");
    let dinner = event_with(&handle, "Dinner", "19:00", &ana);
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Gift ideas", "body": "For [[Ana Lima]]: a lamp" }),
    );
    let shown = open(&handle, &format!("notes/note/{note}/linked"));
    assert_eq!(
        said(&around(&shown)),
        [("Dinner", "With Ana Lima")],
        "{}",
        rendered(&shown)
    );
    assert!(rendered(&shown).contains(&format!("around/{dinner}")));
}

#[test]
fn three_rows_show_and_the_rest_wait_behind_show_all_until_the_next_visit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-count");
    let here = event(&handle, "Here", "10:00", "10:30");
    let ana = person(&handle, "Ana Lima");
    let money = account(&handle);
    workout(&handle, "Run", "09:00");
    photo(&handle, 1, "09:30");
    call(&handle, &ana, "08:00");
    let three = page(&handle, &here);
    assert_eq!(around(&three).len(), 3);
    assert!(!rendered(&three).contains("Show all"));

    payment(&handle, &money, "Coffee");
    let four = page(&handle, &here);
    assert_eq!(around(&four).len(), 3);
    assert!(rendered(&four).contains("Show all"));
    let opened = last(send(&handle, &four, tap("around:all")));
    assert_eq!(around(&opened).len(), 4, "{}", rendered(&opened));
    assert!(!rendered(&opened).contains("Show all"));
    assert_eq!(around(&page(&handle, &here)).len(), 3);
}

#[test]
fn a_person_a_place_and_locker_have_no_around_and_locker_is_in_no_one_elses() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-never");
    let here = event(&handle, "Here", "10:00", "10:30");
    let ana = person(&handle, "Ana Lima");
    let item = "018f0000-0000-7000-8000-000000000001";
    command(
        &handle,
        "locker.add_item",
        json!({ "item_id": item, "title": "Here", "type": "login" }),
        "item",
    );
    command(
        &handle,
        "link.add",
        json!({ "a": item, "b": ana }),
        "locker-link",
    );
    workout(&handle, "Run", "09:00");
    let shown = page(&handle, &here);
    assert_eq!(said(&around(&shown)), [("Run", "09:00")]);
    let shown = open(&handle, &format!("person/{ana}"));
    let drawn = rendered(&shown);
    assert!(!drawn.contains("Around this"), "{drawn}");
    assert!(!drawn.contains(item), "Locker stays in Locker: {drawn}");
}

#[test]
fn an_event_across_midnight_is_as_close_as_the_hours_it_spans() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-span");
    let money = account(&handle);
    payment(&handle, &money, "Coffee");
    workout(&handle, "Run", "09:50");
    made(
        &handle,
        "event.propose",
        json!({ "title": "Overnight", "starts": "2026-11-25T22:00", "ends": "2026-11-26T11:00",
                "timing": "floating" }),
    );
    let here = event(&handle, "Here", "10:00", "10:30");
    let shown = page(&handle, &here);
    assert_eq!(
        said(&around(&shown)),
        [
            ("Overnight", "22:00"),
            ("Run", "09:50"),
            ("Coffee · $5.00", "Same day")
        ],
        "{}",
        rendered(&shown)
    );
}

#[test]
fn one_more_request_in_linked_photos_reaches_the_first_photo_beyond_a_full_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "linked-photos-more");
    let here = event(&handle, "Here", "10:00", "10:30");
    let ids: Vec<_> = (0..101).map(|i| photo(&handle, i, "10:05")).collect();
    command(
        &handle,
        "link.add",
        json!({"a":here,"b":ids[0],"more":&ids[1..]}),
        "link-photos",
    );
    let group = page(&handle, &here);
    let grid = last(send(&handle, &group, tap("linked/photos")));
    let initial = rendered(&grid);
    assert_eq!(initial.matches("tile/").count(), 100);
    assert!(initial.contains("linked/more"));
    let more = last(send(&handle, &grid, tap("linked/more")));
    let all = rendered(&more);
    assert_eq!(all.matches("tile/").count(), 101);
    assert!(!all.contains("linked/more"));
    for id in &ids {
        assert!(all.contains(id));
    }
}

#[test]
fn same_named_targets_keep_separate_links_across_restarts_trash_and_tag_removal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "link-tag-cycle");
    let hub = event(&handle, "Team review", "10:30", "11:00");
    let note = |body: &str| made(&handle, "note.create", json!({"title":"Plans","body":body}));
    let first = note("Draft one");
    let second = note("Draft two");
    command(
        &handle,
        "tag.add",
        json!({"ids":[hub,first,second],"label":"Roadmap"}),
        "roadmap",
    );
    for (source, target) in [(&hub, &second), (&second, &hub)] {
        command(
            &handle,
            "link.add",
            json!({"a":source,"b":target}),
            &format!("pair-{source}"),
        );
    }
    let linked = |handle: &Handle| {
        let event = page(handle, &hub);
        let text = rendered(&event);
        assert_eq!(rows(&event, "row #linked/").len(), 1);
        assert!(text.contains(&format!("row #linked/{second} ")));
        assert!(!text.contains(&format!("linked/{first}")));
        let opened = last(send(handle, &event, tap(&format!("linked/{second}"))));
        assert_eq!(
            opened.room.as_ref().expect("note").key,
            format!("notes/note/{second}")
        );
        let back = last(send(handle, &opened, tap("back")));
        assert_eq!(back.instance, event.instance);
        assert!(
            rendered(&open(handle, &format!("notes/note/{second}/linked")))
                .contains(&format!("linked/{hub}"))
        );
    };
    linked(&handle);
    drop(handle);
    let handle = super::promise_support::bare_phone(dir.path(), "link-tag-reopen");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("reopened");
    centraid_screens::attach(&handle);
    linked(&handle);
    command(
        &handle,
        "tag.remove",
        json!({"id":second,"label":"Roadmap"}),
        "remove-tag",
    );
    linked(&handle);
    command(
        &handle,
        "entity.trash",
        json!({"ids":[second]}),
        "trash-note",
    );
    assert!(rows(&page(&handle, &hub), "row #linked/").is_empty());
    command(
        &handle,
        "entity.restore",
        json!({"id":second}),
        "restore-note",
    );
    linked(&handle);
    let unlinked = last(send(
        &handle,
        &page(&handle, &hub),
        tap(&format!("linked/{second}/remove")),
    ));
    assert!(rows(&unlinked, "row #linked/").is_empty());
    assert!(
        !rendered(&open(&handle, &format!("notes/note/{second}/linked")))
            .contains(&format!("linked/{hub}"))
    );
}

#[test]
fn grouped_photo_removal_and_undo_apply_to_the_entire_group_beyond_one_hundred() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-remove-photos");
    let here = event(&handle, "Here", "10:00", "10:30");
    let ids: Vec<_> = (0..101).map(|i| photo(&handle, i, "10:05")).collect();
    command(
        &handle,
        "link.add",
        json!({"a":here,"b":ids[0],"more":&ids[1..]}),
        "link-photos",
    );
    let group = page(&handle, &here);
    let removed = last(send(&handle, &group, tap("linked/photos/remove")));
    assert!(
        rows(&removed, "row #linked/").is_empty(),
        "{:?}",
        said(&rows(&removed, "row #linked/"))
    );
    let rendered_removed = rendered(&removed);
    let undo = rendered_removed
        .split_whitespace()
        .find(|word| word.contains("status/undo"))
        .expect("Undo")
        .trim_start_matches('#');
    let restored = last(send(&handle, &removed, tap(undo)));
    assert!(rendered(&restored).contains("linked/photos"));
    let grid = last(send(&handle, &restored, tap("linked/photos")));
    let next = last(send(&handle, &grid, tap("linked/more")));
    let text = rendered(&next);
    assert!(ids.iter().all(|id| text.contains(id)));
}

#[test]
fn multiple_pages_of_manual_links_have_no_duplicate_rows_or_stale_more_button() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "manual-links-pages");
    let here = event(&handle, "Here", "10:00", "10:30");
    let ids: Vec<_> = (0..151)
        .map(|i| {
            made(
                &handle,
                "note.create",
                json!({"title":format!("Record {i}"),"body":"Shared"}),
            )
        })
        .collect();
    command(
        &handle,
        "link.add",
        json!({"a":here,"b":ids[0],"more":&ids[1..]}),
        "link-all",
    );
    let mut shown = page(&handle, &here);
    for n in [50, 100, 150, 151] {
        let text = rendered(&shown);
        assert_eq!(rows(&shown, "row #linked/").len(), n);
        assert_eq!(
            ids.iter()
                .filter(|id| text.contains(&format!("row #linked/{id} ")))
                .count(),
            n
        );
        if n < 151 {
            let selector = text
                .split_whitespace()
                .find_map(|value| {
                    value
                        .strip_prefix("next=#")
                        .filter(|id| id.starts_with("linked/more"))
                })
                .expect("current page selector");
            shown = last(send(&handle, &shown, tap(selector)));
            assert!(send(&handle, &shown, tap(selector)).shown.is_empty());
        } else {
            assert!(!text.contains("linked/more"));
        }
    }
    let repeated = send(&handle, &shown, tap("linked/more"));
    assert!(repeated.shown.is_empty());
}
