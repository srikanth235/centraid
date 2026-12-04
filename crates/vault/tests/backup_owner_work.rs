use std::sync::atomic::Ordering;

use centraid_media::sealed::PlaintextHash;
use centraid_vault::backup::files::{self, BlobOwner};
use centraid_vault::backup::state::DeviceState;
use centraid_vault::{Vault, testdoor};

fn founded() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().expect("a directory");
    let vault = Vault::create(dir.path().join("vault.db")).expect("a vault");
    vault.found("Household", "Ada").expect("founds");
    (dir, vault)
}

fn owners(vault: &Vault, hash: &PlaintextHash) -> Vec<BlobOwner> {
    vault
        .read(|connection| Ok(files::owners_for_hash(connection, hash)))
        .expect("reads")
        .expect("targeted owners")
}

fn sorted(mut owners: Vec<BlobOwner>) -> Vec<BlobOwner> {
    owners.sort_by(|a, b| {
        a.owner_id
            .cmp(&b.owner_id)
            .then_with(|| a.slot.cmp(&b.slot))
            .then_with(|| a.hash.as_bytes().cmp(b.hash.as_bytes()))
    });
    owners
}

fn assert_matches_full_owners(vault: &Vault, hash: &PlaintextHash) {
    let expected = vault
        .read(|connection| Ok(files::all_owners(connection)))
        .expect("reads")
        .expect("complete owners")
        .into_iter()
        .filter(|owner| owner.hash == *hash)
        .collect();
    assert_eq!(sorted(owners(vault, hash)), sorted(expected));
}

#[test]
fn one_blob_owner_lookup_uses_indexes_across_real_document_cohorts() {
    for count in [512, 4_096] {
        let (_dir, vault) = founded();
        testdoor::seed_backup_blobs(&vault, count).expect("real owned document blobs");
        assert_eq!(
            testdoor::backup_owned_blob_counts(&vault).expect("actual rows"),
            (u64::from(count), u64::from(count))
        );
        let hash = PlaintextHash::of(&0_u32.to_be_bytes());
        let work = testdoor::backup_owner_work(&vault, &hash).expect("actual owner query");
        assert_eq!(work.rows, 1, "{work:?}");
        assert_eq!(work.full_scan_steps, 0, "{work:?}");
        assert_eq!(work.sort_operations, 0, "{work:?}");
        assert!(work.vm_steps < 2_000, "{count} owners: {work:?}");
        assert!(
            work.query_plan
                .iter()
                .any(|step| step.contains("SEARCH d USING INDEX document_by_blob")),
            "{work:?}"
        );
        assert!(
            work.query_plan
                .iter()
                .any(|step| step.contains("SEARCH e USING INDEX") && step.contains("id=?")),
            "{work:?}"
        );
        assert!(
            work.query_plan
                .iter()
                .all(|step| !step.starts_with("SCAN e ")),
            "{work:?}"
        );
        assert_matches_full_owners(&vault, &hash);
    }
}

#[test]
fn shared_owners_and_derivatives_keep_their_policy_and_notes_skip_owner_lookups() {
    let (_dir, vault) = founded();
    testdoor::seed_backup_blobs(&vault, 512).expect("unrelated real owners");
    let still = PlaintextHash::of(b"shared still");
    let motion = PlaintextHash::of(b"shared motion");
    let thumb = PlaintextHash::of(b"shared thumbnail");
    testdoor::seed_shared_live_photo(&vault, (still, 12), (motion, 13), vault.clock().now_ms())
        .expect("shared photo owners");
    let document = vault.ids().next();
    let note = vault.ids().next();
    let now = vault.clock().now_text();
    vault
        .commit(|tx| {
            tx.insert_entity(
                &document,
                centraid_vault::model::Kind::Document,
                "Shared video document",
                &now,
            )?;
            tx.connection().execute(
                "INSERT INTO document(id,blob,media_type) VALUES(?1,?2,'video/mp4')",
                rusqlite::params![
                    centraid_vault::id::parse_id_bytes(&document)?,
                    still.as_bytes().as_slice(),
                ],
            )?;
            centraid_vault::blob::write_derivative(
                tx.connection(),
                &now,
                &still.to_hex(),
                "thumb",
                Some((&thumb.to_hex(), 16, "image/jpeg")),
                None,
            )?;
            tx.insert_entity(&note, centraid_vault::model::Kind::Note, "Plain note", &now)?;
            tx.connection().execute(
                "INSERT INTO note(id) VALUES(?1)",
                [centraid_vault::id::parse_id_bytes(&note)?],
            )?;
            Ok(())
        })
        .expect("shared owners and a plain note");
    for hash in [still, motion, thumb] {
        assert_matches_full_owners(&vault, &hash);
    }
    let original_policy = files::policy_for_owners(&owners(&vault, &still), true);
    assert_eq!(original_policy.tier, 1);
    assert!(original_policy.must_backup);
    assert!(original_policy.forbid_metered);
    assert_eq!(
        files::policy_for_owners(&owners(&vault, &thumb), true).tier,
        0
    );
    let state = DeviceState::open_beside(vault.path()).expect("ledger");
    let before = state
        .blob_row(&still)
        .expect("policy")
        .expect("shared blob");
    let probe = testdoor::backup_owner_query_probe(&vault).expect("owner statement probe");
    vault
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE entity SET title='Renamed plain note' WHERE id=?1",
                [centraid_vault::id::parse_id_bytes(&note)?],
            )?;
            Ok(())
        })
        .expect("plain note edit");
    assert_eq!(probe.load(Ordering::Relaxed), 0);
    assert_eq!(state.blob_row(&still).expect("policy"), Some(before));
    vault
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE entity SET title='Renamed shared document' WHERE id=?1",
                [centraid_vault::id::parse_id_bytes(&document)?],
            )?;
            Ok(())
        })
        .expect("renter edit records its earlier blob");
    assert!(probe.load(Ordering::Relaxed) > 0);
    testdoor::clear_backup_owner_query_probe(&vault).expect("removes statement probe");
    assert_matches_full_owners(&vault, &still);
    let updated_policy = files::policy_for_owners(&owners(&vault, &still), true);
    assert_eq!(
        (
            updated_policy.tier,
            updated_policy.must_backup,
            updated_policy.forbid_metered,
        ),
        (
            original_policy.tier,
            original_policy.must_backup,
            original_policy.forbid_metered,
        )
    );
    assert!(updated_policy.priority_ts_ms >= original_policy.priority_ts_ms);
}

#[test]
fn required_owners_and_video_metering_are_independent() {
    use centraid_vault::backup::files::BlobOwner;
    let owner = |kind, is_video, is_sealed, slot: &str| BlobOwner {
        owner_id: [1; 16],
        slot: slot.to_owned(),
        hash: PlaintextHash::of(b"shared"),
        owner_kind: kind,
        media_type: "application/octet-stream".to_owned(),
        is_video,
        is_sealed,
        priority_ts_ms: 0,
    };
    let photo_video = owner(2, true, false, "blob");
    let note_video = owner(1, true, false, "asset:1");
    let document_video = owner(0, true, false, "blob");
    let motion = owner(2, false, false, "motion");
    let sealed = owner(3, false, true, "field:1");
    let revision = owner(6, true, false, "revision:1:asset:1");
    for (owners, must_backup, forbid_metered) in [
        (vec![photo_video.clone()], false, true),
        (vec![note_video], true, true),
        (vec![document_video], true, true),
        (vec![revision], true, true),
        (vec![motion.clone()], true, false),
        (vec![sealed.clone()], true, false),
        (vec![photo_video.clone(), motion], true, true),
        (vec![photo_video, sealed], true, true),
    ] {
        for exclude_videos in [true, false] {
            let policy = files::policy_for_owners(&owners, exclude_videos);
            assert_eq!(
                policy.must_backup,
                !exclude_videos || must_backup,
                "{owners:?}"
            );
            assert_eq!(policy.forbid_metered, forbid_metered, "{owners:?}");
        }
    }
}
