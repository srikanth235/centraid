mod common;
use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_vault::bytes::BlobStore;
use common::*;
use serde_json::json;
use std::collections::BTreeMap;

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

fn first_backup(count: usize, size: u64, ty: &str) {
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
    pair(&p, &home);
    drain(&p, at_home());
    assert!(home.writer(&vault_id()).1.is_some());
    for i in 0..count {
        let id = format!("resource-{i}");
        let hash = stream(&p, &id, size, ty);

        command(
            &p,
            "follow.camera_roll",
            &json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},
            "records":[{"external_id":id,"device_id":"this-phone","size":size,
                "fields":{"blob":hash,"media_type":ty}}],"complete":i+1==count
            }),
            &format!("follow-{id}"),
        );
        inventory.insert(id, hash);
        if (i + 1) % 64 == 0 || i + 1 == count {
            let pass = drain(&p, at_home());
            assert!(
                pass.need_bytes.is_empty(),
                "the original must open after just one source read"
            );
            assert_eq!(status(&p).content_confirmed, (i + 1) as u64);
        }
    }
    let records = rows(&dir.path().join("vault.db"));
    p.close();
    drop(p);
    dir.close().unwrap();

    let fresh = tempfile::tempdir().unwrap();
    let restored = restore(fresh.path(), &home);
    let path = std::path::Path::new(&restored.vaults[0].path);
    assert_eq!(rows(path), records);
    let replacement = reopen(path);
    drain(&replacement, at_home());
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
    first_backup(1, 13 * MIB, "video/mp4");
}

#[test]
#[ignore = "writes and restores a GiB through a local gateway"]
fn one_gib_original() {
    first_backup(1, 1024 * MIB, "video/mp4");
}

#[test]
#[ignore = "writes and restores a GiB through a local gateway"]
fn one_gib_photo_library() {
    first_backup(1024, MIB, "image/jpeg");
}
