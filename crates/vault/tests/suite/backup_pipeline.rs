use crate::backup_support;

use std::cell::Cell;

use backup_support::{Rig, T0};
use centraid_media::sealed::{CHUNK_BYTES, Name};
use centraid_vault::backup::content::{MemoryBudget, RUST_PIPELINE_BYTES};
use centraid_vault::backup::engine::{GatewayPass, Step};
use centraid_vault::backup::snapshot::Options;
use centraid_vault::backup::store::{
    Deleted, FrameAnswer, Head, HeldEntry, MemoryStore, ObjectEntry, Outgoing, SnapshotEntry,
    Store, StoreError,
};

fn pipeline_lock() -> crate::common::MemoryLockGuard {
    crate::common::backup_memory_exclusive()
}

type BundleObserver<'a> = Box<dyn Fn(&[Outgoing]) + 'a>;
type HeadObserver<'a> = Box<dyn Fn(u64) + 'a>;

struct Watching<'a> {
    inner: &'a MemoryStore,
    bundle: BundleObserver<'a>,
    head: HeadObserver<'a>,
    catalog: Option<Box<dyn Fn() + 'a>>,
}
impl Store for Watching<'_> {
    fn catalog(
        &self,
        known: Option<centraid_gateway::rules::wire::CatalogVersion>,
    ) -> Result<Option<centraid_gateway::rules::wire::CatalogView>, StoreError> {
        let Some(callback) = &self.catalog else {
            return Ok(None);
        };
        let answer = self.inner.catalog(known)?;
        callback();
        Ok(answer)
    }

    fn incarnation(&self) -> Result<[u8; 16], StoreError> {
        self.inner.incarnation()
    }

    fn gateway_id(&self) -> &str {
        self.inner.gateway_id()
    }
    fn exists(&self, names: &[Name]) -> Result<Vec<Name>, StoreError> {
        self.inner.exists(names)
    }
    fn bundle(&self, parts: &[Outgoing]) -> Result<Vec<(Name, FrameAnswer)>, StoreError> {
        (self.bundle)(parts);
        self.inner.bundle(parts)
    }
    fn get(&self, name: &Name, sink: &mut dyn std::io::Write) -> Result<u64, StoreError> {
        self.inner.get(name, sink)
    }
    fn head(&self) -> Result<Option<Head>, StoreError> {
        self.inner.head()
    }
    fn generation(&self) -> u64 {
        self.inner.generation()
    }
    fn set_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        at: u64,
        writes: u64,
    ) -> Result<Head, StoreError> {
        let head = self.inner.set_head(name, prev, at, writes)?;
        (self.head)(writes);
        Ok(head)
    }
    fn snapshots(&self) -> Result<Vec<SnapshotEntry>, StoreError> {
        self.inner.snapshots()
    }
    fn list(&self, after: Option<&Name>, limit: usize) -> Result<Vec<ObjectEntry>, StoreError> {
        self.inner.list(after, limit)
    }
    fn delete(&self, names: &[Name], head: Option<&Name>) -> Result<Deleted, StoreError> {
        self.inner.delete(names, head)
    }
    fn held(&self, after: Option<&Name>, limit: usize) -> Result<Vec<HeldEntry>, StoreError> {
        self.inner.held(after, limit)
    }
    fn undo(&self, names: Option<&[Name]>) -> Result<u64, StoreError> {
        self.inner.undo(names)
    }
}

fn bytes(chunks: usize, tail: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(chunks * CHUNK_BYTES + tail);
    for index in 0..chunks {
        bytes.extend(std::iter::repeat_n(index as u8, CHUNK_BYTES));
    }
    bytes.extend(std::iter::repeat_n(0xa5, tail));
    bytes
}

fn finish(pass: &mut GatewayPass<'_, '_>) {
    for _ in 0..10_000 {
        match pass.step().expect("stream step") {
            Step::Worked | Step::Restarted => {}
            Step::Done => return,
            Step::Stopped(stop) => panic!("stopped {stop:?}"),
        }
    }
    panic!("stream did not converge within the bounded work count");
}

#[test]
fn producer_reads_next_bundle_before_ack_and_records_preempt_at_that_boundary() {
    let _serial = pipeline_lock();
    let rig = Rig::new("overlapped-records");
    let body = bytes(4, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let env = rig.env(T0);
    let bundles = Cell::new(0u64);
    let note_writes = Cell::new(0u64);
    let ack_at_bundle = Cell::new(None);
    let watched = Watching {
        catalog: None,
        inner: &store,
        bundle: Box::new(|parts| {
            bundles.set(bundles.get() + 1);
            if bundles.get() != 1 {
                return;
            }
            assert_eq!(parts.len(), 2, "a large bundle contains two chunks");
            while env.source_reads() < 3 {
                std::thread::yield_now();
            }
            assert_eq!(
                env.source_bytes(),
                3 * CHUNK_BYTES as u64,
                "the next bundle advances while this acknowledgement is withheld"
            );
            let before = store.counts().bundles;
            backup_support::common::insert_note(rig.vault(), &"a".repeat(64 * 1024))
                .expect("a concurrent note edit");
            let captured = rig.snapshot_to(&store, Options::at(T0 + 1000));
            note_writes.set(captured.writes);
            assert_eq!(
                store.counts().bundles - before,
                1,
                "the note streams on the records plane while the original bundle is pending"
            );
            assert!(MemoryBudget::peak_bytes().expect("memory count") <= RUST_PIPELINE_BYTES);
        }),
        head: Box::new(|writes| {
            if note_writes.get() > 0 && writes >= note_writes.get() && ack_at_bundle.get().is_none()
            {
                ack_at_bundle.set(Some(bundles.get()));
            }
        }),
    };
    let mut pass = GatewayPass::new(&env, &watched).expect("engine");
    finish(&mut pass);
    assert_eq!(
        ack_at_bundle.get(),
        Some(1),
        "records publish before another original bundle"
    );
    assert!(
        rig.state
            .blob_confirmed(&hash)
            .expect("original confirmation")
    );
    assert_eq!(
        env.source_bytes(),
        body.len() as u64,
        "one successful transfer reads each byte once"
    );
    assert_eq!(
        rig.state
            .gateway("desk")
            .expect("gateway")
            .expect("paired")
            .acked_writes,
        note_writes.get()
    );
}

#[test]
fn thirty_two_small_files_share_one_bundle() {
    let _serial = pipeline_lock();
    let rig = Rig::new("small-frame-batch");
    for index in 0..32 {
        rig.add_original(format!("attachment {index}").as_bytes());
    }
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let env = rig.env(T0);
    let bundles = Cell::new(0);
    let watched = Watching {
        catalog: None,
        inner: &store,
        bundle: Box::new(|parts| {
            bundles.set(bundles.get() + 1);
            assert_eq!(parts.len(), 32);
        }),
        head: Box::new(|_| {}),
    };
    let mut pass = GatewayPass::new(&env, &watched).expect("engine");
    finish(&mut pass);
    assert_eq!(bundles.get(), 1);
    assert_eq!(rig.state.blob_status().expect("status").tiers[1].held, 32);
    drop(pass);
    for row in rig.state.ledger_blob_set().expect("files") {
        rig.state
            .mark_blob_confirmed(&row.h, false)
            .expect("forget receipts");
    }
    let resumed = rig.env(T0 + 1);
    let mut pass = GatewayPass::new(&resumed, &watched).expect("resume");
    finish(&mut pass);
    assert_eq!(pass.stats.exists_calls, 1);
    assert_eq!(pass.stats.there, 32);
    assert_eq!(bundles.get(), 1);
    assert_eq!(resumed.source_reads(), 0);
    assert_eq!(rig.state.blob_status().expect("status").tiers[1].held, 32);
}

#[test]
fn a_mixed_batch_reads_only_missing_files_and_checks_the_incarnation_before_crediting_hits() {
    use centraid_media::sealed;

    let _serial = pipeline_lock();
    let rig = Rig::new("mixed batch");
    let hashes = [b"one", b"two", b"six"].map(|contents| rig.add_original(contents));
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    let first = sealed::seal_blob_chunk(&rig.keys, b"one").expect("chunk");
    store
        .bundle(&[Outgoing::of(first.name, first.object)])
        .expect("prior upload");
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("engine");
    finish(&mut pass);
    assert_eq!(env.source_reads(), 2);
    assert_eq!(rig.state.blob_status().expect("status").tiers[1].held, 3);
    drop(pass);

    for hash in hashes {
        rig.state
            .mark_blob_confirmed(&hash, false)
            .expect("forget receipts");
    }
    let env = rig.env(T0 + 1);
    let mut pass = GatewayPass::new(&env, &store).expect("resume");
    assert!(matches!(pass.step().expect("start"), Step::Worked));
    store.roll_back(&store.checkpoint());
    pass.step().expect("check existing chunk names");
    assert_eq!(pass.stats.restarts, 1);
    assert_eq!(rig.state.blob_status().expect("status").tiers[1].held, 0);
    finish(&mut pass);
    assert_eq!(rig.state.blob_status().expect("status").tiers[1].held, 3);
    assert_eq!(env.source_reads(), 0);
}

#[test]
fn a_verified_interrupted_file_seeks_past_the_acknowledged_prefix() {
    let _serial = pipeline_lock();
    let rig = Rig::new("seek-frontier");
    let body = bytes(8, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    {
        let env = rig.env(T0);
        let mut pass = GatewayPass::new(&env, &store).expect("engine");
        while pass.stats.bundles < 2 {
            assert!(matches!(pass.step().expect("first transfer"), Step::Worked));
        }
    }
    let partial = rig
        .state
        .partial_ingest(&format!("store:{hash}"))
        .expect("resume record")
        .expect("partial file");
    assert_eq!(partial.confirmed_chunks, 4);
    assert!(rig.state.trusted_partial_ingest(&partial));
    for index in 0..64 {
        rig.state
            .put_partial_ingest(&centraid_vault::backup::state::PartialIngest {
                source_key: format!("unrelated-witness-{index}"),
                updated_at_ms: 0,
                ..Default::default()
            })
            .expect("bounded witness cache eviction");
    }
    assert!(
        !rig.state.trusted_partial_ingest(&partial),
        "a cache miss uses strict restart proofs"
    );
    let before = store.counts();
    let env = rig.env(T0 + 1);
    let mut pass = GatewayPass::new(&env, &store).expect("resume engine");
    finish(&mut pass);
    assert_eq!(
        store.counts().frames - before.frames,
        6,
        "five remaining chunks and one manifest, with no held-prefix resend"
    );
    assert_eq!(
        env.source_bytes(),
        body.len() as u64 - 4 * CHUNK_BYTES as u64 + 128 * 1024,
        "only the missing suffix and two verification windows are read"
    );
    assert!(rig.state.blob_confirmed(&hash).expect("confirmed file"));
    assert!(
        rig.state
            .partial_ingest(&format!("store:{hash}"))
            .expect("finished resume")
            .is_none()
    );
}

#[test]
fn a_present_byte_store_wins_and_a_missing_one_falls_back_to_the_os_locator() {
    use centraid_vault::backup::state::{LocalBytes, LocalSource};
    let _serial = pipeline_lock();
    for present in [true, false] {
        let rig = Rig::new(if present {
            "actual-store"
        } else {
            "gone-store"
        });
        let hash = rig.add_original(b"shared camera roll and note bytes");
        rig.state
            .put_local(&LocalBytes {
                hash,
                source: LocalSource::Store,
                os_ref: None,
                edited: false,
            })
            .expect("store location");
        rig.state
            .put_local(&LocalBytes {
                hash,
                source: LocalSource::Os,
                os_ref: Some("roll:stale-or-current".into()),
                edited: false,
            })
            .expect("library location");
        let store = MemoryStore::new("desk");
        store.set_clock_ms(T0 * 2);
        rig.pair(&store);
        rig.snapshot(T0);
        if !present {
            rig.vault()
                .blobs()
                .expect("byte store")
                .remove(&hash.to_hex())
                .expect("file removed");
        }
        let env = rig.env(T0);
        let mut pass = GatewayPass::new(&env, &store).expect("engine");
        finish(&mut pass);
        let row = rig
            .state
            .blob_row(&hash)
            .expect("blob row")
            .expect("known file");
        if present {
            assert!(row.gateway_confirmed);
            assert_eq!(row.source_kind, 0);
            assert!(
                rig.state
                    .ready_os_blobs(10)
                    .expect("native requests")
                    .is_empty()
            );
        } else {
            assert!(!row.gateway_confirmed);
            assert_eq!(row.source_kind, 1);
            assert_eq!(
                rig.state.ready_os_blobs(10).expect("native requests")[0].hash,
                hash
            );
            assert!(
                rig.state
                    .local_all(&hash)
                    .expect("locations")
                    .iter()
                    .all(|local| local.source == LocalSource::Os)
            );
        }
    }
}

#[test]
fn a_link_change_retries_policy_waits_without_advancing_the_injected_clock() {
    use centraid_vault::backup::engine::{Link, Policy};
    let _serial = pipeline_lock();
    let rig = Rig::new("same-clock-link-change");
    let hash = rig.add_original(b"a standalone video");
    rig.state
        .connection()
        .execute(
            "UPDATE blob_state SET forbid_metered=1 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )
        .expect("video transfer policy");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    rig.state
        .connection()
        .execute(
            "UPDATE blob_state SET forbid_metered=1 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )
        .expect("video transfer policy");
    let mut metered = rig.env(T0);
    metered.policy = Policy {
        manual: false,
        link: Link::Metered,
        photos_on_cellular: true,
        asked: false,
    };
    finish(&mut GatewayPass::new(&metered, &store).expect("metered pass"));
    assert!(!rig.state.blob_confirmed(&hash).expect("deferred video"));
    assert_eq!(
        rig.state
            .blob_row(&hash)
            .expect("row")
            .expect("known")
            .wait_reason,
        10
    );
    let wifi = rig.env(T0);
    finish(&mut GatewayPass::new(&wifi, &store).expect("Wi-Fi pass at the same instant"));
    assert!(rig.state.blob_confirmed(&hash).expect("video acknowledged"));
}

#[test]
fn a_file_that_does_not_match_its_name_waits_and_the_others_go() {
    let _serial = pipeline_lock();
    let rig = Rig::new("one-damaged-file");
    let broken = rig.add_original(b"a photo that was damaged on this phone");
    let whole = rig.add_original(b"another photo");
    let file = rig
        .vault()
        .blobs()
        .expect("a content store")
        .path_of(&broken.to_hex())
        .expect("reads")
        .expect("a file");
    std::fs::write(file, b"a photo that was changed! on this phone").expect("the file changes");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).expect("a pass"));
    assert!(rig.state.blob_confirmed(&whole).expect("reads"));
    assert!(!rig.state.blob_confirmed(&broken).expect("reads"));
    let counts = rig.state.blob_status().expect("status").without_absent();
    assert_eq!((counts.tiers[1].held, counts.tiers[1].total), (1, 2));
}

#[test]
fn gc_refreshes_in_flight_names_after_its_walk_even_after_the_young_object_lease() {
    use centraid_media::sealed::{self, PlaintextHash};
    use centraid_vault::backup::{retention, state::PartialIngest};
    let _serial = pipeline_lock();
    let rig = Rig::new("gc-in-flight-old");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).expect("initial records"));
    let head = store.head().expect("head").expect("standing").name;
    let body = vec![0x33; CHUNK_BYTES];
    let hash = PlaintextHash::of(&body);
    let chunk = sealed::seal_blob_chunk(&rig.keys, &body).expect("partial chunk");
    let partial_name = chunk.name;
    let pending =
        sealed::seal_blob_chunk(&rig.keys, b"an uncommitted reused chunk").expect("pending chunk");
    let pending_name = pending.name;
    let paused_body = b"a paused native resource with unknown declared size";
    let paused_hash = PlaintextHash::of(paused_body);
    let paused = sealed::seal_blob_chunk(&rig.keys, paused_body).expect("native pause chunk");
    let paused_name = paused.name;
    let garbage = sealed::seal_blob_chunk(&rig.keys, b"an abandoned old chunk").expect("orphan");
    let garbage_name = garbage.name;
    store
        .bundle(&[
            Outgoing::of(chunk.name, chunk.object),
            Outgoing::of(pending.name, pending.object),
            Outgoing::of(garbage.name, garbage.object),
            Outgoing::of(paused.name, paused.object),
        ])
        .expect("initial upload");
    let later = T0 + 25 * 60 * 60 * 1000;
    store.set_clock_ms(later);
    let env = rig.env(later);
    for _ in 0..1000 {
        let result = retention::collect(&env, &store).expect("GC walk");
        let phase: i64 = rig
            .state
            .connection()
            .query_row("SELECT phase FROM gc_meta WHERE id=1", [], |row| row.get(0))
            .expect("durable walk");
        if phase == 1 {
            break;
        }
        assert!(matches!(result, retention::Collected::Pending { .. }));
    }
    let mut frontier = centraid_vault::backup::content::frontier::Frontier::new();
    frontier.update(&body).expect("resume hash");
    rig.state
        .put_partial_ingest(&PartialIngest {
            source_key: "long-running-source".into(),
            version_token: "same-source".into(),
            declared_size: 2 * CHUNK_BYTES as u64,
            confirmed_chunks: 1,
            chunk_hashes: vec![hash],
            first_64k_hash: Some(*blake3::hash(&body[..64 * 1024]).as_bytes()),
            boundary_64k_hash: Some(*blake3::hash(&body[CHUNK_BYTES - 64 * 1024..]).as_bytes()),
            blake3_frontier: frontier.encode().expect("frontier"),
            updated_at_ms: later as i64,
        })
        .expect("paused partial");
    rig.state
        .note_pending_ingest_name("still-uncommitted", &pending_name, later as i64)
        .expect("in-flight name");
    rig.state
        .put_native_pause(
            "unknown-native-resource",
            "same-version",
            &[paused_hash],
            later as i64,
        )
        .expect("native pause without a normal partial");
    let mut finished = false;
    for _ in 0..1000 {
        match retention::collect(&env, &store).expect("GC page") {
            retention::Collected::Pending { .. } => {}
            retention::Collected::Done { .. } => {
                finished = true;
                break;
            }
            retention::Collected::Doubt(reason) => panic!("GC doubted {reason}"),
        }
    }
    assert!(finished);
    assert_eq!(store.head().expect("head").expect("standing").name, head);
    assert!(
        store
            .exists(&[partial_name, pending_name, paused_name])
            .expect("in-flight holdings")
            .is_empty()
    );
    assert_eq!(
        store.exists(&[garbage_name]).expect("orphan holding"),
        vec![garbage_name]
    );
}

#[test]
fn a_modified_cached_root_is_refused_before_it_can_become_a_new_head() {
    use centraid_vault::backup::tree::Node;
    let _serial = pipeline_lock();
    let rig = Rig::new("corrupt-root-cache");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    let captured = rig.snapshot(T0);
    let plaintext = rig
        .state
        .get_node(&captured.root.name)
        .expect("cached root")
        .expect("root exists");
    let Node::Root(mut root) = Node::decode(&plaintext).expect("root shape") else {
        panic!("root node")
    };
    root.taken_at_ms += 1;
    rig.state
        .connection()
        .execute(
            "UPDATE node SET plaintext=?2 WHERE name=?1",
            rusqlite::params![
                captured.root.name.as_bytes().as_slice(),
                Node::Root(root).encode()
            ],
        )
        .expect("corrupt private cache");
    let env = rig.env(T0 + 1);
    assert!(env.newest().is_err());
    assert!(GatewayPass::new(&env, &store).is_err());
    assert!(store.head().expect("gateway head").is_none());
}

#[test]
fn the_largest_manifest_metadata_leaves_room_for_native_bytes_and_records() {
    use centraid_media::sealed::MAX_MANIFEST_CHUNKS;
    let _serial = pipeline_lock();
    let rig = Rig::new("largest-manifest-metadata");
    let hash =
        rig.add_original(b"a deliberately changed source is not confirmed by this partial pass");
    let size = MAX_MANIFEST_CHUNKS as u64 * CHUNK_BYTES as u64;
    let path = rig
        .vault()
        .blobs()
        .expect("byte store")
        .path_of(&hash.to_hex())
        .expect("source path")
        .expect("file");
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("source")
        .set_len(size)
        .expect("sparse declared-size source");
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE blob SET size=?2 WHERE hash=?1",
                rusqlite::params![hash.as_bytes().as_slice(), size as i64],
            )?;
            Ok(())
        })
        .expect("declared size");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let native_memory = MemoryBudget::acquire(CHUNK_BYTES).expect("native producer reservation");
    let native_bytes = vec![0x91; CHUNK_BYTES];
    let env = rig.env(T0);
    let media_bundles = Cell::new(0);
    let watched = Watching {
        catalog: None,
        inner: &store,
        bundle: Box::new(|parts| {
            media_bundles.set(media_bundles.get() + 1);
            assert_eq!(
                parts.len(),
                1,
                "large metadata constrains a bundle to one chunk"
            );
            assert_eq!(
                env.source_reads(),
                1,
                "the next chunk waits until the durable hash checkpoint"
            );
            assert_eq!(native_bytes.len(), CHUNK_BYTES);
            backup_support::common::insert_note(rig.vault(), &"n".repeat(64 * 1024))
                .expect("urgent records");
            let before = store.counts().bundles;
            rig.snapshot_to(&store, Options::at(T0 + 1));
            assert_eq!(
                store.counts().bundles - before,
                1,
                "records retain their own working space"
            );
            assert!(MemoryBudget::peak_bytes().expect("memory count") <= RUST_PIPELINE_BYTES);
        }),
        head: Box::new(|_| {}),
    };
    let mut pass = GatewayPass::new(&env, &watched).expect("engine");
    for _ in 0..64 {
        assert!(matches!(
            pass.step().expect("bounded step"),
            Step::Worked | Step::Restarted
        ));
        if media_bundles.get() != 0 {
            break;
        }
    }
    assert_eq!(media_bundles.get(), 1);
    let partial = rig
        .state
        .partial_ingest(&format!("store:{hash}"))
        .expect("durable checkpoint")
        .expect("partial");
    assert_eq!(partial.confirmed_chunks, 1);
    assert_eq!(partial.chunk_hashes.len(), 1);
    assert!(
        !rig.state
            .blob_confirmed(&hash)
            .expect("not a completed source")
    );
    drop(pass);
    drop(watched);
    drop(native_bytes);
    drop(native_memory);
}

#[test]
fn gc_does_not_use_a_local_roster_when_the_kept_manifest_is_missing() {
    use centraid_media::sealed::{self, BlobManifest, PlaintextHash};
    use centraid_vault::backup::retention::{self, Collected};
    let _serial = pipeline_lock();
    let rig = Rig::new("gc-unauthenticated-roster");
    let body = bytes(2, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).expect("standing backup"));
    let manifest_name = sealed::manifest_name(&rig.keys, &hash);
    assert!(store.lose_bytes(&manifest_name));
    let wrong = PlaintextHash::of(b"a damaged private cache cannot decide what is retained");
    rig.state
        .put_blob_manifest(&BlobManifest {
            blob_hash: hash,
            total_size: body.len() as u64,
            chunk_hashes: vec![wrong; 3],
        })
        .expect("a structurally valid but unauthenticated roster");
    let orphan = sealed::seal_blob_chunk(&rig.keys, b"an old unreferenced object").expect("orphan");
    let orphan_name = orphan.name;
    store
        .bundle(&[Outgoing::of(orphan.name, orphan.object)])
        .expect("old orphan");
    let before = store.counts().deletes;
    let later = T0 + 25 * 60 * 60 * 1000;
    store.set_clock_ms(later);
    let env = rig.env(later);
    let mut doubt = false;
    for _ in 0..1000 {
        match retention::collect(&env, &store).expect("collection step") {
            Collected::Pending { .. } => {}
            Collected::Doubt(reason) => {
                assert!(reason.contains("manifest"));
                doubt = true;
                break;
            }
            Collected::Done { .. } => panic!("collection trusted an unauthenticated cached roster"),
        }
    }
    assert!(doubt);
    assert_eq!(
        store.counts().deletes,
        before,
        "collection stops before any delete page"
    );
    assert!(
        store
            .exists(&[orphan_name])
            .expect("orphan retained on doubt")
            .is_empty()
    );
    let good = BlobManifest {
        blob_hash: hash,
        total_size: body.len() as u64,
        chunk_hashes: body.chunks(CHUNK_BYTES).map(PlaintextHash::of).collect(),
    };
    store
        .check_name(&manifest_name)
        .expect("observe physical loss before repair");
    let object = sealed::seal_blob_manifest(&rig.keys, &good).expect("authenticated repair");
    store
        .bundle(&[Outgoing::of(object.name, object.object)])
        .expect("repair manifest");
    let mut completed = false;
    for _ in 0..1000 {
        match retention::collect(&env, &store).expect("resumed collection") {
            Collected::Pending { .. } => {}
            Collected::Doubt(reason) => panic!("repaired manifest still refused: {reason}"),
            Collected::Done { .. } => {
                completed = true;
                break;
            }
        }
    }
    assert!(completed);
    assert_eq!(
        store.exists(&[orphan_name]).expect("collected orphan"),
        vec![orphan_name]
    );
}

#[test]
fn a_priority_boundary_yields_without_partially_reserving_contended_memory() {
    use centraid_vault::backup::engine::sync_priority_blobs;
    let _serial = pipeline_lock();
    let rig = Rig::new("priority-reservation-yield");
    let body = bytes(2, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let env = rig.env(T0);
    let stage_memory = MemoryBudget::acquire(CHUNK_BYTES).expect("retained Stage metadata");
    let stage_metadata = vec![0x51; CHUNK_BYTES];
    let paused_memory = MemoryBudget::acquire(CHUNK_BYTES).expect("another pass metadata");
    let paused_metadata = vec![0x62; CHUNK_BYTES];
    let before = store.counts();
    let deferred = sync_priority_blobs(&env, &store).expect("a contended boundary yields");
    assert_eq!(deferred.bundles, 0);
    assert_eq!(store.counts(), before, "yielding does no gateway work");
    assert_eq!(env.source_reads(), 0);
    assert_eq!(
        stage_metadata.len() + paused_metadata.len(),
        2 * CHUNK_BYTES
    );
    drop(paused_metadata);
    drop(paused_memory);
    let sent = Cell::new(0);
    let watched = Watching {
        catalog: None,
        inner: &store,
        bundle: Box::new(|parts| {
            sent.set(sent.get() + 1);
            assert_eq!(
                parts.len(),
                if sent.get() == 1 { 2 } else { 1 },
                "large Tier1 documents and one already-read chunk remain eligible"
            );
        }),
        head: Box::new(|_| {}),
    };
    let moved = sync_priority_blobs(&env, &watched)
        .expect("one priority bundle fits beside Stage metadata");
    assert!(
        (1..=2).contains(&moved.bundles),
        "at most one prefetched chunk follows the original bundle"
    );
    assert_eq!(sent.get(), moved.bundles);
    assert!(
        !rig.state
            .blob_confirmed(&hash)
            .expect("the manifest is not yet acknowledged")
    );
    drop(watched);
    drop(stage_metadata);
    drop(stage_memory);
    assert!(
        MemoryBudget::try_acquire(RUST_PIPELINE_BYTES)
            .expect("reservation was fully released")
            .is_some()
    );
}

#[test]
fn bounded_passes_drain_prefetch_and_continue_without_any_duplicate_source_reads() {
    let _serial = pipeline_lock();
    let rig = Rig::new("bounded-pass-continuation");
    let body = bytes(8, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let mut read_bytes = 0;
    let mut read_calls = 0;
    let mut completed = false;
    for _ in 0..16 {
        let env = rig.env(T0);
        let mut pass = GatewayPass::new(&env, &store).expect("bounded engine");
        for _ in 0..64 {
            let before = pass.stats.bundles;
            match pass.step().expect("bounded source step") {
                Step::Worked | Step::Restarted => {}
                Step::Done => break,
                Step::Stopped(stop) => panic!("stopped {stop:?}"),
            }
            if pass.past_records() && pass.stats.bundles > before {
                let sent = pass.stats.bundles;
                pass.yield_after_bundle().expect("drain already-read chunk");
                assert!(
                    pass.stats.bundles <= sent + 1,
                    "yield drains at most one existing chunk"
                );
                assert!(pass.stop_reason().is_none());
                break;
            }
        }
        drop(pass);
        read_bytes += env.source_bytes();
        read_calls += env.source_reads();
        if rig.state.blob_confirmed(&hash).expect("file status") {
            completed = true;
            break;
        }
    }
    assert!(completed);
    assert_eq!(
        read_bytes,
        body.len() as u64,
        "all physical reads, including producer prefetch and any proofs, are counted"
    );
    assert_eq!(
        read_calls, 9,
        "each source chunk is read exactly once across pass boundaries"
    );
}

#[test]
fn reused_old_chunks_stay_pending_until_their_new_blob_is_in_an_acknowledged_root() {
    use centraid_media::sealed;
    use centraid_vault::backup::retention::{self, Collected};
    let _serial = pipeline_lock();
    let rig = Rig::new("old-reused-chunk-before-records");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).expect("old empty checkpoint"));
    let old_head = store.head().expect("head").expect("standing").name;
    let body = b"a reused old content address needs a new records acknowledgement";
    let chunk = sealed::seal_blob_chunk(&rig.keys, body).expect("old held chunk");
    let name = chunk.name;
    let orphan =
        sealed::seal_blob_chunk(&rig.keys, b"an actual unreferenced old object").expect("orphan");
    let orphan_name = orphan.name;
    store
        .bundle(&[
            Outgoing::of(name, chunk.object),
            Outgoing::of(orphan.name, orphan.object),
        ])
        .expect("old receipt times");
    let later = T0 + 25 * 60 * 60 * 1000;
    store.set_clock_ms(later);
    let hash = rig.add_original(body);
    finish(
        &mut GatewayPass::new(&rig.env(later), &store)
            .expect("media work before coalesced records"),
    );
    assert_eq!(
        store.head().expect("head").expect("standing").name,
        old_head,
        "media does not republish records"
    );
    let count: i64 = rig
        .state
        .connection()
        .query_row(
            "SELECT count(*) FROM ingest_pending_name WHERE source_key=?1",
            [format!("store:{hash}")],
            |row| row.get(0),
        )
        .expect("pending name");
    assert_eq!(
        count, 1,
        "an old healthy Exists result is protected before the new Root ACK"
    );
    let env = rig.env(later);
    let mut done = false;
    for _ in 0..1000 {
        match retention::collect(&env, &store).expect("old-head collection") {
            Collected::Pending { .. } => {}
            Collected::Done { .. } => {
                done = true;
                break;
            }
            Collected::Doubt(reason) => panic!("collection refused {reason}"),
        }
    }
    assert!(done);
    assert!(
        store
            .exists(&[name])
            .expect("pending object held")
            .is_empty()
    );
    assert_eq!(
        store
            .exists(&[orphan_name])
            .expect("unrelated orphan collected"),
        vec![orphan_name]
    );
    rig.snapshot(later + 1);
    finish(
        &mut GatewayPass::new(&rig.env(later + 1), &store).expect("new records acknowledgement"),
    );
    let count: i64 = rig
        .state
        .connection()
        .query_row(
            "SELECT count(*) FROM ingest_pending_name WHERE source_key=?1",
            [format!("store:{hash}")],
            |row| row.get(0),
        )
        .expect("pending cleanup");
    assert_eq!(count, 0, "the acknowledged Root now owns retention");
    assert!(
        store
            .exists(&[name])
            .expect("new root object held")
            .is_empty()
    );
}

#[test]
fn a_restart_during_the_manifest_ack_cannot_confirm_a_rolled_back_prefix() {
    use centraid_media::sealed::{self, Class};
    use centraid_vault::backup::store::Checkpoint;
    use std::cell::RefCell;
    let _serial = pipeline_lock();
    let rig = Rig::new("restart-during-final-ack");
    let body = bytes(4, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let checkpoint: RefCell<Option<Checkpoint>> = RefCell::new(None);
    let restarted = Cell::new(false);
    let manifest = sealed::manifest_name(&rig.keys, &hash);
    let watched = Watching {
        catalog: None,
        inner: &store,
        bundle: Box::new(|parts| {
            if !restarted.get() && parts.iter().any(|part| part.name == manifest) {
                store.roll_back(
                    checkpoint
                        .borrow()
                        .as_ref()
                        .expect("checkpoint before media"),
                );
                restarted.set(true);
            }
        }),
        head: Box::new(|_| {}),
    };
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &watched).expect("engine");
    while !pass.past_records() {
        assert!(matches!(
            pass.step().expect("record checkpoint"),
            Step::Worked | Step::Restarted
        ));
    }
    *checkpoint.borrow_mut() = Some(store.checkpoint());
    for _ in 0..64 {
        assert!(matches!(
            pass.step().expect("media step"),
            Step::Worked | Step::Restarted
        ));
        if restarted.get() {
            break;
        }
    }
    assert!(restarted.get());
    assert!(
        !rig.state
            .blob_confirmed(&hash)
            .expect("confirmation withdrawn"),
        "a manifest ACK on the new runtime cannot vouch for chunks lost with the old one"
    );
    assert_eq!(
        pass.next_class(),
        Some(Class::Records),
        "the changed runtime revalidates its records before more media"
    );
    finish(&mut pass);
    assert!(rig.state.blob_confirmed(&hash).expect("repaired full copy"));
    let object = store.get_owned(&manifest).expect("manifest held");
    let manifest = sealed::open_blob_manifest_owned(&rig.keys, &hash, body.len() as u64, object)
        .expect("authenticated manifest");
    for hash in manifest.chunk_hashes {
        let object = store
            .get_owned(&sealed::chunk_name(&rig.keys, &hash))
            .expect("every repaired chunk");
        sealed::open_blob_chunk_owned(&rig.keys, &hash, object).expect("every chunk authenticates");
    }
}

#[test]
fn a_completed_gc_cycle_revisits_young_orphans_when_the_head_has_not_changed() {
    use centraid_media::sealed;
    use centraid_vault::backup::retention::{self, Collected};
    let _serial = pipeline_lock();
    let rig = Rig::new("gc-young-orphan-same-head");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).expect("standing checkpoint"));
    let head = store.head().expect("head").expect("standing");
    let orphan =
        sealed::seal_blob_chunk(&rig.keys, b"a young unreferenced upload").expect("orphan");
    let name = orphan.name;
    store
        .bundle(&[Outgoing::of(name, orphan.object)])
        .expect("young receipt");
    for now in [T0 + 60 * 60 * 1000, T0 + 25 * 60 * 60 * 1000] {
        store.set_clock_ms(now);
        let env = rig.env(now);
        let mut done = false;
        for _ in 0..1000 {
            match retention::collect(&env, &store).expect("bounded collection cycle") {
                Collected::Pending { .. } => {}
                Collected::Done { .. } => {
                    done = true;
                    break;
                }
                Collected::Doubt(reason) => panic!("collection refused {reason}"),
            }
        }
        assert!(done);
        let missing = store.exists(&[name]).expect("orphan state");
        if now < T0 + 24 * 60 * 60 * 1000 {
            assert!(missing.is_empty(), "first cycle preserves the24h lease");
        } else {
            assert_eq!(
                missing,
                vec![name],
                "a later cycle re-lists the same head after the lease expires"
            );
        }
        assert_eq!(
            store.head().expect("head"),
            Some(head),
            "collection never manufactures a new records checkpoint"
        );
    }
}

#[test]
fn review_purged_partial() {
    use centraid_media::sealed::{PlaintextHash, chunk_name};
    use centraid_vault::backup::retention::{self, Collected};
    let _serial = pipeline_lock();
    let rig = Rig::new("purge interrupted file");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).unwrap());
    let body = bytes(4, 17);
    let name = chunk_name(&rig.keys, &PlaintextHash::of(&body[..CHUNK_BYTES]));
    let hash = rig.add_original(&body);
    {
        let env = rig.env(T0 + 1);
        let mut pass = GatewayPass::new(&env, &store).unwrap();
        for _ in 0..100 {
            pass.step().unwrap();
            if store.exists(&[name]).unwrap().is_empty() {
                break;
            }
        }
        assert!(store.exists(&[name]).unwrap().is_empty());
        assert!(!rig.state.blob_confirmed(&hash).unwrap());
    }
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "DELETE FROM blob WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(rig.state.blob_row(&hash).unwrap().is_none());
    rig.snapshot(T0 + 2);
    finish(&mut GatewayPass::new(&rig.env(T0 + 2), &store).unwrap());
    let later = T0 + 90 * 86400000;
    store.set_clock_ms(later);
    for _ in 0..100 {
        match retention::collect(&rig.env(later), &store).unwrap() {
            Collected::Pending { .. } => (),
            Collected::Doubt(reason) => panic!("{reason}"),
            Collected::Done { .. } => {
                assert_eq!(
                    store.exists(&[name]).unwrap(),
                    vec![name],
                    "purged chunk is still live after 90 days"
                );
                return;
            }
        }
    }
    panic!("did not finish GC")
}

#[test]
fn review_kept_chunks_survive_missing_manifest() {
    use centraid_media::sealed::{self, BlobManifest, PlaintextHash};
    use centraid_vault::backup::retention::{self, Collected};
    let _serial = pipeline_lock();
    let rig = Rig::new("kept chunks");
    let body = bytes(2, 17);
    let hash = rig.add_original(&body);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).unwrap());
    let real: Vec<_> = body
        .chunks(CHUNK_BYTES)
        .map(|part| sealed::chunk_name(&rig.keys, &PlaintextHash::of(part)))
        .collect();
    assert!(store.exists(&real).unwrap().is_empty());
    assert!(store.lose_bytes(&sealed::manifest_name(&rig.keys, &hash)));
    rig.state
        .put_blob_manifest(&BlobManifest {
            blob_hash: hash,
            total_size: body.len() as u64,
            chunk_hashes: vec![PlaintextHash::of(b"incorrect cached entry"); real.len()],
        })
        .unwrap();
    let later = T0 + 25 * 60 * 60 * 1000;
    store.set_clock_ms(later);
    for _ in 0..1000 {
        match retention::collect(&rig.env(later), &store).unwrap() {
            Collected::Pending { .. } => continue,
            Collected::Done { .. } | Collected::Doubt(_) => {
                let missing = store.exists(&real).unwrap();
                assert!(
                    missing.is_empty(),
                    "{} of {} retained chunks are no longer live",
                    missing.len(),
                    real.len()
                );
                return;
            }
        }
    }
    panic!("collection never completed or stopped")
}

#[test]
fn an_invalid_final_wal_harvest_invalidates_the_incremental_baseline() {
    use centraid_vault::backup::{snapshot, tree, wal};
    use std::io::{Read, Seek, SeekFrom, Write};
    let _serial = pipeline_lock();
    let rig = Rig::new("invalid final wal");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    rig.snapshot(T0);
    rig.grow(2, "before");
    let changed = Cell::new(false);
    let watched = Watching {
        catalog: None,
        inner: &store,
        bundle: Box::new(|parts| {
            if changed.get() {
                return;
            }
            let is_root = parts.iter().any(|part| {
                centraid_media::sealed::open_records_named_owned(
                    &rig.keys,
                    &part.name,
                    part.bytes.to_vec(),
                    tree::MAX_NODE_PLAINTEXT_BYTES,
                )
                .ok()
                .and_then(|plain| tree::Node::decode(&plain).ok())
                .is_some_and(|node| matches!(node, tree::Node::Root(_)))
            });
            if !is_root {
                return;
            }
            changed.set(true);
            rig.grow(1, "concurrent");
            let tail = wal::frames_after(rig.vault().path(), None).unwrap();
            assert!(!tail.invalid_tail);
            assert!(tail.consumed_frames > 0);
            let page_size = rig
                .vault()
                .read(|c| Ok(c.pragma_query_value(None, "page_size", |r| r.get::<_, u32>(0))?))
                .unwrap();
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(wal::wal_path(rig.vault().path()))
                .unwrap();
            let offset = 32 + (tail.consumed_frames - 1) * (24 + u64::from(page_size)) + 16;
            file.seek(SeekFrom::Start(offset)).unwrap();
            let mut byte = [0];
            file.read_exact(&mut byte).unwrap();
            byte[0] ^= 1;
            file.seek(SeekFrom::Start(offset)).unwrap();
            file.write_all(&byte).unwrap();
            file.sync_all().unwrap();
            assert!(
                wal::frames_after(rig.vault().path(), None)
                    .unwrap()
                    .invalid_tail
            );
        }),
        head: Box::new(|_| {}),
    };
    snapshot::take_streaming(
        rig.vault(),
        &rig.keys,
        &rig.state,
        &watched,
        Options::at(T0 + 1),
    )
    .unwrap();
    assert!(changed.get());
    assert!(rig.state.disk_mark().unwrap().is_none());
    assert!(rig.state.wal_position().unwrap().is_none());
    let next = rig.snapshot(T0 + 2);
    assert!(next.full);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("restored.db");
    centraid_vault::backup::restore::Restore::open(&rig.keys, &[&store], &next.root.name)
        .unwrap()
        .records(&path)
        .unwrap();
    assert_eq!(
        centraid_vault::backup::drill::dump(&centraid_vault::Vault::open(path).unwrap()).unwrap(),
        centraid_vault::backup::drill::dump(rig.vault()).unwrap(),
    );
}

#[test]
fn collection_preserves_pending_file_chunks_without_reporting_damage() {
    use centraid_vault::backup::retention::{self, Collected};
    let _serial = pipeline_lock();
    let rig = Rig::new("pending original collection");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.add_original(&bytes(3, 17));
    rig.snapshot(T0);
    {
        let mut env = rig.env(T0);
        env.policy.manual = true;
        finish(&mut GatewayPass::new(&env, &store).unwrap());
    }
    let later = T0 + 25 * 60 * 60 * 1000;
    store.set_clock_ms(later);
    for _ in 0..1000 {
        match retention::collect(&rig.env(later), &store).unwrap() {
            Collected::Pending { .. } => (),
            Collected::Doubt(why) => panic!("{why}"),
            Collected::Done { .. } => return,
        }
    }
    panic!("pending content blocked collection")
}

#[test]
fn verified_native_manifest_protects_excluded_bytes_without_opening_a_provider() {
    use centraid_media::sealed::{BlobManifest, PlaintextHash};
    use centraid_vault::backup::{
        engine::{Env, Policy},
        retention::{self, Collected},
    };
    let _serial = pipeline_lock();
    let rig = Rig::new("excluded native collection");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    let body = bytes(2, 17);
    let hash = rig.add_original(&body);
    rig.snapshot(T0);
    {
        let mut env = rig.env(T0);
        env.policy.manual = true;
        finish(&mut GatewayPass::new(&env, &store).unwrap());
    }
    rig.state
        .put_verified_blob_manifest(
            &rig.keys,
            &BlobManifest {
                blob_hash: hash,
                total_size: body.len() as u64,
                chunk_hashes: body.chunks(CHUNK_BYTES).map(PlaintextHash::of).collect(),
            },
        )
        .unwrap();
    rig.state
        .connection()
        .execute(
            "UPDATE blob_state SET source_kind=1,must_backup=0 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )
        .unwrap();
    let later = T0 + 25 * 60 * 60 * 1000;
    store.set_clock_ms(later);
    let env = Env::from_sources(
        rig.vault().path(),
        None,
        &rig.keys,
        &rig.state,
        Policy::WIFI,
        later,
    );
    for _ in 0..1000 {
        match retention::collect(&env, &store).unwrap() {
            Collected::Pending { .. } => (),
            Collected::Doubt(why) => panic!("{why}"),
            Collected::Done { .. } => {
                assert_eq!(env.source_reads(), 0);
                return;
            }
        }
    }
    panic!("excluded native content blocked collection")
}

#[test]
fn clean_restarts_preserve_receipts_but_same_head_rollbacks_withdraw_them() {
    use centraid_media::sealed::{self, PlaintextHash};
    let _serial = pipeline_lock();
    let rig = Rig::new("catalog continuity");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    let bytes = bytes(0, 12000);
    let hash = rig.add_original(&bytes);
    rig.snapshot(T0);
    {
        let mut env = rig.env(T0);
        env.policy.manual = true;
        finish(&mut GatewayPass::new(&env, &store).unwrap());
    }
    let before_media = store.checkpoint();
    let head = store.head().unwrap();
    finish(&mut GatewayPass::new(&rig.env(T0), &store).unwrap());
    assert!(rig.state.blob_confirmed(&hash).unwrap());
    let clean = store.checkpoint();
    store.roll_back(&clean);
    assert!(
        !rig.state
            .observe_gateway_store(&store, &store.incarnation().unwrap())
            .unwrap()
    );
    let exists = store.counts().exists;
    finish(&mut GatewayPass::new(&rig.env(T0), &store).unwrap());
    assert_eq!(store.counts().exists, exists);
    assert!(rig.state.blob_confirmed(&hash).unwrap());
    store.roll_back(&before_media);
    assert_eq!(store.head().unwrap(), head);
    assert!(
        rig.state
            .observe_gateway_store(&store, &store.incarnation().unwrap())
            .unwrap()
    );
    assert!(!rig.state.blob_confirmed(&hash).unwrap());
    assert!(
        rig.state
            .gateway(store.gateway_id())
            .unwrap()
            .unwrap()
            .conf
            .is_none()
    );
    assert_eq!(
        store
            .exists(&[sealed::chunk_name(&rig.keys, &PlaintextHash::of(&bytes))])
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn equal_catalog_sequences_from_different_histories_do_not_preserve_receipts() {
    use centraid_media::sealed;
    let _serial = pipeline_lock();
    let rig = Rig::new("divergent catalog");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).unwrap());
    let before = store.checkpoint();
    let first = sealed::seal_blob_chunk(&rig.keys, b"first branch").unwrap();
    store
        .bundle(&[Outgoing::of(first.name, first.object)])
        .unwrap();
    let observed = store.catalog(None).unwrap().unwrap().version;
    store.roll_back(&before);
    let other = sealed::seal_blob_chunk(&rig.keys, b"other branch").unwrap();
    store
        .bundle(&[Outgoing::of(other.name, other.object)])
        .unwrap();
    let current = store.catalog(Some(observed)).unwrap().unwrap();
    assert_eq!(current.version.sequence, observed.sequence);
    assert_ne!(current.version.hash, observed.hash);
    assert!(!current.agrees);
}

#[test]
fn an_old_catalog_reply_cannot_replace_a_newer_phone_observation() {
    use centraid_media::sealed;
    let _serial = pipeline_lock();
    let rig = Rig::new("concurrent catalog observations");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    let hash = rig.add_original(&bytes(0, 12000));
    rig.snapshot(T0);
    finish(&mut GatewayPass::new(&rig.env(T0), &store).unwrap());
    let before = store.checkpoint();
    let asked = Cell::new(0_u32);
    let others = Cell::new(1_u32);
    let watched = Watching {
        inner: &store,
        bundle: Box::new(|_| {}),
        head: Box::new(|_| {}),
        catalog: Some(Box::new(|| {
            asked.set(asked.get() + 1);
            if asked.get() > others.get() {
                return;
            }
            let next =
                sealed::seal_blob_chunk(&rig.keys, format!("mutation {}", asked.get()).as_bytes())
                    .unwrap();
            store
                .bundle(&[Outgoing::of(next.name, next.object)])
                .unwrap();
            let state = centraid_vault::backup::state::DeviceState::open(rig.state.path()).unwrap();
            state
                .observe_gateway_store(&store, &store.incarnation().unwrap())
                .unwrap();
        })),
    };
    assert!(
        !rig.state
            .observe_gateway_store(&watched, &store.incarnation().unwrap())
            .unwrap()
    );
    assert_eq!(asked.get(), 2, "the old reply is dropped and asked again");
    assert!(rig.state.blob_confirmed(&hash).unwrap());
    others.set(u32::MAX);
    assert!(
        rig.state
            .observe_gateway_store(&watched, &store.incarnation().unwrap())
            .is_err()
    );
    store.roll_back(&before);
    assert!(
        rig.state
            .observe_gateway_store(&store, &store.incarnation().unwrap())
            .unwrap()
    );
    assert!(!rig.state.blob_confirmed(&hash).unwrap());
}
