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

fn answer_launch_prompt(phone: &mut Phone, topic: &str) {
    let request = phone
        .driver
        .effects
        .iter()
        .find(|req| {
            matches!(
                req.effect.as_ref().and_then(|e| e.kind.as_ref()),
                Some(wire::effect::Kind::Announce(note)) if note.topic == topic
            )
        })
        .expect("launch prompt")
        .clone();
    phone.driver.send(
        request.instance,
        wire::screen_event::Kind::EffectResult(wire::EffectResult {
            effect_id: request.effect_id,
            outcome: Some(wire::effect_result::Outcome::Done(wire::EffectDone {})),
        }),
    );
    phone.driver.serve(&mut phone.shell);
}

fn choose_restore(phone: &mut Phone, topic: &str) {
    let request = phone
        .driver
        .effects
        .iter()
        .rfind(|req| {
            matches!(
                req.effect.as_ref().and_then(|e| e.kind.as_ref()),
                Some(wire::effect::Kind::Announce(note)) if note.topic == topic
            )
        })
        .expect("launch prompt")
        .clone();
    phone.driver.effects.clear();
    phone.driver.send(
        request.instance,
        wire::screen_event::Kind::EffectResult(wire::EffectResult {
            effect_id: request.effect_id,
            outcome: Some(wire::effect_result::Outcome::VaultRestoreChosen(
                wire::VaultRestoreChosen {},
            )),
        }),
    );
    phone.driver.serve(&mut phone.shell);
}

fn prompts(phone: &Phone) -> Vec<String> {
    phone
        .driver
        .effects
        .iter()
        .filter_map(|req| match req.effect.as_ref()?.kind.as_ref()? {
            wire::effect::Kind::Announce(note) => Some(note.topic.clone()),
            _ => None,
        })
        .collect()
}

fn kept_copies(dir: &std::path::Path, file: &str) -> Vec<Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| std::fs::read(entry.unwrap().path().join(file)).ok())
        .collect()
}

fn unreadable_phone(dir: &std::path::Path) -> Phone {
    let mut phone = Phone::on(dir, None);
    phone
        .shell
        .device
        .insert("sqlcipher-root-v1".into(), "07".repeat(32));
    phone.shell.refuse_listing = Some(wire::SecretStore::Device);
    phone.launch();
    assert_eq!(prompts(&phone), ["vault.unavailable"]);
    phone
}

fn protected_vault() -> (Scratch, std::path::PathBuf, Vec<u8>) {
    let dir = scratch();
    lay_down(&dir, "mine", "Mine");
    protect(&dir);
    let file = dir.join("mine/vault.db");
    let before = std::fs::read(&file).unwrap();
    (dir, file, before)
}

fn relaunch(dir: &std::path::Path, phone: Phone) -> Phone {
    let stores = phone.shell.clone();
    drop(phone);
    let mut next = Phone::on(dir, None);
    next.shell = stores;
    next.launch();
    next
}

#[test]
fn an_unreadable_store_is_set_aside_and_a_separate_copy_is_restored() {
    let (dir, file, before) = protected_vault();
    let mut phone = unreadable_phone(&dir);
    choose_restore(&mut phone, "vault.unavailable");
    assert!(restore_is_open(&phone));
    assert!(prompts(&phone).is_empty());
    assert_eq!(phone.shell.set_aside.len(), 1);
    assert_eq!(
        phone.shell.set_aside[0]["sqlcipher-root-v1"],
        "07".repeat(32)
    );
    assert!(phone.shell.device.contains_key("sqlcipher-recovery-v1"));
    assert!(phone.holdings().vaults.is_empty());
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn quitting_after_setting_aside_opens_to_vault_locked() {
    let (dir, file, before) = protected_vault();
    let mut phone = unreadable_phone(&dir);
    choose_restore(&mut phone, "vault.unavailable");
    let mut next = relaunch(&dir, phone);
    assert_eq!(prompts(&next), ["vault.key-missing"]);
    assert!(!restore_is_open(&next));
    assert!(next.holdings().vaults.is_empty());
    answer_launch_prompt(&mut next, "vault.key-missing");
    assert!(restore_is_open(&next));
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn a_store_that_cannot_be_set_aside_reports_unavailable_once_more() {
    let (dir, file, before) = protected_vault();
    let mut phone = unreadable_phone(&dir);
    phone.shell.refuse_set_aside = true;
    let store = phone.shell.device.clone();
    choose_restore(&mut phone, "vault.unavailable");
    assert_eq!(prompts(&phone), ["vault.unavailable"]);
    assert!(!restore_is_open(&phone));
    assert_eq!(phone.shell.device, store);
    assert!(!dir.join(".recovered").exists());
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn a_readable_store_restores_without_setting_anything_aside() {
    let dir = scratch();
    protect(&dir);
    std::fs::create_dir_all(dir.join("broken/vault.db")).unwrap();
    let mut phone = launch_protected(&dir, None);
    assert_eq!(prompts(&phone), ["vault.unavailable"]);
    choose_restore(&mut phone, "vault.unavailable");
    assert!(restore_is_open(&phone));
    assert!(phone.shell.set_aside.is_empty());
    assert!(dir.join("broken/vault.db").is_dir());
}

#[test]
fn an_unreadable_recovery_copy_is_kept_and_a_second_failure_keeps_every_copy() {
    let (dir, file, before) = protected_vault();
    let prior = dir.join(".recovered");
    lay_down(&prior, "old", "Recovered");
    protect(&prior);
    let recovered = std::fs::read(prior.join("old/vault.db")).unwrap();
    let mut phone = unreadable_phone(&dir);
    choose_restore(&mut phone, "vault.unavailable");
    assert!(restore_is_open(&phone));
    assert_eq!(
        kept_copies(&dir, "old/vault.db"),
        std::slice::from_ref(&recovered)
    );

    let mut next = relaunch(&dir, phone);
    assert_eq!(prompts(&next), ["vault.key-missing"]);
    next.shell.refuse_listing = Some(wire::SecretStore::Device);
    let mut again = relaunch(&dir, next);
    assert_eq!(prompts(&again), ["vault.unavailable"]);
    choose_restore(&mut again, "vault.unavailable");
    assert!(restore_is_open(&again));
    assert_eq!(again.shell.set_aside.len(), 2);
    assert_eq!(kept_copies(&dir, "old/vault.db"), [recovered]);
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn only_the_unavailable_page_can_ask_for_a_separate_copy() {
    let (dir, file, before) = protected_vault();
    let mut phone = Phone::on(&dir, None);
    phone.launch();
    choose_restore(&mut phone, "vault.key-missing");
    assert_eq!(prompts(&phone), ["vault.key-missing"]);
    assert!(!restore_is_open(&phone));
    assert!(phone.shell.set_aside.is_empty());
    assert!(!dir.join(".recovered").exists());
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

fn restore_is_open(phone: &Phone) -> bool {
    phone.driver.effects.iter().any(|r| {
        matches!(
            r.effect.as_ref().and_then(|e| e.kind.as_ref()),
            Some(wire::effect::Kind::OpenRoute(open))
                if open.route == Some(centraid_screens::custody::routes::restore())
        )
    })
}

fn protect(dir: &std::path::Path) {
    centraid_vault::file::protection::Protection::mount(dir, [7; 32])
        .unwrap()
        .encrypt_samples()
        .unwrap();
}

fn launch_protected(dir: &std::path::Path, seed: Option<&str>) -> Phone {
    let mut phone = Phone::on(dir, seed);
    phone
        .shell
        .device
        .insert("sqlcipher-root-v1".into(), "07".repeat(32));
    phone.launch();
    phone
}

#[test]
fn a_missing_foreground_reports_damage_and_keeps_the_healthy_sibling_open() {
    let dir = scratch();
    let main = lay_down(&dir, "mine", "Mine");
    let other = lay_down(&dir, "other", "Other");
    protect(&dir);
    std::fs::write(dir.join("shelf.foreground"), main).unwrap();
    let file = dir.join("mine/vault.db");
    std::fs::write(&file, [0xa5; 16384]).unwrap();
    let mut phone = launch_protected(&dir, None);
    assert!(phone.shelf.loaded());
    answer_launch_prompt(&mut phone, "vault.partial-damage");
    assert_eq!(phone.ids(), [other]);
    assert!(!restore_is_open(&phone));
    assert_eq!(std::fs::metadata(file).unwrap().len(), 16384);
}

/// One row page of the vault in `home` overwritten: it does not open, and still says which it is.
fn damage(home: &std::path::Path) -> Vec<u8> {
    let file = home.join("vault.db");
    let (size, root) = {
        let pinned = centraid_vault::pagesource::PinnedPages::begin(&file).unwrap();
        let at = (
            pinned.page_size(),
            pinned.root_page("person").unwrap().unwrap(),
        );
        pinned.end().unwrap();
        at
    };
    let mut bytes = std::fs::read(&file).unwrap();
    let page = usize::try_from(root - 1).unwrap() * usize::try_from(size).unwrap();
    bytes[page + 3..page + 11].fill(0xff);
    std::fs::write(&file, &bytes).unwrap();
    bytes
}

fn launch_problems(phone: &Phone) -> usize {
    phone
        .driver
        .effects
        .iter()
        .filter(|req| {
            matches!(
                req.effect.as_ref().and_then(|e| e.kind.as_ref()),
                Some(wire::effect::Kind::Announce(note)) if note.topic.starts_with("vault.")
            )
        })
        .count()
}

#[test]
fn a_damaged_copy_is_kept_out_of_the_way_once_its_restored_vault_opens() {
    for (damaged, restored) in [("a", "b"), ("b", "a")] {
        let dir = scratch();
        let id = lay_down(&dir, damaged, "Mine");
        std::fs::create_dir_all(dir.join(restored)).unwrap();
        std::fs::copy(
            dir.join(damaged).join("vault.db"),
            dir.join(restored).join("vault.db"),
        )
        .unwrap();
        std::fs::write(dir.join("shelf.foreground"), &id).unwrap();
        let bad = damage(&dir.join(damaged));
        for _ in 0..2 {
            let mut phone = Phone::on(&dir, None);
            phone.launch();
            assert_eq!(phone.ids().as_slice(), std::slice::from_ref(&id));
            assert_eq!(launch_problems(&phone), 0);
        }
        let kept: Vec<_> = std::fs::read_dir(dir.join(".damaged"))
            .unwrap()
            .map(|entry| std::fs::read(entry.unwrap().path().join("vault.db")).unwrap())
            .collect();
        assert!(kept == [bad], "the damaged copy is kept as it was");
    }
}

#[test]
fn a_damaged_vault_with_no_restored_copy_stays_where_it_is_and_is_said() {
    let dir = scratch();
    lay_down(&dir, "mine", "Mine");
    let other = lay_down(&dir, "other", "Other");
    damage(&dir.join("mine"));
    let mut phone = Phone::on(&dir, None);
    phone.launch();
    answer_launch_prompt(&mut phone, "vault.partial-damage");
    assert_eq!(phone.ids(), [other]);
    assert!(dir.join("mine/vault.db").exists() && !dir.join(".damaged").exists());
}

#[test]
fn sample_files_added_after_encryption_open_and_stay_encrypted() {
    let dir = scratch();
    protect(&dir);
    let temp = scratch();
    let demo = lay_down(&temp, "demo-vault", "Sample");
    let home = dir.join("demo-vault");
    std::fs::rename(temp.join("demo-vault"), &home).unwrap();
    for seed in [Some(SEED), None] {
        let phone = launch_protected(&dir, seed);
        assert_eq!(phone.ids().as_slice(), std::slice::from_ref(&demo));
        assert!(
            !std::fs::read(home.join("vault.db"))
                .unwrap()
                .starts_with(b"SQLite format 3")
        );
    }
}

#[test]
fn damaged_encrypted_vault_offers_restore_without_reopening_the_file() {
    let dir = scratch();
    lay_down(&dir, "bad", "Damaged");
    protect(&dir);
    let file = dir.join("bad/vault.db");
    let bad = vec![0xa5; 16384];
    std::fs::write(&file, &bad).unwrap();
    let mut phone = Phone::standard(&dir);
    phone
        .shell
        .device
        .insert("sqlcipher-root-v1".into(), "07".repeat(32));
    phone.launch();
    assert!(!phone.shelf.loaded());
    answer_launch_prompt(&mut phone, "vault.damaged");
    assert!(restore_is_open(&phone));
    assert!(phone.shelf.loaded());
    assert_eq!(std::fs::read(file).unwrap(), bad);
}

#[test]
fn missing_or_wrong_secret_restores_separately_and_reopens_the_recovered_vault() {
    for wrong in [None, Some("08".repeat(32))] {
        let dir = scratch();
        lay_down(&dir, "old", "Original");
        protect(&dir);
        let original = dir.join("old/vault.db");
        let before = std::fs::read(&original).unwrap();
        let mut phone = Phone::on(&dir, None);
        if let Some(secret) = wrong.as_ref() {
            phone
                .shell
                .device
                .insert("sqlcipher-root-v1".into(), secret.clone());
        }
        phone.launch();
        assert!(!phone.shelf.loaded());
        assert!(!phone.shell.device.contains_key("sqlcipher-recovery-v1"));
        answer_launch_prompt(&mut phone, "vault.key-missing");
        assert!(restore_is_open(&phone));
        assert_eq!(phone.shell.device.get("sqlcipher-root-v1"), wrong.as_ref());
        let destination = phone
            .driver
            .handle
            .vaults()
            .unwrap()
            .recovery_directory()
            .unwrap();
        assert_ne!(destination, dir.as_ref());
        let id = lay_down(destination, "old", "Recovered");
        let shell = phone.shell.clone();
        drop(phone);
        let mut again = Phone::on(&dir, None);
        again.shell = shell;
        again.launch();
        assert_eq!(again.ids(), [id]);
        assert_eq!(std::fs::read(original).unwrap(), before);
    }
}

#[test]
fn failed_device_read_can_retry_without_replacing_the_key() {
    let dir = scratch();
    let id = lay_down(&dir, "home", "Orchids");
    protect(&dir);
    let mut phone = Phone::on(&dir, None);
    phone
        .shell
        .device
        .insert("sqlcipher-root-v1".into(), "07".repeat(32));
    phone.shell.refuse_listing = Some(wire::SecretStore::Device);
    phone.launch();
    assert!(!phone.shelf.loaded());
    phone.shell.refuse_listing = None;
    answer_launch_prompt(&mut phone, "vault.unavailable");
    assert_eq!(phone.ids(), [id]);
}

#[test]
fn lost_recovery_key_does_not_block_another_restore_or_discard_the_previous_copy() {
    let dir = scratch();
    protect(&dir);
    let prior = dir.join(".recovered");
    lay_down(&prior, "old", "Recovered");
    protect(&prior);
    let path = prior.join("old/vault.db");
    let before = std::fs::read(&path).unwrap();
    let mut phone = Phone::on(&dir, None);
    phone.launch();
    assert!(path.exists());
    answer_launch_prompt(&mut phone, "vault.key-missing");
    assert!(restore_is_open(&phone));
    assert!(std::fs::read_dir(&dir).unwrap().any(|entry| {
        let dir = entry.unwrap().path();
        dir != prior && std::fs::read(dir.join("old/vault.db")).is_ok_and(|bytes| bytes == before)
    }));
}

#[test]
fn a_vault_from_before_encryption_offers_restore_and_is_left_as_it_was() {
    let dir = scratch();
    lay_down(&dir, "old", "Original");
    let file = dir.join("old/vault.db");
    let before = std::fs::read(&file).unwrap();
    centraid_vault::file::protection::Protection::mount(&dir, [7; 32]).unwrap();
    let mut phone = launch_protected(&dir, None);
    assert!(!phone.shelf.loaded());
    answer_launch_prompt(&mut phone, "vault.damaged");
    assert!(restore_is_open(&phone));
    assert_eq!(std::fs::read(file).unwrap(), before);
}

#[test]
fn a_vault_from_a_newer_build_is_passed_over_as_an_empty_phone() {
    let dir = scratch();
    lay_down(&dir, "old", "Original");
    let file = dir.join("old/vault.db");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[60..64].copy_from_slice(&99_u32.to_be_bytes());
    std::fs::write(&file, bytes).unwrap();
    protect(&dir);
    let phone = launch_protected(&dir, None);
    assert!(phone.shelf.loaded());
    assert!(phone.ids().is_empty());
}
