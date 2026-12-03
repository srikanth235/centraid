mod common;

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
                kind: Some(wire::stage_request::Kind::Begin(begin.clone())),
            })
        )
        .is_err()
    );
    let wire::stage_response::Kind::Begun(begun) = send(wire::stage_request::Kind::Begin(begin))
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
fn first_database_larger_than_staging_restores_on_a_fresh_phone() {
    let home = gateway();
    let original = tempfile::tempdir().expect("old phone");
    let source = phone_with(original.path(), |config| {
        config.with_staging_ceiling(150 * 1024)
    });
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
        "the database exceeds its staging window"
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
fn video_larger_than_staging_finishes_with_an_offline_replica_and_restores_on_a_fresh_phone() {
    let (home, away) = (gateway(), gateway());
    let original = tempfile::tempdir().expect("old phone");
    let ceiling = CHUNK_BYTES as u64 + 4096;
    let source = phone_with(original.path(), |config| {
        config.with_staging_ceiling(ceiling)
    });
    pair(&source, &home);
    pair(&source, &away);
    away.cable().cut();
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
        assert!(status(&source).spool_bytes <= ceiling);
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
fn a_note_only_checkpoint_preserves_evidence_for_a_completed_photo() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    followed_library_photo(&p, "can-read", "image/jpeg", b"ready");
    followed_library_photo(&p, "cannot-read", "image/jpeg", b"wait");
    let initial = drain(&p, at_home());
    assert_eq!(initial.need_bytes.len(), 2);
    stage(
        &p,
        library("image/jpeg", "can-read", b"ready", false),
        b"ready",
    );
    drain(&p, at_home());
    let before = status(&p);
    assert_eq!(before.content_confirmed, 1);
    command(
        &p,
        "note.create",
        &json!({"title":"new note","body":"new","format":"plain"}),
        "note",
    );
    assert!(status(&p).destinations[0].records_behind);
    drain(
        &p,
        wire::DrainRequest {
            metered: true,
            asked: true,
            ..at_home()
        },
    );
    let after = status(&p);
    assert!(!after.destinations[0].records_behind);
    assert!(
        home.held(&vault_id())
            .contains(&name_of(&keys().backup, Class::Originals, b"ready"))
    );
    assert_eq!(
        after.content_confirmed, before.content_confirmed,
        "same photo, same gateway, only records changed"
    );
}

#[test]
fn a_readable_65th_original_gets_a_turn() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    for i in 0..65 {
        let id = format!("photo-{i}");
        followed_library_photo(&p, &id, "image/jpeg", id.as_bytes());
    }
    let first = drain(&p, at_home()).need_bytes;
    assert_eq!(first.len(), 64);
    let mut offered = std::collections::BTreeSet::new();
    for need in first {
        offered.insert(need.os_ref);
    }
    for _ in 0..4 {
        for need in drain(&p, at_home()).need_bytes {
            offered.insert(need.os_ref);
        }
    }
    assert_eq!(
        offered.len(),
        65,
        "the first 64 are unavailable, so the remaining original must get a turn"
    );
}

#[test]
fn restart_after_native_stage_preserves_uploadable_bytes() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    followed_library_photo(&p, "original", "image/jpeg", b"ready");
    assert_eq!(drain(&p, at_home()).need_bytes.len(), 1);
    stage(
        &p,
        library("image/jpeg", "original", b"ready", false),
        b"ready",
    );
    let staged = status(&p).spool_bytes;
    assert!(staged > 0);
    p.close();
    drop(p);
    let p = reopen(&dir.path().join("vault.db"));
    let pass = drain(&p, at_home());
    let after = status(&p);
    assert!(pass.need_bytes.is_empty());
    assert_eq!(after.content_confirmed, 1);
    assert!(
        home.held(&vault_id())
            .contains(&name_of(&keys().backup, Class::Originals, b"ready"))
    );
}

#[test]
fn a_live_photo_movie_obeys_the_metered_video_rule() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    let still = stage(&p, library("image/heic", "live", b"still", false), b"still");
    let motion = stage(
        &p,
        library("video/quicktime", "live#pairedVideo", b"movie", false),
        b"movie",
    );
    command(
        &p,
        "follow.camera_roll",
        &json!({
     "origin":{"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},
     "records":[{"external_id":"live","device_id":"this-phone","size":5,
       "fields":{"blob":still.content_hash,"media_type":"image/heic","motion_blob":motion.content_hash,"motion_size":5}}],
     "complete":true}),
        "live",
    );
    let cellular = wire::DrainRequest {
        metered: true,
        asked: true,
        rule: wire::TransferRule::WifiAndCellularPhotos as i32,
        ..at_home()
    };
    let needs = drain(&p, cellular).need_bytes;
    assert!(needs.iter().any(|n| n.os_ref == "live"));
    for need in needs {
        assert_ne!(need.os_ref, "live#pairedVideo");
        if need.os_ref == "live" {
            stage(&p, library("image/heic", "live", b"still", false), b"still");
        } else {
            stage(
                &p,
                library("video/quicktime", "live#pairedVideo", b"movie", false),
                b"movie",
            );
        }
    }
    drain(&p, cellular);
    let held = home.held(&vault_id());
    assert!(held.contains(&name_of(&keys().backup, Class::Originals, b"still")));
    assert!(
        !held.contains(&name_of(&keys().backup, Class::Originals, b"movie")),
        "paired movie crossed a metered link under photos-only policy"
    );
}

#[test]
fn existing_library_gets_one_backup_read_even_when_the_movie_exceeds_staging() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone_with(dir.path(), |config| {
        config.with_staging_ceiling(CHUNK_BYTES as u64 + 4096)
    });
    let video = bytes_of("existing movie", 3 * CHUNK_BYTES);
    followed_library_photo(&p, "movie", "video/mp4", &video);
    pair(&p, &home);
    let pass = drain(&p, at_home());
    assert_eq!(pass.need_bytes.len(), 1);
    assert!(home.writer(&vault_id()).1.is_some());
    let mut begin = library("video/mp4", "movie", &video, false);
    begin.stream_backup = true;
    stage(&p, begin, &video);
    assert!(drain(&p, at_home()).need_bytes.is_empty());
    assert_eq!(status(&p).content_confirmed, 1);
    for chunk in video.chunks(CHUNK_BYTES) {
        assert!(
            home.held(&vault_id())
                .contains(&name_of(&keys().backup, Class::Originals, chunk))
        );
    }
}

#[test]
fn discovery_does_not_spend_a_previous_manual_tap_or_upload_on_a_metered_link() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    for (id, request) in [
        (
            "manual",
            wire::DrainRequest {
                rule: wire::TransferRule::Manual as i32,
                asked: true,
                ..at_home()
            },
        ),
        (
            "metered",
            wire::DrainRequest {
                metered: true,
                ..at_home()
            },
        ),
        (
            "excluded",
            wire::DrainRequest {
                exclude_videos: true,
                ..at_home()
            },
        ),
        (
            "off charger",
            wire::DrainRequest {
                charging: false,
                ..at_home()
            },
        ),
    ] {
        drain(&p, request);
        let mut begin = library("video/mp4", id, id.as_bytes(), false);
        begin.stream_backup = true;
        stage(&p, begin, id.as_bytes());
        assert!(
            !home.held(&vault_id()).contains(&name_of(
                &keys().backup,
                Class::Originals,
                id.as_bytes()
            )),
            "{id}"
        );
    }
}
