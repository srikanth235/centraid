//! A foreground vault switch, like going to the background, ends Locker sessions in every
//! affected vault, cancels a pending owner prompt and demands a fresh check.

use std::sync::Arc;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_core::{Handle, vaults::Vaults as _};
use centraid_screens::room::{RoomRuntime, shell};

use super::room_support::{
    background, cancels_owner_prompt, first, foreground, owner_answer, owner_prompt, passed,
    room_call, tap,
};
use super::vault_support::{Phone, lay_down, scratch};

fn drain_effects(handle: &Handle) -> Vec<wire::ShellEffect> {
    let mut effects = Vec::new();
    while let Ok(Some(event)) = handle.next_event(Duration::ZERO) {
        if let Some(wire::event::Kind::Effect(effect)) = event.kind {
            effects.push(effect);
        }
    }
    effects
}

fn open_locker(handle: &Handle) -> wire::RoomShown {
    let open = || {
        room_call(
            handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: "locker".to_owned(),
                tab: "home".to_owned(),
                root: true,
                ..Default::default()
            }),
        )
        .shown
        .into_iter()
        .last()
        .expect("RoomOpen returns a shown screen")
    };
    let mut shown = open();
    if shown
        .room
        .as_ref()
        .is_some_and(|room| room.key == "welcome")
    {
        shown = first(tap(handle, shown.instance, "welcome/start"));
        assert_eq!(shown.room.as_ref().unwrap().key, "home");
        shown = open();
    }
    assert_eq!(shown.room.as_ref().unwrap().key, "locker");
    shown
}

fn ask(handle: &Handle, wall: &wire::RoomShown) -> u64 {
    owner_prompt(&tap(handle, wall.instance, "wall/unlock")).expect("the wall asks the phone owner")
}

fn answer(handle: &Handle, wall: &wire::RoomShown, effect: u64) -> wire::RoomShown {
    first(owner_answer(handle, wall.instance, effect, passed()))
}

fn clears_clipboard_of(effects: &[wire::ShellEffect], vault: &str) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect.kind.as_ref(),
            Some(wire::shell_effect::Kind::ClipboardCopy(copy))
                if copy.owner_vault_id == vault && copy.clear_owned
        )
    })
}

#[test]
fn switching_vaults_relocks_both_sides_and_each_return_needs_a_fresh_owner_check() {
    let dir = scratch();
    let first_id = lay_down(&dir, "first", "First");
    let second_id = lay_down(&dir, "second", "Second");
    let mut phone = Phone::on(&dir, None);
    phone.keep_seed();
    phone.record_index(&first_id, 0);
    phone.record_index(&second_id, 1);
    phone.launch();
    assert!(phone.shelf.bring_to_front(&first_id));
    assert_eq!(phone.holdings().foreground, first_id);

    let front = phone.driver.handle.clone();
    front.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    let first_scope = front.vault_id();
    let first_core = phone.shelf.core_of(&first_id).expect("first core is open");
    let second_core = phone
        .shelf
        .core_of(&second_id)
        .expect("second core is open");
    assert!(!first_core.locker_unlocked());
    assert!(!second_core.locker_unlocked());

    let wall = open_locker(&front);
    let effect = ask(&front, &wall);
    let unlocked = answer(&front, &wall, effect);
    assert!(first_core.locker_unlocked());
    let first_epoch = unlocked.secure_epoch;

    first_core.locker_lock().expect("relock the first child");
    let pending_wall = open_locker(&front);
    let pending = ask(&front, &pending_wall);

    assert!(phone.shelf.bring_to_front(&second_id));
    let second_scope = front.vault_id();
    assert!(
        !first_core.locker_unlocked(),
        "leaving a vault wipes its Locker session"
    );
    assert!(!second_core.locker_unlocked());
    let boundary = drain_effects(&front);
    assert!(
        boundary.iter().any(|effect| {
            effect.effect_id != pending
                && matches!(
                    effect.kind.as_ref(),
                    Some(wire::shell_effect::Kind::OwnerCheck(check)) if check.cancel
                )
        }),
        "a vault switch cancels the old prompt with a fresh effect id"
    );
    assert!(
        clears_clipboard_of(&boundary, &first_scope),
        "a switch clears only the outgoing vault's own clipboard copy: {boundary:?}"
    );
    let late = owner_answer(&front, pending_wall.instance, pending, passed());
    assert!(
        !first_core.locker_unlocked(),
        "the late success unlocks neither vault"
    );
    assert!(!second_core.locker_unlocked());
    assert!(late.secure_epoch > first_epoch);

    let second_wall = open_locker(&front);
    let second_effect = ask(&front, &second_wall);
    let second_unlocked = answer(&front, &second_wall, second_effect);
    assert!(second_core.locker_unlocked());
    assert!(second_unlocked.secure_epoch > first_epoch);

    assert!(phone.shelf.bring_to_front(&first_id));
    assert!(
        !second_core.locker_unlocked(),
        "the departing vault is relocked"
    );
    assert!(
        !first_core.locker_unlocked(),
        "returning does not restore the old session"
    );
    let wall_again = open_locker(&front);
    assert!(
        clears_clipboard_of(&drain_effects(&front), &second_scope),
        "returning clears only the other vault's copy"
    );
    let effect_again = ask(&front, &wall_again);
    assert_ne!(
        effect_again, effect,
        "an earlier prompt token cannot be replayed"
    );
    let again = answer(&front, &wall_again, effect_again);
    assert!(first_core.locker_unlocked());
    assert!(again.secure_epoch > second_unlocked.secure_epoch);
}

#[test]
fn background_invalidates_a_pending_owner_result_in_the_shelf_too() {
    let dir = scratch();
    let first_id = lay_down(&dir, "first", "First");
    let mut phone = Phone::on(&dir, None);
    phone.keep_seed();
    phone.record_index(&first_id, 0);
    phone.launch();

    let front = phone.driver.handle.clone();
    front.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    let core = phone.shelf.core_of(&first_id).expect("core is open");
    let wall = open_locker(&front);
    let pending = ask(&front, &wall);

    let backgrounded = background(&front);
    assert!(!core.locker_unlocked());
    assert!(cancels_owner_prompt(&backgrounded, pending));
    assert!(
        !backgrounded.effects.iter().any(|effect| matches!(
            effect.kind.as_ref(),
            Some(wire::shell_effect::Kind::ClipboardCopy(copy)) if copy.clear_owned
        )),
        "backgrounding leaves a copy to its own expiry"
    );
    let epoch = backgrounded
        .shown
        .iter()
        .map(|shown| shown.secure_epoch)
        .max()
        .expect("an authoritative Locker wall");

    let late = owner_answer(&front, wall.instance, pending, passed());
    assert!(
        !core.locker_unlocked(),
        "a late owner result never restores the session"
    );
    assert_eq!(late.secure_epoch, epoch);

    let returned = foreground(&front)
        .shown
        .into_iter()
        .last()
        .expect("the wall again");
    assert_eq!(returned.room.as_ref().unwrap().key, "locker");
    let fresh = ask(&front, &returned);
    assert_ne!(fresh, pending);
    answer(&front, &returned, fresh);
    assert!(core.locker_unlocked());
}
