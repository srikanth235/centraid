use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::CHUNK_BYTES;
use common::*;
use serde_json::json;

#[test]
fn background_records_are_acknowledged_while_a_media_bundle_waits_for_ack() {
    let _alone = crate::common::backup_memory_lock();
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
    let video = bytes_of("inflight original", 4 * CHUNK_BYTES);
    let staged = stage(&phone, owned("video/mp4", &video), &video);
    add_asset(&phone, &staged, "video");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let receiver = Mutex::new(release_rx);
    let mut release = Release(Some(release_tx));
    let first = AtomicBool::new(true);
    let media_frames = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&media_frames);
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
                entered_tx.send(()).expect("announce media bundle");
                receiver
                    .lock()
                    .expect("release receiver")
                    .recv()
                    .expect("release media bundle");
            }
        })));
    let uploader = phone.clone();
    let upload = std::thread::spawn(move || {
        crate::common::join_exclusive();
        drain(&uploader, at_home())
    });
    entered_rx.recv().expect("media frame reached the gateway");
    let bundles_before = home.spawned.shared().store().knobs().bundle_calls();
    command(
        &phone,
        "note.create",
        &json!({"title":"Before the media acknowledgement","body":"recover this record during the outstanding media bundle","format":"plain"}),
        "edit-inflight-bundle",
    );
    let records = drain(
        &phone,
        wire::DrainRequest {
            wants_snapshot: true,
            ..at_home()
        },
    );
    let pending_writes = status(&phone).pending_writes;
    let frames = media_frames.load(Ordering::SeqCst);
    let bundle_calls = home.spawned.shared().store().knobs().bundle_calls();
    release
        .0
        .take()
        .expect("release sender")
        .send(())
        .expect("continue media upload");
    let finished = upload.join().expect("uploader remains running");
    assert!(records.acked_at_ms.is_some());
    assert_eq!(pending_writes, 0, "{records:?}");
    assert_eq!(frames, 1, "records did not wait for another media bundle");
    assert!(
        bundle_calls > bundles_before,
        "records used their own stream"
    );
    assert_eq!(finished.stopped, wire::DrainStop::Empty as i32);
    assert_eq!(
        status(&phone).pending_writes,
        0,
        "the older pass cannot roll the acknowledged records back"
    );
    home.spawned.shared().store().knobs().on_staged(None);
}
