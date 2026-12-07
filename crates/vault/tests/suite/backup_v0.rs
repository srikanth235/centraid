use crate::backup_support;

use std::collections::BTreeMap;

use backup_support::{Rig, T0};
use centraid_media::sealed::PlaintextHash;
use centraid_vault::backup::{
    drill,
    engine::{Env, GatewayPass, Step},
    restore::Restore,
    store::{MemoryStore, Store},
    tree,
};
use centraid_vault::{Command, CommandStatus, Principal, Vault, commands::Registry, model::Kind};
use serde_json::json;

fn finish(env: &Env<'_>, store: &MemoryStore) {
    let mut pass = GatewayPass::new(env, store).expect("pass");
    for _ in 0..10_000 {
        match pass.step().expect("step") {
            Step::Done => return,
            Step::Stopped(reason) => panic!("backup stopped: {reason:?}"),
            Step::Worked | Step::Restarted => {}
        }
    }
    panic!("bounded backup did not finish");
}

fn recovered(rig: &Rig, store: &MemoryStore) -> BTreeMap<PlaintextHash, Vec<u8>> {
    let fresh = tempfile::tempdir().expect("fresh phone");
    let stores: [&dyn Store; 1] = [store];
    let head = store.head().expect("head").expect("published");
    let restore = Restore::open(&rig.keys, &stores, &head.name).expect("fresh manifest");
    let expected = drill::dump(rig.vault()).expect("source records");
    let mut media = BTreeMap::new();
    restore
        .restore_all(
            &fresh.path().join("vault.db"),
            &mut |path| {
                let vault = Vault::open(path).expect("fresh phone opens");
                assert_eq!(drill::dump(&vault).expect("restored records"), expected);
                Ok(())
            },
            &mut |entry, bytes| {
                assert_eq!(PlaintextHash::of(bytes), entry.h);
                media.insert(entry.h, bytes.to_vec());
                Ok(())
            },
        )
        .expect("fresh phone restore");
    media
}

#[test]
fn first_backup_accumulates_across_repeated_cuts_before_publication() {
    let rig = Rig::new("first-cuts");
    rig.grow(90, "notes");
    let photo = b"an original";
    let hash = rig.add_original(photo);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    let target = rig.snapshot(T0);
    let env = rig.env(T0);
    let mut first = GatewayPass::new(&env, &store).expect("pass");
    assert!(matches!(
        first.step().expect("discover streamed records"),
        Step::Worked
    ));
    assert!(store.head().expect("head").is_none());
    drop(first);
    let stored = store.counts().frames;
    for _ in 0..10 {
        let mut pass = GatewayPass::new(&env, &store).expect("restart");
        assert!(matches!(pass.step().expect("discover"), Step::Worked));
    }
    assert_eq!(
        store.counts().frames,
        stored,
        "discovery preserves remote progress"
    );
    finish(&env, &store);
    assert_eq!(
        store.head().expect("head").expect("published").name,
        target.root.name
    );
    assert_eq!(
        store.counts().frames,
        store.counts().stored,
        "acknowledged objects are never resubmitted"
    );
    assert_eq!(
        recovered(&rig, &store).get(&hash).map(Vec::as_slice),
        Some(photo.as_slice())
    );
}

#[test]
fn records_restore_before_local_media_is_read_then_media_catches_up() {
    let rig = Rig::new("records-before-media");
    rig.grow(4, "saved notes");
    let original = b"a PDF that can wait for Wi-Fi";
    let hash = rig.add_original(original);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    let first = rig.snapshot(T0);
    let env = rig.env(T0);
    let mut records = GatewayPass::new(&env, &store).expect("pass");
    while !records.past_records() {
        assert!(matches!(records.step().expect("records"), Step::Worked));
    }
    assert_eq!(env.source_reads(), 0);
    assert!(
        !rig.state
            .blob_confirmed(&hash)
            .expect("unconfirmed original")
    );
    let root = tree::root_of(&rig.state, &first.root).expect("root");
    let entries = tree::entries_of(&rig.state, &root.blob_set_root).expect("entries");
    assert!(
        entries
            .iter()
            .any(|entry| entry.h == hash && entry.size == original.len() as u64)
    );
    assert!(recovered(&rig, &store).is_empty());
    drop(records);
    let heads = store.counts().heads;
    finish(&rig.env(T0 + 1_000), &store);
    assert_eq!(
        store.counts().heads,
        heads,
        "media confirmation never rewrites the head"
    );
    assert_eq!(
        store.head().expect("head").expect("published").name,
        first.root.name
    );
    assert_eq!(
        recovered(&rig, &store).get(&hash).map(Vec::as_slice),
        Some(original.as_slice())
    );
}

#[test]
fn overdue_trash_shared_attachment_and_committed_purge_restore_exactly() {
    let rig = Rig::new("deletion-boundary");
    let body = b"shared PDF bytes";
    let hash = rig.add_original(body);
    let ids = [rig.vault().ids().next(), rig.vault().ids().next()];
    for id in &ids {
        rig.vault()
            .commit(|tx| {
                tx.insert_entity(id, Kind::Document, "Lease", &rig.vault().clock().now_text())?;
                tx.connection().execute(
                    "INSERT INTO document(id, blob, media_type) VALUES (?1, ?2, 'application/pdf')",
                    rusqlite::params![
                        centraid_vault::id::parse_id_bytes(id)?,
                        hash.as_bytes().as_slice()
                    ],
                )?;
                Ok(())
            })
            .expect("document");
    }
    let registry = Registry::with_system_commands().expect("commands");
    let act = |name: &str, id: &str| {
        let out = rig
            .vault()
            .execute(
                &registry,
                &Principal::owner("phone"),
                &Command::new(name, json!({"id": id})),
            )
            .expect("command");
        assert_eq!(out.status, CommandStatus::Executed, "{out:?}");
    };
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    act("entity.trash", &ids[0]);
    act("entity.trash", &ids[1]);
    rig.scratch.clock.advance_ms(31 * 86_400_000);
    rig.snapshot(T0);
    finish(&rig.env(T0), &store);
    assert_eq!(
        recovered(&rig, &store).get(&hash).map(Vec::as_slice),
        Some(body.as_slice())
    );
    act("entity.restore", &ids[1]);
    act("entity.purge", &ids[0]);
    rig.vault().collect_blobs().expect("collect");
    rig.snapshot(T0 + 1_000);
    finish(&rig.env(T0 + 1_000), &store);
    assert!(
        recovered(&rig, &store).contains_key(&hash),
        "live renter protects the shared bytes"
    );
    act("entity.trash", &ids[1]);
    act("entity.purge", &ids[1]);
    rig.vault().collect_blobs().expect("last renter collected");
    rig.snapshot(T0 + 2_000);
    finish(&rig.env(T0 + 2_000), &store);
    assert!(
        !recovered(&rig, &store).contains_key(&hash),
        "committed purge drops the last reference"
    );
}

#[test]
fn an_unavailable_original_does_not_hide_an_acknowledged_file() {
    let rig = Rig::new("independent-media");
    let present = rig.add_original(b"available original");
    let missing = rig.add_original(b"unavailable original");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    let target = rig.snapshot(T0);
    rig.vault()
        .blobs()
        .expect("store")
        .remove(&missing.to_hex())
        .expect("unavailable source");
    let env = rig.env(T0);
    finish(&env, &store);
    assert_eq!(
        store.head().expect("head").expect("published").name,
        target.root.name
    );
    assert!(
        rig.state
            .blob_confirmed(&present)
            .expect("available receipt")
    );
    assert!(!rig.state.blob_confirmed(&missing).expect("missing receipt"));
    assert!(centraid_vault::backup::engine::held_whole(&env, "desk", &present).expect("holding"));
    assert!(!centraid_vault::backup::engine::held_whole(&env, "desk", &missing).expect("missing"));
    let restored = recovered(&rig, &store);
    assert_eq!(
        restored.get(&present).map(Vec::as_slice),
        Some(b"available original".as_slice())
    );
    assert!(!restored.contains_key(&missing));
}
