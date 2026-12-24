//! A phone that made a vault loses it to another phone and takes it back (#1301): the restore
//! lands on the vault already here, and the running app reads and writes the restored one.

use std::path::Path;

use centraid_api_proto::core_v1 as wire;
use centraid_core::vaults::Vaults;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::door::Refused;
use centraid_screens::vault::Found;
use centraid_screens::vault::files::VAULT_FILE;

use crate::backup_survives_restart::{
    Look, drain_when_free, gateway, launched, pair, status, until,
};
use crate::vault_support::*;

fn seed() -> [u8; centraid_core::SEED_BYTES] {
    std::array::from_fn(|at| u8::from_str_radix(&SEED[at * 2..at * 2 + 2], 16).expect("hex"))
}

fn note(core: &Handle, title: &str) {
    core.command(
        "note.create",
        &serde_json::json!({ "title": title, "body": "a note" }),
        title,
    )
    .expect("a note is written");
}

fn holds(core: &Handle, title: &str) -> bool {
    core.with_vault(|vault| {
        Ok(vault.read(|db| Ok(centraid_vault::testdoor::live_entities_titled(db, title)))?)
    })
    .expect("the notes read")
        > 0
}

/// Restore through `door` as a shell does: what it asks to keep is kept, then it is asked again.
fn restore(
    door: &Handle,
    payload: &str,
    replace: Vec<wire::UnsentConsent>,
) -> wire::RestoreResponse {
    let mut request = wire::RestoreRequest {
        seed: Some(seed().to_vec()),
        payload: payload.to_owned(),
        confirm_unproven: true,
        replace_unsent: replace,
        ..Default::default()
    };
    let mut saved = Vec::new();
    loop {
        let answer = door
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Restore(request.clone())),
            })
            .expect("the restore answers");
        let Some(wire::response::Kind::Restore(answer)) = answer.kind else {
            panic!("a restore answers as a restore");
        };
        if answer.credentials_to_store.is_empty() {
            return answer;
        }
        saved.extend(answer.credentials_to_store);
        request.credentials = Some(wire::WriterCredentials {
            saved: saved.clone(),
        });
    }
}

/// Another phone restores the vault, adds a note and backs it up.
pub(crate) fn taken_by_another_phone(dir: &Path, payload: &str) {
    let door = Core::open(
        CoreConfig::new(dir.join("custody.db"))
            .opening_existing()
            .with_pkarr_relays(Vec::new()),
    )
    .expect("a core with no vault opens");
    let answer = restore(&door, payload, Vec::new());
    let path = Path::new(&answer.vaults[0].path);
    let core = Core::open(
        CoreConfig::new(path)
            .with_seed(centraid_core::Seed::from_bytes(seed()), 0)
            .with_pkarr_relays(Vec::new()),
    )
    .expect("the restored vault opens");
    core.open_own_bytes(path.with_extension("bytes"))
        .expect("the store opens");
    core.call(&wire::Request {
        kind: Some(wire::request::Kind::GatewayTokens(
            wire::GatewayTokensRequest {
                tokens: answer.tokens,
                ..Default::default()
            },
        )),
    })
    .expect("the tokens are handed over");
    note(&core, "From the other phone");
    core.call(&wire::Request {
        kind: Some(wire::request::Kind::Drain(wire::DrainRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            charging: true,
            wants_snapshot: true,
            ..Default::default()
        })),
    })
    .expect("the other phone backs up");
}

#[test]
fn the_phone_that_made_a_vault_takes_it_back_in_place_and_goes_on_writing_to_it() {
    let gateway = gateway();
    let other = scratch();
    let dir = scratch();
    let mut phone = Phone::standard(&dir);
    phone.keep_seed();
    phone.launch();
    let found = phone.shelf.found(None, "Mine");
    assert!(matches!(found.value, Found::Made(_)), "{:?}", found.value);
    phone.apply(&found.writes);
    let id = phone.holdings().foreground;
    let shell = phone.shell.clone();
    drop(phone);
    let mut phone = launched(&dir, &id, shell);
    let core = phone.shelf.core_of(&id).expect("the vault is open");
    pair(&mut phone, &gateway.payload());
    drain_when_free(&mut phone, &core);

    taken_by_another_phone(&other, &gateway.payload());
    note(&core, "Never sent");
    until(&mut phone, |_| {
        let _ = core.call(&wire::Request {
            kind: Some(wire::request::Kind::Drain(wire::DrainRequest {
                rule: wire::TransferRule::WifiOnly as i32,
                charging: true,
                wants_snapshot: true,
                ..Default::default()
            })),
        });
        if status(&core).frozen {
            Look::Ready(())
        } else {
            Look::Idle("this phone has not learnt that the vault moved".to_owned())
        }
    });

    let refused = core
        .command(
            "note.create",
            &serde_json::json!({ "title": "Too late", "body": "a note" }),
            "too-late",
        )
        .expect_err("a vault that moved is read-only");
    assert_eq!(
        Refused::of(&refused).0,
        "This vault moved to another phone. Open Backup to use this phone instead."
    );

    let door = phone.driver.handle.clone();
    let asked = restore(&door, &gateway.payload(), Vec::new());
    assert_eq!(asked.unsent_local.len(), 1, "it asks first: {asked:?}");
    assert!(holds(&core, "Never sent"));

    let consent = asked.unsent_local[0].consent.clone().expect("a consent");
    let done = restore(&door, &gateway.payload(), vec![consent]);
    assert_eq!(done.vaults.len(), 1, "{done:?}");
    assert_eq!(phone.homes().len(), 1, "one vault, one folder");
    let left: Vec<String> = std::fs::read_dir(&phone.homes()[0])
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("text")
        })
        .filter(|name| {
            name.contains("restor")
                || name.contains("replaced")
                || name.contains("swap")
                || name.contains("vault.db.state")
        })
        .collect();
    assert!(left.is_empty(), "the restore left {left:?} behind");

    let live = phone.shelf.core_of(&id).expect("the vault is still open");
    assert!(!status(&live).frozen, "it is this phone's again");
    assert!(holds(&live, "From the other phone"));
    assert!(!holds(&live, "Never sent"));

    note(&live, "After taking it back");
    let path = phone.homes()[0].join(VAULT_FILE);
    let on_disk = Core::open(CoreConfig::new(path).opening_existing()).expect("opens");
    assert!(holds(&on_disk, "After taking it back"));
}

/// **#1301, 98 and 106.** A phone that holds the vault asks its own device: no code, what is
/// replaced is said first, and after the yes the page says the vault is coming back.
#[test]
fn a_paired_phone_restores_from_its_own_device_without_a_code() {
    use wire::words_enter_event::Kind as K;
    let gateway = gateway();
    let dir = scratch();
    let mut phone = Phone::standard(&dir);
    // A key no other test uses: the public directory lists every gateway a key was paired with.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_nanos();
    phone.shell.synced.insert(
        "recovery-seed".to_owned(),
        format!("{:0128x}", nanos ^ (u128::from(std::process::id()) << 96)),
    );
    phone.launch();
    let found = phone.shelf.found(None, "Mine");
    assert!(matches!(found.value, Found::Made(_)), "{:?}", found.value);
    phone.apply(&found.writes);
    let id = phone.holdings().foreground;
    let shell = phone.shell.clone();
    drop(phone);
    let mut phone = launched(&dir, &id, shell);
    let core = phone.shelf.core_of(&id).expect("the vault is open");
    note(&core, "Kept");
    let page = phone
        .driver
        .push("home", centraid_screens::custody::routes::restore());
    phone.driver.serve(&mut phone.shell);
    let Some(wire::view_state::Kind::WordsEnter(state)) = &phone.driver.view(page).kind else {
        panic!("not the restore page");
    };
    assert_eq!(
        (state.cells.len(), state.held_found.as_str()),
        (24, ""),
        "no backup opens with the key of a vault that never had one"
    );
    pair(&mut phone, &gateway.payload());
    drain_when_free(&mut phone, &core);
    let device = status(&core).destinations[0].label.clone();

    let page = phone
        .driver
        .push("home", centraid_screens::custody::routes::restore());
    phone.driver.serve(&mut phone.shell);
    let shown = |phone: &mut Phone| match &phone.driver.view(page).kind {
        Some(wire::view_state::Kind::WordsEnter(state)) => state.clone(),
        other => panic!("not the restore page: {other:?}"),
    };
    let send = |phone: &mut Phone, kind: K| {
        phone.driver.send(
            page,
            wire::screen_event::Kind::WordsEnter(wire::WordsEnterEvent { kind: Some(kind) }),
        );
    };
    let state = shown(&mut phone);
    assert_eq!(
        state.body,
        format!(
            "{device} has your backup, so you don’t need a code. The backup replaces the vault on this phone."
        )
    );
    assert_eq!((state.code_slots, state.endpoint_label.as_str()), (0, ""));
    assert_eq!(state.scan_label, "");
    assert!(state.primary_enabled);

    assert_eq!(state.another_label, "Use a code instead");
    send(&mut phone, K::Another(wire::WordsAnother {}));
    let coded = shown(&mut phone);
    assert_eq!(
        coded.body,
        "You only need a code from your computer. The backup replaces the vault on this phone."
    );
    assert_eq!(coded.code_slots, 8);
    assert!(!coded.primary_enabled);

    let page = phone
        .driver
        .push("home", centraid_screens::custody::routes::restore());
    phone.driver.serve(&mut phone.shell);
    let shown = |phone: &mut Phone| match &phone.driver.view(page).kind {
        Some(wire::view_state::Kind::WordsEnter(state)) => state.clone(),
        other => panic!("not the restore page: {other:?}"),
    };
    let primary = || {
        wire::screen_event::Kind::WordsEnter(wire::WordsEnterEvent {
            kind: Some(K::Primary(wire::WordsPrimary {})),
        })
    };
    phone.driver.send(page, primary());
    let asks_the_owner = |request: &wire::EffectRequest| {
        matches!(
            request.effect.as_ref().and_then(|effect| effect.kind.as_ref()),
            Some(wire::effect::Kind::OwnerCheck(check)) if check.ask
        )
    };
    phone.driver.effects.retain(asks_the_owner);
    assert_eq!(phone.driver.effects.len(), 1);
    phone
        .driver
        .answer_effect(crate::words_support::owner_checked(
            wire::owner_checked::Outcome::Succeeded,
        ));
    let asked = until(&mut phone, |phone| {
        let state = shown(phone);
        if state.phase == wire::words_enter_state::Phase::Offer as i32 {
            Look::Ready(state)
        } else if state.phase == wire::words_enter_state::Phase::Working as i32 {
            Look::Busy
        } else {
            Look::Idle(format!("looking: {:?} {}", state.title, state.notice))
        }
    });
    assert_eq!(
        asked.body,
        format!(
            "This is the newest backup on {device}. The backup replaces the vault on this phone."
        )
    );
    phone.driver.send(page, primary());
    assert_eq!(shown(&mut phone).title, "Bringing your vault back");
    until(&mut phone, |phone| match &phone.driver.view(page).kind {
        Some(wire::view_state::Kind::WordsEnter(state)) if !state.finished => {
            if state.phase == wire::words_enter_state::Phase::Working as i32 {
                Look::Busy
            } else {
                Look::Idle(format!("restoring: {:?} {}", state.title, state.notice))
            }
        }
        _ => Look::Ready(()),
    });
    let core = phone
        .shelf
        .core_of(&phone.holdings().foreground)
        .expect("the restored vault is in front");
    assert!(holds(&core, "Kept"));
}
