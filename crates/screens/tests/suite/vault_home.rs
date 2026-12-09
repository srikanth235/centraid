//! First backup scheduling and the restore entry on a phone with no open vault.

use crate::vault_support;

use std::sync::Arc;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use vault_support::*;

fn launched(phone: &mut Phone) {
    phone.launch();
    phone.driver.pump(Duration::from_millis(800));
}

#[test]
fn a_launch_asks_for_the_first_pass_on_the_vaults_it_opened_and_a_restore_for_its_first_snapshot() {
    let dir = scratch();
    let a = lay_down(&dir, "a", "Alpha");
    let mut phone = Phone::standard(&dir);
    phone.keep_seed();
    launched(&mut phone);
    let drained = |phone: &Phone| {
        phone
            .secrets
            .conductor()
            .take_issued()
            .into_iter()
            .filter(|(_, request)| matches!(request.kind, Some(wire::request::Kind::Drain(_))))
            .count()
    };
    // The pass service ran the pass the shelf asked for, on the vault it opened.
    assert!(
        drained(&phone) >= 1,
        "no pass was asked for after the launch"
    );
    let _ = a;

    // A restore laid a vault down: its first snapshot, now.
    let restored = lay_down(&dir, "restored", "Restored");
    let path = dir.join("restored").join("vault.db");
    let adopted = phone.adopt_restored(&[centraid_screens::vault::Restored {
        path: path.to_string_lossy().into_owned(),
        index: 0,
        own: None,
    }]);
    assert_eq!(adopted.value, 1);
    phone.driver.pump(Duration::from_millis(800));
    assert!(
        drained(&phone) >= 1,
        "no pass was asked for after the restore"
    );
    let _ = restored;
}

/// **#1214, S-1.** Restore asked of Home (the damaged screen's reopen, Backup's Restore) opens the
/// restore entry; it is never dropped onto Welcome.
#[test]
fn restore_asked_of_home_opens_the_restore_entry() {
    let dir = scratch();
    let mut phone = Phone::standard(&dir);
    launched(&mut phone);
    let home = phone
        .driver
        .navigation
        .as_ref()
        .and_then(|nav| {
            nav.tabs
                .iter()
                .find(|stack| stack.tab == centraid_screens::shell::TAB)
        })
        .and_then(|stack| stack.entries.first())
        .map(|entry| entry.instance)
        .expect("Home is open");
    phone.driver.effects.clear();
    phone.driver.send(
        home,
        wire::screen_event::Kind::Home(wire::HomeEvent {
            kind: Some(wire::home_event::Kind::Restore(
                wire::home_event::RestorePressed {},
            )),
        }),
    );
    let opened = phone.driver.effects.iter().any(|request| {
        matches!(
            request.effect.as_ref().and_then(|e| e.kind.as_ref()),
            Some(wire::effect::Kind::OpenRoute(open))
                if open.route.as_ref().is_some_and(|route| route.screen == centraid_screens::custody::routes::restore().screen)
        )
    });
    assert!(opened, "{:?}", phone.driver.effects);
}

fn home_state(phone: &Phone) -> (bool, bool, usize) {
    let shown = crate::room_support::open(&phone.driver.handle, "home", true);
    let room = shown.room.expect("room");
    let loading = matches!(room.state, Some(wire::room::State::Loading(_)));
    let welcome = room.key == "welcome";
    let blocks = match room.state {
        Some(wire::room::State::Ready(ready)) => ready.blocks.len(),
        _ => 0,
    };
    (loading, welcome, blocks)
}

fn with_rooms(phone: &Phone) {
    phone
        .driver
        .handle
        .attach_rooms(Arc::new(centraid_screens::room::RoomRuntime::new(
            centraid_screens::room::shell::registry(),
        )));
}

/// A vault on disk is not yet opened on the first draw of a cold start: Home says loading, never
/// Welcome, and draws a real room once the launch has opened it.
#[test]
fn a_returning_member_never_sees_welcome_while_the_launch_opens_the_vault() {
    let dir = scratch();
    lay_down(&dir, "a", "Alpha");
    let mut phone = Phone::standard(&dir);
    with_rooms(&phone);
    assert_eq!(home_state(&phone), (true, false, 0));
    launched(&mut phone);
    let (loading, _, blocks) = home_state(&phone);
    assert!(!loading && blocks > 0, "{loading} {blocks}");
}

/// A fresh install is loading only until the launch has read an empty shelf, then Welcome.
#[test]
fn a_fresh_install_draws_welcome_once_the_launch_found_no_vault() {
    let dir = scratch();
    let mut phone = Phone::standard(&dir);
    with_rooms(&phone);
    assert_eq!(home_state(&phone), (true, false, 0));
    launched(&mut phone);
    let (loading, welcome, _) = home_state(&phone);
    assert!(!loading && welcome);
}
