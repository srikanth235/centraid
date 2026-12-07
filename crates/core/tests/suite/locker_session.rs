//! Locker's session: closed it refuses every secret, open it opens after an idle limit on the
//! injected clock, and a secret comes back exactly as sealed.

use std::sync::Arc;

use centraid_core::rooms::RoomCtx as _;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_identity::RecoveryPhrase;
use centraid_vault::CommandStatus;
use centraid_vault::clock::{FixedClock, SeededIds};
use centraid_vault::commands::locker::field_id_of;
use serde_json::{Value, json};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const MINUTE: i64 = 60 * 1_000;
const ITEM: &str = "01900000-0000-7000-8000-000000000101";
const OTP_ITEM: &str = "01900000-0000-7000-8000-000000000102";
const OTP_FIELD: &str = "01900000-0000-7000-8000-000000000103";
const SECRET: &str = "  correct horse battery staple  ";

fn core(dir: &std::path::Path, clock: Arc<FixedClock>) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .for_fast_test()
            .with_seed(seed, 0)
            .with_clock(clock, Arc::new(SeededIds::new("locker-session"))),
    )
    .expect("core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle
}

fn command(handle: &Handle, name: &str, input: Value, key: &str) -> centraid_vault::CommandOutcome {
    handle.command(name, &input, key).expect("command runs")
}

fn seeded(dir: &std::path::Path, clock: Arc<FixedClock>) -> Handle {
    let handle = core(dir, clock);
    handle.locker_unlock().expect("unlock to seed");
    let field = field_id_of(ITEM, "password");
    let (ciphertext, key_id) = handle.locker_seal_field(&field, SECRET).expect("seal");
    let outcome = command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": ITEM, "type": "login", "title": "Bank",
            "fields": [{
                "field_id": field, "field_key": "password", "label": "Password",
                "kind": "sealed", "value": ciphertext, "key_id": key_id
            }]
        }),
        "seed-item",
    );
    assert_eq!(
        outcome.status,
        CommandStatus::Executed,
        "{:?}",
        outcome.reason
    );
    handle
}

#[test]
fn a_locked_locker_seals_reveals_and_compares_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded(dir.path(), Arc::new(FixedClock::at(NOW)));
    let field = field_id_of(ITEM, "password");
    let (_, key_id) = handle
        .locker_seal_field(&field, "other")
        .expect("open Locker seals");
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, &field)
            .expect("open")
            .as_str(),
        SECRET
    );

    handle.locker_lock().expect("lock");
    assert!(!handle.locker_unlocked());
    assert!(
        handle.locker_reveal_field(ITEM, &field).is_err(),
        "no reveal while locked"
    );
    assert!(
        handle.locker_seal_field(&field, "x").is_err(),
        "no sealing while locked"
    );
    assert!(
        handle.locker_shared_password_items().is_err(),
        "no comparison while locked"
    );

    let refused = command(
        &handle,
        "locker.set_field",
        json!({
            "item_id": ITEM, "field_id": field, "field_key": "password", "label": "Password",
            "kind": "sealed", "changed": true, "value": "plaintext", "key_id": key_id
        }),
        "plaintext-write",
    );
    assert_eq!(
        refused.status,
        CommandStatus::Failed,
        "a plaintext secret is never stored"
    );

    handle.locker_unlock().expect("unlock");
    assert_eq!(
        handle
            .locker_reveal_field(ITEM, &field)
            .expect("open again")
            .as_str(),
        SECRET,
        "a secret comes back exactly as sealed, spaces included"
    );
}

#[test]
fn an_idle_locker_locks_at_the_limit_and_every_use_restarts_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = seeded(dir.path(), clock.clone());
    let field = field_id_of(ITEM, "password");

    clock.advance_ms(5 * MINUTE - 1);
    assert!(
        handle.locker_unlocked(),
        "one tick short of the limit is still open"
    );
    assert!(handle.locker_reveal_field(ITEM, &field).is_ok());
    clock.advance_ms(4 * MINUTE);
    assert!(
        handle.locker_unlocked(),
        "a reveal counts as use and restarts the limit"
    );

    clock.advance_ms(MINUTE);
    assert!(!handle.locker_unlocked(), "five idle minutes lock it");
    assert!(handle.locker_reveal_field(ITEM, &field).is_err());
    assert!(handle.locker_shared_password_items().is_err());

    handle.locker_unlock().expect("unlock again");
    assert!(
        handle.locker_unlocked(),
        "a fresh unlock starts a fresh limit"
    );
}

#[test]
fn a_refused_unlock_is_counted_and_opens_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded(dir.path(), Arc::new(FixedClock::at(NOW)));
    handle.locker_lock().expect("lock");
    assert_eq!(handle.locker_failed_unlocks().expect("count").0, 0);
    assert_eq!(handle.locker_unlock_failed().expect("recorded"), 1);
    assert_eq!(handle.locker_unlock_failed().expect("recorded"), 2);
    assert_eq!(handle.locker_failed_unlocks().expect("count").0, 2);
    assert!(!handle.locker_unlocked(), "a refusal never opens Locker");
}

#[test]
fn a_one_time_code_seed_never_leaves_through_the_reveal_path() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded(dir.path(), Arc::new(FixedClock::at(NOW)));
    let (ciphertext, key_id) = handle
        .locker_seal_field(OTP_FIELD, "JBSWY3DPEHPK3PXP")
        .expect("seal the seed");
    let outcome = command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": OTP_ITEM, "type": "login", "title": "Mail",
            "fields": [{
                "field_id": OTP_FIELD, "label": "One-time code", "kind": "otp",
                "value": ciphertext, "key_id": key_id
            }]
        }),
        "seed-otp",
    );
    assert_eq!(
        outcome.status,
        CommandStatus::Executed,
        "{:?}",
        outcome.reason
    );
    assert!(
        handle.locker_reveal_field(OTP_ITEM, OTP_FIELD).is_err(),
        "the reveal path never answers a seed"
    );
}
