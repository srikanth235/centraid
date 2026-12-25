//! `words.make`: make a vault (#1047 E1, R-1047-E1/E2), headless: every phase, what is drawn and
//! the order of the effects. Its state has no place for a word.

use crate::words_support;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::custody::keeper::{Found, FoundRefusal};
use centraid_screens::custody::secrets;
use wire::words_make_event::Kind as K;
use wire::words_make_state::Phase;
use words_support::*;

fn no_keychain(phone: &mut Phone) {
    // Neither store synchronises (Block Store without Google Play services).
    phone.shell.synced_works = false;
    phone.shell.synced_accepts = false;
}

/// A phone that will keep the key on itself alone, with no seed yet.
fn no_keychain_phone() -> Phone {
    let mut phone = make_phone("ios");
    no_keychain(&mut phone);
    phone
}

#[test]
fn a_locked_store_does_not_authorize_a_new_identity_and_can_be_retried() {
    for store in [wire::SecretStore::Device, wire::SecretStore::Synced] {
        let mut phone = make_phone("ios");
        phone.shell.refuse_listing = Some(store);
        phone.driver.start();
        phone.serve();
        let state = phone.make();
        assert_eq!(state.phase, Phase::Failed as i32);
        assert_eq!(state.primary_label, "Try again");
        assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
        assert!(!phone.shell.synced.contains_key(secrets::SEED_KEY));
        phone.shell.refuse_listing = None;
        phone.primary_make();
        phone.serve();
        assert!(phone.make().finished);
    }
}

#[test]
fn a_phone_with_no_seed_mints_and_keeps_it_without_showing_the_words_even_with_no_keychain() {
    // THE KEY IS ASKED FOR AFTER THE FIRST BACKUP, ON BOTH PLATFORMS (owner, 2026-11-18).
    let mut phone = no_keychain_phone();
    phone.driver.start();
    phone.serve();
    let state = phone.make();
    assert!(state.finished, "{state:?}");
    // NOT CLAIMED SAVED: the Backup tab asks for it after the first backup.
    assert!(!phone.shell.device.contains_key(secrets::WORDS_SAVED));
    assert!(phone.shell.device.contains_key(secrets::LOCAL_SEED));
    assert!(phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(phone.shell.synced.is_empty());
    assert!(phone.shell.device.contains_key(secrets::SEED_SETTLED));
    assert_eq!(
        phone.keeper.log(),
        vec!["found own=None name=My vault seed=true".to_owned()]
    );
}

#[test]
fn a_keychain_that_will_hold_the_key_keeps_it_without_showing_the_words() {
    let mut phone = make_phone("ios");
    phone.serve();
    let state = phone.make();
    assert!(state.finished, "{state:?}");
    // The key is in the synchronised store, and not claimed saved: the Backup
    // tab still offers it.
    assert!(phone.shell.synced.contains_key(secrets::SEED_KEY));
    assert!(!phone.shell.device.contains_key(secrets::WORDS_SAVED));
    // The words are still kept on this phone, so the Backup tab can show them.
    assert!(phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
    assert_eq!(phone.keeper.log().len(), 1);
}

fn with_seed_settled(vaults_here: bool) -> Phone {
    // The member's seed, settled: made here before, or put back after a reinstall.
    let mut first = make_phone("ios");
    first.serve();
    let mut phone = make_phone("ios");
    phone.shell.synced = first.shell.synced.clone();
    phone.shell.device = first.shell.device.clone();
    phone.keeper.set_holds(vaults_here);
    phone.driver.start();
    phone
}

#[test]
fn a_settled_seed_with_no_vault_is_a_reinstalls_first_make_and_asks_nothing() {
    let first = with_seed_settled(false);
    let mut fresh = make_phone("ios");
    fresh.shell = first.shell.clone();
    fresh.serve();
    let state = fresh.make();
    assert!(state.finished);
    assert_eq!(fresh.keeper.log().len(), 1);
}

#[test]
fn a_seed_that_arrived_from_elsewhere_is_sent_to_restore_first_and_the_restore_opens_in_its_place()
{
    let mut phone = make_phone("ios");
    // The keychain carried a seed here, with no record of its indices.
    let seed = "ab".repeat(64);
    phone
        .shell
        .synced
        .insert(secrets::SEED_KEY.to_owned(), seed);
    phone.serve();
    let state = phone.make();
    assert_eq!(state.phase, Phase::RestoreFirst as i32);
    assert_eq!(state.restore_label, "Restore my vault");
    assert_eq!(state.primary_label, "");
    assert_eq!(state.title, "Restore your vault first");
    phone.send_make(K::Restore(wire::WordsRestoreTapped {}));
    assert!(phone.make().finished);
    let opened = phone.pending();
    let [wire::effect::Kind::OpenRoute(open)] = opened.as_slice() else {
        panic!("restore opens words.enter: {opened:?}")
    };
    let route = open.route.as_ref().expect("a route");
    assert_eq!(route.screen, "words.enter");
    assert!(matches!(
        &route.args,
        Some(wire::route::Args::WordsEnter(args)) if args.purpose == wire::WordsEnterPurpose::RestoreHeld as i32
    ));
}

#[test]
fn a_new_vault_beside_a_key_from_elsewhere_gets_its_own_key_and_leaves_the_other_alone() {
    let mut phone = make_phone("ios");
    let elsewhere = "ab".repeat(64);
    phone
        .shell
        .synced
        .insert(secrets::SEED_KEY.to_owned(), elsewhere.clone());
    phone.serve();
    let state = phone.make();
    assert_eq!(state.phase, Phase::RestoreFirst as i32);
    assert_eq!(state.make_new_label, "Make a new vault");
    assert_eq!(state.restore_label, "Restore my vault");
    phone.send_make(K::MakeNew(wire::WordsMakeNewTapped {}));
    phone.serve();
    let state = phone.make();
    assert!(state.finished, "{state:?}");
    assert_eq!(phone.shell.synced.get(secrets::SEED_KEY), Some(&elsewhere));
    assert!(!phone.shell.device.contains_key(secrets::SEED_SETTLED));
    let log = phone.keeper.log();
    let [made] = log.as_slice() else {
        panic!("one vault is made: {log:?}")
    };
    assert!(!made.contains("own=None"), "{made}");
    let own = phone
        .shell
        .synced
        .iter()
        .chain(phone.shell.device.iter())
        .filter(|(key, _)| key.starts_with(secrets::OWN_SEED_PREFIX))
        .count();
    assert!(own > 0);
}

#[test]
fn a_new_vault_is_made_only_when_restore_first_was_shown() {
    let mut phone = no_keychain_phone();
    phone.driver.start();
    phone.send_make(K::MakeNew(wire::WordsMakeNewTapped {}));
    phone.serve();
    assert_eq!(phone.make().make_new_label, "");
    assert_eq!(
        phone.keeper.log(),
        vec!["found own=None name=My vault seed=true".to_owned()]
    );
}

#[test]
fn a_founding_that_is_refused_says_so_and_try_again_founds_on_the_same_words() {
    let mut phone = no_keychain_phone();
    phone
        .keeper
        .set_found(Some(Found::Refused(FoundRefusal::NotFounded)));
    phone.driver.start();
    phone.serve();
    let state = phone.make();
    assert_eq!(state.phase, Phase::Failed as i32);
    assert_eq!(state.notice, "Couldn’t make the vault. Try again.");
    assert_eq!(state.primary_label, "Try again");
    assert_eq!(state.secondary_label, "Cancel");
    // The keep happened once; try again founds without keeping again.
    phone.keeper.set_found(None);
    let before = phone.shell.device.clone();
    phone.primary_make();
    assert!(phone.make().finished);
    assert_eq!(
        phone.shell.device.get(secrets::LOCAL_SEED),
        before.get(secrets::LOCAL_SEED)
    );
    assert_eq!(phone.keeper.log().len(), 2);
}

#[test]
fn a_session_still_opening_is_not_a_failure_to_blame_on_the_member() {
    let mut phone = no_keychain_phone();
    phone.keeper.set_found(Some(Found::NoSession));
    phone.driver.start();
    phone.serve();
    assert_eq!(
        phone.make().notice,
        "Centraid is still opening. Try again in a moment."
    );
}

#[test]
fn a_store_that_took_nothing_refuses_the_keep_and_try_again_keeps_the_same_words() {
    let mut phone = no_keychain_phone();
    phone.shell.refuse_device_writes = true;
    phone.driver.start();
    phone.serve();
    let state = phone.make();
    assert_eq!(state.phase, Phase::Failed as i32);
    assert_eq!(
        state.notice,
        "Couldn’t keep your recovery key on this phone. Try again."
    );
    assert!(phone.keeper.log().is_empty(), "nothing is founded unkept");
    // THE WORDS ARE STILL HELD, so "Try again" keeps the same ones and founds.
    phone.shell.refuse_device_writes = false;
    phone.primary_make();
    assert!(phone.make().finished);
    assert!(phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(
        !phone.shell.device.contains_key(secrets::WORDS_SAVED),
        "a second try is not a saved copy"
    );
}
