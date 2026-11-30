use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::{
    Build, Event, Input, Outcome, Registry, RoomRuntime, RoomScreen, blocks,
    frame::room,
    selector::{Act, Handler},
    snapshot,
};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::{Value, json};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const SOURCE: &str = "019a7711-2222-7222-8222-000000000101";
const FIELD: &str = "019a7711-2222-7222-8222-000000000101:password";
const DUPLICATE: &str = "019a7711-2222-7222-8222-000000000103";
const DUPLICATE_FIELD: &str = "019a7711-2222-7222-8222-000000000103:password";
const SECRET: &str = "Locker-undo-secret-5v8q";

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("locker-undo")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    let registry = centraid_screens::room::shell::registry()
        .merge(Registry::new().exact("test/locker-duplicate", || Box::new(DuplicateActionRoom {})));
    handle.attach_rooms(Arc::new(RoomRuntime::new(registry)));
    handle
}

struct DuplicateActionRoom {}

impl RoomScreen for DuplicateActionRoom {
    fn key(&self) -> String {
        "test/locker-duplicate".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let (ciphertext, key_id) = b
            .door
            .locker_seal_field(DUPLICATE_FIELD, SECRET)
            .expect("re-seal duplicate secret against its derived field id");
        let input = json!({
            "item_id": SOURCE,
            "new_item_id": DUPLICATE,
            "fields": [{
                "field_id": DUPLICATE_FIELD,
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

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request")
        .kind
        .expect("response kind");
    match answer {
        wire::response::Kind::Room(response) => response,
        other => panic!("unexpected response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    let response = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            ..Default::default()
        }),
    );
    let debug = format!("{response:?}");
    response
        .shown
        .into_iter()
        .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
        .unwrap_or_else(|| panic!("room {key} not shown: {debug}"))
}

fn tap(handle: &Handle, shown: &wire::RoomShown, selector_id: &str) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector_id.to_owned(),
                })),
            }),
        }),
    )
}

fn change_text(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector_id: &str,
    value: &str,
) -> wire::RoomShown {
    let response = room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: selector_id.to_owned(),
                    seq: 1,
                    value: Some(wire::room_change::Value::Text(value.to_owned())),
                })),
            }),
        }),
    );
    response
        .shown
        .into_iter()
        .find(|next| next.instance == shown.instance)
        .expect("edited room is shown")
}

fn shown_at(response: &wire::RoomResponse, key: &str) -> wire::RoomShown {
    response
        .shown
        .iter()
        .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
        .cloned()
        .unwrap_or_else(|| panic!("room {key} not shown: {response:?}"))
}

fn assert_undo_status(shown: &wire::RoomShown) -> String {
    let line = shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("successful write status");
    assert!(!line.refused, "{line:?}");
    assert_eq!(line.action_label, "Undo", "{line:?}");
    assert!(!line.action_selector_id.is_empty(), "{line:?}");
    line.action_selector_id.clone()
}

fn command(handle: &Handle, name: &str, input: Value, key: &str) -> Value {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
    outcome.output
}

fn item_exists(handle: &Handle, id: &str) -> bool {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    !centraid_domain::read::Reader::open(path)
        .expect("reader")
        .run(
            &centraid_domain::apps::locker::ITEM_BY_ID,
            &centraid_domain::read::Args::new().text("id", id),
        )
        .expect("item read")
        .rows
        .is_empty()
}

fn seed_sealed_item(handle: &Handle, id: &str, field_id: &str) {
    let (ciphertext, key_id) = handle
        .locker_seal_field(field_id, SECRET)
        .expect("seal field with the unlocked Locker session");
    command(
        handle,
        "locker.add_item",
        json!({
            "item_id": id,
            "type": "login",
            "title": "Mailbox",
            "fields": [{
                "field_id": field_id,
                "field_key": "password",
                "label": "Password",
                "kind": "sealed",
                "value": ciphertext,
                "key_id": key_id
            }]
        }),
        &format!("seed-{id}"),
    );
}

fn secret_field_state(
    handle: &Handle,
    field_id: &str,
) -> Option<(centraid_domain::apps::locker::LockerFieldMeta, String)> {
    let item_id = field_id
        .split_once(':')
        .map(|(item_id, _)| item_id)
        .expect("field id has item prefix");
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let field = centraid_domain::read::Reader::open(path)
        .expect("registered reader opens")
        .run(
            &centraid_domain::apps::locker::FIELDS_OF_ITEM,
            &centraid_domain::read::Args::new().text("item_id", item_id),
        )
        .expect("registered Locker metadata read")
        .rows
        .into_iter()
        .find(|field| field.id == field_id)?;
    let value = handle
        .locker_reveal_field(item_id, field_id)
        .expect("stored encrypted field decrypts through the real Locker API")
        .as_str()
        .to_owned();
    Some((field, value))
}

#[test]
fn room_create_and_duplicate_are_undoable_without_trashing_the_source() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    handle.locker_unlock().expect("unlock Locker");

    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    let form = change_text(&handle, &form, "field/title", "Created in Locker");
    let created_response = tap(&handle, &form, "form/save");
    let locker = shown_at(&created_response, "locker");
    let create_undo = assert_undo_status(&locker);
    let created_id = centraid_domain::read::Reader::open(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("vault path"),
    )
    .expect("reader")
    .run(
        &centraid_domain::apps::locker::ITEMS,
        &centraid_domain::read::Args::new(),
    )
    .expect("items read")
    .rows
    .into_iter()
    .find(|item| item.title == "Created in Locker")
    .expect("new item exists before Undo")
    .id;
    let after_create_undo = tap(&handle, &locker, &create_undo);
    let locker = shown_at(&after_create_undo, "locker");
    assert!(
        !locker
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .refused
    );
    assert!(
        !item_exists(&handle, &created_id),
        "Undo trashes the new item"
    );

    seed_sealed_item(&handle, SOURCE, FIELD);
    let action_room = open(&handle, "test/locker-duplicate", false);
    let duplicated_response = tap(&handle, &action_room, "duplicate/run");
    let action_room = shown_at(&duplicated_response, "test/locker-duplicate");
    let duplicate_undo = assert_undo_status(&action_room);
    assert!(item_exists(&handle, SOURCE), "duplicate leaves source live");
    assert!(
        item_exists(&handle, DUPLICATE),
        "duplicate is live before Undo"
    );
    assert_eq!(
        handle
            .locker_reveal_field(DUPLICATE, DUPLICATE_FIELD)
            .expect("duplicate ciphertext is usable")
            .as_str(),
        SECRET
    );
    let undone = tap(&handle, &action_room, &duplicate_undo);
    let action_room = shown_at(&undone, "test/locker-duplicate");
    assert!(item_exists(&handle, SOURCE), "Undo preserves the source");
    assert!(
        !item_exists(&handle, DUPLICATE),
        "Undo removes the duplicate"
    );
    assert_eq!(
        handle
            .locker_reveal_field(SOURCE, FIELD)
            .expect("source secret remains usable")
            .as_str(),
        SECRET
    );
    assert!(
        action_room
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .is_some_and(|line| !line.refused),
        "successful Undo status is shown"
    );
}

#[test]
fn room_field_edit_and_remove_undo_restore_metadata_and_secret() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    handle.locker_unlock().expect("unlock Locker");
    seed_sealed_item(&handle, SOURCE, FIELD);
    let original = secret_field_state(&handle, FIELD).expect("sealed field row");

    open(&handle, "locker", true);
    let manager = open(&handle, &format!("locker/item/{SOURCE}/fields"), false);
    let editor_response = tap(&handle, &manager, &format!("field/{FIELD}/edit"));
    let mut editor = shown_at(
        &editor_response,
        &format!("locker/item/{SOURCE}/field/{FIELD}/edit"),
    );
    editor = change_text(&handle, &editor, "field/label", "Primary password");
    let edited_response = tap(&handle, &editor, "form/save");
    let manager = shown_at(&edited_response, &format!("locker/item/{SOURCE}/fields"));
    let edit_undo = assert_undo_status(&manager);
    let edited = secret_field_state(&handle, FIELD).expect("edited field remains");
    assert_eq!(edited.0.label, "Primary password");
    assert_eq!(edited.0.value_set_at, original.0.value_set_at);
    assert_eq!(edited.1, SECRET, "the exact stored secret still decrypts");
    let after_edit_undo = tap(&handle, &manager, &edit_undo);
    let manager = shown_at(&after_edit_undo, &format!("locker/item/{SOURCE}/fields"));
    let restored = secret_field_state(&handle, FIELD).expect("field restored");
    assert_eq!(
        restored.0, original.0,
        "all registered field metadata restored"
    );
    assert_eq!(
        restored.1, original.1,
        "restored ciphertext reveals the same secret"
    );

    let removed_response = tap(&handle, &manager, &format!("field/{FIELD}/remove"));
    let manager = shown_at(&removed_response, &format!("locker/item/{SOURCE}/fields"));
    let remove_undo = assert_undo_status(&manager);
    assert!(
        secret_field_state(&handle, FIELD).is_none(),
        "field was removed"
    );
    let after_remove_undo = tap(&handle, &manager, &remove_undo);
    let manager = shown_at(&after_remove_undo, &format!("locker/item/{SOURCE}/fields"));
    let restored = secret_field_state(&handle, FIELD).expect("field restored");
    assert_eq!(
        restored.0, original.0,
        "all registered field metadata restored"
    );
    assert_eq!(
        restored.1, original.1,
        "restored ciphertext reveals the same secret"
    );
    assert!(
        manager
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .is_some_and(|line| !line.refused),
        "field restore status is successful"
    );
}

#[test]
fn a_one_time_code_field_shows_the_code_and_never_the_seed() {
    const OTP_ITEM: &str = "019a7711-2222-7222-8222-000000000105";
    const OTP_FIELD: &str = "019a7711-2222-7222-8222-000000000106";
    const SEED: &str = "JBSWY3DPEHPK3PXP";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    handle.locker_unlock().expect("unlock Locker");
    let (ciphertext, key_id) = handle
        .locker_seal_field(OTP_FIELD, SEED)
        .expect("seal the seed");
    command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": OTP_ITEM,
            "type": "login",
            "title": "Bank",
            "fields": [{
                "field_id": OTP_FIELD,
                "label": "One-time code",
                "kind": "otp",
                "value": ciphertext,
                "key_id": key_id
            }]
        }),
        "seed-otp",
    );
    assert!(
        handle.locker_reveal_field(OTP_ITEM, OTP_FIELD).is_err(),
        "the reveal path never answers a seed"
    );

    open(&handle, "locker", true);
    let key = format!("locker/item/{OTP_ITEM}");
    let page = format!("{:?}", open(&handle, &key, false));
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
    const OTP_ITEM: &str = "019a7711-2222-7222-8222-000000000107";
    const OTP_FIELD: &str = "019a7711-2222-7222-8222-000000000108";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    handle.locker_unlock().expect("unlock Locker");
    let (ciphertext, key_id) = handle
        .locker_seal_field(OTP_FIELD, "not a seed!")
        .expect("seal");
    command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": OTP_ITEM,
            "type": "login",
            "title": "Bank",
            "fields": [{
                "field_id": OTP_FIELD,
                "label": "One-time code",
                "kind": "otp",
                "value": ciphertext,
                "key_id": key_id
            }]
        }),
        "seed-bad-otp",
    );
    open(&handle, "locker", true);
    let page = open(&handle, &format!("locker/item/{OTP_ITEM}"), false);
    let rendered = centraid_screens::room::snapshot::render(page.room.as_ref().unwrap());
    assert!(
        rendered.contains("\"One-time code\" \"Couldn't read this. Try again.\""),
        "{rendered}"
    );
}

#[test]
fn an_idle_locker_locks_itself_and_use_keeps_it_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(dir.path().join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(clock.clone(), Arc::new(SeededIds::new("locker-idle"))),
    )
    .expect("core");
    handle.attach_rooms(Arc::new(RoomRuntime::new(
        centraid_screens::room::shell::registry(),
    )));
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle.locker_unlock().expect("unlock Locker");
    seed_sealed_item(&handle, SOURCE, FIELD);

    clock.advance_ms(4 * 60 * 1_000);
    assert!(handle.locker_unlocked());
    assert!(handle.locker_reveal_field(SOURCE, FIELD).is_ok());
    clock.advance_ms(4 * 60 * 1_000);
    assert!(handle.locker_unlocked(), "a reveal counts as use");

    clock.advance_ms(5 * 60 * 1_000);
    assert!(!handle.locker_unlocked(), "five idle minutes lock Locker");
    assert!(handle.locker_reveal_field(SOURCE, FIELD).is_err());

    handle.locker_unlock().expect("unlock again");
    open(&handle, "locker", true);
    let key = format!("locker/item/{SOURCE}");
    let item = open(&handle, &key, false);
    let revealed = tap(&handle, &item, &format!("field/{FIELD}/reveal"));
    assert!(
        format!("{revealed:?}").contains(SECRET),
        "the reveal shows the value"
    );
    clock.advance_ms(5 * 60 * 1_000);
    let after = tap(&handle, &item, &format!("field/{FIELD}/copy"));
    let shown = format!("{after:?}");
    assert!(
        !shown.contains(SECRET),
        "an idle lock hides what was revealed: {shown}"
    );
    let wall = snapshot::render(open(&handle, "locker", true).room.as_ref().expect("root"));
    assert!(
        wall.contains("wall"),
        "Locker's root is the wall again: {wall}"
    );
    handle.locker_unlock().expect("unlock once more");
    let reopened = format!("{:?}", open(&handle, &key, false));
    assert!(!reopened.contains(SECRET), "a fresh unlock starts masked");
}
