//! The Locker wall: the phone's owner check opens it, anything that leaves or backgrounds
//! Locker closes it again, and a closed Locker shows nothing of what it holds.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::locker as reads;
use centraid_domain::read::Args;
use centraid_vault::clock::FixedClock;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    NOW, add_login, background, cancelled, cancels_owner_prompt, change_text, command, first,
    foreground, key_of, open, owner_answer, owner_prompt, passed, phone, phone_at, reader, refused,
    shown_at, tap, text, unlock_wall,
};

const ITEM: &str = "01900000-0000-7000-8000-000000000101";
const SECRET: &str = "correct horse battery staple";

fn field() -> String {
    field_id_of(ITEM, "password")
}

fn locked_phone(dir: &std::path::Path, ids: &str) -> Handle {
    let handle = phone(dir, ids);
    handle.locker_unlock().expect("unlock to seed");
    add_login(&handle, ITEM, "Bank login", &field(), SECRET);
    handle.locker_lock().expect("lock again");
    handle
}

fn failed_unlocks(handle: &Handle) -> u32 {
    handle
        .with_vault(|vault| Ok(vault.locker_failed_unlocks()?.0))
        .expect("failed count")
}

fn is_wall(shown: &wire::RoomShown) -> bool {
    let room = shown.room.as_ref().expect("room");
    room.key == "locker" && room.secure
}

#[test]
fn a_refused_or_cancelled_owner_check_leaves_locker_locked_and_only_a_refusal_counts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-owner");

    let deep_link = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert!(is_wall(&deep_link), "a locked deep link lands on the wall");
    assert!(!text(&deep_link).contains("Bank login"));

    let wall = open(&handle, "locker", true);
    let ask = tap(&handle, wall.instance, "wall/unlock");
    let effect = owner_prompt(&ask).expect("unlock asks the phone owner");
    let after_cancel = first(owner_answer(&handle, wall.instance, effect, cancelled()));
    assert!(is_wall(&after_cancel));
    assert_eq!(
        failed_unlocks(&handle),
        0,
        "cancelling is not a failed unlock"
    );

    let failed = unlock_wall(&handle, &after_cancel, refused());
    assert!(is_wall(&failed), "a refused check keeps the wall");
    assert!(!text(&failed).contains("Bank login"));
    assert_eq!(failed_unlocks(&handle), 1);
    assert!(
        is_wall(&open(&handle, &format!("locker/item/{ITEM}"), true)),
        "a deep link stays gated after a refusal"
    );

    let wall = open(&handle, "locker", true);
    let contradictory = unlock_wall(
        &handle,
        &wall,
        wire::ShellOwner {
            passed: true,
            cancelled: true,
            ..Default::default()
        },
    );
    assert!(
        is_wall(&contradictory),
        "passed and cancelled together never unlock"
    );
    assert!(!handle.locker_unlocked());
    assert_eq!(
        failed_unlocks(&handle),
        1,
        "a cancellation is not counted as a refusal"
    );

    let wall = open(&handle, "locker", true);
    let unlocked = unlock_wall(&handle, &wall, passed());
    assert!(handle.locker_unlocked());
    let all = first(tap(&handle, unlocked.instance, "tile/all"));
    assert!(text(&all).contains("Bank login"));
}

#[test]
fn leaving_locker_cancels_a_pending_owner_check_and_ignores_its_late_success() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-cover");

    let wall = open(&handle, "locker", true);
    let pending = tap(&handle, wall.instance, "wall/unlock");
    let effect = owner_prompt(&pending).expect("pending owner check");
    let away = super::room_support::room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "notes".to_owned(),
            tab: "home".to_owned(),
            ..Default::default()
        }),
    );
    assert!(away.secure_epoch > pending.secure_epoch);
    assert!(
        cancels_owner_prompt(&away, effect),
        "leaving cancels the prompt with a fresh effect id"
    );
    let late = owner_answer(&handle, wall.instance, effect, passed());
    assert_eq!(late.secure_epoch, away.secure_epoch);
    assert!(
        late.shown.is_empty(),
        "a covered wall ignores the late answer"
    );
    assert!(
        !handle.locker_unlocked(),
        "the late success unlocked nothing"
    );
}

#[test]
fn backgrounding_cancels_a_pending_owner_check_and_a_late_success_never_unlocks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-background-prompt");

    let wall = open(&handle, "locker", true);
    let pending = tap(&handle, wall.instance, "wall/unlock");
    let effect = owner_prompt(&pending).expect("pending owner check");
    let backgrounded = background(&handle);
    assert!(backgrounded.secure_epoch > pending.secure_epoch);
    assert!(cancels_owner_prompt(&backgrounded, effect));
    assert!(
        !backgrounded.effects.iter().any(|effect| matches!(
            effect.kind.as_ref(),
            Some(wire::shell_effect::Kind::ClipboardCopy(copy)) if copy.clear_owned
        )),
        "backgrounding leaves a copy to its own expiry"
    );
    let covered = backgrounded
        .shown
        .iter()
        .find(|shown| is_wall(shown))
        .expect("an authoritative wall");

    let late = owner_answer(&handle, covered.instance, effect, passed());
    assert!(!handle.locker_unlocked());
    assert_eq!(late.secure_epoch, backgrounded.secure_epoch);

    let returned = foreground(&handle);
    let wall = returned
        .shown
        .iter()
        .find(|shown| is_wall(shown))
        .expect("foreground rebuilds the wall");
    let again = owner_answer(&handle, wall.instance, effect, passed());
    assert!(
        again.shown.is_empty(),
        "the old prompt token cannot be replayed"
    );
    assert!(!handle.locker_unlocked());

    let unlocked = unlock_wall(&handle, wall, passed());
    assert!(handle.locker_unlocked(), "a fresh check does unlock");
    assert!(!is_wall(&unlocked) || text(&unlocked).contains("Lock now"));
}

#[test]
fn backgrounding_wipes_a_reveal_and_an_unsaved_secret_and_a_deep_link_waits_for_a_fresh_check() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-background");
    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    let field = field();

    let manager = open(&handle, &format!("locker/item/{ITEM}/fields"), false);
    let editor = first(tap(
        &handle,
        manager.instance,
        &format!("field/{field}/edit"),
    ));
    change_text(
        &handle,
        editor.instance,
        "field/value/sealed",
        "unsaved secret draft",
    );
    let backgrounded = background(&handle);
    assert!(
        backgrounded.shown.iter().any(is_wall),
        "backgrounding replaces the editor with the wall"
    );
    assert!(
        !format!("{backgrounded:?}").contains("unsaved secret draft"),
        "an unsaved secret is not kept"
    );
    foreground(&handle);
    assert!(
        handle
            .device()
            .expect("device")
            .list("draft.")
            .expect("keys")
            .is_empty(),
        "Locker never writes a draft to disk"
    );

    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert!(!text(&detail).contains(SECRET));
    let revealed = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(text(&revealed).contains(SECRET));

    let backgrounded = background(&handle);
    assert!(backgrounded.shown.iter().any(is_wall));
    assert!(
        !format!("{backgrounded:?}").contains(SECRET),
        "the background response carries no revealed value"
    );
    let returned = foreground(&handle);
    assert!(
        returned
            .shown
            .iter()
            .filter(|shown| is_wall(shown))
            .all(|shown| !text(shown).contains(SECRET))
    );

    let gated = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert!(
        is_wall(&gated),
        "a deep link stays gated until a fresh owner check"
    );
    assert!(!format!("{gated:?}").contains(SECRET));
    unlock_wall(&handle, &gated, passed());
    let reopened = open(&handle, &format!("locker/item/{ITEM}"), false);
    assert!(
        !text(&reopened).contains(SECRET),
        "unlocking again does not restore the earlier reveal"
    );
    let again = first(tap(
        &handle,
        reopened.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(
        text(&again).contains(SECRET),
        "a fresh check permits an explicit reveal"
    );
}

#[test]
fn a_copy_leases_the_clipboard_and_lock_clears_only_lockers_own_copy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-copy");
    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    let field = field();

    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    let revealed = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    let copied = tap(&handle, revealed.instance, &format!("field/{field}/copy"));
    let copy = copied
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::ClipboardCopy(copy)) => Some(copy),
            _ => None,
        })
        .expect("a copy goes through the clipboard lease effect");
    assert_eq!(copy.text, SECRET);
    assert!(copy.sealed);
    assert_eq!(copy.lease_s, 30);
    let done = owner_effect_done(&handle, revealed.instance, copied.effects[0].effect_id);
    assert!(text(&first(done)).contains("Copied"));
    let item = reader(&handle)
        .run(&reads::ITEM_BY_ID, &Args::new().text("id", ITEM))
        .expect("item read")
        .rows
        .remove(0);
    assert!(item.last_used_at.is_some(), "a copy counts as use");

    let locked = tap(&handle, revealed.instance, "menu/lock");
    let clear = locked
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::ClipboardCopy(copy)) if copy.clear_owned => Some(copy),
            _ => None,
        })
        .expect("Lock clears the clipboard copy Locker owns");
    assert!(clear.text.is_empty());
    assert!(!clear.owner_vault_id.is_empty());
    assert!(!handle.locker_unlocked());
    assert!(is_wall(&first(locked)));
}

fn owner_effect_done(handle: &Handle, instance: u64, effect_id: u64) -> wire::RoomResponse {
    super::room_support::room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Done(wire::ShellDone {})),
                    },
                )),
            }),
        }),
    )
}

#[test]
fn starred_items_and_lock_now_sit_on_lockers_home_and_search_keeps_them() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-home");
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [ITEM] }),
        "star-locker-item",
    );

    let wall = open(&handle, "locker", true);
    let unlocked = unlock_wall(&handle, &wall, passed());
    let home = text(&unlocked);
    assert!(home.contains("Starred"), "{home}");
    assert!(home.contains("Lock now"), "{home}");

    let opened = tap(&handle, unlocked.instance, "band/search");
    let room = shown_at(&opened, "locker");
    let search = room
        .room
        .as_ref()
        .unwrap()
        .search
        .as_ref()
        .expect("search slot");
    assert!(
        search.ask.is_none(),
        "Locker search never asks the assistant"
    );
    assert!(search.recent.is_empty(), "Locker search remembers nothing");

    let searched = change_text(&handle, room.instance, &search.selector_id, "Bank");
    let searched = settle(&handle, shown_at(&searched, "locker"));
    let shown = text(&searched);
    assert!(shown.contains("Bank login"), "{shown}");
    assert!(
        shown.contains("Lock now"),
        "search keeps the lock action: {shown}"
    );

    let locked = tap(&handle, searched.instance, "key/lock");
    assert!(
        locked.shown.iter().any(|shown| shown
            .room
            .as_ref()
            .is_some_and(|room| room.key == "locker" && text(shown).contains("Unlock"))),
        "Lock now locks Locker"
    );
    assert!(!handle.locker_unlocked());
}

fn settle(handle: &Handle, mut shown: wire::RoomShown) -> wire::RoomShown {
    let pending = |shown: &wire::RoomShown| {
        shown
            .room
            .as_ref()
            .and_then(|room| room.search.as_ref())
            .is_some_and(|search| search.feedback == "Searching…")
    };
    for _ in 0..10_000 {
        if !pending(&shown) {
            break;
        }
        let event = handle
            .next_event(std::time::Duration::from_secs(60))
            .expect("event queue")
            .expect("the search worker answers");
        if let Some(wire::event::Kind::Room(next)) = event.kind
            && next.instance == shown.instance
            && next.revision >= shown.revision
        {
            shown = *next;
        }
    }
    shown
}

#[test]
fn emptying_lockers_trash_leaves_notes_trash_alone() {
    const NOTE: &str = "01900000-0000-7000-8000-000000000109";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = locked_phone(dir.path(), "locker-wall-trash");
    command(
        &handle,
        "note.create",
        json!({ "id": NOTE, "title": "Keep this note", "body": "still here" }),
        "seed-note",
    );
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [ITEM, NOTE] }),
        "trash-both",
    );

    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    let trash = open(&handle, "locker/trash", false);
    assert!(trash.room.as_ref().expect("trash").secure);
    assert!(text(&trash).contains("Bank login"));
    let confirm = shown_at(
        &tap(&handle, trash.instance, "trash/empty"),
        "locker/trash/empty",
    );
    assert!(confirm.room.as_ref().expect("confirm").secure);
    let emptied = tap(&handle, confirm.instance, "confirm/yes");
    assert!(
        emptied
            .shown
            .iter()
            .any(|shown| key_of(shown) == "locker/trash"),
        "the trash is rebuilt after one confirmed command"
    );

    let reader = reader(&handle);
    assert!(
        reader
            .run(&reads::TRASH, &Args::new())
            .expect("Locker trash")
            .rows
            .is_empty()
    );
    assert!(
        reader
            .run(&centraid_domain::apps::notes::TRASH, &Args::new())
            .expect("Notes trash")
            .rows
            .iter()
            .any(|row| row.id == NOTE),
        "emptying Locker's trash did not touch Notes'"
    );
}

#[test]
fn an_idle_locker_locks_itself_and_use_keeps_it_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "locker-wall-idle", clock.clone());
    handle.locker_unlock().expect("unlock");
    add_login(&handle, ITEM, "Bank login", &field(), SECRET);
    let field = field();
    let minutes = |n: i64| n * 60 * 1_000;

    clock.advance_ms(minutes(4));
    assert!(handle.locker_unlocked());
    assert!(handle.locker_reveal_field(ITEM, &field).is_ok());
    clock.advance_ms(minutes(4));
    assert!(handle.locker_unlocked(), "a reveal counts as use");

    clock.advance_ms(minutes(5));
    assert!(!handle.locker_unlocked(), "five idle minutes lock Locker");
    assert!(handle.locker_reveal_field(ITEM, &field).is_err());

    handle.locker_unlock().expect("unlock again");
    open(&handle, "locker", true);
    let item = open(&handle, &format!("locker/item/{ITEM}"), false);
    let revealed = tap(&handle, item.instance, &format!("field/{field}/reveal"));
    assert!(format!("{revealed:?}").contains(SECRET));

    clock.advance_ms(minutes(5));
    let after = tap(&handle, item.instance, &format!("field/{field}/copy"));
    assert!(
        !format!("{after:?}").contains(SECRET),
        "an idle lock hides what was revealed"
    );
    assert!(
        text(&open(&handle, "locker", true)).contains("wall"),
        "Locker's root is the wall again"
    );
    handle.locker_unlock().expect("unlock once more");
    assert!(
        !text(&open(&handle, &format!("locker/item/{ITEM}"), false)).contains(SECRET),
        "a fresh unlock starts masked"
    );
}
