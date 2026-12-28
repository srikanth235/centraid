use centraid_media::sealed::{BlobManifest, CHUNK_BYTES, Name, PlaintextHash};
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::content::{
    MEMORY_LIMIT_BYTES, MemoryBudget, RUST_PIPELINE_BYTES, SEAL_RESERVATION_BYTES,
};
use centraid_vault::backup::state::{
    Device, DeviceState, DiscoveryCandidate, Gateway, GatewayNotesRecord, LocalBytes, LocalSource,
    PartialIngest, STATE_APPLICATION_ID, WalPosition,
};
use rusqlite::Connection;

const GATEWAY: &str = "0123456789abcdef0123456789abcdef";

fn name(seed: u8) -> Name {
    Name::from_hex(&format!("{seed:02x}").repeat(32)).expect("a name")
}

fn paired(id: &str, epoch: u64) -> Gateway {
    Gateway::paired(
        id.to_owned(),
        vec!["192.168.1.5:7443".to_owned()],
        Some("https://relay.example.com".to_owned()),
        false,
        "the desk".to_owned(),
        epoch,
        100,
    )
}

/// A temp directory that also holds the shared side of the phone-wide memory gate, so a test
/// that asserts on the whole budget never runs beside one that spends it.
struct Held {
    dir: tempfile::TempDir,
    _pool: Option<std::sync::RwLockReadGuard<'static, ()>>,
}

impl std::ops::Deref for Held {
    type Target = tempfile::TempDir;
    fn deref(&self) -> &tempfile::TempDir {
        &self.dir
    }
}

fn open() -> (Held, DeviceState) {
    let pool = crate::common::backup_memory_shared();
    let dir = tempfile::tempdir().expect("a temp dir");
    let state = DeviceState::open(dir.path().join("v.state.db")).expect("opens");
    (Held { dir, _pool: pool }, state)
}

fn refused(connection: &Connection, sql: &str, params: impl rusqlite::Params) -> bool {
    connection.execute(sql, params).is_err_and(|error| {
        error.to_string().contains("CHECK") || error.to_string().contains("constraint")
    })
}

fn memory_test_lock() -> crate::common::MemoryLockGuard {
    crate::common::backup_memory_exclusive()
}

#[test]
fn cbs3_has_one_founding_rung_and_no_disk_spool_or_upload_ref_tables() {
    let (_dir, state) = open();
    let connection = state.connection();
    let tables: std::collections::BTreeSet<String> = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type='table'")
        .expect("prepares")
        .query_map([], |row| row.get(0))
        .expect("lists")
        .collect::<rusqlite::Result<_>>()
        .expect("rows");
    for required in [
        "sync_meta",
        "gateway",
        "blob_state",
        "blob_owner",
        "blob_manifest_cache",
        "partial_ingest",
        "discovery_candidate",
        "dirty_range",
        "snapshot_range",
        "snapshot_dirty",
        "native_pause",
        "pinned_checkpoint",
    ] {
        assert!(tables.contains(required), "missing {required}");
    }
    for obsolete in [
        "staged",
        "blob_chunk",
        "media_receipt",
        "record_attempt",
        "device",
    ] {
        assert!(!tables.contains(obsolete), "obsolete {obsolete}");
    }
    let id: i64 = connection
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .expect("id");
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version");
    assert_eq!(id, STATE_APPLICATION_ID);
    assert_eq!(id, 0x4342_5333);
    assert_eq!(version, 1);
}

#[test]
fn every_gateway_constraint_is_enforced_with_raw_updates() {
    let (_dir, state) = open();
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let c = state.connection();
    for assignment in [
        "gateway_id=''",
        "epoch=0",
        "relay_url=''",
        "relay_custom=1,relay_url=NULL",
        "reach='asleep'",
        "reach='moved'",
        "moved_epoch=2",
        "conf=zeroblob(32)",
        "sample_counter=-1",
        "generation=-1",
        "acked_writes=-1",
        "scrub_cursor=x'01'",
        "regressed=2",
        "collected_ms=-1",
        "held_count=-1",
        "held_purge_at_ms=-1",
        "damaged_flag=2",
        "sample_checked=-1",
        "manifest_unreadable=2",
        "discovery_slot=1",
        "claim_owed=2",
        "claim_sent=2",
        "writer_token=x'01'",
        "checked_bytes=-1",
        "checked_head=x'01'",
    ] {
        assert!(
            refused(c, &format!("UPDATE gateway SET {assignment}"), []),
            "{assignment}"
        );
    }
    assert!(state.add_gateway(&paired("another", 1)).is_err());
    assert!(refused(
        c,
        "INSERT INTO gateway(gateway_id,addrs,label,epoch,paired_ms) VALUES('raw-second','[]','second',1,1)",
        []
    ));
}

#[test]
fn raw_sync_ledger_constraints_reject_malformed_work() {
    let (_dir, state) = open();
    let c = state.connection();
    for assignment in [
        "applied_vault_writes=-1",
        "db_accumulator=x'01'",
        "saved_disk_mark=x'01'",
        "wal_consumed_frames=-1",
        "newest_root=x'01'",
        "newest_writes=-1",
        "exclude_videos=2",
        "discovery_pending=-1",
    ] {
        assert!(
            refused(c, &format!("UPDATE sync_meta SET {assignment}"), []),
            "{assignment}"
        );
    }
    assert!(refused(c, "INSERT INTO sync_meta(id) VALUES(2)", []));
    c.execute("INSERT INTO blob_state(hash,size,tier,must_backup,forbid_metered,priority_ts_ms) VALUES(zeroblob(32),10,1,1,0,0)",[]).expect("valid blob");
    for assignment in [
        "hash=x'01'",
        "size=-1",
        "tier=3",
        "must_backup=2",
        "forbid_metered=2",
        "gateway_confirmed=2",
        "source_kind=3",
        "wait_reason=-1",
        "retry_after_ms=-1",
        "attempts=-1",
    ] {
        assert!(
            refused(c, &format!("UPDATE blob_state SET {assignment}"), []),
            "{assignment}"
        );
    }
    c.execute("INSERT INTO blob_owner(owner_id,slot,hash,owner_kind,media_type,is_video,is_sealed,priority_ts_ms) VALUES(zeroblob(16),'blob',zeroblob(32),2,'image/jpeg',0,0,0)",[]).expect("valid owner");
    for assignment in [
        "owner_id=x'01'",
        "slot=''",
        "hash=x'01'",
        "owner_kind=8",
        "is_video=2",
        "is_sealed=2",
        "is_sealed=1,is_video=1",
    ] {
        assert!(
            refused(c, &format!("UPDATE blob_owner SET {assignment}"), []),
            "{assignment}"
        );
    }
    for sql in [
        "INSERT INTO node(name,plaintext) VALUES(x'01',x'01')",
        "INSERT INTO node(name,plaintext) VALUES(zeroblob(32),x'')",
        "INSERT INTO dirty_range(range_index,noted_ms) VALUES(-1,0)",
        "INSERT INTO dirty_range(range_index,noted_ms) VALUES(0,-1)",
        "INSERT INTO snapshot_range(range_index,range_ref,range_tag) VALUES(0,zeroblob(70),zeroblob(32))",
        "INSERT INTO snapshot_range(range_index,range_ref,range_tag) VALUES(0,zeroblob(69),x'01')",
        "INSERT INTO blob_manifest_cache(hash,total_size,chunk_hashes) VALUES(zeroblob(32),4194304,zeroblob(64))",
        "INSERT INTO blob_manifest_cache(hash,total_size,chunk_hashes) VALUES(zeroblob(32),4194305,x'01')",
        "INSERT INTO local_bytes(hash,source) VALUES(zeroblob(32),'os')",
        "INSERT INTO local_bytes(hash,source,ref) VALUES(zeroblob(32),'store','x')",
        "INSERT INTO local_bytes(hash,source,edited) VALUES(zeroblob(32),'store',1)",
        "INSERT INTO partial_ingest(source_key,version_token,declared_size,confirmed_chunks,chunk_hashes,blake3_frontier,updated_at_ms) VALUES('too-many','v1',4194304,2,zeroblob(64),x'',0)",
        "INSERT INTO partial_ingest(source_key,version_token,declared_size,confirmed_chunks,chunk_hashes,blake3_frontier,updated_at_ms) VALUES('unhashed','v1',8388608,2,zeroblob(32),x'',0)",
    ] {
        assert!(refused(c, sql, []), "{sql}");
    }
    assert!(
        c.execute(
            "INSERT INTO undone(gateway_id,name,until_ms) VALUES('absent',zeroblob(32),1)",
            []
        )
        .is_err()
    );
}

#[test]
fn what_a_gateway_confirmed_survives_a_reopen_and_a_new_epoch_is_a_new_ask() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("v.state.db");
    {
        let state = DeviceState::open(&path).expect("opens");
        state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
        state
            .confirm_records_writes(GATEWAY, &name(1), 42, 10)
            .expect("records");
        state.set_generation(GATEWAY, 7).expect("generation");
    }
    let state = DeviceState::open(&path).expect("reopens");
    let gateway = state.gateway(GATEWAY).expect("reads").expect("there");
    assert_eq!(gateway.conf, Some((name(1), 10)));
    assert_eq!(gateway.acked_writes, 42);
    assert_eq!(gateway.generation, 7);

    let mut again = paired(GATEWAY, 1);
    again.addrs = vec!["10.0.0.9:7443".to_owned()];
    again.reach_ms = Some(30);
    state.add_gateway(&again).expect("repairs");
    let kept = state.gateway(GATEWAY).expect("reads").expect("there");
    assert_eq!(kept.reach_ms, Some(30), "it answered the pairing");
    assert_eq!(kept.addrs, vec!["10.0.0.9:7443".to_owned()]);
    assert_eq!(kept.conf, Some((name(1), 10)));

    state.add_gateway(&paired(GATEWAY, 2)).expect("a new epoch");
    let moved = state.gateway(GATEWAY).expect("reads").expect("there");
    assert_eq!(
        (moved.conf, moved.acked_writes, moved.generation),
        (None, 0, 0)
    );

    state
        .confirm_records_writes(GATEWAY, &name(2), 43, 20)
        .expect("conf");
    state.withdraw(GATEWAY).expect("withdraws");
    let withdrawn = state.gateway(GATEWAY).expect("reads").expect("there");
    assert!(withdrawn.conf.is_none() && withdrawn.acked_writes == 0);
}

#[test]
fn a_regressed_head_is_kept_until_a_new_head_is_confirmed_there() {
    let (_dir, state) = open();
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let flag = |state: &DeviceState| {
        let raw: i64 = state
            .connection()
            .query_row(
                "SELECT regressed FROM gateway WHERE gateway_id = ?1",
                [GATEWAY],
                |row| row.get(0),
            )
            .expect("the column");
        let read = state.gateway(GATEWAY).expect("reads").expect("there");
        assert_eq!(read.regressed, raw == 1, "the row and the column agree");
        read.regressed
    };
    assert!(!flag(&state), "a pairing has gone backwards from nothing");
    state
        .confirm_records_writes(GATEWAY, &name(1), 42, 10)
        .expect("conf");
    state.set_regressed(GATEWAY, true).expect("flags");
    assert!(flag(&state));
    state.withdraw(GATEWAY).expect("withdraws");
    assert!(flag(&state), "withdrawing is not a new head");
    state.add_gateway(&paired(GATEWAY, 1)).expect("repairs");
    assert!(flag(&state));
    state
        .confirm_records_writes(GATEWAY, &name(2), 43, 20)
        .expect("conf");
    assert!(!flag(&state), "a new confirmed head clears it");
    state.set_regressed(GATEWAY, true).expect("flags");
    state.add_gateway(&paired(GATEWAY, 2)).expect("a new epoch");
    assert!(!flag(&state), "a new epoch forgets it");
}

#[test]
fn reopening_current_state_can_read_during_a_backup_write() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("state.db");
    drop(DeviceState::open(&path).expect("founds"));
    let writer = Connection::open(&path).expect("writer");
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("writer holds the transaction");
    let reader = DeviceState::open(&path).expect("a reader needs no writer lock");
    assert_eq!(reader.node_count().expect("reads"), 0);
}

#[test]
fn unsupported_files_are_refused_without_rewriting_them() {
    for (id, version) in [
        (0, 0),
        (1234, 3),
        (0x4342_5332, 3),
        (STATE_APPLICATION_ID, 2),
        (STATE_APPLICATION_ID, 4),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("state.db");
        let db = Connection::open(&path).expect("opens");
        db.execute_batch("CREATE TABLE sentinel (a); INSERT INTO sentinel VALUES (42)")
            .expect("founds");
        db.pragma_update(None, "application_id", id)
            .expect("file id");
        db.pragma_update(None, "user_version", version)
            .expect("version");
        drop(db);
        let before = std::fs::read(&path).expect("original bytes");
        assert!(matches!(
            DeviceState::open(&path),
            Err(PlaneError::Invariant { .. })
        ));
        assert_eq!(std::fs::read(&path).expect("refused file"), before);
    }
}

#[test]
fn the_node_cache_keeps_and_forgets_by_name() {
    let (_dir, state) = open();
    for seed in 1..=5 {
        state.put_node(&name(seed), &[seed]).expect("puts");
    }
    state.put_node(&name(1), &[1]).expect("idempotent");
    assert_eq!(state.node_count().expect("count"), 5);
    let keep = [name(2), name(4)].into_iter().collect();
    assert_eq!(state.forget_nodes_except(&keep).expect("forgets"), 3);
    assert_eq!(state.node_count().expect("count"), 2);
    assert_eq!(state.get_node(&name(2)).expect("reads"), Some(vec![2]));
    assert_eq!(state.get_node(&name(1)).expect("reads"), None);
}

#[test]
fn the_snapshot_marker_and_undone_names_round_trip() {
    let (_dir, state) = open();
    assert_eq!(state.device().expect("row"), Device::default());
    let device = Device {
        newest: Some((name(9), 55)),
    };
    state.set_device(&device).expect("writes");
    assert_eq!(state.device().expect("row"), device);
    assert!(!state.exclude_videos().expect("default"));
    state.set_exclude_videos(true).expect("sets");
    assert!(state.exclude_videos().expect("true"));
    state.set_exclude_videos(false).expect("clears");
    assert!(!state.exclude_videos().expect("false"));

    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    state
        .undone_add(GATEWAY, &[name(4), name(5)], 1_000)
        .expect("undone");
    assert_eq!(state.undone_names(GATEWAY, 999).expect("names").len(), 2);
    assert!(
        state
            .undone_names(GATEWAY, 1_000)
            .expect("lapsed")
            .is_empty()
    );
}

#[test]
fn local_bytes_keep_the_blobs_doors_contract() {
    let (_dir, state) = open();
    let h = PlaintextHash::of(b"a photo in the library");
    state
        .put_local(&LocalBytes {
            hash: h,
            source: LocalSource::Os,
            os_ref: Some("ph://1".to_owned()),
            edited: true,
        })
        .expect("records");
    assert_eq!(
        state
            .local(&h)
            .expect("reads")
            .expect("there")
            .os_ref
            .as_deref(),
        Some("ph://1")
    );
    assert!(
        state
            .put_local(&LocalBytes {
                hash: h,
                source: LocalSource::Store,
                os_ref: Some("x".to_owned()),
                edited: false,
            })
            .is_err()
    );
    state.forget_local(&h).expect("forgets");
    assert!(state.local(&h).expect("reads").is_none());
}

#[test]
fn the_phone_wide_ram_budget_bounds_overlapped_sealing() {
    let _serial = memory_test_lock();
    assert_eq!(MEMORY_LIMIT_BYTES, 16 * 1024 * 1024);
    assert_eq!(RUST_PIPELINE_BYTES, 13 * 1024 * 1024);
    assert!(MemoryBudget::acquire(MEMORY_LIMIT_BYTES + 1).is_err());
    let mut reservation =
        MemoryBudget::acquire(SEAL_RESERVATION_BYTES).expect("producer reservation");
    assert!(reservation.resize(SEAL_RESERVATION_BYTES + 1).is_err());
    reservation
        .resize(CHUNK_BYTES)
        .expect("queued ciphertext reservation");
    let other = MemoryBudget::acquire(SEAL_RESERVATION_BYTES).expect("overlapped producer");
    assert!(MemoryBudget::peak_bytes().expect("peak") <= MEMORY_LIMIT_BYTES);
    drop(other);
    drop(reservation);
    drop(MemoryBudget::acquire(RUST_PIPELINE_BYTES).expect("all reservations released"));
}

#[test]
fn partial_ingest_survives_restart_and_its_lru_is_bounded() {
    let (dir, state) = open();
    let hash = PlaintextHash::of(b"chunk");
    for index in 0..65 {
        state
            .put_partial_ingest(&PartialIngest {
                source_key: format!("asset-{index:03}"),
                version_token: "generation-7".into(),
                declared_size: CHUNK_BYTES as u64 * 2,
                confirmed_chunks: 1,
                chunk_hashes: vec![hash],
                first_64k_hash: Some([1; 32]),
                boundary_64k_hash: Some([2; 32]),
                blake3_frontier: vec![],
                updated_at_ms: index,
            })
            .expect("records restart progress");
    }
    let count: i64 = state
        .connection()
        .query_row("SELECT count(*) FROM partial_ingest", [], |r| r.get(0))
        .expect("count");
    assert_eq!(count, 64);
    assert!(state.partial_ingest("asset-000").expect("read").is_none());
    drop(state);
    let state = DeviceState::open(dir.path().join("v.state.db")).expect("reopens");
    let partial = state
        .partial_ingest("asset-064")
        .expect("reads")
        .expect("kept");
    assert_eq!(partial.version_token, "generation-7");
    assert_eq!(partial.confirmed_chunks, 1);
    assert_eq!(partial.chunk_hashes, vec![hash]);
    assert_eq!(partial.first_64k_hash, Some([1; 32]));
    assert_eq!(partial.boundary_64k_hash, Some([2; 32]));
    assert!(!dir.path().join("v.staging").exists());
    state
        .remove_partial_ingest("asset-064")
        .expect("forgets completed ingest");
    assert!(state.partial_ingest("asset-064").expect("reads").is_none());
}

#[test]
fn large_manifest_cache_is_keyed_by_whole_hash_and_survives_reopen() {
    let (dir, state) = open();
    let manifest = BlobManifest {
        blob_hash: PlaintextHash::of(b"whole"),
        total_size: CHUNK_BYTES as u64 + 1,
        chunk_hashes: vec![PlaintextHash::of(b"first"), PlaintextHash::of(b"tail")],
    };
    state.put_blob_manifest(&manifest).expect("caches");
    let invalid = BlobManifest {
        total_size: CHUNK_BYTES as u64,
        ..manifest.clone()
    };
    assert!(state.put_blob_manifest(&invalid).is_err());
    assert_eq!(
        state.blob_manifest(&manifest.blob_hash).expect("reads"),
        Some(manifest.clone())
    );
    drop(state);
    let state = DeviceState::open(dir.path().join("v.state.db")).expect("reopens");
    assert_eq!(
        state.blob_manifest(&manifest.blob_hash).expect("reads"),
        Some(manifest)
    );
}

#[test]
fn gateway_relay_fields_round_trip_and_update_on_re_pair() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let db = dir.path().join("v.state.db");
    {
        let state = DeviceState::open(&db).expect("opens");
        state
            .add_gateway(&Gateway::paired(
                GATEWAY.to_owned(),
                vec!["192.168.1.5:7443".to_owned()],
                Some("https://relay.example.com".to_owned()),
                true,
                "home".to_owned(),
                1,
                100,
            ))
            .expect("pairs");
    }
    let state = DeviceState::open(&db).expect("reopens");
    let gw = state.gateway(GATEWAY).expect("reads").expect("present");
    assert_eq!(gw.relay_url.as_deref(), Some("https://relay.example.com"));
    assert!(gw.relay_custom);

    state
        .add_gateway(&Gateway::paired(
            GATEWAY.to_owned(),
            vec!["192.168.1.6:7443".to_owned()],
            None,
            false,
            "home".to_owned(),
            1,
            200,
        ))
        .expect("re-pairs");
    let updated = state.gateway(GATEWAY).expect("reads").expect("present");
    assert_eq!(updated.relay_url, None);
    assert!(!updated.relay_custom);
}

#[test]
fn gateway_notes_and_dirty_ranges_round_trip() {
    let (_dir, state) = open();
    assert!(
        state
            .update_gateway_notes(GATEWAY, |notes| notes.damaged = true)
            .is_err()
    );
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let stored = || {
        state
            .paired_gateway()
            .expect("reads")
            .expect("paired")
            .notes
    };
    assert_eq!(stored(), GatewayNotesRecord::default());
    let notes = GatewayNotesRecord {
        collected_ms: 123_456,
        held_count: 7,
        held_purge_at_ms: Some(999_000),
        refusal_code: Some(42),
        damaged: true,
        sample_checked: 64,
        sample_of: 120,
        manifest_unreadable: true,
        verdict_ms: 456_000,
        verdict_damaged: true,
    };
    state
        .update_gateway_notes(GATEWAY, |current| *current = notes)
        .expect("sets notes");
    assert_eq!(stored(), notes);
    state.add_gateway(&paired(GATEWAY, 1)).expect("re-adds");
    assert_eq!(stored(), notes);

    assert!(state.dirty_ranges().expect("empty").is_empty());
    state.add_dirty_ranges([3_u64, 1], 1_000).expect("adds");
    state.add_dirty_ranges([5_u64, 3], 2_000).expect("adds");
    assert_eq!(
        state.dirty_ranges().expect("ranges"),
        [1_u64, 3, 5].into_iter().collect()
    );
    state.clear_dirty_ranges().expect("clears");
    assert!(state.dirty_ranges().expect("cleared").is_empty());

    state.add_dirty_ranges([2_u64, 4], 5_000).expect("adds");
    state
        .transaction(|state| state.begin_range_capture(false))
        .expect("copies capture stamps");
    let mut consumed = centraid_vault::backup::wal::RangeSet::default();
    state
        .captured_dirty_ranges(&mut consumed)
        .expect("streams captured indices");
    assert_eq!(consumed.iter().collect::<Vec<_>>(), vec![2, 4]);
    let stamps = || -> Vec<(u64, i64)> {
        state
            .connection()
            .prepare("SELECT range_index,noted_ms FROM dirty_range ORDER BY range_index")
            .expect("prepares stamps")
            .query_map([], |row| Ok((row.get::<_, i64>(0)? as u64, row.get(1)?)))
            .expect("reads stamps")
            .collect::<rusqlite::Result<_>>()
            .expect("stamps")
    };
    assert_eq!(stamps(), vec![(2, 5_000), (4, 5_000)]);

    state
        .add_dirty_ranges([4_u64, 6], 5_000)
        .expect("concurrent fold bumps 4 and adds 6");
    assert_eq!(stamps(), vec![(2, 5_000), (4, 5_001), (6, 5_000)]);

    state
        .transaction(|state| state.clear_captured_dirty_ranges())
        .expect("clears matching");
    assert_eq!(stamps(), vec![(4, 5_001), (6, 5_000)]);
    let mut cleared = centraid_vault::backup::wal::RangeSet::default();
    state
        .captured_dirty_ranges(&mut cleared)
        .expect("capture stamps cleared");
    assert_eq!(cleared.iter().count(), 0);
}

fn insert_blob(state: &DeviceState, hash: &PlaintextHash, size: u64, tier: u8, at: i64) {
    state.connection().execute(
        "INSERT INTO blob_state(hash,size,tier,must_backup,forbid_metered,priority_ts_ms) VALUES(?1,?2,?3,1,0,?4)",
        rusqlite::params![hash.as_bytes().as_slice(),size as i64,tier,at],
    ).expect("inserts blob");
}

#[test]
fn item_recoverability_requires_its_latest_records_and_every_required_blob() {
    let (_dir, state) = open();
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let owner = [7; 16];
    let still = PlaintextHash::of(b"still");
    let motion = PlaintextHash::of(b"motion");
    for (slot, hash) in [("blob", still), ("motion", motion)] {
        state.connection().execute("INSERT INTO blob_owner(owner_id,slot,hash,owner_kind,media_type,is_video,is_sealed,priority_ts_ms) VALUES(?1,?2,?3,2,'image/live-photo',0,0,100)",rusqlite::params![owner.as_slice(),slot,hash.as_bytes().as_slice()]).expect("records paired owner");
    }
    state
        .connection()
        .execute(
            "INSERT INTO entity_backup_edit(owner_id,writes) VALUES(?1,12)",
            [owner.as_slice()],
        )
        .expect("latest edit");
    state
        .confirm_records_writes(GATEWAY, &name(1), 12, 100)
        .expect("records acknowledged");
    assert!(
        !state
            .entity_complete(&owner)
            .expect("missing ledger entries")
    );
    insert_blob(&state, &still, 5, 2, 100);
    insert_blob(&state, &motion, 6, 2, 100);
    state.mark_blob_confirmed(&still, true).expect("still held");
    assert!(!state.entity_complete(&owner).expect("motion missing"));
    state
        .mark_blob_confirmed(&motion, true)
        .expect("motion held");
    assert!(state.entity_complete(&owner).expect("both parts held"));
    state
        .connection()
        .execute(
            "UPDATE entity_backup_edit SET writes=13 WHERE owner_id=?1",
            [owner.as_slice()],
        )
        .expect("a newer caption edit");
    assert!(
        !state
            .entity_complete(&owner)
            .expect("local records pending")
    );
    state
        .confirm_records_writes(GATEWAY, &name(2), 13, 110)
        .expect("new edit acknowledged");
    assert!(state.entity_complete(&owner).expect("records current"));
    state
        .connection()
        .execute(
            "UPDATE blob_state SET must_backup=0,gateway_confirmed=0 WHERE hash=?1",
            [motion.as_bytes().as_slice()],
        )
        .expect("excluded by policy");
    assert!(
        !state
            .entity_complete(&owner)
            .expect("exclusion is not recoverability")
    );
}

#[test]
fn byte_store_locators_win_over_stale_os_locators_and_restore_pages_advance() {
    let (_dir, state) = open();
    let newest = PlaintextHash::of(b"newest");
    let oldest = PlaintextHash::of(b"oldest");
    insert_blob(&state, &newest, 1, 2, 200);
    insert_blob(&state, &oldest, 1, 2, 100);
    state
        .mark_restore_sources()
        .expect("new phone needs originals");
    assert_eq!(
        state.restore_blob_page(None, 1).expect("page")[0].hash,
        newest
    );
    state
        .put_local(&LocalBytes {
            hash: newest,
            source: LocalSource::Store,
            os_ref: None,
            edited: false,
        })
        .expect("original fetched");
    state
        .put_local(&LocalBytes {
            hash: newest,
            source: LocalSource::Os,
            os_ref: Some("stale-library-ref".into()),
            edited: false,
        })
        .expect("os locator arrives later");
    assert_eq!(
        state
            .blob_row(&newest)
            .expect("blob")
            .expect("there")
            .source_kind,
        0
    );
    assert_eq!(
        state.local(&newest).expect("local").expect("there").source,
        LocalSource::Store
    );
    assert_eq!(
        state
            .restore_blob_page(None, 10)
            .expect("remaining")
            .into_iter()
            .map(|b| b.hash)
            .collect::<Vec<_>>(),
        vec![oldest]
    );
    state
        .forget_local_ref(&newest, LocalSource::Os, Some("stale-library-ref"))
        .expect("library deletion");
    assert_eq!(
        state
            .blob_row(&newest)
            .expect("blob")
            .expect("there")
            .source_kind,
        0
    );
}

#[test]
fn summary_counters_follow_blob_size_tier_confirmation_exclusion_and_deletion() {
    let (_dir, state) = open();
    let hash = PlaintextHash::of(b"blob");
    insert_blob(&state, &hash, 10, 1, 100);
    let status = state.blob_status().expect("status");
    assert_eq!(
        (
            status.tiers[1].total,
            status.tiers[1].total_bytes,
            status.tiers[1].held
        ),
        (1, 10, 0)
    );
    state.mark_blob_confirmed(&hash, true).expect("held");
    assert_eq!(
        (
            state.blob_status().expect("status").tiers[1].held,
            state.blob_status().expect("status").tiers[1].held_bytes
        ),
        (1, 10)
    );
    state
        .connection()
        .execute(
            "UPDATE blob_state SET size=20,tier=0 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )
        .expect("preview changes size");
    let status = state.blob_status().expect("status");
    assert_eq!(
        (
            status.tiers[1].total,
            status.tiers[0].total,
            status.tiers[0].held_bytes
        ),
        (0, 1, 20)
    );
    state
        .connection()
        .execute(
            "UPDATE blob_state SET must_backup=0 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )
        .expect("excludes");
    let status = state.blob_status().expect("status");
    assert_eq!(
        (
            status.tiers[0].total,
            status.excluded_count,
            status.excluded_bytes
        ),
        (0, 1, 20)
    );
    state
        .connection()
        .execute(
            "DELETE FROM blob_state WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )
        .expect("deletes");
    let status = state.blob_status().expect("status");
    assert_eq!(
        (
            status.excluded_count,
            status.excluded_bytes,
            status.tiers[0].total
        ),
        (0, 0, 0)
    );
}

fn local(hash: &PlaintextHash, source: LocalSource, reference: Option<&str>) -> LocalBytes {
    LocalBytes {
        hash: *hash,
        source,
        os_ref: reference.map(str::to_owned),
        edited: false,
    }
}

fn insert_original(state: &DeviceState, hash: &PlaintextHash, owner: u8, kind: u8, video: bool) {
    insert_blob(state, hash, 10, 1, 100);
    state
        .connection()
        .execute(
            "INSERT INTO blob_owner(owner_id,slot,hash,owner_kind,media_type,is_video,is_sealed,priority_ts_ms) VALUES(?1,'blob',?2,?3,'',?4,0,100)",
            rusqlite::params![[owner; 16].as_slice(), hash.as_bytes().as_slice(), kind, video],
        )
        .expect("an owner");
    if kind == 2 {
        state
            .connection()
            .execute(
                "UPDATE blob_state SET photos=1 WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )
            .expect("counted as a photo");
    }
}

#[test]
fn an_original_no_copy_exists_of_is_counted_apart_until_it_turns_up_or_another_gateway_is_asked() {
    let (_dir, state) = open();
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let clip = PlaintextHash::of(b"clip");
    let shot = PlaintextHash::of(b"shot");
    let paper = PlaintextHash::of(b"paper");
    let held = PlaintextHash::of(b"held");
    insert_original(&state, &clip, 1, 2, true);
    insert_original(&state, &shot, 2, 2, false);
    insert_original(&state, &paper, 3, 0, false);
    insert_original(&state, &held, 4, 2, false);
    state.mark_blob_confirmed(&held, true).expect("held");
    let counts = || state.blob_status().expect("status");
    let absent = || {
        let absent = counts().absent;
        (absent.photos, absent.videos, absent.files)
    };
    assert_eq!(absent(), (0, 0, 0), "the gateway was not asked yet");
    assert_eq!(state.originals_absent(&[clip]).expect("reads"), Vec::new());

    for hash in [&clip, &shot, &paper] {
        state
            .mark_bytestore_missing(hash)
            .expect("asked, not there");
    }
    assert_eq!(absent(), (1, 1, 1));
    assert_eq!(counts().tiers[1].total, 4, "what was counted still is");
    let left = counts().without_absent().tiers[1];
    assert_eq!((left.total, left.held), (1, 1));
    assert_eq!((left.photos, left.photos_held), (1, 1));
    assert_eq!((left.total_bytes, left.held_bytes), (10, 10));
    assert_eq!(left.oldest_pending_ms, None);
    assert_eq!(
        state.originals_absent(&[clip, held, clip]).expect("reads"),
        vec![clip]
    );
    assert_eq!(
        state.originals_not_back(&[clip, shot]).expect("reads"),
        Vec::new()
    );

    state
        .put_local(&local(&clip, LocalSource::Os, Some("library-1")))
        .expect("found in the photo library");
    state
        .put_local(&local(&shot, LocalSource::Store, None))
        .expect("brought by another device");
    assert_eq!(absent(), (0, 0, 1));
    assert_eq!(counts().without_absent().tiers[1].total, 3);
    for hash in [&clip, &shot] {
        assert_eq!(
            state
                .blob_row(hash)
                .expect("reads")
                .expect("a row")
                .wait_reason,
            0,
            "it is sent now"
        );
    }

    state.withdraw(GATEWAY).expect("the gateway lost its store");
    assert_eq!(absent(), (0, 0, 0), "it is asked again");
    state.mark_bytestore_missing(&paper).expect("asked again");
    assert_eq!(absent(), (0, 0, 1));
    state.remove_gateway(GATEWAY).expect("forgets");
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs again");
    assert_eq!(absent(), (0, 0, 0), "the new pairing was not asked yet");
}

#[test]
fn a_video_left_out_that_no_copy_exists_of_is_absent_once_the_gateway_was_asked() {
    let (_dir, state) = open();
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let gone = PlaintextHash::of(b"gone");
    let there = PlaintextHash::of(b"there");
    for (owner, hash) in [(1, &gone), (2, &there)] {
        insert_original(&state, hash, owner, 2, true);
    }
    state
        .connection()
        .execute("UPDATE blob_state SET must_backup=0", [])
        .expect("left out");
    let left_out = || {
        let counts = state.blob_status().expect("status").without_absent();
        (
            counts.excluded_count,
            counts.excluded_bytes,
            counts.absent.videos,
        )
    };
    assert!(
        state.excluded_unasked().expect("reads").is_empty(),
        "only a restore leaves this unknown"
    );
    state.mark_restore_sources().expect("a restore");
    assert_eq!(state.excluded_unasked().expect("reads").len(), 2);
    assert_eq!(left_out(), (2, 20, 0), "the gateway was not asked yet");
    state.note_excluded_asked(&gone, false).expect("notes");
    state.note_excluded_asked(&there, true).expect("notes");
    state
        .connection()
        .execute("UPDATE blob_state SET must_backup=1", [])
        .expect("included again");
    assert_eq!(
        state
            .eligible_restore_blobs(true, true, 9)
            .expect("reads")
            .iter()
            .map(|row| row.hash)
            .collect::<Vec<_>>(),
        vec![there],
        "what the gateway has comes back"
    );
    state
        .connection()
        .execute("UPDATE blob_state SET must_backup=0", [])
        .expect("left out again");
    assert!(state.excluded_unasked().expect("reads").is_empty());
    assert_eq!(left_out(), (1, 10, 1));
    assert_eq!(
        state.originals_absent(&[gone, there]).expect("reads"),
        vec![gone]
    );

    state.withdraw(GATEWAY).expect("the gateway lost its store");
    assert_eq!(left_out(), (2, 20, 0));
    assert_eq!(
        state.excluded_unasked().expect("reads").len(),
        2,
        "it is asked again"
    );
    state.note_excluded_asked(&gone, false).expect("notes");
    state
        .put_local(&local(&gone, LocalSource::Os, Some("library-1")))
        .expect("found in the photo library");
    assert_eq!(left_out(), (2, 20, 0), "it is left out, not missing");
}

#[test]
fn a_file_on_this_phone_that_does_not_match_its_name_is_not_called_absent() {
    let (_dir, state) = open();
    state.add_gateway(&paired(GATEWAY, 1)).expect("pairs");
    let shot = PlaintextHash::of(b"shot");
    insert_original(&state, &shot, 2, 2, false);
    state.set_blob_wait(&shot, 3, 0).expect("it did not match");
    let counts = state.blob_status().expect("status");
    assert_eq!(counts.absent.photos, 0);
    assert_eq!(counts.without_absent().tiers[1].total, 1);
}

#[test]
fn a_photo_is_counted_once_whatever_it_is_made_of() {
    let dir = tempfile::tempdir().expect("a directory");
    let vault = centraid_vault::Vault::create(dir.path().join("vault.db")).expect("a vault");
    vault.found("Household", "Ada").expect("founds");
    let still = PlaintextHash::of(b"still");
    let motion = PlaintextHash::of(b"motion");
    centraid_vault::testdoor::seed_shared_live_photo(
        &vault,
        (still, 12),
        (motion, 13),
        vault.clock().now_ms(),
    )
    .expect("a photo and a live photo of one still");
    let (_state_dir, state) = open();
    state.reconcile_from_vault(&vault).expect("reconciles");
    let photos = || {
        let tiers = state.blob_status().expect("status").tiers;
        (
            tiers.iter().map(|tier| tier.photos).sum::<u64>(),
            tiers.iter().map(|tier| tier.photos_held).sum::<u64>(),
        )
    };
    assert_eq!(photos(), (2, 0));
    state.mark_blob_confirmed(&motion, true).expect("held");
    assert_eq!(photos(), (2, 0));
    state.mark_blob_confirmed(&still, true).expect("held");
    assert_eq!(photos(), (2, 2));
    state
        .mark_blob_confirmed(&motion, false)
        .expect("lost motion");
    assert_eq!(photos(), (2, 1), "only the ordinary photo is complete");
    state
        .mark_blob_confirmed(&still, false)
        .expect("lost still");
    assert_eq!(photos(), (2, 0));
}

#[test]
fn a_photo_with_multiple_pending_or_missing_parts_is_counted_once() {
    let (_dir, state) = open();
    let still = PlaintextHash::of(b"still");
    let motion = PlaintextHash::of(b"motion");
    let raw = PlaintextHash::of(b"raw");
    insert_original(&state, &still, 1, 2, false);
    for (slot, hash) in [("motion", motion), ("companion", raw)] {
        insert_blob(&state, &hash, 12, 2, 100);
        state.connection().execute(
            "INSERT INTO blob_owner(owner_id,slot,hash,owner_kind,media_type,is_video,is_sealed,priority_ts_ms)
             VALUES(?1,?2,?3,2,'image/live-photo',0,0,100)",
            rusqlite::params![[1_u8; 16].as_slice(), slot, hash.as_bytes().as_slice()],
        ).expect("a component of the same photo");
    }
    let photos = || {
        let counts = state.blob_status().expect("status").without_absent();
        let primary = counts.tiers[1];
        (primary.photos_held, primary.photos, counts.absent.photos)
    };
    state.mark_blob_confirmed(&still, true).expect("held");
    assert_eq!(photos(), (0, 1, 0));
    state.mark_blob_confirmed(&motion, true).expect("held");
    assert_eq!(photos(), (0, 1, 0), "the RAW component is pending");
    state.mark_blob_confirmed(&raw, true).expect("held");
    assert_eq!(photos(), (1, 1, 0));
    for hash in [&motion, &raw, &still] {
        state.mark_blob_confirmed(hash, false).expect("unconfirmed");
        state.mark_bytestore_missing(hash).expect("no local copy");
        assert_eq!(photos(), (0, 0, 1));
    }
    for hash in [&raw, &still] {
        state.mark_blob_confirmed(hash, true).expect("held again");
        assert_eq!(photos(), (0, 0, 1));
    }
    state
        .mark_blob_confirmed(&motion, true)
        .expect("held again");
    assert_eq!(photos(), (1, 1, 0));
}

#[test]
fn discovery_persists_metadata_before_progress_and_version_changes_requeue() {
    let (_dir, state) = open();
    let mut candidate = DiscoveryCandidate {
        origin_id: [8; 16],
        external_id: "photo-1".into(),
        version_token: "v1".into(),
        media_type: "image/jpeg".into(),
        is_video: false,
        size_hint: Some(50),
        taken_at_ms: 123,
        cloud_only: false,
        paired_roles: "still,motion".into(),
        metadata_json: "{}".into(),
        ..DiscoveryCandidate::default()
    };
    state
        .put_discovery_candidates(std::slice::from_ref(&candidate))
        .expect("metadata commits");
    assert_eq!(state.blob_status().expect("status").discovery_pending, 1);
    let read = state.discovery_candidates(500).expect("pending");
    assert_eq!(read, vec![candidate.clone()]);
    assert!(
        state
            .commit_discovery_candidate(
                &candidate.origin_id,
                &candidate.external_id,
                &candidate.version_token,
                10,
            )
            .expect("commits item")
    );
    assert_eq!(state.blob_status().expect("status").discovery_pending, 0);
    state
        .put_discovery_candidates(std::slice::from_ref(&candidate))
        .expect("boundary replay");
    assert!(
        state
            .discovery_candidates(500)
            .expect("same version stays done")
            .is_empty()
    );
    candidate.version_token = "v2".into();
    state
        .put_discovery_candidates(std::slice::from_ref(&candidate))
        .expect("asset changed");
    assert_eq!(
        state.discovery_candidates(1).expect("requeued"),
        vec![candidate]
    );
    assert_eq!(state.blob_status().expect("status").discovery_pending, 1);
}

#[test]
fn wal_position_range_tags_and_accumulator_survive_reopen() {
    let (dir, state) = open();
    let position = WalPosition {
        salt1: 7,
        salt2: 8,
        consumed_frames: 123,
    };
    state
        .set_wal_position(Some(position))
        .expect("records consumed frames");
    state.set_db_accumulator(&[3; 32]).expect("accumulator");
    state
        .set_disk_mark(Some(&[4; 32]))
        .expect("disk fingerprint");
    state.put_range_tag(0, &[1; 32]).expect("first range");
    state.put_range_tag(1, &[2; 32]).expect("second range");
    drop(state);
    let state = DeviceState::open(dir.path().join("v.state.db")).expect("reopens");
    assert_eq!(state.wal_position().expect("position"), Some(position));
    assert_eq!(state.db_accumulator().expect("accumulator"), [3; 32]);
    assert_eq!(state.disk_mark().expect("disk fingerprint"), Some([4; 32]));
    assert_eq!(state.range_tag(1).expect("tag"), Some([2; 32]));
    state.truncate_range_tags(1).expect("database shrank");
    assert_eq!(state.range_tags().expect("remaining"), vec![(0, [1; 32])]);
}

#[test]
fn queue_restore_retry_discovery_and_owner_reads_use_indexes_without_sorting() {
    let (_dir, state) = open();
    for (sql, expected) in [
        (
            centraid_vault::backup::state::CHECKED_OS_ITEMS_SQL,
            "local_os_item",
        ),
        (
            centraid_vault::backup::state::READY_SMALL_SQL,
            "idx_blob_ready_small",
        ),
        (
            centraid_vault::backup::state::READY_LARGE_SQL,
            "idx_blob_ready",
        ),
        (
            centraid_vault::backup::state::READY_LIBRARY_NEWEST_SQL,
            "idx_blob_ready",
        ),
        (
            centraid_vault::backup::state::READY_LIBRARY_OLDEST_SQL,
            "idx_blob_ready",
        ),
    ] {
        let plan: Vec<String> = state
            .connection()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("plans real queue SQL")
            .query_map([1_i64, 32], |row| row.get(3))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("plan");
        assert!(
            plan.iter().any(|row| row.contains(expected)),
            "{sql}: {plan:?}"
        );
        assert!(
            !plan.iter().any(|row| row.contains("TEMP B-TREE")),
            "{sql}: {plan:?}"
        );
    }
    for (sql, expected) in [
        (
            centraid_vault::backup::state::DISCOVERY_READY_NEWEST_SQL,
            "idx_discovery_ready",
        ),
        (
            centraid_vault::backup::state::DISCOVERY_READY_OLDEST_SQL,
            "idx_discovery_ready",
        ),
        (
            centraid_vault::backup::state::READY_OS_NEWEST_SQL,
            "idx_blob_os_ready",
        ),
        (
            centraid_vault::backup::state::READY_OS_OLDEST_SQL,
            "idx_blob_os_oldest",
        ),
    ] {
        let plan: Vec<String> = state
            .connection()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("plans real native queue SQL")
            .query_map([32_i64], |row| row.get(3))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("plan");
        assert!(
            plan.iter().any(|row| row.contains(expected)),
            "{sql}: {plan:?}"
        );
        assert!(
            !plan.iter().any(|row| row.contains("TEMP B-TREE")),
            "{sql}: {plan:?}"
        );
    }
    for (sql, expected) in [
        (
            "SELECT external_id FROM discovery_candidate WHERE origin_id=zeroblob(16) AND state=0 AND external_id>'x' ORDER BY external_id LIMIT 1",
            "idx_discovery_pending",
        ),
        (
            "SELECT hash FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND retry_after_ms>0 AND retry_after_ms<=100 ORDER BY retry_after_ms LIMIT 32",
            "idx_blob_retry",
        ),
        (
            "SELECT hash FROM blob_state WHERE source_kind=2 AND must_backup=1 AND restore_pending=1 ORDER BY tier,-priority_ts_ms,hash LIMIT 32",
            "idx_restore_ready",
        ),
        (
            "SELECT media_type FROM blob_owner WHERE hash=zeroblob(32) AND is_sealed=0 AND owner_kind=7 LIMIT 1",
            "blob_owner_by_media",
        ),
        (
            centraid_vault::backup::state::ABSENT_TIERS_SQL,
            "idx_blob_absent",
        ),
        (
            centraid_vault::backup::state::ABSENT_FILES_SQL,
            "idx_blob_absent",
        ),
        (
            centraid_vault::backup::state::EXCLUDED_UNASKED_SQL,
            "idx_restore_pending",
        ),
    ] {
        let plan: Vec<String> = state
            .connection()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("plans")
            .query_map([], |row| row.get(3))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("plan rows");
        assert!(
            plan.iter().any(|row| row.contains(expected)),
            "{sql}: {plan:?}"
        );
        assert!(
            !plan.iter().any(|row| row.contains("TEMP B-TREE")),
            "{sql}: {plan:?}"
        );
    }
}

#[test]
fn discovery_completion_binds_only_the_current_pending_version_and_its_sources() {
    let (_dir, state) = open();
    let candidate = DiscoveryCandidate {
        origin_id: [8; 16],
        external_id: "photo".into(),
        version_token: "v2".into(),
        paired_roles: r#"[{"role":"motion"}]"#.into(),
        metadata_json: "{}".into(),
        ..DiscoveryCandidate::default()
    };
    state
        .put_discovery_candidates(std::slice::from_ref(&candidate))
        .expect("candidate persists");
    let source = format!(
        "{}:{}",
        hex::encode(candidate.origin_id),
        candidate.external_id
    );
    state
        .finish_discovery_part(&source, "v2", "preview", &PlaintextHash::of(b"preview"), 7)
        .expect("preview role persists");
    let associated = [
        (name(1), source.clone()),
        (name(2), format!("{source}#original")),
        (name(3), format!("{source}#thumb")),
        (name(4), format!("{source}#motion")),
        (name(5), format!("{source}#preview")),
    ];
    for (name, source) in &associated {
        state
            .note_pending_ingest_name(source, name, 1)
            .expect("unreferenced bytes protected");
    }
    let unrelated = name(6);
    state
        .note_pending_ingest_name("another-source#original", &unrelated, 1)
        .expect("another upload remains pending");
    let bound_writes = |name: &Name| -> Option<i64> {
        state
            .connection()
            .query_row(
                "SELECT vault_writes FROM ingest_pending_name WHERE name=?1",
                [name.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .expect("binding")
    };
    assert!(
        !state
            .commit_discovery_candidate(&candidate.origin_id, "photo", "v1", 22)
            .expect("old completion is refused")
    );
    assert!(
        associated
            .iter()
            .all(|(name, _)| bound_writes(name).is_none())
    );
    assert!(
        !state
            .set_discovery_metadata(&candidate.origin_id, "photo", "v1", r#"{"old":true}"#)
            .expect("old metadata is refused")
    );
    assert!(
        state
            .set_discovery_metadata(&candidate.origin_id, "photo", "v2", r#"{"current":true}"#)
            .expect("current metadata is accepted")
    );
    assert!(
        state
            .commit_discovery_candidate(&candidate.origin_id, "photo", "v2", 23)
            .expect("current completion commits")
    );
    assert!(
        associated
            .iter()
            .all(|(name, _)| bound_writes(name) == Some(23))
    );
    assert_eq!(bound_writes(&unrelated), None);
    assert_eq!(state.blob_status().expect("status").discovery_pending, 0);
    assert!(
        !state
            .commit_discovery_candidate(&candidate.origin_id, "photo", "v2", 99)
            .expect("a completed candidate cannot be completed again")
    );
    assert!(
        !state
            .set_discovery_metadata(&candidate.origin_id, "photo", "v2", "{}")
            .expect("a completed candidate cannot be changed")
    );
    assert!(
        associated
            .iter()
            .all(|(name, _)| bound_writes(name) == Some(23))
    );
    assert_eq!(
        state
            .candidate_by_source_key(&source)
            .expect("candidate")
            .expect("retained candidate")
            .metadata_json,
        r#"{"current":true}"#
    );
}

#[test]
fn oversized_cached_hashes_and_frontiers_are_refused_before_decoding() {
    let (_dir, state) = open();
    let connection = state.connection();
    let too_many = i64::try_from((centraid_media::sealed::MAX_MANIFEST_CHUNKS + 1) * 32)
        .expect("bounded fixture size");
    let hash = PlaintextHash::of(b"oversized manifest");
    let manifest_sql = "INSERT INTO blob_manifest_cache(hash,total_size,chunk_hashes) VALUES(?1,8388608,zeroblob(?2))";
    let partial_sql = "INSERT INTO partial_ingest(source_key,version_token,declared_size,confirmed_chunks,chunk_hashes,blake3_frontier,updated_at_ms) VALUES('source','v1',8388608,1,zeroblob(?1),zeroblob(?2),0)";
    assert!(refused(
        connection,
        manifest_sql,
        rusqlite::params![hash.as_bytes().as_slice(), too_many],
    ));
    assert!(refused(
        connection,
        partial_sql,
        rusqlite::params![too_many, 0],
    ));
    assert!(refused(
        connection,
        partial_sql,
        rusqlite::params![32, 4097],
    ));
    connection
        .execute_batch("PRAGMA ignore_check_constraints=ON")
        .expect("simulates damaged derived rows");
    connection
        .execute(
            manifest_sql,
            rusqlite::params![hash.as_bytes().as_slice(), too_many],
        )
        .expect("plants oversized manifest");
    connection
        .execute(partial_sql, rusqlite::params![too_many, 4097])
        .expect("plants oversized ingest");
    connection
        .execute_batch("PRAGMA ignore_check_constraints=OFF")
        .expect("restores constraints");
    assert!(state.blob_manifest(&hash).is_err());
    assert!(state.blob_manifest_budgeted(&hash).is_err());
    assert!(state.partial_ingest("source").is_err());
    assert!(state.partial_ingest_budgeted("source").is_err());
}

#[test]
fn cached_manifest_owns_its_hash_reservation_until_the_guard_is_dropped() {
    let _serial = memory_test_lock();
    let (_dir, state) = open();
    let hash = PlaintextHash::of(b"maximum cached manifest");
    let manifest = BlobManifest {
        blob_hash: hash,
        total_size: centraid_media::sealed::MAX_MANIFEST_CHUNKS as u64 * CHUNK_BYTES as u64,
        chunk_hashes: vec![
            PlaintextHash::of(b"chunk");
            centraid_media::sealed::MAX_MANIFEST_CHUNKS
        ],
    };
    state
        .put_blob_manifest(&manifest)
        .expect("persists manifest");
    drop(manifest);
    let foreign = MemoryBudget::acquire(5 * 1024 * 1024).expect("other pipeline work");
    let (manifest, memory) = state
        .blob_manifest_budgeted(&hash)
        .expect("bounded cache read")
        .expect("cached manifest");
    assert_eq!(
        manifest.chunk_hashes.len(),
        centraid_media::sealed::MAX_MANIFEST_CHUNKS
    );
    assert!(
        MemoryBudget::try_acquire(9 * 1024 * 1024 / 2)
            .expect("reservation check")
            .is_none()
    );
    drop(manifest);
    assert!(
        MemoryBudget::try_acquire(9 * 1024 * 1024 / 2)
            .expect("lease still owns the hash allocation")
            .is_none()
    );
    drop(memory);
    drop(
        MemoryBudget::try_acquire(8 * 1024 * 1024)
            .expect("reservation check")
            .expect("cache lease released"),
    );
    drop(foreign);
}

#[test]
fn a_terminal_restore_attempt_keeps_unavailable_bytes_unconfirmed() {
    let (_dir, state) = open();
    let hash = PlaintextHash::of(b"unavailable original");
    insert_blob(&state, &hash, 1_024, 2, 100);
    state.mark_restore_sources().expect("restore begins");
    assert_eq!(state.restore_blob_page(None, 1).expect("pending").len(), 1);
    state
        .finish_restore_blob(&hash)
        .expect("gateway confirmed the copy unavailable");
    assert!(
        state
            .restore_blob_page(None, 1)
            .expect("finished attempt")
            .is_empty()
    );
    assert!(
        state
            .originals_not_back(&[hash])
            .expect("still coming")
            .is_empty(),
        "an unavailable original is not on its way"
    );
    let row = state.blob_row(&hash).expect("row").expect("retained debt");
    assert_eq!(row.source_kind, 2);
    assert!(!row.gateway_confirmed);
    let status = state.blob_status().expect("status");
    assert_eq!(status.tiers[2].total, 1);
    assert_eq!(status.tiers[2].held, 0);
    assert_eq!(status.tiers[2].local_count, 0);
}

fn overwrite(path: &std::path::Path, from: usize, to: usize) {
    let mut bytes = std::fs::read(path).expect("reads");
    let to = to.min(bytes.len());
    bytes[from..to].fill(0xa5);
    std::fs::write(path, bytes).expect("writes");
}

fn closed_record(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("vault.state.db");
    let state = DeviceState::open(&path).expect("opens");
    for seed in 0..200_u8 {
        state
            .put_node(&name(seed), &[seed; 900])
            .expect("something to damage");
    }
    path
}

#[test]
fn only_a_record_that_is_broken_for_good_is_damaged() {
    use centraid_vault::file::protection::Protection;
    let dir = tempfile::tempdir().expect("a directory");
    let missing = dir.path().join("vault.state.db");
    assert!(!DeviceState::is_damaged(&missing));
    assert!(!missing.exists(), "asking makes none");

    let whole = closed_record(dir.path());
    assert!(!DeviceState::is_damaged(&whole));
    let busy = Connection::open(&whole).expect("opens");
    busy.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT")
        .expect("another program has it");
    assert!(!DeviceState::is_damaged(&whole));
    drop(busy);
    Connection::open(&whole)
        .expect("opens")
        .pragma_update(None, "user_version", 99)
        .expect("a newer build wrote it");
    assert!(!DeviceState::is_damaged(&whole));

    for (from, to) in [(0, 4096), (40 * 4096, usize::MAX)] {
        let dir = tempfile::tempdir().expect("a directory");
        let broken = closed_record(dir.path());
        overwrite(&broken, from, to);
        assert!(DeviceState::is_damaged(&broken), "from {from}");
    }

    let root = tempfile::tempdir().expect("a directory");
    let guard = Protection::mount(root.path(), [7; 32]).expect("mounts");
    let home = root.path().join("vault-0");
    std::fs::create_dir(&home).expect("a home");
    let sealed = closed_record(&home);
    assert!(!DeviceState::is_damaged(&sealed));
    drop(guard);
    assert!(
        !DeviceState::is_damaged(&sealed),
        "a phone that has not handed over its key says nothing of the file"
    );
    let _guard = Protection::mount(root.path(), [7; 32]).expect("mounts");
    overwrite(&sealed, 30 * 4096, 31 * 4096);
    assert!(DeviceState::is_damaged(&sealed));
}

#[test]
fn a_record_set_aside_is_kept_whole_and_overwrites_no_earlier_one() {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("vault.state.db");
    let beside = dir.path().join("vault.db");
    std::fs::write(&beside, b"the vault").expect("writes");
    for (record, log) in [(b"first", b"1 log"), (b"other", b"2 log")] {
        std::fs::write(&path, record).expect("writes");
        std::fs::write(dir.path().join("vault.state.db-wal"), log).expect("writes");
        DeviceState::set_aside(&path).expect("moves");
        assert!(!path.exists());
    }
    let read = |name: &str| std::fs::read(dir.path().join(name)).expect("it is there");
    assert_eq!(read("vault.state.db.damaged"), b"first");
    assert_eq!(read("vault.state.db.damaged-wal"), b"1 log");
    assert_eq!(read("vault.state.db.damaged2"), b"other");
    assert_eq!(read("vault.state.db.damaged2-wal"), b"2 log");
    std::fs::write(&path, b"the new one").expect("writes");
    DeviceState::drop_asides(&path).expect("drops");
    let mut left: Vec<_> = std::fs::read_dir(dir.path())
        .expect("lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["vault.db", "vault.state.db"]);
}
