//! Home and the shelf (#1135, lane H2): what the Rust shelf tells Home, and what
//! Home asks of it. Ports the shelf's side of `HomeSwitchSpec`, `HomeNoVaultSpec`
//! and `HomeNoticeSpec` over the standard runtime and real vaults; Home's own
//! behaviour is `shell_home.rs`.

mod vault_support;

use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use vault_support::*;

/// Launch the standard runtime and let the shelf tell Home what it holds.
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
