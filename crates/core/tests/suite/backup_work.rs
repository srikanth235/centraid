use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{self, CHUNK_BYTES, PlaintextHash};
use common::*;
use serde_json::json;

struct NativeReader {
    id: String,
    seq: u64,
    read: u64,
    label: String,
}

impl NativeReader {
    fn open(phone: &centraid_core::Handle, need: &wire::NeedBytes) -> Self {
        let wire::stage_response::Kind::Begun(begun) = stage_frame(
            phone,
            wire::stage_request::Kind::Begin(
                wire::StageBegin {
                    media_type: need.media_type.clone(),
                    byte_size: need.size,
                    source: wire::StageSource::OsLibrary as i32,
                    os_ref: need.os_ref.clone(),
                    source_key: need.source_key.clone(),
                    version_token: need.version_token.clone(),
                    paired_role: need.paired_role.clone(),
                    stream_lane: need.stream_lane,
                    quantum_bytes: need.quantum_bytes,
                    ..Default::default()
                }
                .into(),
            ),
        ) else {
            panic!("native cursor starts")
        };
        Self {
            id: begun.staging_id,
            seq: 0,
            read: 0,
            label: need.os_ref.clone(),
        }
    }
    fn advance(&mut self, phone: &centraid_core::Handle, bytes: u64) {
        let target = self.read + bytes;
        while self.read < target {
            let size =
                usize::try_from((target - self.read).min(256 * 1024)).expect("bounded frame");
            let payload = bytes_of(&format!("{}:{}", self.label, self.seq), size);
            stage_frame(
                phone,
                wire::stage_request::Kind::Chunk(wire::StageChunk {
                    staging_id: self.id.clone(),
                    seq: self.seq,
                    payload,
                }),
            );
            self.seq += 1;
            self.read += size as u64;
        }
    }
    fn advance_bytes(&mut self, phone: &centraid_core::Handle, bytes: &[u8]) {
        for payload in bytes.chunks(256 * 1024) {
            stage_frame(
                phone,
                wire::stage_request::Kind::Chunk(wire::StageChunk {
                    staging_id: self.id.clone(),
                    seq: self.seq,
                    payload: payload.to_vec(),
                }),
            );
            self.seq += 1;
            self.read += payload.len() as u64;
        }
    }
    fn pause(&self, phone: &centraid_core::Handle) {
        let wire::stage_response::Kind::Chunked(held) = stage_frame(
            phone,
            wire::stage_request::Kind::Pause(wire::StagePause {
                staging_id: self.id.clone(),
            }),
        ) else {
            panic!("provider cursor pauses")
        };
        assert_eq!(held.received, self.read);
    }
    fn finish(&self, phone: &centraid_core::Handle) -> wire::StageHandle {
        let wire::stage_response::Kind::Handle(ready) = stage_frame(
            phone,
            wire::stage_request::Kind::End(wire::StageEnd {
                staging_id: self.id.clone(),
            }),
        ) else {
            panic!("provider cursor finishes")
        };
        let thumb = bytes_of(&format!("{} thumbnail", self.label), 128);
        stage(phone, thumb_of(&ready, &thumb), &thumb);
        ready
    }
}

#[test]
fn a_native_note_attachment_uses_bounded_priority_quanta_and_keeps_its_reader() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    let original = bytes_of(
        "a library photograph rented by a note",
        2 * CHUNK_BYTES + 123,
    );
    let staged = stage(&phone, owned("image/jpeg", &original), &original);
    let note = command(
        &phone,
        "note.create",
        &json!({"title":"Native attachment","body":"A photograph","format":"plain"}),
        "native-attachment-note",
    )["id"]
        .as_str()
        .expect("note id")
        .to_owned();
    command(
        &phone,
        "note.asset_add",
        &json!({"id":note,"blob":staged.content_hash,"name":"photograph.jpg","media_type":"image/jpeg"}),
        "attach-native-photo",
    );
    let library_copy = stage(
        &phone,
        library("image/jpeg", "native-note-photo", &original, false),
        &original,
    );
    assert_eq!(library_copy.content_hash, staged.content_hash);
    let store = phone.bytes().expect("the attached ByteStore");
    let hash = centraid_blobs::ContentHash::from_bytes(*PlaintextHash::of(&original).as_bytes());
    assert!(
        store
            .store()
            .remove(hash)
            .expect("the local file is removed")
    );
    assert!(
        !store
            .store()
            .is_complete(hash)
            .expect("the OS copy remains the source")
    );
    pair(&phone, &home);
    let mut need = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!(
        (need.stream_lane, need.quantum_bytes),
        (0, CHUNK_BYTES as u64)
    );
    let before = state(phone.path())
        .library_schedule()
        .expect("library credits");
    let mut reader = NativeReader::open(&phone, &need);
    let original_id = reader.id.clone();
    for chunk in original.chunks(CHUNK_BYTES) {
        assert_eq!(need.os_ref, "native-note-photo");
        assert_eq!(
            (need.stream_lane, need.quantum_bytes),
            (0, CHUNK_BYTES as u64)
        );
        reader.advance_bytes(&phone, chunk);
        if chunk.len() == CHUNK_BYTES {
            reader.pause(&phone);
            need = drain(&phone, at_home()).need_bytes.remove(0);
        }
    }
    let wire::stage_response::Kind::Handle(held) = stage_frame(
        &phone,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: reader.id.clone(),
        }),
    ) else {
        panic!("native attachment ends")
    };
    assert_eq!(held.content_hash, staged.content_hash);
    assert_eq!(reader.id, original_id);
    assert_eq!(reader.read, original.len() as u64);
    assert!(
        state(phone.path())
            .blob_confirmed(&PlaintextHash::of(&original))
            .expect("whole attachment receipt")
    );
    let after = state(phone.path())
        .library_schedule()
        .expect("library credits");
    assert_eq!(
        (after.newest_credit, after.oldest_credit),
        (before.newest_credit, before.oldest_credit),
        "Tier1 does not spend the library age credits"
    );
}

#[test]
fn a_gateway_restart_after_an_exact_chunk_pause_withholds_the_final_receipt() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    discovered_video_or_photo(&phone, "exact-chunk-photo", 1, CHUNK_BYTES as u64, false);
    let bytes = bytes_of("a file ending exactly at the paused boundary", CHUNK_BYTES);
    let need = wire::NeedBytes {
        os_ref: "exact-chunk-photo".to_owned(),
        media_type: "image/jpeg".to_owned(),
        size: CHUNK_BYTES as u64,
        source_key: format!("{}:exact-chunk-photo", "71".repeat(16)),
        version_token: "v1".to_owned(),
        paired_role: "original".to_owned(),
        stream_lane: 1,
        quantum_bytes: CHUNK_BYTES as u64,
        ..Default::default()
    };
    let mut reader = NativeReader::open(&phone, &need);
    reader.advance_bytes(&phone, &bytes);
    reader.pause(&phone);
    let chunk_name = sealed::chunk_name(&keys().backup, &PlaintextHash::of(&bytes));
    assert!(home.held(&vault_id()).contains(&chunk_name));
    let restarted = home.restart();
    let wire::stage_response::Kind::Handle(held) = stage_frame(
        &phone,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: reader.id,
        }),
    ) else {
        panic!("local bytes still materialize")
    };
    assert_eq!(held.content_hash, PlaintextHash::of(&bytes).to_hex());
    assert!(
        !state(phone.path())
            .blob_confirmed(&PlaintextHash::of(&bytes))
            .expect("old incarnation is not a new receipt")
    );
    assert!(restarted.held(&vault_id()).contains(&chunk_name));
}

#[test]
fn native_quanta_preserve_readers_and_a_new_photo_preempts_two_videos() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let size = 128 * 1024 * 1024;
    discovered_video_or_photo(&phone, "newest-video", 200, size, true);
    discovered_video_or_photo(&phone, "oldest-video", 100, size, true);
    let first = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!(
        (&*first.os_ref, first.stream_lane, first.quantum_bytes),
        ("newest-video", 1, 64 * 1024 * 1024)
    );
    let mut newest = NativeReader::open(&phone, &first);
    newest.advance(&phone, first.quantum_bytes);
    newest.pause(&phone);
    let old = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!(
        (&*old.os_ref, old.stream_lane, old.quantum_bytes),
        ("oldest-video", 2, 16 * 1024 * 1024)
    );
    let mut oldest = NativeReader::open(&phone, &old);
    oldest.advance(&phone, old.quantum_bytes);
    oldest.pause(&phone);
    discovered_video_or_photo(&phone, "new-photo", 300, 1000, false);
    let fresh = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!((&*fresh.os_ref, fresh.stream_lane), ("new-photo", 1));
    let mut photo = NativeReader::open(&phone, &fresh);
    photo.advance(&phone, 1000);
    photo.finish(&phone);
    let resume = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!((&*resume.os_ref, resume.stream_lane), ("newest-video", 1));
    let original_id = newest.id.clone();
    newest.advance(&phone, size - newest.read);
    newest.finish(&phone);
    assert_eq!(
        newest.id, original_id,
        "quantum continuation keeps the same staging session"
    );
    assert_eq!(newest.read, size, "the original is read exactly once");
    assert_eq!(
        oldest.read,
        16 * 1024 * 1024,
        "the oldest lane made its byte quantum of progress"
    );
    assert_eq!(photo.read, 1000);
    stage_frame(
        &phone,
        wire::stage_request::Kind::Abort(wire::StageAbort {
            staging_id: oldest.id,
        }),
    );
    assert_eq!(status(&phone).spool_bytes, 0);
}

#[test]
fn a_native_photo_preempts_a_bytestore_video_without_rereading_its_prefix() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    };
    struct Release(Option<mpsc::Sender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(sender) = self.0.take() {
                let _ = sender.send(());
            }
        }
    }
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let video = bytes_of("ByteStore video with a native competitor", 8 * CHUNK_BYTES);
    let owned = stage(&phone, owned("video/mp4", &video), &video);
    add_asset(&phone, &owned, "video");
    let before = phone.backup_source_bytes();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut release = Release(Some(release_tx));
    let receiver = Mutex::new(release_rx);
    let first = AtomicBool::new(true);
    let frames = Arc::new(AtomicU64::new(0));
    let counted = frames.clone();
    home.spawned
        .shared()
        .store()
        .knobs()
        .on_staged(Some(Arc::new(move |size| {
            if size < CHUNK_BYTES as u64 {
                return;
            }
            counted.fetch_add(1, Ordering::SeqCst);
            if first.swap(false, Ordering::SeqCst) {
                entered_tx.send(()).expect("video starts");
                receiver
                    .lock()
                    .expect("receiver")
                    .recv()
                    .expect("continue video");
            }
        })));
    let uploader = phone.clone();
    let upload = std::thread::spawn(move || drain(&uploader, at_home()));
    entered_rx.recv().expect("video bundle is in flight");
    let captured = phone
        .with_vault(|vault| Ok(vault.clock().now_ms() + 1000))
        .expect("capture time");
    discovered_video_or_photo(&phone, "new-native-photo", captured, 1000, false);
    release
        .0
        .take()
        .expect("release sender")
        .send(())
        .expect("finish in-flight bundle");
    let mut yielded = upload.join().expect("video worker");
    assert!(
        !state(phone.path())
            .blob_confirmed(&PlaintextHash::of(&video))
            .expect("video receipt")
    );
    assert!(
        frames.load(Ordering::SeqCst) <= 3,
        "at most the in-flight two chunks plus one already-read lookahead were acknowledged"
    );
    let native = yielded.need_bytes.remove(0);
    assert_eq!(native.os_ref, "new-native-photo");
    let read = phone.backup_source_bytes() - before;
    assert!(
        read < video.len() as u64,
        "native work did not wait for video EOF"
    );
    let shared = state(phone.path())
        .library_schedule()
        .expect("shared byte credits");
    assert_eq!(shared.newest_credit, 64 * 1024 * 1024 - read as i64);
    assert_eq!(
        native.quantum_bytes,
        u64::try_from(shared.newest_credit)
            .expect("remaining credit")
            .div_ceil(CHUNK_BYTES as u64)
            * CHUNK_BYTES as u64
    );
    let mut photo = NativeReader::open(&phone, &native);
    photo.advance(&phone, 1000);
    let ready = photo.finish(&phone);
    let preview = bytes_of("new-native-photo preview", 128);
    stage(
        &phone,
        wire::StageBegin {
            tier: "preview".to_owned(),
            ..thumb_of(&ready, &preview)
        },
        &preview,
    );
    assert_eq!(
        state(phone.path())
            .library_schedule()
            .expect("native charge")
            .newest_credit,
        shared.newest_credit - 1000,
        "both sources debit the same newest byte quantum"
    );
    let done = drain(&phone, at_home());
    assert_eq!(done.stopped, wire::DrainStop::Empty as i32);
    assert!(
        state(phone.path())
            .blob_confirmed(&PlaintextHash::of(&video))
            .expect("whole video receipt")
    );
    assert_eq!(
        phone.backup_source_bytes() - before,
        video.len() as u64 + 256,
        "normal same-process continuation reads each video byte, the thumbnail and the preview exactly once, including proof/prefetch counters"
    );
    assert_eq!(photo.read, 1000);
    home.spawned.shared().store().knobs().on_staged(None);
}

#[test]
fn a_quiet_records_only_wake_reuses_its_checkpoint_and_flushes_the_next_edit() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let path = phone.path().to_owned();
    let checkpoint = state(&path)
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway")
        .conf;
    phone.close();
    drop(phone);
    let phone = reopen(&path);
    let quiet = wire::DrainRequest {
        records_only: true,
        wants_snapshot: false,
        ..at_home()
    };
    let wake = drain(&phone, quiet);
    assert!(wake.acked_at_ms.is_some());
    assert_eq!(phone.walks_taken(), (0, 0));
    assert_eq!(
        state(&path)
            .paired_gateway()
            .expect("ledger")
            .expect("paired gateway")
            .conf,
        checkpoint
    );
    command(
        &phone,
        "note.create",
        &json!({"title":"After a quiet wake","body":"Back up immediately","format":"plain"}),
        "edit-after-quiet-records-wake",
    );
    assert!(status(&phone).pending_writes > 0);
    let changed = drain(&phone, quiet);
    assert!(changed.acked_at_ms.is_some());
    assert_eq!(phone.walks_taken().0, 1);
    assert_eq!(status(&phone).pending_writes, 0);
}

#[test]
fn a_quiet_records_only_wake_captures_a_changed_main_file_marker() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let ledger = state(phone.path());
    let trusted_mark = || {
        phone
            .with_vault(|vault| {
                Ok(centraid_vault::backup::snapshot::has_trusted_disk_mark(
                    vault, &ledger,
                ))
            })
            .expect("held vault")
            .expect("checkpoint mark")
    };
    assert!(trusted_mark());
    std::fs::File::options()
        .write(true)
        .open(phone.path())
        .expect("main file")
        .set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::UNIX_EPOCH))
        .expect("an external main-file change invalidates the saved mark");
    assert!(!trusted_mark());
    let before = phone.walks_taken();
    let wake = drain(
        &phone,
        wire::DrainRequest {
            records_only: true,
            wants_snapshot: false,
            ..at_home()
        },
    );
    assert!(wake.acked_at_ms.is_some());
    assert_eq!(phone.walks_taken().0 - before.0, 1);
    assert_eq!(status(&phone).pending_writes, 0);
}

#[test]
fn an_edit_after_a_recent_snapshot_is_acknowledged_without_a_settle_gap() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let ledger = state(phone.path());
    let baseline = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    let first = baseline.acked_writes;
    let first_root = baseline.conf.expect("first checkpoint").0;
    let first_nodes = ledger.node_count().expect("cached nodes");
    command(
        &phone,
        "note.create",
        &json!({"title":"After the snapshot","body":"Every edit matters","format":"plain"}),
        "edit-after-snapshot",
    );
    let pending = status(&phone);
    assert!(pending.pending_writes > 0);
    assert!(
        !pending
            .classes
            .iter()
            .find(|class| class.class == wire::BackupClass::Records as i32)
            .expect("records")
            .backed_up
    );
    let pass = drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: false,
            ..at_home()
        },
    );
    assert!(pass.acked_at_ms.is_some());
    let gateway = state(phone.path())
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    let writes = phone
        .with_vault(|vault| Ok(vault.read(centraid_vault::clock::writes_and_written_at)?.0))
        .expect("writes");
    assert!(gateway.acked_writes > first);
    assert_eq!(
        gateway.acked_writes,
        u64::try_from(writes).expect("positive")
    );
    assert_eq!(status(&phone).pending_writes, 0);
    assert!(ledger.node_count().expect("cached nodes") > first_nodes);
    assert!(
        ledger
            .get_node(&first_root)
            .expect("previous root")
            .is_some(),
        "a warm note does not walk the whole BlobSet to prune the node cache"
    );
}

#[test]
fn individual_receipts_survive_another_deferred_video() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let photo = bytes_of("held photo", 50_000);
    let staged = stage(&phone, owned("image/jpeg", &photo), &photo);
    add_asset(&phone, &staged, "photo");
    let video = bytes_of("waiting video", 90_000);
    let staged = stage(&phone, owned("video/mp4", &video), &video);
    add_asset(&phone, &staged, "video");
    drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    let hash = PlaintextHash::of(&photo);
    let wire::response::Kind::HeldWhole(held) = ask(
        &phone,
        wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
            content_hash: hash.as_bytes().to_vec(),
            content_hashes: vec![
                hash.as_bytes().to_vec(),
                PlaintextHash::of(&video).as_bytes().to_vec(),
            ],
        }),
    ) else {
        panic!("holdings response")
    };
    assert!(held.held_whole);
    assert_eq!(
        held.not_held,
        vec![PlaintextHash::of(&video).as_bytes().to_vec()]
    );
    assert_eq!(status(&phone).spool_bytes, 0);
    assert!(!phone.path().with_extension("staging").exists());
}

#[test]
fn a_background_records_flush_keeps_an_incomplete_video_stream_open() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    discovered_video_or_photo(&phone, "long-video", 1, 1 << 30, true);
    let wire::stage_response::Kind::Begun(begun) = stage_frame(
        &phone,
        wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: "video/mp4".to_owned(),
                byte_size: 1 << 30,
                source: wire::StageSource::OsLibrary as i32,
                os_ref: "long-video".to_owned(),
                source_key: format!("{}:long-video", "71".repeat(16)),
                version_token: "v1".to_owned(),
                paired_role: "original".to_owned(),
                ..Default::default()
            }
            .into(),
        ),
    ) else {
        panic!("opened stream")
    };
    let frame = bytes_of("video frame", 512 * 1024);
    let frames = CHUNK_BYTES / frame.len();
    for seq in 0..frames {
        stage_frame(
            &phone,
            wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: begun.staging_id.clone(),
                seq: seq as u64,
                payload: frame.clone(),
            }),
        );
    }
    let first_name = sealed::chunk_name(&keys().backup, &PlaintextHash::of(&frame.repeat(frames)));
    assert!(home.held(&vault_id()).contains(&first_name));
    command(
        &phone,
        "note.create",
        &json!({"title":"While the video uploads","body":"this record must be recoverable now","format":"plain"}),
        "edit-mid-video",
    );
    let records = drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: true,
            ..at_home()
        },
    );
    assert!(records.acked_at_ms.is_some());
    assert_eq!(status(&phone).pending_writes, 0);
    let wire::stage_response::Kind::Chunked(chunked) = stage_frame(
        &phone,
        wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: frames as u64,
            payload: frame,
        }),
    ) else {
        panic!("stream continues after records confirmation")
    };
    assert_eq!(chunked.received, (CHUNK_BYTES + 512 * 1024) as u64);
    stage_frame(
        &phone,
        wire::stage_request::Kind::Abort(wire::StageAbort {
            staging_id: begun.staging_id,
        }),
    );
    assert!(!phone.path().with_extension("staging").exists());
}

#[test]
fn partial_native_chunk_leaves_room_for_background_records() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    discovered_video_or_photo(&phone, "paused-video", 1, 1 << 30, true);
    let wire::stage_response::Kind::Begun(begun) = stage_frame(
        &phone,
        wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: "video/mp4".to_owned(),
                byte_size: 1 << 30,
                source: wire::StageSource::OsLibrary as i32,
                os_ref: "paused-video".to_owned(),
                source_key: format!("{}:paused-video", "71".repeat(16)),
                version_token: "v1".to_owned(),
                paired_role: "original".to_owned(),
                ..Default::default()
            }
            .into(),
        ),
    ) else {
        panic!("opened stream")
    };
    stage_frame(
        &phone,
        wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: vec![7; 512 * 1024],
        }),
    );
    command(
        &phone,
        "note.create",
        &json!({"title":"While the source is paused","body":"the next file byte is not needed to back this up","format":"plain"}),
        "edit-paused-video",
    );
    let flushed = drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: true,
            ..at_home()
        },
    );
    assert!(flushed.acked_at_ms.is_some());
    assert_eq!(status(&phone).pending_writes, 0);
    let wire::stage_response::Kind::Chunked(next) = stage_frame(
        &phone,
        wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 1,
            payload: vec![8; 512 * 1024],
        }),
    ) else {
        panic!("stream survives records flush")
    };
    assert_eq!(next.received, 1024 * 1024);
    stage_frame(
        &phone,
        wire::stage_request::Kind::Abort(wire::StageAbort {
            staging_id: begun.staging_id,
        }),
    );
}

#[test]
fn a_held_photos_metadata_edit_waits_for_its_records_acknowledgement() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    let photo = bytes_of("photo with an edited place", 24 * 1024);
    let staged = stage(&phone, owned("image/jpeg", &photo), &photo);
    let id = add_asset(&phone, &staged, "photo");
    pair(&phone, &home);
    drain(&phone, at_home());
    let owner = centraid_vault::id::parse_id_bytes(&id).expect("owner id");
    let hash = PlaintextHash::of(&photo);
    assert!(
        state(phone.path())
            .entity_complete(&owner)
            .expect("complete photo")
    );
    command(
        &phone,
        "photo.edit",
        &json!({"id":id,"lat":10.0,"lon":20.0}),
        "change-backed-up-photo-place",
    );
    let state = state(phone.path());
    assert!(
        state
            .blob_confirmed(&hash)
            .expect("physical bytes stay acknowledged")
    );
    assert!(
        !state
            .entity_complete(&owner)
            .expect("the latest metadata is pending")
    );
    drop(state);
    drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: true,
            records_only: true,
            ..at_home()
        },
    );
    assert!(
        common::state(phone.path())
            .entity_complete(&owner)
            .expect("updated photo records acknowledged")
    );
}

#[test]
fn live_cloud_motion_tracks_still_policy() {
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    let home = gateway();
    pair(&phone, &home);
    let ledger = state(phone.path());
    discovered_video_or_photo(&phone, "live", 1, 100, false);
    let mut cand = ledger.discovery_candidates(1).unwrap().remove(0);
    cand.paired_roles=json!([{"role":"original","os_ref":"live","media_type":"image/jpeg","size_hint":100},{"role":"motion","os_ref":"live#pairedVideo","media_type":"video/quicktime","size_hint":100}]).to_string();
    ledger.put_discovery_candidates(&[cand]).unwrap();
    let req = wire::DrainRequest {
        exclude_videos: true,
        ..at_home()
    };
    let need = drain(&phone, req).need_bytes.remove(0);
    assert_eq!(need.paired_role, "original");
    let mut reader = NativeReader::open(&phone, &need);
    reader.advance(&phone, 100);
    reader.finish(&phone);
    let motion = drain(&phone, req).need_bytes.remove(0);
    assert_eq!(motion.paired_role, "motion");
    assert!(
        motion.allow_network,
        "iCloud motion must be downloadable on Wi-Fi with Include videos off"
    );
}

#[test]
fn preview_failure_lets_next_photo_through() {
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    discovered_video_or_photo(&phone, "bad-preview", 20, 100, false);
    discovered_video_or_photo(&phone, "good", 1, 100, false);
    let file = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!(file.os_ref, "bad-preview");
    assert!(!file.derivatives_only);
    let mut reader = NativeReader::open(&phone, &file);
    reader.advance(&phone, 100);
    let wire::stage_response::Kind::Handle(original) = stage_frame(
        &phone,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: reader.id,
        }),
    ) else {
        panic!("original staged")
    };
    let preview = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!(preview.os_ref, "bad-preview");
    assert!(preview.derivatives_only);
    assert_eq!(hex::encode(preview.content_hash), original.content_hash);
    stage_frame(
        &phone,
        wire::stage_request::Kind::Failure(wire::StageFailure {
            source_key: preview.source_key,
            version_token: preview.version_token,
            paired_role: preview.paired_role,
            reason: wire::stage_failure::Reason::Unavailable as i32,
            ..Default::default()
        }),
    );
    let good = drain(&phone, at_home()).need_bytes.remove(0);
    assert_eq!(good.os_ref, "good");
    assert!(!good.derivatives_only);
    assert_eq!(
        waiting(&status(&phone), wire::WaitReason::LibraryUnreadable),
        1
    );
}

#[test]
fn import_without_pairing() {
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    discovered_video_or_photo(&phone, "first", 20, 100, false);
    discovered_video_or_photo(&phone, "second", 1, 100, false);
    let mut requested = Vec::new();
    for _ in 0..4 {
        let pass = drain(&phone, at_home());
        let Some(need) = pass.need_bytes.first() else {
            break;
        };
        requested.push((need.os_ref.clone(), need.source_key.clone()));
        if need.os_ref == "second" {
            return;
        }
        if need.source_key.is_empty() {
            continue;
        }
        let mut reader = NativeReader::open(&phone, need);
        reader.advance(&phone, 100);
        reader.finish(&phone);
    }
    panic!("second photo never requested: {requested:?}");
}

#[test]
fn review_lost_delta() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    let photo = bytes_of("photo with an edited place", 24 * 1024);
    let staged = stage(&phone, owned("image/jpeg", &photo), &photo);
    let id = add_asset(&phone, &staged, "photo");
    pair(&phone, &home);
    drain(&phone, at_home());
    let owner = centraid_vault::id::parse_id_bytes(&id).expect("owner id");
    let hash = PlaintextHash::of(&photo);
    assert!(
        state(phone.path())
            .entity_complete(&owner)
            .expect("complete photo")
    );
    centraid_vault::testdoor::interrupt_backup_edit_tracking(&state(phone.path()), true).unwrap();
    command(
        &phone,
        "photo.edit",
        &json!({"id":id,"lat":10.0,"lon":20.0}),
        "change-backed-up-photo-place",
    );
    centraid_vault::testdoor::interrupt_backup_edit_tracking(&state(phone.path()), false).unwrap();
    let state = state(phone.path());
    assert!(
        phone
            .with_vault(|v| Ok(state.reconcile_from_vault(v).unwrap()))
            .unwrap()
    );
    assert!(
        state
            .blob_confirmed(&hash)
            .expect("physical bytes stay acknowledged")
    );
    assert!(
        !state
            .entity_complete(&owner)
            .expect("the latest metadata is pending")
    );
    drop(state);
    drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: true,
            records_only: true,
            ..at_home()
        },
    );
    assert!(
        common::state(phone.path())
            .entity_complete(&owner)
            .expect("updated photo records acknowledged")
    );
}

#[test]
fn review_manual_owned() {
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    let data = bytes_of("manual", 24000);
    let staged = stage(&h, owned("image/jpeg", &data), &data);
    add_asset(&h, &staged, "photo");
    pair(&h, &g);
    drain(
        &h,
        wire::DrainRequest {
            rule: wire::TransferRule::Manual as i32,
            asked: false,
            reach_now: true,
            ..at_home()
        },
    );
    assert!(
        !state(h.path())
            .blob_confirmed(&PlaintextHash::of(&data))
            .unwrap(),
        "manual uploaded the owned original"
    );
}

#[test]
fn review_excluded_video_retry() {
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    let home = gateway();
    pair(&phone, &home);
    let req = wire::DrainRequest {
        metered: true,
        exclude_videos: true,
        rule: wire::TransferRule::WifiAndCellularPhotos as i32,
        ..at_home()
    };
    discovered_video_or_photo(&phone, "bad-preview", 20, 100, true);

    let file = drain(&phone, req).need_bytes.remove(0);
    assert_eq!(file.os_ref, "bad-preview");
    assert!(!file.derivatives_only);
    let mut reader = NativeReader::open(&phone, &file);
    reader.advance(&phone, 100);
    let wire::stage_response::Kind::Handle(original) = stage_frame(
        &phone,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: reader.id,
        }),
    ) else {
        panic!("original staged")
    };
    let preview = drain(&phone, req).need_bytes.remove(0);
    assert_eq!(preview.os_ref, "bad-preview");
    assert!(preview.derivatives_only);
    assert_eq!(hex::encode(preview.content_hash), original.content_hash);
    stage_frame(
        &phone,
        wire::stage_request::Kind::Failure(wire::StageFailure {
            source_key: preview.source_key,
            version_token: preview.version_token,
            paired_role: preview.paired_role,
            reason: wire::stage_failure::Reason::Unavailable as i32,
            ..Default::default()
        }),
    );

    let hash = PlaintextHash::from_hex(&original.content_hash).unwrap();
    assert!(!state(phone.path()).blob_confirmed(&hash).unwrap());
    let retry = drain(&phone, req);
    for need in &retry.need_bytes {
        let mut reader = NativeReader::open(&phone, need);
        reader.advance(&phone, 100);
        stage_frame(
            &phone,
            wire::stage_request::Kind::End(wire::StageEnd {
                staging_id: reader.id,
            }),
        );
    }
    assert!(
        !state(phone.path()).blob_confirmed(&hash).unwrap(),
        "excluded video uploaded on metered retry"
    );
}

#[test]
fn reconciliation_recovers_a_library_source_before_retrying_upload() {
    let dir = tempfile::tempdir().unwrap();
    let home = gateway();
    let handle = phone(dir.path());
    let bytes = bytes_of("reconciled library photo", 24000);
    followed_library_photo(&handle, "reconciled-os", "image/jpeg", &bytes);
    let hash = PlaintextHash::of(&bytes);
    let ledger = state(handle.path());
    centraid_vault::testdoor::remove_backup_blob_tracking(&ledger, &hash).unwrap();
    handle
        .with_vault(|v| {
            Ok(ledger
                .reconcile_on_force(&rusqlite::Connection::open(v.path()).unwrap(), true)
                .unwrap())
        })
        .unwrap();
    let row = ledger.blob_row(&hash).unwrap().unwrap();
    assert_eq!(row.source_kind, 1);
    assert_eq!(row.os_locator.as_deref(), Some("reconciled-os"));
    pair(&handle, &home);
    let requested = drain(&handle, at_home());
    assert!(
        requested
            .need_bytes
            .iter()
            .any(|n| n.os_ref == "reconciled-os")
    );
    stage(
        &handle,
        library("image/jpeg", "reconciled-os", &bytes, false),
        &bytes,
    );
    assert!(ledger.blob_confirmed(&hash).unwrap());
}

#[test]
fn rendition_metadata_protects_every_native_part_from_release() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let home = gateway();
    pair(&handle, &home);
    discovered_video_or_photo(&handle, "edited", 20, 100, false);
    let ledger = state(handle.path());
    let mut candidate = ledger.discovery_candidates(1).unwrap().remove(0);
    candidate.paired_roles=json!([{"role":"original","os_ref":"edited#r123","media_type":"image/jpeg","size_hint":100}]).to_string();
    ledger.put_discovery_candidates(&[candidate]).unwrap();
    let need = drain(&handle, at_home()).need_bytes.remove(0);
    assert_eq!(need.os_ref, "edited#r123");
    let mut reader = NativeReader::open(&handle, &need);
    reader.advance(&handle, 100);
    stage_frame(
        &handle,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: reader.id,
        }),
    );
    drain(&handle, at_home());
    assert!(
        ledger
            .latest_local_for_ref("edited#r123")
            .unwrap()
            .unwrap()
            .edited
    );
}

#[test]
fn incomplete_discovery_cannot_report_empty_media_classes_as_backed_up() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let home = gateway();
    pair(&handle, &home);
    drain(&handle, at_home());
    discovered_video_or_photo(&handle, "not-yet-hashed", 20, 100, false);
    let status = status(&handle);
    assert!(status.discovery_pending > 0);
    for class in status
        .classes
        .iter()
        .filter(|c| c.class != wire::BackupClass::Records as i32)
    {
        assert!(!class.backed_up, "{class:?}");
    }
}

#[test]
fn a_reverted_pending_asset_replaces_its_cursor_and_partial_before_later_items_progress() {
    for version in ["v2-reverted", "v3-metadata"] {
        let home = gateway();
        let dir = tempfile::tempdir().unwrap();
        let phone = phone(dir.path());
        pair(&phone, &home);
        let size = CHUNK_BYTES as u64 + 1000;
        discovered_video_or_photo(&phone, "changed", 20, size, false);
        discovered_video_or_photo(&phone, "later", 1, 100, false);
        let first = drain(&phone, at_home()).need_bytes.remove(0);
        let mut prior = NativeReader::open(&phone, &first);
        prior.advance(&phone, CHUNK_BYTES as u64);
        prior.pause(&phone);
        let ledger = state(phone.path());
        let mut candidate = ledger
            .candidate_by_source_key(&first.source_key)
            .unwrap()
            .unwrap();
        candidate.version_token = version.to_owned();
        let mut metadata: serde_json::Value =
            serde_json::from_str(&candidate.metadata_json).unwrap();
        metadata["record"]["version_token"] = json!(version);
        candidate.metadata_json = metadata.to_string();
        ledger.put_discovery_candidates(&[candidate]).unwrap();
        let next = drain(&phone, at_home()).need_bytes.remove(0);
        assert_eq!(next.os_ref, "changed");
        assert_eq!(next.version_token, version);
        assert_eq!(next.resume_offset, 0);
        assert!(
            try_ask(
                &phone,
                wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(wire::stage_request::Kind::Pause(wire::StagePause {
                        staging_id: prior.id
                    })),
                    ..Default::default()
                })
            )
            .is_err()
        );
        let mut replacement = NativeReader::open(&phone, &next);
        replacement.advance(&phone, size);
        replacement.finish(&phone);
        let later = drain(&phone, at_home()).need_bytes.remove(0);
        assert_eq!(later.os_ref, "later");
        assert_eq!(later.resume_offset, 0);
    }
}
