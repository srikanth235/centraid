//! The promise charter, behaviourally: for every kind the registry declares, the verbs the
//! charter promises work through Core. A kind with a Trash list can be trashed (it leaves its live
//! list and shows in its app's Trash), restored (it is back and gone from Trash) and deleted
//! forever (nothing is left to restore); a kind purged outright refuses the trash and deletes at
//! once; every kind keeps an earlier version when its title changes, and one can be put back.
//!
//! A kind the registry gains with no row in `make` fails `every_declared_kind_has_a_charter_row`,
//! so a new kind cannot skip the charter.

use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::KINDS;
use centraid_domain::apps::{Trashed, entity as entity_reads};
use centraid_domain::kind::Trash;
use centraid_domain::read::{Args, Read};
use centraid_vault::commands::locker::field_id_of;
use serde_json::{Value, json};

use super::promise_support::{command, phone, read, stage_bytes};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn trash_read(name: &str) -> &'static Read<Trashed> {
    use centraid_domain::apps::{
        calendar, docs, health, locker, money, notes, people, photos, reminders, shared,
    };
    match name {
        "calendar.trash" => &calendar::TRASH,
        "docs.trash" => &docs::TRASH,
        "health.trash" => &health::TRASH,
        "locker.trash" => &locker::TRASH,
        "money.trash" => &money::TRASH,
        "notes.trash" => &notes::TRASH,
        "people.trash" => &people::TRASH,
        "photos.trash" => &photos::TRASH,
        "reminders.trash" => &reminders::TRASH,
        "shared.trash" => &shared::TRASH,
        other => panic!("a Trash read the charter test does not know: {other}"),
    }
}

fn id_of(output: &Value, key: &str) -> String {
    output[key]
        .as_str()
        .unwrap_or_else(|| panic!("no {key} in {output}"))
        .to_owned()
}

fn made(handle: &Handle, name: &str, input: Value) -> String {
    id_of(
        &command(
            handle,
            name,
            input,
            &format!("charter-{name}-{}", rand_key()),
        ),
        "id",
    )
}

fn rand_key() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn container(handle: &Handle, kind: &str) -> String {
    made(
        handle,
        "container.create",
        json!({ "kind": kind, "title": format!("Charter {kind}") }),
    )
}

/// One live item of `kind`, made the way a member makes it. `None` for a kind the charter test
/// has not been given a way to make; the caller fails on it.
fn make(handle: &Handle, kind: &str) -> Option<String> {
    Some(match kind {
        "person" => made(handle, "person.add", json!({ "title": "Charter Person" })),
        "touch" => {
            let person = made(handle, "person.add", json!({ "title": "Touch Person" }));
            made(
                handle,
                "touch.log",
                json!({ "people": [person], "kind": "Met up", "starts": "2026-06-14T10:00:00Z" }),
            )
        }
        "document" => made(
            handle,
            "document.create_text",
            json!({ "title": "Charter document", "body_text": "Words", "media_type": "text/plain" }),
        ),
        "folder" | "album" | "notebook" | "list" | "task_list" | "calendar" => {
            container(handle, kind)
        }
        "photo" => {
            let staged = stage_bytes(handle, "image/png", TINY_PNG);
            made(
                handle,
                "photo.add",
                json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
            )
        }
        "place" => made(handle, "place.add", json!({ "title": "Charter place" })),
        "account" => made(
            handle,
            "account.add",
            json!({ "title": "Charter account", "type": "checking", "currency": "USD" }),
        ),
        "txn" => {
            let account = made(
                handle,
                "account.add",
                json!({ "title": "Txn account", "type": "checking", "currency": "USD" }),
            );
            made(
                handle,
                "txn.add",
                json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -1250, "title": "Espresso" }),
            )
        }
        "task" => made(handle, "task.add", json!({ "title": "Charter task" })),
        "workout" => made(
            handle,
            "workout.log",
            json!({ "starts": "2026-11-27T07:00:00Z", "title": "Charter walk", "type": "walking", "distance_m": 1200 }),
        ),
        "reading" => made(
            handle,
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-11-27T07:00:00Z", "value": 70.5 }),
        ),
        "event" => made(
            handle,
            "event.propose",
            json!({ "title": "Charter event", "starts": "2026-11-26T10:00", "ends": "2026-11-26T11:00", "timing": "floating" }),
        ),
        "note" => made(
            handle,
            "note.create",
            json!({ "title": "Charter note", "body": "Words" }),
        ),
        "thread" => id_of(
            &command(
                handle,
                "thread.save_turn",
                json!({
                    "scope_app": "reminders",
                    "turn": {
                        "question": { "text": "What is due today?" },
                        "answer": { "outcome": "answered", "text": "Nothing due." }
                    }
                }),
                "charter-thread",
            ),
            "thread_id",
        ),
        "locker_item" => {
            handle.locker_unlock().expect("the Locker unlocks");
            let item = "019a7711-3333-7333-8333-000000000901";
            let field = field_id_of(item, "password");
            let (sealed, key_id) = handle
                .locker_seal_field(&field, "Charter#99")
                .expect("seals");
            command(
                handle,
                "locker.add_item",
                json!({
                    "item_id": item,
                    "type": "login",
                    "title": "Charter login",
                    "fields": [
                        { "field_key": "username", "label": "Username", "kind": "text", "value": "ada" },
                        { "field_id": field, "field_key": "password", "label": "Password",
                          "kind": "sealed", "value": sealed, "key_id": key_id }
                    ]
                }),
                "charter-locker",
            );
            item.to_owned()
        }
        _ => return None,
    })
}

fn live(handle: &Handle, kind: &str, id: &str) -> bool {
    read(
        handle,
        &entity_reads::TITLES_BY_KIND_PAGE,
        &Args::new().text("kind", kind),
    )
    .iter()
    .any(|row| row.id == id)
}

fn trashed(handle: &Handle, read_name: &str, id: &str) -> bool {
    read(handle, trash_read(read_name), &Args::new())
        .iter()
        .any(|row| row.id == id)
}

fn outcome(handle: &Handle, name: &str, input: Value, key: &str) -> centraid_vault::CommandStatus {
    handle
        .command(name, &input, key)
        .expect("the command answers")
        .status
}

#[test]
fn every_declared_kind_has_a_charter_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "charter-rows");
    let missing: Vec<_> = KINDS
        .iter()
        .filter(|kind| matches!(kind.trash, Trash::Listed(_)))
        .filter(|kind| make(&handle, kind.id).is_none())
        .map(|kind| kind.id)
        .collect();
    assert!(
        missing.is_empty(),
        "kinds with no way to make one in the charter test: {missing:?}"
    );
}

#[test]
fn every_kind_with_a_trash_trashes_restores_and_deletes_forever() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "charter-trash");
    let mut checked = 0;
    for kind in KINDS {
        let Trash::Listed(list) = kind.trash else {
            continue;
        };
        let id = make(&handle, kind.id).unwrap_or_else(|| panic!("no way to make a {}", kind.id));
        let what = |step: &str| format!("{} ({}): {step}", kind.id, kind.noun);

        assert!(live(&handle, kind.id, &id), "{}", what("a new one is live"));
        assert!(
            !trashed(&handle, list, &id),
            "{}",
            what("a live one is not in the Trash")
        );

        command(
            &handle,
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("trash-{}", kind.id),
        );
        assert!(
            !live(&handle, kind.id, &id),
            "{}",
            what("trashing takes it out of its list")
        );
        assert!(
            trashed(&handle, list, &id),
            "{}",
            what("the Trash read shows it")
        );
        let row = read(&handle, trash_read(list), &Args::new())
            .into_iter()
            .find(|row| row.id == id)
            .expect("the trashed row");
        assert_eq!(
            row.kind,
            kind.id,
            "{}",
            what("the Trash row names its kind")
        );
        assert!(
            row.purge_at > row.deleted_at,
            "{}",
            what("the Trash says when it goes for good")
        );

        command(
            &handle,
            "entity.restore",
            json!({ "ids": [id] }),
            &format!("restore-{}", kind.id),
        );
        assert!(
            live(&handle, kind.id, &id),
            "{}",
            what("restoring puts it back")
        );
        assert!(
            !trashed(&handle, list, &id),
            "{}",
            what("restoring empties its Trash row")
        );

        command(
            &handle,
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("retrash-{}", kind.id),
        );
        command(
            &handle,
            "entity.purge",
            json!({ "id": id }),
            &format!("purge-{}", kind.id),
        );
        assert!(
            !live(&handle, kind.id, &id),
            "{}",
            what("delete forever leaves nothing live")
        );
        assert!(
            !trashed(&handle, list, &id),
            "{}",
            what("delete forever leaves nothing in the Trash")
        );
        assert_eq!(
            outcome(
                &handle,
                "entity.restore",
                json!({ "ids": [id] }),
                &format!("gone-{}", kind.id)
            ),
            centraid_vault::CommandStatus::Failed,
            "{}",
            what("a deleted-forever one cannot be restored")
        );
        checked += 1;
    }
    assert!(checked >= 20, "the charter reached only {checked} kinds");
}

#[test]
fn every_named_kind_keeps_an_earlier_version_when_its_title_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "charter-versions");
    let mut checked = Vec::new();
    let mut unnamed = Vec::new();
    for kind in KINDS {
        let Trash::Listed(_) = kind.trash else {
            continue;
        };
        let id = make(&handle, kind.id).unwrap_or_else(|| panic!("no way to make a {}", kind.id));
        let head = |id: &str| {
            read(
                &handle,
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", id),
            )
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{}: a revision head", kind.id))
        };
        let before = head(&id);
        let renamed = handle
            .command(
                "entity.retitle",
                &json!({ "id": id, "title": format!("Renamed {}", kind.id) }),
                &format!("retitle-{}", kind.id),
            )
            .expect("the command answers");
        if renamed.status != centraid_vault::CommandStatus::Executed {
            unnamed.push((kind.id, renamed.reason));
            continue;
        }
        assert!(
            head(&id).count > before.count,
            "{}: a rename keeps the earlier version",
            kind.id
        );
        checked.push(kind.id);
    }
    assert_eq!(
        unnamed.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        ["reading"],
        "only a kind that has no name may refuse a rename: {unnamed:?}"
    );
    assert!(checked.len() >= 19, "the rename reached only {checked:?}");
}

/// One live item of a kind that is purged outright, found after the member does what makes one.
fn make_purged(handle: &Handle, kind: &str) -> Option<String> {
    match kind {
        "tag" => {
            let note = made(
                handle,
                "note.create",
                json!({ "title": "Tagged", "body": "Words" }),
            );
            command(
                handle,
                "tag.add",
                json!({ "id": note, "label": "charter" }),
                "charter-tag",
            );
        }
        "category" => {
            made(
                handle,
                "category.add",
                json!({ "title": "Charter category" }),
            );
        }
        "relation" => {
            let person = made(handle, "person.add", json!({ "title": "Relative Person" }));
            command(
                handle,
                "person.add_relationship",
                json!({ "id": person, "name": "Sam", "kind": "friend" }),
                "charter-relation",
            );
        }
        "touch_kind" => {
            make(handle, "touch");
        }
        "workout_kind" => {}
        _ => return None,
    }
    read(
        handle,
        &entity_reads::TITLES_BY_KIND_PAGE,
        &Args::new().text("kind", kind),
    )
    .into_iter()
    .next()
    .map(|row| row.id)
}

#[test]
fn every_kind_purged_outright_refuses_the_trash_and_deletes_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "charter-purged");
    let mut checked = Vec::new();
    for kind in KINDS {
        let Trash::Purged(why) = kind.trash else {
            continue;
        };
        assert!(
            !why.trim().is_empty(),
            "{}: a purged kind says why",
            kind.id
        );
        let id = make_purged(&handle, kind.id)
            .unwrap_or_else(|| panic!("{}: no way to make one, or none was made", kind.id));
        assert!(
            live(&handle, kind.id, &id),
            "{}: a new one is live",
            kind.id
        );
        assert_eq!(
            outcome(
                &handle,
                "entity.trash",
                json!({ "ids": [id] }),
                &format!("trash-{}", kind.id)
            ),
            centraid_vault::CommandStatus::Failed,
            "{}: a kind with no trash refuses it",
            kind.id
        );
        assert!(
            live(&handle, kind.id, &id),
            "{}: a refused trash leaves it live",
            kind.id
        );
        command(
            &handle,
            "entity.purge",
            json!({ "id": id }),
            &format!("purge-{}", kind.id),
        );
        assert!(
            !live(&handle, kind.id, &id),
            "{}: delete forever takes it at once",
            kind.id
        );
        checked.push(kind.id);
    }
    assert_eq!(checked.len(), 5, "the purged-outright kinds: {checked:?}");
}
