use crate::common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_media::sealed::{self, CHUNK_BYTES, PlaintextHash};
use centraid_vault::Vault;
use centraid_vault::backup::content::{MEMORY_LIMIT_BYTES, MemoryBudget};
use centraid_vault::backup::tree::{self, Node};
use common::*;
use serde_json::json;

const GIB: u64 = 1 << 30;
const NOTES: usize = GIB as usize / (64 * 1024);

#[test]
#[ignore = "nightly backup-volume: physical 1 GiB SQLite snapshot and restore"]
fn a_gibibyte_vault_streams_without_a_spool_and_restores_every_record() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    phone
        .with_vault(|vault| {
            Ok(centraid_vault::testdoor::seed_backup_notes(
                vault,
                NOTES,
                64 * 1024,
            )?)
        })
        .expect("seeds bounded note batches");
    let expected = phone
        .with_vault(|vault| Ok(centraid_vault::testdoor::backup_note_digest(vault)?))
        .expect("records digest");
    assert_eq!(expected.0, NOTES as u64);
    assert_eq!(expected.1, GIB);
    let backed = drain(&phone, at_home());
    assert!(backed.acked_at_ms.is_some(), "{backed:?}");
    assert_eq!(backed.pending_bytes, 0);
    assert_eq!(status(&phone).spool_bytes, 0);
    assert!(!phone.path().with_extension("staging").exists());
    let ledger = state(phone.path());
    let (root_name, _) = ledger.device().expect("snapshot").newest.expect("root");
    let Node::Root(root) = Node::decode(
        &ledger
            .get_node(&root_name)
            .expect("cache")
            .expect("root bytes"),
    )
    .expect("root") else {
        panic!("checkpoint is a root")
    };
    assert!(root.page_size * root.page_count >= GIB);
    assert_ne!(root.db_accumulator, [0; 32]);
    let ranges = tree::ranges_of(&ledger, &root).expect("range references");
    let range_names: BTreeSet<_> = ranges.iter().map(|r| *r.name.as_bytes()).collect();
    let fetched_before = home.spawned.shared().store().knobs().get_names().len();
    let restore_dir = tempfile::tempdir().expect("new phone");
    let front = shelf(restore_dir.path());
    let mut request = wire::RestoreRequest {
        phrase: WORDS.to_owned(),
        payload: home.payload(),
        indices: vec![0],
        confirm_unproven: true,
        ..Default::default()
    };
    let first = front
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Restore(request.clone())),
        })
        .expect("credential preflight");
    let Some(wire::response::Kind::Restore(first)) = first.kind else {
        panic!("restore preflight")
    };
    assert_eq!(first.credentials_to_store.len(), 1);
    assert!(first.vaults.is_empty());
    assert_eq!(
        home.spawned.shared().store().knobs().get_names().len(),
        fetched_before,
        "credential handoff reads no database ranges"
    );
    assert!(
        std::fs::read_dir(restore_dir.path())
            .expect("private restore directory")
            .all(|entry| !entry.expect("entry").path().is_dir())
    );
    request.credentials = Some(wire::WriterCredentials {
        saved: first.credentials_to_store,
    });
    let answer = front
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Restore(request)),
        })
        .expect("restores checked records once");
    let Some(wire::response::Kind::Restore(answer)) = answer.kind else {
        panic!("restore")
    };
    assert_eq!(answer.vaults.len(), 1);
    let fetched = home.spawned.shared().store().knobs().get_names();
    let mut range_fetches = std::collections::BTreeMap::<[u8; 32], usize>::new();
    for name in &fetched[fetched_before..] {
        if range_names.contains(name) {
            *range_fetches.entry(*name).or_default() += 1;
        }
    }
    assert_eq!(range_fetches.len(), range_names.len());
    assert!(
        range_fetches.values().all(|count| *count == 1),
        "each range is fetched once, after credentials are durable"
    );
    keep_restored(&answer);
    let recovered = Vault::open(&answer.vaults[0].path).expect("restored vault opens");
    assert_eq!(
        centraid_vault::testdoor::backup_note_digest(&recovered).expect("recovered records"),
        expected
    );
    recovered.close().expect("closes recovered vault");
    assert!(MemoryBudget::peak_bytes().expect("peak") <= MEMORY_LIMIT_BYTES);
}

fn begin_stream(phone: &Handle, begin: wire::StageBegin) -> wire::StageBegun {
    let wire::stage_response::Kind::Begun(answer) =
        stage_frame(phone, wire::stage_request::Kind::Begin(begin.into()))
    else {
        panic!("stream begins")
    };
    answer
}

fn send_block(phone: &Handle, staging_id: &str, block: &[u8], sequence: &mut u64) {
    for frame in block.chunks(512 * 1024) {
        let wire::stage_response::Kind::Chunked(answer) = stage_frame(
            phone,
            wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: staging_id.to_owned(),
                seq: *sequence,
                payload: frame.to_vec(),
            }),
        ) else {
            panic!("stream accepts frame")
        };
        assert!(answer.received >= frame.len() as u64);
        *sequence += 1;
    }
}

fn end_stream(phone: &Handle, staging_id: String) -> wire::StageHandle {
    let wire::stage_response::Kind::Handle(answer) = stage_frame(
        phone,
        wire::stage_request::Kind::End(wire::StageEnd { staging_id }),
    ) else {
        panic!("stream ends")
    };
    answer
}

struct Release(Arc<(Mutex<bool>, Condvar)>);
impl Drop for Release {
    fn drop(&mut self) {
        let (lock, available) = &*self.0;
        *lock.lock().expect("transfer latch") = true;
        available.notify_all();
    }
}

#[test]
#[ignore = "nightly backup-volume: 1 GiB PDF with an in-flight media bundle"]
fn a_gibibyte_pdf_keeps_its_stream_while_backgrounding_confirms_a_note() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let begun = begin_stream(
        &phone,
        wire::StageBegin {
            media_type: "application/pdf".into(),
            byte_size: GIB,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        },
    );
    let mut sequence = 0;
    let mut expected = blake3::Hasher::new();
    for index in 0..GIB as usize / CHUNK_BYTES {
        let block = bytes_of(&format!("large PDF block {index}"), CHUNK_BYTES);
        expected.update(&block);
        send_block(&phone, &begun.staging_id, &block, &mut sequence);
    }
    let staged = end_stream(&phone, begun.staging_id);
    assert_eq!(
        staged.content_hash,
        expected.finalize().to_hex().to_string()
    );
    command(
        &phone,
        "document.add",
        &json!({"title":"Large PDF","blob":staged.content_hash,"size":staged.byte_size,"media_type":"application/pdf"}),
        "volume-pdf",
    );
    let paused = Arc::new(AtomicBool::new(false));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let (ready, waiting) = mpsc::channel();
    let signal = ready.clone();
    let blocked = release.clone();
    let once = paused.clone();
    home.spawned
        .shared()
        .store()
        .knobs()
        .on_staged(Some(Arc::new(move |size| {
            if size >= CHUNK_BYTES as u64 && !once.swap(true, Ordering::SeqCst) {
                signal.send(true).expect("notifies paused bundle");
                let (lock, available) = &*blocked;
                let mut released = lock.lock().expect("transfer latch");
                while !*released {
                    released = available.wait(released).expect("transfer latch");
                }
            }
        })));
    std::thread::scope(|scope| {
        let uploader = phone.clone();
        let worker = scope.spawn(move || {
            let answer = drain(&uploader, at_home());
            let _ = ready.send(false);
            answer
        });
        let released_on_exit = Release(release);
        assert!(
            waiting.recv().expect("uploader answered"),
            "a media bundle must be in flight"
        );
        command(
            &phone,
            "note.create",
            &json!({"title":"Saved during a large transfer","body":"n".repeat(64*1024),"format":"plain"}),
            "volume-urgent-note",
        );
        let bundles_before = home.spawned.shared().store().knobs().bundle_calls();
        let urgent = drain(
            &phone,
            wire::DrainRequest {
                wants_snapshot: true,
                asked: true,
                ..at_home()
            },
        );
        assert!(urgent.acked_at_ms.is_some(), "{urgent:?}");
        assert_eq!(status(&phone).pending_writes, 0);
        assert!(
            home.spawned.shared().store().knobs().bundle_calls() - bundles_before < 2,
            "the note is confirmed in fewer than two bundles"
        );
        assert!(paused.load(Ordering::SeqCst));
        drop(released_on_exit);
        let answer = worker.join().expect("PDF upload continues");
        assert_eq!(answer.pending_bytes, 0, "{answer:?}");
    });
    home.spawned.shared().store().knobs().on_staged(None);
    assert!(
        state(phone.path())
            .blob_confirmed(&PlaintextHash::from_hex(&staged.content_hash).expect("hash"))
            .expect("PDF held")
    );
    assert!(!phone.path().with_extension("staging").exists());
    assert!(MemoryBudget::peak_bytes().expect("peak") <= MEMORY_LIMIT_BYTES);
}

#[test]
#[ignore = "nightly backup-volume: interrupted 1 GiB native stream resumes at 512 MiB"]
fn a_gibibyte_os_video_resumes_without_reading_or_sending_held_prefix_chunks() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let old = phone(dir.path());
    pair(&old, &home);
    drain(&old, at_home());
    let source_key = "00000000000000000000000000000001:volume-video";
    let mut origin = [0; 16];
    origin[15] = 1;
    state(old.path())
        .put_discovery_candidates(&[centraid_vault::backup::state::DiscoveryCandidate {
            origin_id: origin,
            external_id: "volume-video".to_owned(),
            version_token: "generation-1".to_owned(),
            size_hint: Some(GIB),
            media_type: "video/mp4".to_owned(),
            is_video: true,
            paired_roles: json!([{
                "role":"original", "os_ref":"volume-video", "media_type":"video/mp4", "size_hint":GIB
            }]).to_string(),
            metadata_json: json!({
                "origin":{"ref":"camera-roll","label":"Camera roll"},
                "record":{"external_id":"volume-video","version_token":"generation-1",
                    "fields":{"form":"video","media_type":"video/mp4"}}
            }).to_string(),
            ..Default::default()
        }])
        .expect("candidate");
    let mut begin = wire::StageBegin {
        media_type: "video/mp4".into(),
        byte_size: GIB,
        source: wire::StageSource::OsLibrary as i32,
        os_ref: "volume-video".into(),
        source_key: source_key.into(),
        version_token: "generation-1".into(),
        paired_role: "original".into(),
        ..Default::default()
    };
    let first = begin_stream(&old, begin.clone());
    let mut sequence = 0;
    let mut expected = blake3::Hasher::new();
    let mut names = BTreeSet::new();
    let (mut prefix, mut boundary) = (Vec::new(), Vec::new());
    for index in 0..128 {
        let block = bytes_of(&format!("OS video block {index}"), CHUNK_BYTES);
        if index == 0 {
            prefix = block[..64 * 1024].to_vec();
        }
        if index == 127 {
            boundary = block[CHUNK_BYTES - 64 * 1024..].to_vec();
        }
        expected.update(&block);
        names.insert(sealed::chunk_name(
            &keys().backup,
            &PlaintextHash::of(&block),
        ));
        send_block(&old, &first.staging_id, &block, &mut sequence);
    }
    let partial_key = format!("{source_key}#original");
    let partial = state(old.path())
        .partial_ingest(&partial_key)
        .expect("restart cache")
        .expect("durable prefix");
    assert_eq!(partial.confirmed_chunks, 128);
    assert!(!partial.blake3_frontier.is_empty());
    let prefix_held = home.held(&vault_id());
    assert!(names.is_subset(&prefix_held));
    stage_frame(
        &old,
        wire::stage_request::Kind::Abort(wire::StageAbort {
            staging_id: first.staging_id,
        }),
    );
    let path = old.path().to_owned();
    old.close();
    drop(old);
    let phone = reopen(&path);
    let wake = drain(
        &phone,
        wire::DrainRequest {
            records_only: true,
            ..at_home()
        },
    );
    assert!(wake.acked_at_ms.is_some(), "{wake:?}");
    assert_eq!(
        state(phone.path())
            .partial_ingest(&partial_key)
            .expect("restart cache after wake")
            .expect("durable prefix after wake")
            .confirmed_chunks,
        128
    );
    let before = home.spawned.commit_order().len();
    let standing = home.writer(&vault_id()).1;
    begin.resume_offset = 128 * CHUNK_BYTES as u64;
    begin.resume_prefix = prefix;
    begin.resume_boundary = boundary;
    let resumed = begin_stream(&phone, begin);
    assert_eq!(resumed.resume_offset, GIB / 2);
    sequence = 0;
    let mut resumed_bytes = 0_u64;
    for index in 128..256 {
        let block = bytes_of(&format!("OS video block {index}"), CHUNK_BYTES);
        expected.update(&block);
        names.insert(sealed::chunk_name(
            &keys().backup,
            &PlaintextHash::of(&block),
        ));
        send_block(&phone, &resumed.staging_id, &block, &mut sequence);
        resumed_bytes += block.len() as u64;
    }
    let staged = end_stream(&phone, resumed.staging_id);
    assert_eq!(staged.byte_size, GIB);
    assert_eq!(
        staged.content_hash,
        expected.finalize().to_hex().to_string()
    );
    assert_eq!(resumed_bytes, GIB / 2);
    assert_eq!(
        home.spawned.commit_order().len() - before,
        129,
        "128 missing chunks and one manifest, no prefix duplicates"
    );
    assert_eq!(
        home.writer(&vault_id()).1,
        standing,
        "media never rewrites the checkpoint"
    );
    assert!(
        state(phone.path())
            .partial_ingest(&partial_key)
            .expect("cache")
            .is_none()
    );
    let hash = PlaintextHash::from_hex(&staged.content_hash).expect("hash");
    let manifest = state(phone.path())
        .blob_manifest(&hash)
        .expect("manifest")
        .expect("cached");
    assert_eq!(manifest.chunk_hashes.len(), 256);
    assert_eq!(manifest.total_size, GIB);
    names.insert(sealed::manifest_name(&keys().backup, &hash));
    assert!(names.is_subset(&home.held(&vault_id())));
    command(
        &phone,
        "follow.camera_roll",
        &json!({
            "origin": {"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},
            "records": [{
                "external_id":"volume-video",
                "device_id":"this-phone",
                "size":staged.byte_size,
                "fields":{"blob":staged.content_hash,"media_type":"video/mp4"}
            }],
            "complete":false
        }),
        "volume-video-record",
    );
    let completed = drain(&phone, at_home());
    assert_eq!(completed.pending_bytes, 0, "{completed:?}");
    assert!(
        state(phone.path())
            .blob_confirmed(&hash)
            .expect("whole video acknowledged")
    );
    assert!(!phone.path().with_extension("staging").exists());
    assert!(MemoryBudget::peak_bytes().expect("peak") <= MEMORY_LIMIT_BYTES);
}

#[test]
#[ignore = "nightly backup-volume: 1,024 photos and independent byte receipts"]
fn one_thousand_twenty_four_photos_restore_without_waiting_for_an_excluded_video() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let mut hashes = Vec::new();
    for index in 0..1_024 {
        let bytes = bytes_of(&format!("volume photograph {index}"), 32 * 1024);
        let staged = stage(&phone, owned("image/jpeg", &bytes), &bytes);
        add_asset(&phone, &staged, "photo");
        hashes.push(hex::decode(&staged.content_hash).expect("hash"));
    }
    let video = bytes_of("excluded volume video", 64 * 1024);
    let staged = stage(&phone, owned("video/mp4", &video), &video);
    add_asset(&phone, &staged, "video");
    drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    let wire::response::Kind::HeldWhole(held) = ask(
        &phone,
        wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
            content_hash: hashes[0].clone(),
            content_hashes: hashes.clone(),
        }),
    ) else {
        panic!("batch holdings")
    };
    assert!(held.held_whole);
    assert!(held.not_held.is_empty());
    let before = home.spawned.commit_order().len();
    drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..quietly()
        },
    );
    assert_eq!(
        home.spawned.commit_order().len(),
        before,
        "idle pass sends no photo again"
    );
    let originals = state(phone.path()).blob_status().expect("status");
    assert_eq!(originals.excluded_count, 1);
    assert_eq!(
        originals.tiers.iter().map(|tier| tier.held).sum::<u64>(),
        1_024
    );
    let restored_dir = tempfile::tempdir().expect("restored phone");
    let restored = restore(restored_dir.path(), &home);
    assert_eq!(restored.vaults.len(), 1);
    let recovered = reopen(std::path::Path::new(&restored.vaults[0].path));
    for _ in 0..1_024 / centraid_core::phone::drive::ORIGINALS_PER_PASS {
        drain(
            &recovered,
            wire::DrainRequest {
                exclude_videos: true,
                ..at_home()
            },
        );
    }
    let content = recovered.bytes().expect("restored content store");
    for (index, hash) in hashes.iter().enumerate() {
        let hash = centraid_blobs::ContentHash::from_bytes(
            hash.as_slice().try_into().expect("photo hash"),
        );
        assert_eq!(
            content.store().read(hash).expect("photo restored"),
            bytes_of(&format!("volume photograph {index}"), 32 * 1024)
        );
    }
    assert!(
        !content
            .store()
            .is_complete(centraid_blobs::ContentHash::of(&video))
            .expect("video state")
    );
    let restored_state = status(&recovered);
    assert!(restored_state.restoring.is_none());
    assert_eq!(restored_state.pending_bytes, 0);
}

#[test]
#[ignore = "nightly backup-volume: 90,000 real vault blobs and bounded warm work"]
fn ninety_thousand_vault_blobs_leave_warm_edits_and_wakes_incremental() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    phone
        .with_vault(|vault| Ok(centraid_vault::testdoor::seed_backup_blobs(vault, 90_000)?))
        .expect("seeds actual blobs and document owners");
    assert_eq!(
        phone
            .with_vault(|vault| Ok(centraid_vault::testdoor::backup_owned_blob_counts(vault)?))
            .expect("counts actual blobs and owners"),
        (90_000, 90_000)
    );
    let records = wire::DrainRequest {
        records_only: true,
        metered: true,
        asked: true,
        ..at_home()
    };
    let initial = drain(&phone, records);
    assert!(initial.acked_at_ms.is_some());
    let ledger = state(phone.path());
    let summary = ledger.blob_status().expect("status from state");
    assert_eq!(
        summary.tiers.iter().map(|tier| tier.total).sum::<u64>(),
        90_000
    );
    let ready =
        centraid_vault::testdoor::backup_ready_work(&ledger).expect("actual queue statement");
    assert_eq!(ready.rows, 32);
    assert_eq!(ready.full_scan_steps, 0);
    assert_eq!(ready.sort_operations, 0);
    assert!(ready.vm_steps < 2_000, "{ready:?}");
    let reads = phone
        .with_vault(|vault| Ok(centraid_vault::testdoor::backup_blob_read_probe(vault)?))
        .expect("guards blob table");
    assert!(
        !phone
            .with_vault(|vault| Ok(ledger
                .reconcile_from_vault(vault)
                .expect("matching writes reconcile")))
            .expect("normal wake check")
    );
    let before = phone.walks_taken();
    command(
        &phone,
        "note.create",
        &json!({"title":"One note among ninety thousand blobs","body":"e".repeat(64*1024),"format":"plain"}),
        "volume-warm-note",
    );
    let edited = drain(&phone, records);
    let latest = status(&phone);
    phone
        .with_vault(|vault| {
            Ok(centraid_vault::testdoor::clear_backup_blob_read_probe(
                vault,
            )?)
        })
        .expect("removes guard");
    assert!(edited.acked_at_ms.is_some());
    assert_eq!(latest.pending_writes, 0);
    assert_eq!(
        reads.load(Ordering::Relaxed),
        0,
        "warm commit, status and records snapshot read no blob rows"
    );
    let after = phone.walks_taken();
    assert_eq!(after.0 - before.0, 1);
    assert!(
        after.1 - before.1 <= 8,
        "a note touches bounded physical ranges: {before:?} -> {after:?}"
    );
    let path = phone.path().to_owned();
    phone.close();
    drop(phone);
    let open_checks = centraid_vault::testdoor::backup_open_probe(&path);
    let reopened = reopen(&path);
    assert_eq!(
        open_checks.load(Ordering::Relaxed),
        0,
        "a matching disk mark skips full quick checks on open"
    );
    let wake = drain(
        &reopened,
        wire::DrainRequest {
            wants_snapshot: false,
            ..records
        },
    );
    assert!(wake.acked_at_ms.is_some());
    assert_eq!(
        reopened.walks_taken(),
        (0, 0),
        "a matching disk mark never reads clean ranges"
    );
}
