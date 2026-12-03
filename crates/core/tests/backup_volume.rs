mod common;
use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_vault::bytes::BlobStore;
use common::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const MIB: u64 = 1 << 20;

fn stream(p: &Handle, id: &str, len: u64, ty: &str) -> String {
    let mut begin = library(ty, id, &[], false);
    begin.stream_backup = true;
    let wire::stage_response::Kind::Begun(start) =
        stage_frame(p, wire::stage_request::Kind::Begin(begin))
    else {
        panic!()
    };
    let mut data = blake3::Hasher::new().update(id.as_bytes()).finalize_xof();
    let mut hash = blake3::Hasher::new();
    let mut left = len;
    let mut seq = 0;
    while left > 0 {
        let mut buf = vec![0; left.min(start.chunk_bytes) as usize];
        data.fill(&mut buf);
        hash.update(&buf);
        left -= buf.len() as u64;
        stage_frame(
            p,
            wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: start.staging_id.clone(),
                seq,
                payload: buf,
            }),
        );
        seq += 1;
    }
    let wire::stage_response::Kind::Handle(result) = stage_frame(
        p,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: start.staging_id,
        }),
    ) else {
        panic!()
    };
    let expected = hash.finalize().to_hex().to_string();
    assert_eq!(result.content_hash, expected);
    expected
}

fn first_backup(count: usize, size: u64, ty: &str, already_discovered: bool) {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone_with(dir.path(), |c| c.with_staging_ceiling(8 * MIB));
    let mut inventory = BTreeMap::new();

    command(
        &p,
        "note.create",
        &json!({"title":"Before first backup","body":"Read me first","format":"plain"}),
        "saved",
    );
    if !already_discovered {
        pair(&p, &home);
        drain(&p, at_home());
        assert!(home.writer(&vault_id()).1.is_some());
    }
    let start = Instant::now();
    let mut streaming = Duration::ZERO;
    let mut importing = Duration::ZERO;
    let mut probes = 0;
    let mut bundles = 0;
    let mut measured = |id: &str| {
        let before = (home.spawned.exists_asked().0, home.spawned.bundle_calls());
        let hash = stream(&p, id, size, ty);
        probes += home.spawned.exists_asked().0 - before.0;
        bundles += home.spawned.bundle_calls() - before.1;
        hash
    };
    let mut page = Vec::new();
    for i in 0..count {
        let id = format!("resource-{i}");
        let t = Instant::now();
        let hash = measured(&id);
        streaming += t.elapsed();
        let t = Instant::now();

        page.push(json!({"external_id":id,"device_id":"this-phone","size":size,"fields":{"blob":hash,"media_type":ty}}));
        if page.len() == 64 || i + 1 == count {
            command(
                &p,
                "follow.camera_roll",
                &json!({"origin":{"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},"records":page,"complete":false}),
                &format!("follow-{id}"),
            );
            page.clear();
        }
        importing += t.elapsed();
        inventory.insert(id, hash);
        if !already_discovered && ((i + 1) % 64 == 0 || i + 1 == count) {
            let pass = drain(&p, at_home());
            assert!(
                pass.need_bytes.is_empty(),
                "the original must open after just one source read"
            );
            assert_eq!(status(&p).content_confirmed, (i + 1) as u64);
        }
    }
    let discovery = start.elapsed();
    let mut backup_start = start;
    let mut rereading = Duration::ZERO;
    if already_discovered {
        pair(&p, &home);
        backup_start = Instant::now();
        let mut unread = inventory.clone();
        loop {
            let pass = drain(&p, at_home());
            assert!(home.writer(&vault_id()).1.is_some());
            if pass.need_bytes.is_empty() {
                break;
            }
            for item in pass.need_bytes {
                let expected = unread
                    .remove(&item.os_ref)
                    .expect("only one extra source read");
                let t = Instant::now();
                assert_eq!(measured(&item.os_ref), expected);
                rereading += t.elapsed();
            }
            assert!(status(&p).spool_bytes <= 8 * MIB);
        }
        assert!(unread.is_empty());
        assert_eq!(status(&p).content_confirmed, count as u64);
    }
    let backup = backup_start.elapsed();
    eprintln!("during library reads {probes} holdings calls and {bundles} bundles");
    if count == 1024 || size == 1024 * MIB {
        assert!(
            probes <= 128 && bundles <= 128,
            "{probes} probes, {bundles} bundles"
        );
    }
    let coverage = status(&p);
    assert_eq!(coverage.library_total, count as u64);
    assert_eq!(coverage.library_confirmed, Some(count as u64));
    let mib = count as f64 * size as f64 / MIB as f64;
    eprintln!(
        "first backup {count} resources, {mib} MiB, discovered before pairing {already_discovered}, first walk {discovery:?}, initial streams {streaming:?}, imports {importing:?}, repeat streams {rereading:?}, paired work {backup:?}, {:.2} MiB/s",
        mib / backup.as_secs_f64()
    );
    let records = rows(&dir.path().join("vault.db"));
    p.close();
    drop(p);
    dir.close().unwrap();

    let fresh = tempfile::tempdir().unwrap();
    let recovery = Instant::now();
    let restored = restore(fresh.path(), &home);
    let path = std::path::Path::new(&restored.vaults[0].path);
    assert_eq!(rows(path), records);
    let replacement = reopen(path);
    drain(&replacement, at_home());
    eprintln!("replacement records and media {:?}", recovery.elapsed());
    let store = replacement.bytes().unwrap();
    for hash in inventory.values() {
        let file = store.path_of(hash).unwrap().unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().len(), size);
        let mut hasher = blake3::Hasher::new();
        std::io::copy(&mut std::fs::File::open(file).unwrap(), &mut hasher).unwrap();
        assert_eq!(hasher.finalize().to_hex().to_string(), *hash);
    }
}

#[test]
fn connected_discovery_streams_a_video_larger_than_staging() {
    first_backup(1, 13 * MIB, "video/mp4", false);
}

#[test]
#[ignore = "writes and restores a GiB through a local gateway"]
fn one_gib_original() {
    first_backup(1, 1024 * MIB, "video/mp4", false);
}

#[test]
#[ignore = "writes and restores a GiB through a local gateway"]
fn one_gib_photo_library() {
    first_backup(1024, MIB, "image/jpeg", false);
}

#[test]
#[ignore = "discovers a GiB before pairing and restores through a local gateway"]
fn already_discovered_one_gib_photo_library() {
    first_backup(1024, MIB, "image/jpeg", true);
}

#[test]
#[ignore = "discovers a GiB before pairing and restores through a local gateway"]
fn already_discovered_one_gib_original() {
    first_backup(1, 1024 * MIB, "video/mp4", true);
}

#[test]
fn photos_share_one_probe_and_bundle_and_skip_held_names() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone_with(dir.path(), |c| c.with_staging_ceiling(8 * MIB));
    pair(&p, &home);
    drain(&p, at_home());
    for expected_bundles in [1, 0] {
        let before = (home.spawned.exists_asked(), home.spawned.bundle_calls());
        for i in 0..8 {
            stream(&p, &format!("photo-{i}"), MIB, "image/jpeg");
        }
        let (calls, names) = home.spawned.exists_asked();
        assert_eq!((calls - before.0.0, names - before.0.1), (1, 8));
        assert_eq!(home.spawned.bundle_calls() - before.1, expected_bundles);
        assert_eq!(status(&p).spool_bytes, 0);
    }
}

#[test]
fn a_refused_group_remains_staged_and_recovers_after_restart() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    drain(&p, at_home());
    home.spawned.fill_disk(true);
    let mut records = Vec::new();
    let before = home.spawned.bundle_calls();
    for i in 0..32 {
        let id = format!("small-{i}");
        let hash = stream(&p, &id, 1024, "image/jpeg");
        records.push(json!({"external_id":id,"device_id":"this-phone","size":1024,"fields":{"blob":hash,"media_type":"image/jpeg"}}));
    }
    assert_eq!(home.spawned.bundle_calls() - before, 1);
    assert!(status(&p).spool_bytes >= 32 * 1024);
    command(
        &p,
        "follow.camera_roll",
        &json!({"origin":{"ref":"camera-roll","label":"Camera roll"},"records":records,"complete":false}),
        "small",
    );
    p.close();
    drop(p);
    home.spawned.fill_disk(false);
    let p = reopen(&dir.path().join("vault.db"));
    assert!(drain(&p, at_home()).need_bytes.is_empty());
    assert_eq!(status(&p).library_confirmed, Some(32));
}

#[test]
fn a_small_group_survives_a_restart_before_the_next_drain() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    drain(&p, at_home());
    let hash = stream(&p, "photo", 1024, "image/jpeg");
    command(
        &p,
        "follow.camera_roll",
        &json!({"origin":{"ref":"camera-roll","label":"Camera roll"},"records":[{"external_id":"photo","device_id":"this-phone","size":1024,"fields":{"blob":hash,"media_type":"image/jpeg"}}],"complete":false}),
        "photo",
    );
    p.close();
    drop(p);
    let p = reopen(&dir.path().join("vault.db"));
    assert!(drain(&p, at_home()).need_bytes.is_empty());
    assert_eq!(status(&p).library_confirmed, Some(1));
}

#[test]
fn a_change_to_video_policy_keeps_a_queued_movie_off_the_wire() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &home);
    drain(&p, at_home());
    stream(&p, "movie", MIB, "video/mp4");
    drain(
        &p,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    let before = home.spawned.exists_asked().1;
    for i in 0..7 {
        stream(&p, &format!("photo-{i}"), MIB, "image/jpeg");
    }
    assert_eq!(home.spawned.exists_asked().1 - before, 7);
    let movie = bytes_of("movie", MIB as usize);
    let name = centraid_media::sealed::name_of(
        &keys().backup,
        centraid_media::sealed::Class::Originals,
        &movie,
    );
    assert!(!home.held(&vault_id()).contains(&name));
}

#[test]
fn a_tiny_staging_budget_still_streams_directly() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone_with(dir.path(), |c| c.with_staging_ceiling(128 * 1024));
    pair(&p, &home);
    drain(&p, at_home());
    let before = home.spawned.bundle_calls();
    stream(&p, "large", MIB, "image/jpeg");
    assert_eq!(home.spawned.bundle_calls() - before, 1);
    assert_eq!(status(&p).spool_bytes, 0);
}
