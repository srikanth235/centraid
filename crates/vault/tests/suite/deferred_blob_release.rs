//! Physical bytes are removed only after the outer transaction commits and the final reference
//! check says no live row reclaimed them.

use crate::common;

use centraid_vault::clock::Clock;
use centraid_vault::commands::Registry;
use common::{Scratch, world::World};
use serde_json::json;

fn world(seed: &str) -> World {
    World {
        scratch: Scratch::founded_with_blobs(seed).expect("vault and byte store"),
        registry: Registry::with_system_commands().expect("command registry"),
    }
}

#[test]
fn release_waits_for_outer_commit_and_final_reference_check() {
    let world = world("deferred_release");
    let note = world.note("File holder");
    let bytes = b"released only after commit";
    let hash = world
        .vault()
        .blobs()
        .expect("attached store")
        .put(bytes)
        .expect("store bytes");

    world
        .vault()
        .commit(|_| {
            world.vault().commit(|tx| {
                tx.defer_blob_release(&hash);
                Ok(())
            })?;
            world.vault().commit(|tx| {
                centraid_vault::blob::stage(tx.connection(), &hash, bytes.len() as i64)?;
                tx.connection().execute(
                    "INSERT INTO note_asset (id, note_id, blob, name, media_type, position)
                     VALUES (?1, ?2, ?3, 'file.bin', 'application/octet-stream', 1)",
                    rusqlite::params![
                        common::bind_param(&world.vault().ids().next()),
                        common::bind_param(&note),
                        common::bind_param(&hash)
                    ],
                )?;
                Ok(())
            })?;
            Ok(())
        })
        .expect("commit with a new reference");
    assert!(world.vault().blobs().unwrap().has(&hash).unwrap());

    let unclaimed = world
        .vault()
        .blobs()
        .expect("attached store")
        .put(b"now unclaimed")
        .expect("store second bytes");
    let outcome = world.vault().commit(|_| {
        world.vault().commit(|tx| {
            tx.defer_blob_release(&unclaimed);
            Ok(())
        })?;
        Ok(())
    });
    assert!(outcome.is_ok());
    assert!(!world.vault().blobs().unwrap().has(&unclaimed).unwrap());
}

#[test]
fn rollback_does_not_remove_a_deferred_blob() {
    let world = world("deferred_release_rollback");
    let hash = world
        .vault()
        .blobs()
        .expect("attached store")
        .put(b"keep on rollback")
        .expect("store bytes");

    let result = world.vault().commit(|_| -> centraid_vault::Result<()> {
        world.vault().commit(|tx| {
            tx.defer_blob_release(&hash);
            Ok(())
        })?;
        Err(centraid_vault::VaultError::Invariant {
            context: "injected rollback".to_owned(),
        })
    });
    assert!(result.is_err());
    assert!(world.vault().blobs().unwrap().has(&hash).unwrap());
}

#[test]
fn regular_blob_collection_still_removes_the_files_after_commit() {
    let world = world("deferred_release_command");
    let hash = world
        .vault()
        .blobs()
        .expect("attached store")
        .put(b"orphaned bytes")
        .expect("store bytes");
    world.ok("blob.stage", json!({ "hash": hash, "size": 14 }));
    world.ok("blob.collect", json!({}));
    assert!(!world.vault().blobs().unwrap().has(&hash).unwrap());
}

#[test]
fn nested_commands_share_the_outer_commit_instant() {
    let world = world("deferred_release_instant");
    world
        .vault()
        .commit(|_| {
            let first = world
                .vault()
                .commit(|tx| Ok(tx.instant(|| world.scratch.clock.now_text())))?
                .value;
            world.scratch.clock.advance_ms(30_000);
            let second = world
                .vault()
                .commit(|tx| Ok(tx.instant(|| world.scratch.clock.now_text())))?
                .value;
            assert_eq!(first, second);
            Ok(())
        })
        .expect("outer commit");
}
