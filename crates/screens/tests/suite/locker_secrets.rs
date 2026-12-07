//! How a Locker secret moves through the editor and the item page: typed into a write-only
//! input, sealed on save, hidden until revealed, hidden again on leaving.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::locker as reads;
use centraid_domain::read::Args;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    change_option, change_text, change_text_seq, command, first, open, phone, reader, shown_at,
    tap, text,
};

const ITEM: &str = "019a7711-3333-7333-8333-000000000101";
const URL_FIELD: &str = "019a7711-3333-7333-8333-000000000102";
const RECOVERY: &str = "019a7711-3333-7333-8333-000000000103";
const PASSWORD: &str = "v7#Lq9-tmZ2!pR";
const DOTS: &str = "••••••••••••";

fn password_field() -> String {
    field_id_of(ITEM, "password")
}

fn unlocked(dir: &std::path::Path, ids: &str) -> Handle {
    let handle = phone(dir, ids);
    handle.locker_unlock().expect("unlock Locker");
    handle
}

/// A login with a username, a sealed password, an address, a sealed recovery code and two tags.
fn seed_github(handle: &Handle) {
    let password_id = password_field();
    let (password, key_id) = handle
        .locker_seal_field(&password_id, PASSWORD)
        .expect("seal");
    let (recovery, _) = handle
        .locker_seal_field(RECOVERY, "1234-5678")
        .expect("seal");
    command(
        handle,
        "locker.add_item",
        json!({
            "item_id": ITEM,
            "type": "login",
            "title": "GitHub",
            "fields": [
                { "field_key": "username", "label": "Username", "kind": "text", "value": "alex" },
                { "field_id": password_id, "field_key": "password", "label": "Password", "kind": "sealed", "value": password, "key_id": key_id },
                { "field_id": URL_FIELD, "field_key": "url", "label": "Website", "kind": "url", "value": "github.com/login" },
                { "field_id": RECOVERY, "label": "Recovery code", "kind": "sealed", "value": recovery, "key_id": key_id }
            ]
        }),
        "seed-github",
    );
    command(
        handle,
        "tag.add",
        json!({ "ids": [ITEM], "label": "work" }),
        "tag-work",
    );
    command(
        handle,
        "tag.add",
        json!({ "ids": [ITEM], "label": "dev" }),
        "tag-dev",
    );
}

fn fields(handle: &Handle) -> Vec<reads::LockerFieldMeta> {
    reader(handle)
        .run(&reads::FIELDS_OF_ITEM, &Args::new().text("item_id", ITEM))
        .expect("fields read")
        .rows
}

fn secret_input<'a>(shown: &'a wire::RoomShown, selector: &str) -> &'a wire::RoomSecret {
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the editor is ready");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| {
            let Some(wire::room_block::Kind::Form(form)) = block.kind.as_ref() else {
                return None;
            };
            form.fields
                .iter()
                .find(|field| field.selector_id == selector)
        })
        .and_then(|field| match field.input.as_ref() {
            Some(wire::room_field::Input::Secret(secret)) => Some(secret),
            _ => None,
        })
        .expect("a secret input")
}

fn rebuilt(response: &wire::RoomResponse, instance: u64) -> wire::RoomShown {
    response
        .shown
        .iter()
        .find(|shown| shown.instance == instance)
        .cloned()
        .expect("the edited room is rebuilt")
}

#[test]
fn a_secret_is_typed_into_a_write_only_input_and_an_empty_new_one_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-input");
    seed_github(&handle);

    let new_field = open(&handle, &format!("locker/item/{ITEM}/field/new"), false);
    change_text(&handle, new_field.instance, "field/label", "Reference");
    change_text(&handle, new_field.instance, "field/value/text", "member-42");
    let sealed_kind = change_option(&handle, new_field.instance, "choice/kind", "sealed");
    let input = rebuilt(&sealed_kind, new_field.instance);
    let secret = secret_input(&input, "field/value/sealed");
    assert!(secret.masked);
    assert_eq!(
        secret.accepted_seq, 0,
        "a new selector starts its own sequence"
    );
    assert!(secret.value.is_empty());
    assert!(secret.reveal_selector_id.is_empty());
    assert!(
        !format!("{sealed_kind:?}").contains("member-42"),
        "switching to sealed drops the plain draft"
    );

    let typed = change_text_seq(
        &handle,
        new_field.instance,
        "field/value/sealed",
        2,
        "member-42",
    );
    let input = rebuilt(&typed, new_field.instance);
    let secret = secret_input(&input, "field/value/sealed");
    assert_eq!(secret.accepted_seq, 2);
    assert!(
        secret.masked && secret.value.is_empty(),
        "a typed secret is not echoed back"
    );
    assert!(!format!("{typed:?}").contains("member-42"));

    change_text_seq(&handle, new_field.instance, "field/value/sealed", 3, "");
    let empty = tap(&handle, new_field.instance, "form/save");
    assert!(
        empty.shown.iter().any(|shown| shown
            .room
            .as_ref()
            .is_some_and(|room| room.key.ends_with("/field/new"))),
        "an empty new secret is refused and the editor stays"
    );
    assert!(
        fields(&handle)
            .iter()
            .all(|field| field.label != "Reference"),
        "nothing was written"
    );
}

#[test]
fn a_plain_field_is_added_edited_and_removed_and_a_secrets_label_edit_keeps_its_ciphertext() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-fields");
    seed_github(&handle);

    let new_field = open(&handle, &format!("locker/item/{ITEM}/field/new"), false);
    change_text(&handle, new_field.instance, "field/label", "Reference");
    change_text(&handle, new_field.instance, "field/value/text", "member-42");
    assert!(
        !tap(&handle, new_field.instance, "form/save")
            .shown
            .is_empty()
    );
    let added = fields(&handle)
        .into_iter()
        .find(|field| field.label == "Reference")
        .expect("the plain field was added");
    assert_eq!(added.value_text.as_deref(), Some("member-42"));

    let manager = open(&handle, &format!("locker/item/{ITEM}/fields"), false);
    let editing = first(tap(
        &handle,
        manager.instance,
        &format!("field/{}/edit", added.id),
    ));
    assert_eq!(
        editing.room.as_ref().unwrap().key,
        format!("locker/item/{ITEM}/field/{}/edit", added.id)
    );
    let changed = change_text(
        &handle,
        editing.instance,
        "field/label",
        "Account reference",
    );
    assert!(text(&first(changed)).contains("Account reference"));
    let saved = tap(&handle, editing.instance, "form/save");
    assert!(
        saved.shown[0]
            .room
            .as_ref()
            .is_some_and(|room| room.key.ends_with("/fields"))
    );
    let edited = fields(&handle)
        .into_iter()
        .find(|field| field.id == added.id)
        .expect("the field remains");
    assert_eq!(edited.label, "Account reference");
    assert_eq!(edited.value_text.as_deref(), Some("member-42"));

    let manager = open(&handle, &format!("locker/item/{ITEM}/fields"), false);
    tap(
        &handle,
        manager.instance,
        &format!("field/{}/remove", added.id),
    );
    assert!(fields(&handle).iter().all(|field| field.id != added.id));

    let password = password_field();
    let manager = open(&handle, &format!("locker/item/{ITEM}/fields"), false);
    let editing = first(tap(
        &handle,
        manager.instance,
        &format!("field/{password}/edit"),
    ));
    change_text(&handle, editing.instance, "field/label", "Primary password");
    tap(&handle, editing.instance, "form/save");
    let kept = fields(&handle)
        .into_iter()
        .find(|field| field.id == password)
        .expect("the sealed field remains");
    assert_eq!(kept.kind, "sealed");
    assert_eq!(kept.label, "Primary password");
    assert!(
        kept.value_text.is_none(),
        "a secret has no plaintext column"
    );
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, &password)
            .expect("still decrypts")
            .as_str(),
        PASSWORD
    );
}

#[test]
fn a_secret_keeps_its_exact_bytes_and_one_too_long_is_refused_without_an_echo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-bytes");
    seed_github(&handle);
    let password = password_field();
    let fields_key = format!("locker/item/{ITEM}/fields");
    let edit = |handle: &Handle| {
        let manager = open(handle, &fields_key, false);
        first(tap(
            handle,
            manager.instance,
            &format!("field/{password}/edit"),
        ))
    };

    let editor = edit(&handle);
    let spaced = format!("  {}  ", "s".repeat(512));
    let typed = change_text(&handle, editor.instance, "field/value/sealed", &spaced);
    let input = rebuilt(&typed, editor.instance);
    let secret = secret_input(&input, "field/value/sealed");
    assert!(secret.masked);
    assert!(
        secret.value.is_empty(),
        "the typed secret is not echoed to the shell"
    );
    assert!(
        secret.reveal_selector_id.is_empty(),
        "a write-only input has no reveal"
    );
    assert!(!format!("{typed:?}").contains(&spaced));
    tap(&handle, editor.instance, "form/save");
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, &password)
            .expect("reveals")
            .as_str(),
        spaced,
        "leading and trailing spaces survive the editor, the sealing and the reveal"
    );

    let editor = edit(&handle);
    let too_long = "x".repeat(100 * 1024);
    change_text(&handle, editor.instance, "field/value/sealed", &too_long);
    let refused = tap(&handle, editor.instance, "form/save");
    assert!(refused.shown.iter().any(|shown| {
        shown
            .room
            .as_ref()
            .is_some_and(|room| room.key.ends_with(&format!("/field/{password}/edit")))
    }));
    assert!(!format!("{refused:?}").contains(&too_long));
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, &password)
            .expect("unchanged")
            .as_str(),
        spaced,
        "the refused save changed nothing"
    );
}

#[test]
fn a_plaintext_secret_is_refused_by_the_vault_and_never_becomes_a_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-plaintext");
    seed_github(&handle);

    let outcome = handle
        .command(
            "locker.set_field",
            &json!({
                "item_id": ITEM,
                "field_id": "01900000-0000-7000-8000-000000000103",
                "label": "Unsafe",
                "kind": "sealed",
                "value": "plaintext must never be stored"
            }),
            "plaintext-field-refusal",
        )
        .expect("the submission is checked");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Failed);
    assert_eq!(
        outcome.predicate.as_deref(),
        Some("field_is_well_formed_and_sealed_when_secret")
    );
    assert!(fields(&handle).iter().all(|field| field.label != "Unsafe"));
}

#[test]
fn the_item_page_hides_secrets_until_revealed_and_hides_them_again_on_leaving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-page");
    seed_github(&handle);
    let password = password_field();
    let key = format!("locker/item/{ITEM}");

    let page = open(&handle, &key, true);
    let drawn = text(&page);
    for expected in [
        "fact \"Username\" \"alex\"",
        &format!("fact \"Password\" \"{DOTS}\" kind=secret sealed"),
        &format!("fact \"Recovery code\" \"{DOTS}\" kind=secret sealed"),
        "fact \"Tags\" \"dev · work\"",
    ] {
        assert!(
            drawn.contains(expected),
            "missing {expected:?} in:\n{drawn}"
        );
    }
    assert!(!drawn.contains(PASSWORD), "hidden until revealed");
    assert!(!drawn.contains("1234-5678"));

    let revealed = shown_at(
        &tap(&handle, page.instance, &format!("field/{password}/reveal")),
        &key,
    );
    assert!(text(&revealed).contains(&format!(
        "fact \"Password\" \"{PASSWORD}\" kind=secret copy=#field/{password}/copy reveal=#field/{password}/hide"
    )));
    let other = shown_at(
        &tap(
            &handle,
            revealed.instance,
            &format!("field/{RECOVERY}/reveal"),
        ),
        &key,
    );
    assert!(
        text(&other).contains(PASSWORD),
        "a reveal never times out and a rebuild keeps it"
    );

    let hidden = shown_at(
        &tap(&handle, other.instance, &format!("field/{password}/hide")),
        &key,
    );
    assert!(text(&hidden).contains(&format!("fact \"Password\" \"{DOTS}\"")));
    assert!(!text(&hidden).contains(PASSWORD));

    let revealed = shown_at(
        &tap(
            &handle,
            hidden.instance,
            &format!("field/{password}/reveal"),
        ),
        &key,
    );
    assert!(text(&revealed).contains(PASSWORD));
    let versions = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    let back = shown_at(&tap(&handle, versions.instance, "back"), &key);
    assert!(
        !text(&back).contains(PASSWORD),
        "leaving the item hides what it showed"
    );
}

#[test]
fn replacing_a_secret_while_it_is_revealed_leaves_the_item_masked_on_return() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-replace");
    seed_github(&handle);
    let password = password_field();
    let key = format!("locker/item/{ITEM}");

    let detail = open(&handle, &key, true);
    first(tap(
        &handle,
        detail.instance,
        &format!("field/{password}/reveal"),
    ));
    let manager = open(&handle, &format!("locker/item/{ITEM}/fields"), false);
    let editor = first(tap(
        &handle,
        manager.instance,
        &format!("field/{password}/edit"),
    ));
    change_text(
        &handle,
        editor.instance,
        "field/value/sealed",
        "replacement secret",
    );
    tap(&handle, editor.instance, "form/save");

    let returned = first(tap(&handle, manager.instance, "back"));
    let shown = text(&returned);
    assert!(
        !shown.contains(PASSWORD),
        "the replaced value is not cached"
    );
    assert!(
        !shown.contains("replacement secret"),
        "the new value is not shown unasked"
    );
    let revealed = first(tap(
        &handle,
        returned.instance,
        &format!("field/{password}/reveal"),
    ));
    assert!(text(&revealed).contains("replacement secret"));
}

#[test]
fn the_editor_saves_every_field_in_one_form_and_an_untouched_secret_keeps_its_ciphertext() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-editor");
    seed_github(&handle);
    let password = password_field();

    open(&handle, &format!("locker/item/{ITEM}"), true);
    let form = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    assert!(
        !text(&form).contains(PASSWORD),
        "a secret is never sent to the form"
    );
    change_text(&handle, form.instance, "field/username", "alex.k");
    change_text(&handle, form.instance, "field/password", "n3w-Secret!");
    change_text(&handle, form.instance, "field/tags", "work, home");
    super::room_support::room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: form.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: "field/compromised".to_owned(),
                    seq: 1,
                    value: Some(wire::room_change::Value::Flag(true)),
                })),
            }),
        }),
    );
    let saved = tap(&handle, form.instance, "form/save");
    assert!(
        saved.shown.iter().all(|shown| shown
            .room
            .as_ref()
            .is_none_or(|room| room.status_line.as_ref().is_none_or(|line| !line.refused))),
        "the save commits: {saved:?}"
    );

    let fields = fields(&handle);
    let username = fields
        .iter()
        .find(|field| field.field_key.as_deref() == Some("username"))
        .expect("username kept");
    assert_eq!(username.value_text.as_deref(), Some("alex.k"));
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, &password)
            .expect("decrypts")
            .as_str(),
        "n3w-Secret!"
    );
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, RECOVERY)
            .expect("untouched")
            .as_str(),
        "1234-5678",
        "an untouched secret keeps its ciphertext"
    );
    let item = reader(&handle)
        .run(&reads::ITEM_BY_ID, &Args::new().text("id", ITEM))
        .expect("item read")
        .rows
        .remove(0);
    assert!(item.compromised, "Mark as compromised saves");
    let mut tags: Vec<String> = reader(&handle)
        .run(&reads::ITEM_TAGS, &Args::new().text("id", ITEM))
        .expect("tags read")
        .rows
        .into_iter()
        .map(|tag| tag.title)
        .collect();
    tags.sort();
    assert_eq!(tags, ["home", "work"]);
}

#[test]
fn a_new_item_seals_its_password_against_its_own_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-secrets-new");

    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    change_text(&handle, form.instance, "field/title", "Bank");
    change_text(&handle, form.instance, "field/username", "ada");
    change_text(&handle, form.instance, "field/password", "s3cret");
    change_text(&handle, form.instance, "field/url", "bank.example");
    tap(&handle, form.instance, "form/save");

    let item = reader(&handle)
        .run(&reads::ITEMS, &Args::new())
        .expect("items read")
        .rows
        .into_iter()
        .find(|item| item.title == "Bank")
        .expect("the new item exists");
    assert_eq!(item.username.as_deref(), Some("ada"));
    assert_eq!(
        handle
            .locker_reveal_field(&item.id, &field_id_of(&item.id, "password"))
            .expect("sealed against its own field")
            .as_str(),
        "s3cret"
    );
}
