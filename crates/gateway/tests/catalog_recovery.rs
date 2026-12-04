//! Missing or blank catalog protection: intact packfiles force read-only recovery
//! mode so `orphans_once` never unlinks them, and `rebuild_catalog` restores
//! physical object locations and verified signed heads/holds from `state.journal`.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use centraid_gateway::rules::bundle::Frame;
use centraid_gateway::rules::ids::{Name, VaultId};
use centraid_gateway::rules::limits::ORPHAN_MIN_AGE_MS;
use centraid_gateway::rules::signing::{HeadFields, sign_head};
use centraid_gateway::rules::state::State as _;
use centraid_gateway::rules::wire::SetHead;
use centraid_gateway::server::Shared;
use centraid_gateway::server::harness::{pair_secret, spawn};
use centraid_gateway::server::recovery::rebuild_catalog;
use centraid_gateway::server::state::STATE_FILE;
use centraid_gateway::server::sweeps::orphans_once;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_state_db_with_intact_pack_enters_recovery_and_rebuilds_catalog() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    let key = ed25519_dalek::SigningKey::from_bytes(&[73_u8; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let paired = pair_secret(
        &gateway.first_contact(),
        &key,
        "recovery-phone",
        gateway.mint_pairing_secret(),
    )
    .await
    .expect("pairs");
    let phone = gateway.client(paired.token);

    let root_name = Name::from_bytes(blake3::derive_key("recovery root", b"root-1"));
    let root_frame = Frame::of(root_name, vec![0xAB; 4096]);
    let chunk_name = Name::from_bytes(blake3::derive_key("recovery chunk", b"chunk-1"));
    let chunk_frame = Frame::of(chunk_name, vec![0xCD; 8192]);
    let answer = phone
        .bundle(&vault, &[root_frame, chunk_frame])
        .await
        .expect("uploads bundle");
    assert_eq!(answer.stored(), 2);

    let now = gateway.shared().now();
    let fields = HeadFields {
        epoch: paired.epoch,
        generation: 1,
        writes: 1,
        taken_at_ms: now,
        manifest: root_name,
        prev: None,
    };
    let sig = sign_head(&key, &gateway.gateway_id, &fields);
    let _head = phone
        .set_head(
            &vault,
            &SetHead {
                generation: fields.generation,
                writes: fields.writes,
                taken_at_ms: fields.taken_at_ms,
                name: fields.manifest,
                prev: fields.prev,
                signature: sig,
            },
        )
        .await
        .expect("sets head");

    let catalog_before = phone.catalog(&vault, None).await.unwrap().version;
    drop(gateway);

    // Delete state.db (and any WAL/SHM sidecars), leaving identity + packs/ + state.journal intact.
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.path().join(format!("{STATE_FILE}{suffix}")));
    }

    let future_clock = Arc::new(AtomicI64::new(
        centraid_gateway::server::system_now_ms() + ORPHAN_MIN_AGE_MS * 10,
    ));
    let clock_fn = {
        let clock = Arc::clone(&future_clock);
        Arc::new(move || clock.load(Ordering::SeqCst))
    };

    let reopened = Shared::open(dir.path(), clock_fn).expect("reopens in recovery mode");
    assert!(
        reopened.is_recovery_mode(),
        "missing state.db beside intact pack must enter read-only recovery mode"
    );

    // Orphan cleanup must refuse to delete the intact pack even far in the future.
    let removed = orphans_once(&reopened).expect("orphans_once succeeds as no-op");
    assert_eq!(removed, 0);
    assert_eq!(
        reopened.store().pack_files().expect("lists packs").len(),
        1,
        "intact packfile must survive orphan cleanup"
    );

    // Rebuild catalog from physical pack headers + verified signed journal.
    let report = rebuild_catalog(&reopened).expect("rebuilds catalog");
    assert_eq!(report.vaults, 1);
    assert_eq!(report.packs_scanned, 1);
    assert_eq!(report.objects_indexed, 2);
    assert_eq!(report.objects_damaged, 0);
    assert_eq!(report.heads_restored, 1);
    assert!(!reopened.is_recovery_mode());

    let catalog_after = reopened
        .rules(|gw| Ok(gw.state.vault(&vault)?.unwrap().catalog))
        .unwrap();
    assert_ne!(catalog_before.id, catalog_after.id);
    rebuild_catalog(&reopened).unwrap();
    let catalog_rebuilt_again = reopened
        .rules(|gw| Ok(gw.state.vault(&vault)?.unwrap().catalog))
        .unwrap();
    assert_ne!(catalog_after.id, catalog_rebuilt_again.id);

    // Both objects and the signed head are now back in state.db.
    reopened
        .rules(|gw| {
            let head = gw.state.head(&vault)?.expect("head restored");
            assert_eq!(head.name, root_name);
            assert_eq!(head.writes, 1);
            assert!(gw.state.object(&vault, &root_name)?.is_some());
            assert!(gw.state.object(&vault, &chunk_name)?.is_some());
            Ok(())
        })
        .expect("catalog contains rebuilt objects and head");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rolled_back_deletion_hold_cannot_purge_a_restored_object() {
    use centraid_gateway::rules::signing::{sign_delete, sign_undo};
    use centraid_gateway::rules::wire::{DeleteRequest, UndoRequest};
    use centraid_gateway::server::system_clock;

    let dir = tempfile::tempdir().unwrap();
    let gateway = spawn(dir.path()).await.unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[65; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let paired = pair_secret(
        &gateway.first_contact(),
        &key,
        "phone",
        gateway.mint_pairing_secret(),
    )
    .await
    .unwrap();
    let phone = gateway.client(paired.token);
    let name = Name::from_bytes([28; 32]);
    phone
        .bundle(&vault, &[Frame::of(name, vec![7; 128])])
        .await
        .unwrap();
    gateway.advance_clock(centraid_gateway::rules::limits::MIN_COLLECT_AGE_MS);
    phone
        .delete(
            &vault,
            &DeleteRequest {
                names: vec![name],
                generation: 1,
                head_root: None,
                signature: sign_delete(&key, &gateway.gateway_id, paired.epoch, 1, None, &[name]),
            },
        )
        .await
        .unwrap();
    let held = phone.held(&vault, None, 10).await.unwrap();
    assert_eq!(held.len(), 1);
    let old_hold = gateway
        .shared()
        .rules(|gw| Ok(gw.state.object(&vault, &name)?.unwrap().hold))
        .unwrap();
    phone
        .undo(
            &vault,
            &UndoRequest {
                names: Some(vec![name]),
                generation: 2,
                signature: sign_undo(&key, &gateway.gateway_id, paired.epoch, 2, Some(&[name])),
            },
        )
        .await
        .unwrap();
    assert!(phone.held(&vault, None, 10).await.unwrap().is_empty());
    gateway
        .shared()
        .rules(|gw| {
            gw.state
                .set_hold(&vault, &name, old_hold)
                .map_err(Into::into)
        })
        .unwrap();
    drop(phone);
    gateway.shutdown().await;

    let reopened = Shared::open(dir.path(), system_clock()).unwrap();
    assert!(reopened.is_recovery_mode());
    rebuild_catalog(&reopened).unwrap();
    let restored = reopened
        .rules(|gw| Ok(gw.state.object(&vault, &name)?.unwrap()))
        .unwrap();
    assert!(restored.hold.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rebuild_catalog_after_lifted_and_operator_undo() {
    use centraid_gateway::rules::signing::sign_delete;
    use centraid_gateway::rules::wire::{DeleteRequest, FrameResult};
    use centraid_gateway::server::operator::{self, Verb};

    for operator_undo in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let gateway = spawn(dir.path()).await.expect("spawned");
        let key = ed25519_dalek::SigningKey::from_bytes(&[79; 32]);
        let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
        let paired = pair_secret(
            &gateway.first_contact(),
            &key,
            "phone",
            gateway.mint_pairing_secret(),
        )
        .await
        .expect("pairs");
        let phone = gateway.client(paired.token);
        let root = Name::from_bytes([80; 32]);
        let name = Name::from_bytes([81; 32]);
        let frame = Frame::of(name, vec![42; 512]);
        phone
            .bundle(&vault, &[Frame::of(root, vec![43; 512]), frame.clone()])
            .await
            .expect("uploads");
        let fields = HeadFields {
            epoch: paired.epoch,
            generation: 1,
            writes: 1,
            taken_at_ms: gateway.shared().now(),
            manifest: root,
            prev: None,
        };
        phone
            .set_head(
                &vault,
                &SetHead {
                    generation: 1,
                    writes: 1,
                    taken_at_ms: fields.taken_at_ms,
                    name: root,
                    prev: None,
                    signature: sign_head(&key, &gateway.gateway_id, &fields),
                },
            )
            .await
            .expect("head");
        gateway.advance_clock(centraid_gateway::rules::limits::MIN_COLLECT_AGE_MS);
        let answer = phone
            .delete(
                &vault,
                &DeleteRequest {
                    generation: 2,
                    head_root: Some(root),
                    names: vec![name],
                    signature: sign_delete(
                        &key,
                        &gateway.gateway_id,
                        paired.epoch,
                        2,
                        Some(&root),
                        &[name],
                    ),
                },
            )
            .await
            .expect("holds");
        assert_eq!(answer.deleted, vec![name]);
        assert_eq!(phone.held(&vault, None, 10).await.expect("held").len(), 1);
        if operator_undo {
            operator::run(gateway.shared(), &vault, Verb::Undo, false).expect("operator undo");
        } else {
            let answer = phone
                .bundle(&vault, std::slice::from_ref(&frame))
                .await
                .expect("lifts");
            assert_eq!(answer.results, vec![FrameResult::Held { name }]);
        }
        assert!(phone.held(&vault, None, 10).await.expect("held").is_empty());
        drop(phone);
        gateway.shutdown().await;
        for suffix in ["", "-wal", "-shm"] {
            let path = dir.path().join(format!("{STATE_FILE}{suffix}"));
            if path.exists() {
                std::fs::remove_file(path).expect("remove catalog");
            }
        }
        let reopened =
            Shared::open(dir.path(), centraid_gateway::server::system_clock()).expect("opens");
        assert!(reopened.is_recovery_mode());
        let report = rebuild_catalog(&reopened).expect("rebuild");
        assert_eq!(report.objects_indexed, 2);
        assert_eq!(report.holds_restored, 0, "undo mode: {operator_undo}");
        reopened
            .rules(|gw| {
                let restored = gw.state.object(&vault, &name)?.expect("restored");
                assert!(restored.hold.is_none(), "undo mode: {operator_undo}");
                assert_eq!(restored.digest, frame.digest);
                assert_eq!(restored.size, frame.bytes.len() as u64);
                Ok(())
            })
            .expect("catalog");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_unhold_journal_write_keeps_the_hold_and_original_pack() {
    use centraid_gateway::rules::signing::{sign_delete, sign_undo};
    use centraid_gateway::rules::wire::{DeleteRequest, UndoRequest};
    use centraid_gateway::server::recovery::JOURNAL_FILE;

    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    let key = ed25519_dalek::SigningKey::from_bytes(&[84; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let paired = pair_secret(
        &gateway.first_contact(),
        &key,
        "phone",
        gateway.mint_pairing_secret(),
    )
    .await
    .expect("pairs");
    let phone = gateway.client(paired.token);
    let name = Name::from_bytes([85; 32]);
    let frame = Frame::of(name, vec![86; 256]);
    phone
        .bundle(&vault, std::slice::from_ref(&frame))
        .await
        .expect("uploads");
    gateway.advance_clock(centraid_gateway::rules::limits::MIN_COLLECT_AGE_MS);
    let deleted = phone
        .delete(
            &vault,
            &DeleteRequest {
                generation: 1,
                head_root: None,
                names: vec![name],
                signature: sign_delete(&key, &gateway.gateway_id, paired.epoch, 1, None, &[name]),
            },
        )
        .await
        .expect("holds");
    assert_eq!(deleted.deleted, vec![name]);
    let original_packs = gateway.shared().store().pack_files().expect("packs");
    let journal = dir
        .path()
        .join("packs")
        .join(vault.hex())
        .join(JOURNAL_FILE);
    let saved = journal.with_extension("saved");
    std::fs::rename(&journal, &saved).expect("save journal");
    std::fs::create_dir(&journal).expect("reject journal writes");
    assert!(
        phone
            .bundle(&vault, std::slice::from_ref(&frame))
            .await
            .is_err()
    );
    assert!(
        phone
            .undo(
                &vault,
                &UndoRequest {
                    names: Some(vec![name]),
                    generation: 2,
                    signature: sign_undo(&key, &gateway.gateway_id, paired.epoch, 2, Some(&[name])),
                },
            )
            .await
            .is_err()
    );
    assert!(
        centraid_gateway::server::operator::run(
            gateway.shared(),
            &vault,
            centraid_gateway::server::operator::Verb::Undo,
            false
        )
        .is_err()
    );
    assert_eq!(phone.held(&vault, None, 10).await.expect("held").len(), 1);
    assert_eq!(
        gateway
            .shared()
            .rules(|gw| Ok(gw.state.vault(&vault)?.expect("vault").generation))
            .expect("catalog generation"),
        1,
        "a failed undo never consumes its generation"
    );
    assert_eq!(
        phone
            .get(&vault, &name, None)
            .await
            .expect("original bytes"),
        frame.bytes
    );
    let after = gateway.shared().store().pack_files().expect("packs");
    assert_eq!(after.len(), original_packs.len());
    assert_eq!(after[0].pack_id, original_packs[0].pack_id);
    std::fs::remove_dir(&journal).expect("remove fault");
    std::fs::rename(&saved, &journal).expect("restore journal");
    gateway.shutdown().await;
}
