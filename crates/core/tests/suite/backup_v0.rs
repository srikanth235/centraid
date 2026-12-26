use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{CHUNK_BYTES, Class, PlaintextHash, name_of};
use centraid_vault::bytes::BlobStore;
use common::*;
use serde_json::json;

#[test]
fn library_stream_frames_name_the_vault_that_requested_them() {
    let dir = tempfile::tempdir().expect("phone");
    let source = phone(dir.path());
    let owner = source
        .with_vault(|vault| Ok(vault.vault_id()?))
        .expect("owner")
        .expect("founded");
    let send = |kind| {
        let wire::response::Kind::Stage(reply) = ask(
            &source,
            wire::request::Kind::Stage(wire::StageRequest {
                kind: Some(kind),
                owner_vault_id: owner.clone(),
            }),
        ) else {
            panic!("stage reply");
        };
        reply.kind.expect("stage outcome")
    };
    let begin = wire::StageBegin {
        media_type: "image/heic".to_owned(),
        byte_size: 4,
        source: wire::StageSource::OsLibrary as i32,
        os_ref: "photo".to_owned(),
        ..Default::default()
    };
    assert!(
        try_ask(
            &source,
            wire::request::Kind::Stage(wire::StageRequest {
                owner_vault_id: "another-vault".to_owned(),
                kind: Some(wire::stage_request::Kind::Begin(begin.clone().into())),
            })
        )
        .is_err()
    );
    let wire::stage_response::Kind::Begun(begun) =
        send(wire::stage_request::Kind::Begin(begin.into()))
    else {
        panic!("begun");
    };
    send(wire::stage_request::Kind::Chunk(wire::StageChunk {
        staging_id: begun.staging_id.clone(),
        seq: 0,
        payload: b"data".to_vec(),
    }));
    let wire::stage_response::Kind::Handle(ended) =
        send(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("ended");
    };
    assert_eq!(ended.content_hash, PlaintextHash::of(b"data").to_hex());
}

#[test]
fn first_database_streams_without_a_spool_and_restores_on_a_fresh_phone() {
    let home = gateway();
    let original = tempfile::tempdir().expect("old phone");
    let source = phone(original.path());
    for index in 0..160 {
        let body = bytes_of(&format!("database range {index}"), 32 * 1024);
        command(
            &source,
            "note.create",
            &json!({"title": format!("Note {index}"), "body": hex::encode(body), "format": "plain"}),
            &format!("note-{index}"),
        );
    }
    pair(&source, &home);
    let first = drain(&source, at_home());
    assert!(first.acked_at_ms.is_some(), "{first:?}");
    assert!(
        source.walks_taken().1 > 10,
        "the database contains multiple range bundles"
    );
    let before = rows(&original.path().join("vault.db"));
    source.close();
    let fresh = tempfile::tempdir().expect("fresh phone");
    home.cable().cut_after_answers(3 * 1024 * 1024);
    assert!(
        try_restore(fresh.path(), &home.payload()).is_err(),
        "the restore is interrupted after a verified range batch"
    );
    fn partials(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir)
            .expect("private restore directory")
            .map(|entry| {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    partials(&path)
                } else {
                    usize::from(path.to_string_lossy().ends_with(".restore-partial"))
                }
            })
            .sum()
    }
    assert!(
        partials(fresh.path()) > 0,
        "verified range progress survives the interrupted phone restore"
    );
    home.cable().mend();
    let restored = restore(fresh.path(), &home);
    assert_eq!(rows(std::path::Path::new(&restored.vaults[0].path)), before);
}

#[test]
fn first_setup_records_restore_on_a_fresh_phone_while_media_waits() {
    let home = gateway();
    let original = tempfile::tempdir().expect("old phone");
    let source = phone(original.path());
    command(
        &source,
        "note.create",
        &json!({"title": "Saved before upload", "body": "recover this first", "format": "plain"}),
        "saved-note",
    );
    let body = bytes_of("large library original", 3 * CHUNK_BYTES);
    let staged = stage(&source, owned("image/heic", &body), &body);
    add_asset(&source, &staged, "photo");
    pair(&source, &home);
    let first = drain(
        &source,
        wire::DrainRequest {
            metered: true,
            asked: true,
            ..at_home()
        },
    );
    assert!(first.acked_at_ms.is_some());
    let name = name_of(&keys().backup, Class::Originals, &body[..CHUNK_BYTES]);
    assert!(!home.held(&vault_id()).contains(&name));
    let before = rows(&original.path().join("vault.db"));
    source.close();

    let fresh = tempfile::tempdir().expect("fresh phone");
    let restored = restore(fresh.path(), &home);
    assert_eq!(restored.vaults.len(), 1);
    assert_eq!(rows(std::path::Path::new(&restored.vaults[0].path)), before);
}

#[test]
fn a_large_library_video_streams_without_a_spool_and_restores_on_a_fresh_phone() {
    let home = gateway();
    let original = tempfile::tempdir().expect("old phone");
    let source = phone(original.path());
    pair(&source, &home);
    let video = bytes_of("camera roll video", 3 * CHUNK_BYTES);
    followed_library_photo(&source, "movie", "video/mp4", &video);
    for _ in 0..5 {
        let pass = drain(&source, at_home());
        if pass.need_bytes.is_empty() {
            break;
        }
        stage(
            &source,
            library("video/mp4", "movie", &video, false),
            &video,
        );
        assert_eq!(status(&source).spool_bytes, 0);
        assert!(!source.path().with_extension("staging").exists());
    }
    let expected: std::collections::BTreeSet<_> = video
        .chunks(CHUNK_BYTES)
        .map(|chunk| name_of(&keys().backup, Class::Originals, chunk))
        .collect();
    assert!(home.held(&vault_id()).is_superset(&expected));
    let before = rows(&original.path().join("vault.db"));
    source.close();

    let fresh = tempfile::tempdir().expect("fresh phone");
    let restored = restore(fresh.path(), &home);
    let path = std::path::Path::new(&restored.vaults[0].path);
    assert_eq!(rows(path), before);
    let replacement = reopen(path);
    home.cable()
        .cut_after_answers(CHUNK_BYTES as u64 + 512 * 1024);
    let _ = try_drain(&replacement, at_home());
    let hash = PlaintextHash::of(&video).to_hex();
    let partial = path.with_extension("bytes").join("recovery").join(&hash);
    assert!(
        std::fs::metadata(&partial)
            .expect("durable media recovery")
            .len()
            >= CHUNK_BYTES as u64
    );
    replacement.close();
    home.cable().mend();
    let replacement = reopen(path);
    drain(&replacement, at_home());
    let bytes = replacement.bytes().expect("byte store");
    let actual = bytes
        .path_of(&hash)
        .expect("lookup")
        .expect("original restored");
    assert_eq!(std::fs::read(actual).expect("video"), video);
}

#[test]
fn reenable_video_after_restoring_photos() {
    let home = gateway();
    let old = tempfile::tempdir().unwrap();
    let source = phone(old.path());
    pair(&source, &home);
    let video = bytes_of("already backed up video", 16000);
    let staged = stage(&source, owned("video/mp4", &video), &video);
    add_asset(&source, &staged, "video");
    drain(&source, at_home());
    assert!(
        state(source.path())
            .blob_confirmed(&PlaintextHash::of(&video))
            .unwrap()
    );
    source.close();
    let fresh = tempfile::tempdir().unwrap();
    let restored = restore(fresh.path(), &home);
    let replacement = reopen(std::path::Path::new(&restored.vaults[0].path));
    drain(
        &replacement,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    for _ in 0..2 {
        drain(&replacement, at_home());
    }
    let store = replacement.bytes().unwrap();
    assert!(
        store.path_of(&staged.content_hash).unwrap().is_some(),
        "turning Include videos back on should resume automatic recovery of the backed-up original"
    );
}

#[test]
fn single_chunk_restore_keeps_tier_order_and_reuses_a_verified_local_file() {
    let home = gateway();
    let old = tempfile::tempdir().expect("old phone");
    let source = phone(old.path());
    pair(&source, &home);
    let mut expected = std::collections::BTreeMap::new();
    for index in 0..4 {
        let data = bytes_of(&format!("photo {index}"), 48_000);
        let photo = stage(&source, owned("image/jpeg", &data), &data);
        add_asset(&source, &photo, "photo");
        if index == 0 {
            let note = command(
                &source,
                "note.create",
                &json!({"title":"Travel","body":"Here","format":"plain"}),
                "travel",
            );
            command(
                &source,
                "note.asset_add",
                &json!({"id":note["id"],"blob":photo.content_hash,"media_type":"image/jpeg","name":"view.jpg"}),
                "shared-photo",
            );
        }
        let thumb = bytes_of(&format!("thumb {index}"), 2_048);
        stage(&source, thumb_of(&photo, &thumb), &thumb);
        for part in [data, thumb] {
            expected.insert(PlaintextHash::of(&part), part);
        }
    }
    assert_eq!(drain(&source, at_home()).pending_bytes, 0);
    source.close();
    let fresh = tempfile::tempdir().expect("replacement");
    let restored = restore(fresh.path(), &home);
    let path = std::path::Path::new(&restored.vaults[0].path);
    let replacement = reopen(path);
    let bytes = replacement.bytes().expect("store");
    let queue = state(path)
        .eligible_restore_blobs(true, true, 32)
        .expect("queue");
    assert_eq!(queue.len(), expected.len());
    let partial = queue
        .iter()
        .find(|row| row.tier != 0)
        .expect("an original")
        .hash;
    let saved = bytes
        .store()
        .recovery_path(centraid_blobs::ContentHash::from_bytes(*partial.as_bytes()))
        .expect("partial");
    std::fs::write(&saved, &expected[&partial]).expect("verified chunk before a power loss");
    let keys = keys();
    let order: Vec<_> = queue
        .iter()
        .filter(|row| row.hash != partial)
        .map(|row| *centraid_media::sealed::chunk_name(&keys.backup, &row.hash).as_bytes())
        .collect();
    let reads = || home.spawned.shared().store().knobs().get_names();
    let start = reads().len();
    let answer = drain(&replacement, at_home());
    assert!(!answer.restore_more);
    assert!(status(&replacement).restoring.is_none());
    assert!(!saved.exists());
    let skipped = centraid_media::sealed::chunk_name(&keys.backup, &partial);
    assert!(!reads()[start..].contains(skipped.as_bytes()));
    let media: Vec<_> = reads()
        .into_iter()
        .skip(start)
        .filter(|name| order.contains(name))
        .collect();
    assert_eq!(media, order);
    for (hash, data) in expected {
        let local = bytes
            .path_of(&hash.to_hex())
            .expect("path")
            .expect("landed");
        assert_eq!(std::fs::read(local).expect("bytes"), data);
    }
}

#[test]
fn requested_foreground_restore_does_not_finish_with_an_original_pending() {
    let home = gateway();
    let old = tempfile::tempdir().unwrap();
    let source = phone(old.path());
    pair(&source, &home);
    for i in 0..=centraid_core::phone::drive::ORIGINALS_PER_PASS {
        let data = bytes_of(&format!("photo {i}"), 512);
        let staged = stage(&source, owned("image/jpeg", &data), &data);
        add_asset(&source, &staged, "photo");
    }
    drain(&source, at_home());
    source.close();
    let fresh = tempfile::tempdir().unwrap();
    let restored = restore(fresh.path(), &home);
    let replacement = reopen(std::path::Path::new(&restored.vaults[0].path));
    let answer = drain(
        &replacement,
        wire::DrainRequest {
            asked: true,
            ..at_home()
        },
    );
    let progress = status(&replacement).restoring;
    assert!(
        progress.is_none()
            || answer.stopped != wire::DrainStop::Empty as i32
            || !answer.need_bytes.is_empty()
            || answer.restore_more,
        "foreground run returned Empty without continuation at {progress:?}"
    );
}

#[test]
fn photos_still_coming_back_say_so_when_the_backup_device_goes_away() {
    let home = gateway();
    let old = tempfile::tempdir().unwrap();
    let source = phone(old.path());
    pair(&source, &home);
    let data = bytes_of("one photo", 512);
    let staged = stage(&source, owned("image/jpeg", &data), &data);
    add_asset(&source, &staged, "photo");
    drain(&source, at_home());
    source.close();
    let fresh = tempfile::tempdir().unwrap();
    let restored = restore(fresh.path(), &home);
    let replacement = reopen(std::path::Path::new(&restored.vaults[0].path));
    assert!(status(&replacement).restoring.is_some());
    home.cable().cut();
    let answer = drain(&replacement, at_home());
    assert_eq!(answer.stopped, wire::DrainStop::Unreachable as i32);
    assert!(answer.restore_waiting && !answer.restore_more);
    home.cable().mend();
    drain(&replacement, at_home());
    let finished = drain(&replacement, at_home());
    assert!(!finished.restore_waiting && !finished.restore_more);
}

#[test]
fn cellular_restore_reaches_a_photo_behind_a_page_of_videos() {
    let gateway = gateway();
    let old = tempfile::tempdir().unwrap();
    let source = phone(old.path());
    pair(&source, &gateway);
    for index in 0_u32..501 {
        let movie = index.to_be_bytes();
        let staged = stage(&source, owned("video/mp4", &movie), &movie);
        add_asset(&source, &staged, "video");
    }
    let picture = bytes_of("cellular photo", 113);
    let staged = stage(&source, owned("image/jpeg", &picture), &picture);
    add_asset(&source, &staged, "photo");
    drain(&source, at_home());
    source.close();
    let fresh = tempfile::tempdir().unwrap();
    let restored = restore(fresh.path(), &gateway);
    let phone = reopen(std::path::Path::new(&restored.vaults[0].path));
    drain(
        &phone,
        wire::DrainRequest {
            rule: wire::TransferRule::WifiAndCellularPhotos as i32,
            metered: true,
            ..at_home()
        },
    );
    let bytes = phone.bytes().unwrap();
    assert_eq!(
        std::fs::read(bytes.path_of(&staged.content_hash).unwrap().unwrap()).unwrap(),
        picture
    );
    let waiting = status(&phone).restoring.unwrap();
    assert_eq!((waiting.originals_total, waiting.originals_back), (502, 1));
}
