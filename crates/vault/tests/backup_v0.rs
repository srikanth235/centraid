mod backup_support;

use std::collections::BTreeMap;

use backup_support::{Rig, T0};
use centraid_media::sealed::{Class, PlaintextHash};
use centraid_vault::backup::{
    content, drill,
    engine::{Env, GatewayPass, Step},
    restore::Restore,
    snapshot::{self, Options},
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
    while first.stats.bundles == 0 {
        assert!(matches!(first.step().expect("step"), Step::Worked));
    }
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
    let options = Options {
        defer_content: true,
        ..Options::at(T0)
    };
    let first = rig.snapshot_with(options);
    let env = rig.env(T0);
    finish(&env, &store);
    assert_eq!(env.source_reads(), 0);
    let root = tree::root_of(&rig.state, &first.root).expect("root");
    assert!(tree::entries_of(&rig.state, &root.blobs).expect("entries")[0].is_unheld());
    assert!(recovered(&rig, &store).is_empty());

    let refs = content::refs_of(
        rig.vault(),
        &rig.keys,
        &hash,
        original.len() as u64,
        Class::Originals,
    )
    .expect("read")
    .expect("available");
    rig.state
        .put_blob_chunks(&hash, Class::Originals, &refs)
        .expect("durable manifest");
    snapshot::take(
        rig.vault(),
        &rig.keys,
        &rig.state,
        &rig.staging,
        &rig.directory,
        Options {
            defer_content: true,
            ..Options::at(T0 + 1_000)
        },
    )
    .expect("media checkpoint");
    finish(&rig.env(T0 + 1_000), &store);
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
    let mut history = Vec::new();
    let mut retain = || {
        let head = store.head().unwrap().unwrap();
        rig.state
            .pin_checkpoint(store.gateway_id(), &head.name, T0 as i64)
            .unwrap();
        history.push((head.name, drill::dump(rig.vault()).unwrap()));
    };
    rig.snapshot(T0 - 1000);
    finish(&rig.env(T0 - 1000), &store);
    retain();
    act("entity.trash", &ids[0]);
    act("entity.trash", &ids[1]);
    rig.scratch.clock.advance_ms(31 * 86_400_000);
    rig.snapshot(T0);
    finish(&rig.env(T0), &store);
    assert_eq!(
        recovered(&rig, &store).get(&hash).map(Vec::as_slice),
        Some(body.as_slice())
    );
    retain();
    act("entity.restore", &ids[1]);
    act("entity.purge", &ids[0]);
    rig.vault().collect_blobs().expect("collect");
    rig.snapshot(T0 + 1_000);
    finish(&rig.env(T0 + 1_000), &store);
    assert!(
        recovered(&rig, &store).contains_key(&hash),
        "live renter protects the shared bytes"
    );
    retain();
    act("entity.trash", &ids[1]);
    act("entity.purge", &ids[1]);
    rig.vault().collect_blobs().expect("last renter collected");
    rig.snapshot(T0 + 2_000);
    finish(&rig.env(T0 + 2_000), &store);
    assert!(
        !recovered(&rig, &store).contains_key(&hash),
        "committed purge drops the last reference"
    );
    let env = rig.env(T0 + 3000);
    let mut outcome = None;
    for _ in 0..256 {
        outcome = centraid_vault::backup::retention::collect_window(&env, &store, 1).unwrap();
        if outcome.is_some() {
            break;
        }
    }
    assert!(matches!(
        outcome,
        Some(centraid_vault::backup::retention::Collected::Done { .. })
    ));
    assert_eq!(history.len(), 3);
    for (head, expected) in history {
        let fresh = tempfile::tempdir().unwrap();
        let restore = Restore::open(&rig.keys, &[&store], &head).unwrap();
        let mut opened = false;
        restore
            .restore_all(
                &fresh.path().join("vault.db"),
                &mut |path| {
                    let vault = Vault::open(path).unwrap();
                    assert_eq!(drill::dump(&vault).unwrap(), expected);
                    Ok(())
                },
                &mut |entry, bytes| {
                    if entry.h == hash {
                        assert_eq!(bytes, body);
                        opened = true;
                    }
                    Ok(())
                },
            )
            .unwrap();
        assert!(opened);
    }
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
    let confirmed = rig
        .state
        .confirmed_media("desk", &target.root.name, Class::Originals)
        .expect("receipts");
    assert!(confirmed.contains(&present));
    assert!(!confirmed.contains(&missing));
    assert!(centraid_vault::backup::engine::held_whole(&env, "desk", &present).expect("holding"));
    assert!(!centraid_vault::backup::engine::held_whole(&env, "desk", &missing).expect("missing"));
    let restored = recovered(&rig, &store);
    assert_eq!(
        restored.get(&present).map(Vec::as_slice),
        Some(b"available original".as_slice())
    );
    assert!(!restored.contains_key(&missing));
}

#[test]
fn publish_a_complete_interrupted_checkpoint_even_if_notes_keep_changing() {
    let rig = Rig::new("three-steps");
    let gateway = MemoryStore::new("desk");
    gateway.set_clock_ms(T0 * 2);
    rig.pair(&gateway);
    rig.grow(1, "first note");
    let first = rig.snapshot(T0);
    {
        let env = rig.env(T0);
        let mut pass = GatewayPass::new(&env, &gateway).expect("pass");
        while pass.stats.bundles == 0 {
            assert!(matches!(pass.step().expect("step"), Step::Worked));
        }
    }
    assert!(gateway.head().expect("head").is_none());
    let sent = gateway.counts().frames;
    rig.grow(1, "second note");
    let latest = rig.snapshot(T0 + 60_000);
    let env = rig.env(T0 + 60_000);
    let mut pass = GatewayPass::new(&env, &gateway).expect("restart");
    pass.step().expect("publish the interrupted revision");
    assert_eq!(gateway.head().expect("head").unwrap().name, first.root.name);
    assert_eq!(gateway.counts().frames, sent);
    drop(pass);
    finish(&env, &gateway);
    assert_eq!(
        gateway.head().expect("head").unwrap().name,
        latest.root.name
    );
    recovered(&rig, &gateway);
}

#[test]
fn a_published_v0_backup_opens_without_the_original_phone_or_writer() {
    use centraid_media::sealed::{BackupKeys, Name};
    use centraid_vault::backup::store::Outgoing;
    use std::io::Read;
    let mut input = &include_bytes!("fixtures/published-v0-6c58ef23.bin")[..];
    let mut name = [0; 32];
    input.read_exact(&mut name).expect("published head");
    let head = Name::from_bytes(name);
    let gateway = MemoryStore::new("reader");
    while !input.is_empty() {
        input.read_exact(&mut name).expect("object name");
        let mut len = [0; 4];
        input.read_exact(&mut len).expect("object length");
        let mut object = vec![0; u32::from_le_bytes(len) as usize];
        input.read_exact(&mut object).expect("sealed object");
        gateway
            .bundle(&[Outgoing::of(Name::from_bytes(name), object)])
            .expect("load fixture");
    }
    let keys = BackupKeys::from_root(&[0x42; 32]);
    let restore = Restore::open(&keys, &[&gateway], &head).expect("published catalog");
    let dir = tempfile::tempdir().expect("replacement phone");
    let mut originals = Vec::new();
    restore
        .restore_all(
            &dir.path().join("vault.db"),
            &mut |file| {
                let vault = Vault::open(file).expect("open published records");
                let notes =
                    centraid_vault::backup::restore::retained_notes(&vault, "", 16).expect("notes");
                assert!(
                    notes
                        .iter()
                        .any(|n| n.title.contains("retained note")
                            || n.body.contains("retained note"))
                );
                Ok(())
            },
            &mut |entry, bytes| {
                assert_eq!(entry.h, PlaintextHash::of(bytes));
                originals.push(bytes.to_vec());
                Ok(())
            },
        )
        .expect("restore the published backup");
    assert_eq!(originals, vec![b"an original from the v0 phone".to_vec()]);
}
