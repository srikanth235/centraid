//! One Locker journey: a closed Locker draws no secret, however it is reached, and one that was
//! open draws none again once the app leaves the foreground. What the lock and its idle limit do
//! is tested in `crates/core/tests/suite/locker_session.rs`.

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_screens::room::snapshot;
use centraid_vault::commands::locker::field_id_of;

use super::room_support::{
    add_login, background, cancelled, first, foreground, open, passed, phone, refused, tap, text,
    unlock_wall,
};

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const SECRET: &str = "never-render-this-secret";

#[test]
fn a_closed_locker_draws_no_secret_and_an_open_one_draws_none_after_leaving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-journey");
    handle.locker_unlock().expect("unlock to seed");
    let field = field_id_of(ITEM, "password");
    add_login(&handle, ITEM, "GitHub", &field, SECRET);
    handle.locker_lock().expect("lock");

    let wall = open(&handle, "locker", true);
    let room = wall.room.as_ref().expect("room");
    assert!(
        room.secure && room.search.is_none(),
        "the wall is secure and unsearchable"
    );
    snapshot::assert_room("locker_locked", room);
    let deep = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert_eq!(
        deep.room.as_ref().unwrap().key,
        "locker",
        "a deep link lands on the wall"
    );
    assert!(!format!("{deep:?}").contains("GitHub"));

    let wall = open(&handle, "locker", true);
    for answer in [refused(), cancelled()] {
        let still = unlock_wall(&handle, &wall, answer);
        assert!(still.room.as_ref().unwrap().secure);
        assert!(
            !text(&still).contains("GitHub"),
            "a refused or cancelled check shows nothing"
        );
    }

    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());
    let detail = open(&handle, &format!("locker/item/{ITEM}"), false);
    assert!(
        !text(&detail).contains(SECRET),
        "a secret stays masked until revealed"
    );
    let revealed = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(text(&revealed).contains(SECRET));

    let left = background(&handle);
    assert!(
        !format!("{left:?}").contains(SECRET),
        "backgrounding wipes the revealed value from every room"
    );
    let back = foreground(&handle);
    assert!(back.shown.iter().all(|shown| !text(shown).contains(SECRET)));
    let gated = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert_eq!(
        gated.room.as_ref().unwrap().key,
        "locker",
        "reopening waits for a fresh check"
    );
    assert!(!format!("{gated:?}").contains(SECRET));
}

#[test]
fn the_login_editor_lists_its_fields_in_the_boards_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-editor");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "GitHub",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());

    let editor = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    let room = editor.room.as_ref().expect("room");
    assert!(room.secure);
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    let form = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => Some(form),
            _ => None,
        })
        .expect("a form");
    let labels: Vec<&str> = form
        .fields
        .iter()
        .map(|field| field.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Title",
            "Username",
            "Password",
            "Address",
            "One-time code",
            "Notes",
            "Recovery codes",
            "Website matching",
            "Ask before showing",
            "Tags",
            "Mark as compromised",
        ]
    );
    assert!(!format!("{room:?}").contains(SECRET));
}
