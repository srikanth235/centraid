//! Locker's item page, one-form editor and home as `LockerItem`, `LockerEditor`, `Locker` and
//! `MoreMenu` draw them (#1214, P22).

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::locker as reads;
use centraid_domain::read::{Args, Reader};
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::{RoomRuntime, snapshot};
use centraid_vault::clock::{FixedClock, SeededIds};
use centraid_vault::commands::locker::field_id_of;
use serde_json::{Value, json};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000; // Thu 26 Nov 2026
const ITEM: &str = "019a7711-3333-7333-8333-000000000101";
const URL_FIELD: &str = "019a7711-3333-7333-8333-000000000102";
const RECOVERY_FIELD: &str = "019a7711-3333-7333-8333-000000000103";
const PASSWORD: &str = "v7#Lq9-tmZ2!pR";
const DOTS: &str = "••••••••••••";

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("locker-item")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle.attach_rooms(Arc::new(RoomRuntime::new(
        centraid_screens::room::shell::registry(),
    )));
    handle.locker_unlock().expect("unlock Locker");
    handle
}

fn command(handle: &Handle, name: &str, input: Value) {
    let outcome = handle
        .command(name, &input, &format!("seed-{name}-{input}"))
        .expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn seal(handle: &Handle, field_id: &str, secret: &str) -> (String, String) {
    handle
        .locker_seal_field(field_id, secret)
        .expect("Core seals against the field's id")
}

/// A login drawn as `LockerItem`: username, password, address, a recovery code, a memo, a
/// passkey and two tags.
fn seed_github(handle: &Handle) {
    let password_id = field_id_of(ITEM, "password");
    let notes_id = field_id_of(ITEM, "notes");
    let (password, key_id) = seal(handle, &password_id, PASSWORD);
    let (notes, _) = seal(handle, &notes_id, "2FA on the phone app.");
    let (recovery, _) = seal(handle, RECOVERY_FIELD, "1234-5678");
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
                { "field_id": notes_id, "field_key": "notes", "label": "Notes", "kind": "sealed", "value": notes, "key_id": key_id },
                { "field_id": RECOVERY_FIELD, "label": "Recovery code", "kind": "sealed", "value": recovery, "key_id": key_id }
            ]
        }),
    );
    command(
        handle,
        "locker.set_passkey",
        json!({ "item_id": ITEM, "rp_id": "github.com", "display_name": "MacBook" }),
    );
    command(handle, "tag.add", json!({ "ids": [ITEM], "label": "work" }));
    command(handle, "tag.add", json!({ "ids": [ITEM], "label": "dev" }));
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

fn shown_at(response: &wire::RoomResponse, key: &str) -> wire::RoomShown {
    response
        .shown
        .iter()
        .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
        .cloned()
        .unwrap_or_else(|| panic!("room {key} not shown: {response:?}"))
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
    shown_at(&response, key)
}

fn send(
    handle: &Handle,
    shown: &wire::RoomShown,
    kind: wire::room_event::Kind,
) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn tap(handle: &Handle, shown: &wire::RoomShown, selector_id: &str) -> wire::RoomResponse {
    send(
        handle,
        shown,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector_id.to_owned(),
        }),
    )
}

fn change(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector_id: &str,
    value: wire::room_change::Value,
) -> wire::RoomShown {
    let response = send(
        handle,
        shown,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq: 1,
            value: Some(value),
        }),
    );
    response
        .shown
        .into_iter()
        .find(|next| next.instance == shown.instance)
        .unwrap_or_else(|| shown.clone())
}

fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("room"))
}

fn fields(handle: &Handle) -> Vec<reads::LockerFieldMeta> {
    reader(handle)
        .run(&reads::FIELDS_OF_ITEM, &Args::new().text("item_id", ITEM))
        .expect("fields read")
        .rows
}

fn reader(handle: &Handle) -> Reader {
    Reader::open(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("vault path"),
    )
    .expect("reader")
}

#[test]
fn the_item_page_draws_the_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_github(&handle);
    let password_id = field_id_of(ITEM, "password");

    let page = open(&handle, &format!("locker/item/{ITEM}"), true);
    let drawn = text(&page);
    for expected in [
        "key verb \"Edit\" #key/edit",
        "line \"Login · never used\"",
        &format!("fact \"Password\" \"{DOTS}\" kind=secret sealed"),
        "fact \"Username\" \"alex\"",
        "fact \"Address\" \"github.com/login\" kind=link",
        "prose \"Lock Locker to hide revealed values. Copies stay until they expire.\"",
        "fact \"Passkey\" \"Stored · MacBook\"",
        &format!("fact \"Recovery code\" \"{DOTS}\" kind=secret sealed"),
        &format!("fact \"Notes\" \"{DOTS}\" kind=secret sealed"),
        "fact \"Tags\" \"dev · work\"",
        "prose \"Created 26 Nov 2026 · Password changed 26 Nov 2026\"",
    ] {
        assert!(
            drawn.contains(expected),
            "missing {expected:?} in:\n{drawn}"
        );
    }
    assert!(
        !drawn.contains("2FA on the phone app."),
        "sealed notes are hidden until revealed: {drawn}"
    );
    assert!(
        !drawn.contains("#section/fields"),
        "the board's item page has no Fields section: {drawn}"
    );
    assert!(!drawn.contains(PASSWORD), "hidden until revealed");

    let revealed = shown_at(
        &tap(&handle, &page, &format!("field/{password_id}/reveal")),
        &format!("locker/item/{ITEM}"),
    );
    let drawn = text(&revealed);
    assert!(
        drawn.contains(&format!(
            "fact \"Password\" \"{PASSWORD}\" kind=secret copy=#field/{password_id}/copy reveal=#field/{password_id}/hide"
        )),
        "a revealed value shows with its Hide key: {drawn}"
    );

    let hidden = shown_at(
        &tap(&handle, &revealed, &format!("field/{password_id}/hide")),
        &format!("locker/item/{ITEM}"),
    );
    let drawn = text(&hidden);
    assert!(drawn.contains(&format!("fact \"Password\" \"{DOTS}\"")));
    assert!(!drawn.contains(PASSWORD));
}

#[test]
fn a_revealed_value_stays_until_hide_or_leaving_and_never_times_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_github(&handle);
    let password_id = field_id_of(ITEM, "password");
    let key = format!("locker/item/{ITEM}");

    let page = open(&handle, &key, true);
    let revealed = shown_at(
        &tap(&handle, &page, &format!("field/{password_id}/reveal")),
        &key,
    );
    let again = shown_at(
        &tap(
            &handle,
            &revealed,
            &format!("field/{RECOVERY_FIELD}/reveal"),
        ),
        &key,
    );
    assert!(
        text(&again).contains(PASSWORD),
        "no auto-hide: a rebuild keeps the reveal (O-8)"
    );

    let versions = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    let back = shown_at(&tap(&handle, &versions, "back"), &key);
    assert!(
        !text(&back).contains(PASSWORD),
        "leaving the item hides what it showed (O-8)"
    );
}

#[test]
fn the_editor_is_one_form_with_every_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_github(&handle);
    let password_id = field_id_of(ITEM, "password");

    open(&handle, &format!("locker/item/{ITEM}"), true);
    let form = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    let drawn = text(&form);
    for expected in [
        "prose \"Secrets are encrypted when you save. Type to replace a secret.\"",
        "\"Title\"",
        "\"Username\"",
        "\"Password\"",
        "\"Address\"",
        "\"One-time code\"",
        "\"Notes\"",
        "\"Tags\"",
        "Separate tags with commas.",
        "\"Mark as compromised\"",
    ] {
        assert!(
            drawn.contains(expected),
            "missing {expected:?} in:\n{drawn}"
        );
    }
    assert!(
        !drawn.contains(PASSWORD),
        "a secret is never sent to the form"
    );

    let form = change(
        &handle,
        &form,
        "field/username",
        wire::room_change::Value::Text("alex.k".to_owned()),
    );
    let form = change(
        &handle,
        &form,
        "field/password",
        wire::room_change::Value::Text("n3w-Secret!".to_owned()),
    );
    let form = change(
        &handle,
        &form,
        "field/tags",
        wire::room_change::Value::Text("work, home".to_owned()),
    );
    let form = change(
        &handle,
        &form,
        "field/compromised",
        wire::room_change::Value::Flag(true),
    );
    let saved = tap(&handle, &form, "form/save");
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
            .locker_reveal_field(ITEM, &password_id)
            .expect("new password decrypts")
            .as_str(),
        "n3w-Secret!"
    );
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, RECOVERY_FIELD)
            .expect("an untouched secret keeps its ciphertext")
            .as_str(),
        "1234-5678"
    );
    let item = reader(&handle)
        .run(&reads::ITEM_BY_ID, &Args::new().text("id", ITEM))
        .expect("item read")
        .rows
        .remove(0);
    assert!(item.compromised, "Mark as compromised saves");
    let tags: Vec<String> = reader(&handle)
        .run(&reads::ITEM_TAGS, &Args::new().text("id", ITEM))
        .expect("tags read")
        .rows
        .into_iter()
        .map(|tag| tag.title)
        .collect();
    let mut tags = tags;
    tags.sort();
    assert_eq!(tags, ["home", "work"]);
}

#[test]
fn a_new_item_saves_its_fields_in_one_form() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());

    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    let form = change(
        &handle,
        &form,
        "field/title",
        wire::room_change::Value::Text("Bank".to_owned()),
    );
    let form = change(
        &handle,
        &form,
        "field/username",
        wire::room_change::Value::Text("ada".to_owned()),
    );
    let form = change(
        &handle,
        &form,
        "field/password",
        wire::room_change::Value::Text("s3cret".to_owned()),
    );
    let form = change(
        &handle,
        &form,
        "field/url",
        wire::room_change::Value::Text("bank.example".to_owned()),
    );
    tap(&handle, &form, "form/save");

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
            .expect("the password is sealed against its own field")
            .as_str(),
        "s3cret"
    );
}

#[test]
fn home_draws_tiles_and_starred_with_more_as_the_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_github(&handle);
    command(
        &handle,
        "locker.add_item",
        json!({ "item_id": "019a7711-3333-7333-8333-000000000201", "type": "login", "title": "Zerodha" }),
    );
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [ITEM] }),
    );

    let home = open(&handle, "locker", true);
    let drawn = text(&home);
    assert!(drawn.contains("Starred"), "{drawn}");
    assert!(
        !drawn.contains("#section/items") && !drawn.contains("#section/recent"),
        "home is tiles and Starred, no extra list (LO-3, O-8): {drawn}"
    );
    assert!(
        drawn.contains("sym=\"Digits\""),
        "Codes tile is 123: {drawn}"
    );
    let more: Vec<&str> = drawn
        .lines()
        .filter(|line| line.trim_start().starts_with("item \"") && line.contains("#more/"))
        .map(str::trim)
        .collect();
    assert_eq!(
        more,
        [
            "item \"Trash\" secondary=\"30 days, then erased\" sym=\"Trash\" chevron #more/trash",
            "item \"Export\" secondary=\"Unencrypted file\" sym=\"Upload\" chevron #more/export",
            "item \"Expiry alerts\" secondary=\"Before a card or document expires\" sym=\"Bell\" chevron #more/alerts",
            "item \"Lock\" secondary=\"Cover every item now\" sym=\"Lock\" #more/lock",
        ],
        "{drawn}"
    );

    let all = shown_at(&tap(&handle, &home, "tile/all"), "locker");
    let drawn = text(&all);
    assert!(
        drawn.contains("GitHub") && drawn.contains("Zerodha"),
        "All lists every item: {drawn}"
    );
}

#[test]
fn reprompt_gate_and_url_match_mode_are_surfaced_and_saved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_github(&handle);
    let password_id = field_id_of(ITEM, "password");

    let edit = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    let drawn = text(&edit);
    assert!(drawn.contains("#field/reprompt"), "{drawn}");
    assert!(drawn.contains("#field/url_match_mode"), "{drawn}");

    let edit = change(
        &handle,
        &edit,
        "field/reprompt",
        wire::room_change::Value::Flag(true),
    );
    let edit = change(
        &handle,
        &edit,
        "field/url_match_mode",
        wire::room_change::Value::Option("exact".to_owned()),
    );
    tap(&handle, &edit, "form/save");

    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    let detail_text = text(&detail);
    assert!(
        detail_text.contains("Ask before showing"),
        "reprompt chip missing:\n{detail_text}"
    );
    assert!(
        detail_text.contains("Address · Exact"),
        "url match_mode missing:\n{detail_text}"
    );

    let reveal_resp = tap(&handle, &detail, &format!("field/{password_id}/reveal"));
    let owner_check = reveal_resp
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel
            )
        })
        .expect("reprompt item gates reveal with OwnerCheck");
    let unlocked = room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: detail.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: owner_check.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Owner(
                            wire::ShellOwner {
                                passed: true,
                                ..Default::default()
                            },
                        )),
                    },
                )),
            }),
        }),
    );
    let revealed = shown_at(&unlocked, &format!("locker/item/{ITEM}"));
    assert!(text(&revealed).contains(PASSWORD));

    let url_meta = fields(&handle)
        .into_iter()
        .find(|f| f.id == URL_FIELD)
        .expect("url field");
    assert_eq!(url_meta.match_mode.as_deref(), Some("exact"));
}
