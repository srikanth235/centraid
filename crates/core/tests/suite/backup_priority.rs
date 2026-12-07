use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{CHUNK_BYTES, PlaintextHash};
use common::*;
use serde_json::json;

#[test]
fn a_small_document_preempts_an_unfinished_native_video_at_the_chunk_boundary() {
    let _guard = backup_memory_lock();
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    discovered_video_or_photo(&phone, "native-long-video", 1, 1 << 30, true);
    let wire::stage_response::Kind::Begun(begun) = stage_frame(
        &phone,
        wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: "video/mp4".to_owned(),
                byte_size: 1 << 30,
                source: wire::StageSource::OsLibrary as i32,
                os_ref: "native-long-video".to_owned(),
                source_key: format!("{}:native-long-video", "71".repeat(16)),
                version_token: "v1".to_owned(),
                paired_role: "original".to_owned(),
                ..Default::default()
            }
            .into(),
        ),
    ) else {
        panic!("opened stream")
    };
    let frame = vec![6; 512 * 1024];
    stage_frame(
        &phone,
        wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: frame.clone(),
        }),
    );
    let document = bytes_of("small urgent document", 24 * 1024);
    let staged = stage(&phone, owned("application/pdf", &document), &document);
    command(
        &phone,
        "document.add",
        &json!({"title":"Urgent attachment","blob":staged.content_hash,"size":staged.byte_size,"media_type":"application/pdf"}),
        "small-urgent-document",
    );
    drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: true,
            records_only: true,
            ..at_home()
        },
    );
    let hash = PlaintextHash::of(&document);
    assert!(
        !state(phone.path())
            .blob_confirmed(&hash)
            .expect("not uploaded by the records plane")
    );
    for seq in 1..CHUNK_BYTES / frame.len() {
        stage_frame(
            &phone,
            wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: begun.staging_id.clone(),
                seq: seq as u64,
                payload: frame.clone(),
            }),
        );
    }
    assert!(
        state(phone.path())
            .blob_confirmed(&hash)
            .expect("small document confirmed before native EOF")
    );
    stage_frame(
        &phone,
        wire::stage_request::Kind::Abort(wire::StageAbort {
            staging_id: begun.staging_id,
        }),
    );
}
