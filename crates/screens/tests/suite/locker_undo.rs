//! Undo in Locker: what a status line's Undo restores, and that a secret stays usable after it.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::locker as reads;
use centraid_domain::read::Args;
use centraid_screens::room::{
    Build, Event, Input, Outcome, Registry, RoomRuntime, RoomScreen, blocks,
    frame::room,
    selector::{Act, Handler},
};
use centraid_vault::clock::FixedClock;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    NOW, add_login, bare_phone, change_text, command, open, reader, shown_at, status_of, tap,
};

const SOURCE: &str = "019a7711-2222-7222-8222-000000000101";
const DUPLICATE: &str = "019a7711-2222-7222-8222-000000000103";
const SECRET: &str = "Locker-undo-secret-5v8q";
const DUPLICATE_ROOM: &str = "test/locker-duplicate";

struct DuplicateActionRoom;

impl RoomScreen for DuplicateActionRoom {
    fn key(&self) -> String {
        DUPLICATE_ROOM.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let field = field_id_of(DUPLICATE, "password");
        let (ciphertext, key_id) = b
            .door
            .locker_seal_field(&field, SECRET)
            .expect("re-seal the duplicate secret against its derived field id");
        let input = json!({
            "item_id": SOURCE,
            "new_item_id": DUPLICATE,
            "fields": [{
                "field_id": field,
                "field_key": "password",
                "label": "Password",
                "kind": "sealed",
                "value": ciphertext,
                "key_id": key_id
            }]
        });
        let row = blocks::row(
            &mut b.sel,
            "duplicate/run",
            "Duplicate Locker item",
            Handler::Act(Act::new("locker.duplicate_item", input)),
        )
        .into_block();
        room(wire::RoomKind::PushedPage, &self.key())
            .title("Duplicate Locker item")
            .secure()
            .ready(vec![row])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

fn unlocked_phone(dir: &std::path::Path, ids: &str) -> Handle {
    let handle = bare_phone(dir, ids, Arc::new(FixedClock::at(NOW)));
    handle.attach_rooms(Arc::new(RoomRuntime::new(
        centraid_screens::room::shell::registry()
            .merge(Registry::new().exact(DUPLICATE_ROOM, || Box::new(DuplicateActionRoom))),
    )));
    handle.locker_unlock().expect("unlock Locker");
    handle
}

fn undo_selector(shown: &wire::RoomShown) -> String {
    let line = status_of(shown).expect("a write leaves a status line");
    assert!(!line.refused, "{line:?}");
    assert_eq!(line.action_label, "Undo", "{line:?}");
    assert!(!line.action_selector_id.is_empty(), "{line:?}");
    line.action_selector_id.clone()
}

fn assert_undone(shown: &wire::RoomShown) {
    assert!(
        status_of(shown).is_some_and(|line| !line.refused),
        "a successful Undo says so: {:?}",
        status_of(shown)
    );
}

fn item_exists(handle: &Handle, id: &str) -> bool {
    !reader(handle)
        .run(&reads::ITEM_BY_ID, &Args::new().text("id", id))
        .expect("item read")
        .rows
        .is_empty()
}

fn field_state(
    handle: &Handle,
    item: &str,
    field: &str,
) -> Option<(reads::LockerFieldMeta, String)> {
    let meta = reader(handle)
        .run(&reads::FIELDS_OF_ITEM, &Args::new().text("item_id", item))
        .expect("registered Locker metadata read")
        .rows
        .into_iter()
        .find(|row| row.id == field)?;
    let value = handle
        .locker_reveal_field(item, field)
        .expect("the stored field decrypts through the real Locker")
        .as_str()
        .to_owned();
    Some((meta, value))
}

#[test]
fn undoing_a_new_item_trashes_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked_phone(dir.path(), "locker-undo-create");

    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    change_text(&handle, form.instance, "field/title", "Created in Locker");
    let saved = tap(&handle, form.instance, "form/save");
    let locker = shown_at(&saved, "locker");
    let undo = undo_selector(&locker);
    let created = reader(&handle)
        .run(&reads::ITEMS, &Args::new())
        .expect("items read")
        .rows
        .into_iter()
        .find(|item| item.title == "Created in Locker")
        .expect("the new item exists before Undo")
        .id;

    let undone = shown_at(&tap(&handle, locker.instance, &undo), "locker");
    assert_undone(&undone);
    assert!(!item_exists(&handle, &created), "Undo trashes the new item");
}

#[test]
fn undoing_a_duplicate_removes_only_the_copy_and_both_secrets_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked_phone(dir.path(), "locker-undo-duplicate");
    let field = field_id_of(SOURCE, "password");
    let copied = field_id_of(DUPLICATE, "password");
    add_login(&handle, SOURCE, "Mailbox", &field, SECRET);

    let room = open(&handle, DUPLICATE_ROOM, false);
    let made = shown_at(
        &tap(&handle, room.instance, "duplicate/run"),
        DUPLICATE_ROOM,
    );
    let undo = undo_selector(&made);
    assert!(
        item_exists(&handle, SOURCE),
        "a duplicate leaves the source live"
    );
    assert!(
        item_exists(&handle, DUPLICATE),
        "the copy is live before Undo"
    );
    assert_eq!(
        handle
            .locker_reveal_field(DUPLICATE, &copied)
            .expect("the copy's ciphertext is usable")
            .as_str(),
        SECRET
    );

    let undone = shown_at(&tap(&handle, made.instance, &undo), DUPLICATE_ROOM);
    assert_undone(&undone);
    assert!(item_exists(&handle, SOURCE), "Undo keeps the source");
    assert!(!item_exists(&handle, DUPLICATE), "Undo removes the copy");
    assert_eq!(
        handle
            .locker_reveal_field(SOURCE, &field)
            .expect("the source secret stays usable")
            .as_str(),
        SECRET
    );
}

#[test]
fn undoing_a_field_edit_or_removal_restores_its_metadata_and_exact_secret() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked_phone(dir.path(), "locker-undo-field");
    let field = field_id_of(SOURCE, "password");
    add_login(&handle, SOURCE, "Mailbox", &field, SECRET);
    let original = field_state(&handle, SOURCE, &field).expect("sealed field row");
    let fields_key = format!("locker/item/{SOURCE}/fields");

    open(&handle, "locker", true);
    let manager = open(&handle, &fields_key, false);
    let editing = shown_at(
        &tap(&handle, manager.instance, &format!("field/{field}/edit")),
        &format!("locker/item/{SOURCE}/field/{field}/edit"),
    );
    change_text(&handle, editing.instance, "field/label", "Primary password");
    let manager = shown_at(&tap(&handle, editing.instance, "form/save"), &fields_key);
    let undo = undo_selector(&manager);
    let edited = field_state(&handle, SOURCE, &field).expect("the edited field remains");
    assert_eq!(edited.0.label, "Primary password");
    assert_eq!(edited.0.value_set_at, original.0.value_set_at);
    assert_eq!(edited.1, SECRET, "the stored secret still decrypts");
    let manager = shown_at(&tap(&handle, manager.instance, &undo), &fields_key);
    let restored = field_state(&handle, SOURCE, &field).expect("the field is restored");
    assert_eq!(
        restored.0, original.0,
        "every registered field column is restored"
    );
    assert_eq!(
        restored.1, original.1,
        "the restored ciphertext reveals the same secret"
    );

    let removed = shown_at(
        &tap(&handle, manager.instance, &format!("field/{field}/remove")),
        &fields_key,
    );
    let undo = undo_selector(&removed);
    assert!(
        field_state(&handle, SOURCE, &field).is_none(),
        "the field was removed"
    );
    let manager = shown_at(&tap(&handle, removed.instance, &undo), &fields_key);
    assert_undone(&manager);
    let restored = field_state(&handle, SOURCE, &field).expect("the field is restored");
    assert_eq!(restored.0, original.0);
    assert_eq!(restored.1, original.1);
}

fn add_otp(handle: &Handle, item: &str, field: &str, seed: &str, seed_id: &str) {
    let (ciphertext, key_id) = handle
        .locker_seal_field(field, seed)
        .expect("seal the seed");
    command(
        handle,
        "locker.add_item",
        json!({
            "item_id": item,
            "type": "login",
            "title": "Bank",
            "fields": [{
                "field_id": field,
                "label": "One-time code",
                "kind": "otp",
                "value": ciphertext,
                "key_id": key_id
            }]
        }),
        seed_id,
    );
}

#[test]
fn a_one_time_code_shows_the_code_and_never_the_seed() {
    const ITEM: &str = "019a7711-2222-7222-8222-000000000105";
    const FIELD: &str = "019a7711-2222-7222-8222-000000000106";
    const SEED: &str = "JBSWY3DPEHPK3PXP";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked_phone(dir.path(), "locker-otp");
    add_otp(&handle, ITEM, FIELD, SEED, "seed-otp");
    assert!(
        handle.locker_reveal_field(ITEM, FIELD).is_err(),
        "the reveal path never answers a seed"
    );

    open(&handle, "locker", true);
    let page = format!("{:?}", open(&handle, &format!("locker/item/{ITEM}"), false));
    let code = centraid_core::locker_totp::code_at(SEED, NOW)
        .expect("a code")
        .code;
    let grouped = format!("{} {}", &code[..3], &code[3..]);
    assert!(page.contains(&grouped), "the page shows the current code");
    assert!(!page.contains(SEED), "the page never shows the seed");
    assert!(!page.to_ascii_uppercase().contains(SEED));
}

#[test]
fn a_one_time_code_that_cannot_be_read_says_so() {
    const ITEM: &str = "019a7711-2222-7222-8222-000000000107";
    const FIELD: &str = "019a7711-2222-7222-8222-000000000108";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked_phone(dir.path(), "locker-otp-bad");
    add_otp(&handle, ITEM, FIELD, "not a seed!", "seed-bad-otp");

    open(&handle, "locker", true);
    let page = open(&handle, &format!("locker/item/{ITEM}"), false);
    assert!(
        super::room_support::text(&page)
            .contains("\"One-time code\" \"Couldn't read this. Try again.\""),
        "{}",
        super::room_support::text(&page)
    );
}
