//! The original-byte census counts distinct held bytes, not photo rows.

use crate::common;

use std::collections::BTreeSet;

use centraid_vault::model::Kind;
use common::{Scratch, world::World};
use serde_json::json;

#[test]
fn census_counts_shared_stills_once_and_includes_kept_live_photo_motion() {
    let scratch = Scratch::founded_with_blobs("originals_census").expect("vault with bytes");
    let w = World {
        scratch,
        registry: centraid_vault::commands::Registry::with_system_commands().expect("registry"),
    };
    let still = w
        .vault()
        .blobs()
        .expect("store")
        .put(b"still bytes")
        .expect("still");
    let motion = w
        .vault()
        .blobs()
        .expect("store")
        .put(b"motion bytes")
        .expect("motion");
    w.ok("blob.stage", json!({ "hash": still, "size": 11 }));
    w.ok("blob.stage", json!({ "hash": motion, "size": 12 }));

    let album = w.ok(
        "container.create",
        json!({ "kind": "album", "title": "Keep" }),
    )["id"]
        .as_str()
        .expect("album id")
        .to_owned();
    let first = w.mint();
    let second = w.mint();
    w.commit(|tx| {
        for (id, title, motion_blob) in [
            (first.as_str(), "First", Some(motion.as_str())),
            (second.as_str(), "Second", None),
        ] {
            tx.insert_entity(id, Kind::Photo, title, common::world::AT)?;
            tx.connection().execute(
                "INSERT INTO photo (id, blob, media_type, form, motion_blob, effective_at)
                 VALUES (?1, ?2, 'image/jpeg', 'scan', ?3, 0)",
                rusqlite::params![
                    common::bind_param(id),
                    common::bind_param(&still),
                    motion_blob.map(common::bind_param)
                ],
            )?;
        }
        Ok(())
    });
    w.ok(
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": first }),
    );

    let kept = BTreeSet::from([album]);
    let census = centraid_vault::originals::census(w.vault(), &kept)
        .expect("census succeeds")
        .expect("store is attached");
    assert_eq!(
        census.on_device.count, 2,
        "still and motion are distinct byte objects"
    );
    assert_eq!(
        census.on_device.bytes, 23,
        "the shared still is counted once"
    );
    assert_eq!(
        census.kept.count, 2,
        "any kept photo holder keeps the still and its motion"
    );
    assert_eq!(census.kept.bytes, 23);
}

#[test]
fn a_protected_raw_photo_keeps_its_jpeg_companion_too() {
    let w = World {
        scratch: Scratch::founded_with_blobs("raw_pair").expect("vault with bytes"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("registry"),
    };
    let stage = |bytes: &[u8]| {
        let hash = w
            .vault()
            .blobs()
            .expect("store")
            .put(bytes)
            .expect("staged");
        w.ok("blob.stage", json!({"hash": hash, "size": bytes.len()}));
        hash
    };
    let raw = stage(b"raw file");
    let jpeg = stage(b"paired jpeg");
    let album = w.ok(
        "container.create",
        json!({"kind": "album", "title": "Keep"}),
    )["id"]
        .as_str()
        .expect("album")
        .to_owned();
    let photo = w.ok(
        "photo.add",
        json!({
            "blob": raw, "media_type": "image/x-adobe-dng",
            "companion_blob": jpeg, "companion_media_type": "image/jpeg",
            "taken_at": "2025-03-03T08:00:00.000Z", "offset_min": 0
        }),
    )["id"]
        .clone();
    w.ok(
        "edge.add",
        json!({"from": album, "rel": "contains", "to": photo}),
    );
    let kept = BTreeSet::from([album]);
    let totals = centraid_vault::originals::census(w.vault(), &kept)
        .expect("census")
        .expect("store");
    assert_eq!(totals.on_device.count, 2);
    assert_eq!(totals.on_device.bytes, 19);
    assert_eq!(totals.kept, totals.on_device);
    let files =
        centraid_vault::originals::assets_for_hashes(w.vault(), std::slice::from_ref(&jpeg))
            .expect("associated photos");
    assert_eq!(files, [photo.as_str().expect("id")]);
    assert_eq!(
        centraid_vault::originals::never_freed(w.vault(), &kept).expect("protected"),
        BTreeSet::from([raw, jpeg])
    );
    w.ok("entity.trash", json!({"id": photo}));
    assert!(
        centraid_vault::originals::kept_hashes(w.vault(), &kept)
            .expect("off")
            .is_empty()
    );
    w.ok("entity.restore", json!({"id": photo}));
    assert_eq!(
        centraid_vault::originals::kept_hashes(w.vault(), &kept)
            .expect("on")
            .len(),
        2
    );
}
