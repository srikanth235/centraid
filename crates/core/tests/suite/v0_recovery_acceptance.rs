//! Recovery acceptance over one blind gateway, authenticated competing checkpoints,
//! range resume, discovery, writer fencing and search reconstruction.

use crate::common;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_core::phone::Plane;
use centraid_gateway::client::generate_token;
use centraid_gateway::client::pkarr::{
    build_discovery_slot_packet, build_discovery_slot_packet_with_nonce, pkarr_client_with_relays,
    resolve_all_discovery_slots, resolve_discovery_slot,
};
use centraid_gateway::rules::discovery::{DISCOVERY_VERSION, DiscoverySlot};
use centraid_gateway::rules::ids::VaultId;
use centraid_gateway::rules::signing::sign_claim;
use centraid_gateway::rules::wire::{ClaimBody, PairKind, PairRequest};
use centraid_gateway::server::harness::{LocalPkarrRelay, pair_read, pair_secret, spawn};
use centraid_gateway::server::sweeps::republish_discovery_once;
use centraid_media::sealed::{self, Class, Name};
use centraid_vault::Vault;
use centraid_vault::backup::restore::Restore;
use centraid_vault::backup::store::{
    Deleted, FrameAnswer, Head, HeldEntry, ObjectEntry, Outgoing, SnapshotEntry, Store, StoreError,
};
use centraid_vault::backup::tree::{self, LineageOrder, Node, Root};
use serde_json::json;

use common::*;

fn note(handle: &centraid_core::Handle, title: &str, body: &str) {
    command(
        handle,
        "note.create",
        &json!({ "title": title, "body": body, "format": "plain" }),
        &format!("note:{title}"),
    );
}

fn restore_request(payload: String, confirm: bool) -> wire::RestoreRequest {
    wire::RestoreRequest {
        phrase: WORDS.to_owned(),
        payload,
        confirm_unproven: confirm,
        ..wire::RestoreRequest::default()
    }
}

fn restore_as_asked(dir: &std::path::Path, request: wire::RestoreRequest) -> wire::RestoreResponse {
    let wire::response::Kind::Restore(restored) =
        ask(&shelf(dir), wire::request::Kind::Restore(request))
    else {
        panic!("a restore answers as a restore");
    };
    keep_restored(&restored);
    restored
}

fn read_gateway_client(gw: &Gateway) -> centraid_gateway::client::Client {
    let k = keys();
    let paired = gw
        .runtime
        .block_on(pair_read(
            &gw.spawned.first_contact(),
            k.vault.identity.signing(),
            "test-reader",
        ))
        .expect("read grant");
    gw.spawned.client(paired.token)
}

fn decode_gateway_head_root(gw: &Gateway) -> (Name, Root) {
    let (_, head_name) = gw.writer(&vault_id());
    let head_name = head_name.expect("gateway holds a head");
    let head_wire = centraid_gateway::rules::ids::Name::from_bytes(*head_name.as_bytes());
    let client = read_gateway_client(gw);
    let bytes = gw
        .runtime
        .block_on(client.get(&vault_id(), &head_wire, None))
        .expect("fetches head object");
    let plain = sealed::open_checked(
        &keys().backup,
        &head_name,
        Class::Records,
        None,
        None,
        &bytes,
    )
    .expect("opens head root");
    let Node::Root(root) = Node::decode(&plain).expect("decodes root") else {
        panic!("head object is not a root");
    };
    (head_name, *root)
}

#[test]
fn a_single_gateway_preserves_authenticated_divergent_checkpoints() {
    use centraid_core::phone::link::GatewayStore;
    use centraid_vault::backup::snapshot::{self, Options};
    let gw = gateway();
    let dir1 = tempfile::tempdir().expect("phone 1 dir");
    let phone1 = phone(dir1.path());
    let paired = pair(&phone1, &gw);
    note(&phone1, "Baseline", "shared across s1");
    drain(&phone1, at_home());
    let (s1_name, s1_root) = decode_gateway_head_root(&gw);
    let ledger = state(phone1.path());
    let row = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    let store = GatewayStore::for_gateway(
        &row,
        paired.tokens[0].token.parse().expect("writer token"),
        keys().vault.identity.signing(),
        gw.runtime.handle(),
    )
    .expect("the writer store");
    note(&phone1, "Unique sibling", "sibling branch");
    let taken = phone1
        .with_vault(|vault| {
            Ok(snapshot::take_streaming(
                vault,
                &keys().backup,
                &ledger,
                &store,
                Options::at(s1_root.taken_at_ms + 1),
            )
            .expect("the sibling snapshot uploads without publishing a head"))
        })
        .expect("the vault slot");
    let s_div_name = taken.root.name;
    let s_div_root = tree::root_of(&ledger, &taken.root).expect("the sibling root");
    assert_eq!(gw.writer(&vault_id()).1, Some(s1_name));

    let dir2 = tempfile::tempdir().expect("replacement phone dir");
    let restored = restore_as_asked(dir2.path(), restore_request(gw.payload(), true));
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    let phone2 = reopen(&PathBuf::from(&restored.vaults[0].path));
    note(&phone2, "Unique descendant", "descendant branch");
    drain(&phone2, at_home());
    let (s2_name, s2_root) = decode_gateway_head_root(&gw);
    assert_eq!(
        tree::compare_lineage(&s2_name, &s2_root, &s1_name, &s1_root),
        LineageOrder::FirstNewer
    );
    assert_eq!(
        tree::compare_lineage(&s1_name, &s1_root, &s2_name, &s2_root),
        LineageOrder::SecondNewer
    );
    assert_eq!(
        tree::compare_lineage(&s2_name, &s2_root, &s_div_name, &s_div_root),
        LineageOrder::Divergent
    );
    assert_eq!(
        s2_root.writes, s_div_root.writes,
        "each branch made one note commit"
    );
    let ledger2 = state(phone2.path());
    let row = ledger2
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    let writer = GatewayStore::for_gateway(
        &row,
        restored.tokens[0]
            .token
            .parse()
            .expect("replacement writer token"),
        keys().vault.identity.signing(),
        gw.runtime.handle(),
    )
    .expect("replacement writer");
    writer
        .set_head(
            &s_div_name,
            Some(&s2_name),
            s_div_root.taken_at_ms,
            s_div_root.writes,
        )
        .expect("registers the competing authenticated checkpoint");
    let blank_dir = tempfile::tempdir().expect("blank phone dir");
    let asked = restore_as_asked(blank_dir.path(), restore_request(gw.payload(), false));
    assert!(
        asked.vaults.is_empty(),
        "divergent branches must not auto-claim without confirmation: {asked:?}"
    );
    assert_eq!(asked.unproven_newest.len(), 1, "{asked:?}");

    let confirmed = restore_as_asked(blank_dir.path(), restore_request(gw.payload(), true));
    assert_eq!(confirmed.vaults.len(), 1, "{confirmed:?}");
    let restored_path = PathBuf::from(&confirmed.vaults[0].path);
    let ledger = Plane::of(&restored_path).state().expect("restored ledger");
    let pinned = ledger.all_pinned_checkpoints().expect("pinned checkpoints");
    assert!(
        !pinned.is_empty(),
        "divergent checkpoint must be durably pinned so retention never deletes it"
    );
    let pinned_names: Vec<Name> = pinned.iter().map(|(_, name, _)| *name).collect();
    assert!(
        pinned_names.contains(&s2_name) || pinned_names.contains(&s_div_name),
        "expected divergent branch head in pinned checkpoints, got {pinned_names:?}"
    );

    // Vault opens whole.
    let reopened = Vault::open(&restored_path).expect("restored vault opens");
    reopened.close().expect("closes");
}

/// 2. 14-day backdated blind Pkarr `CD2` slot republished by the gateway
///    without holding `k_backup` or any discovery signing/decryption keys.
#[test]
fn backdated_14_day_blind_pkarr_cd2_slot_republished_without_keys() {
    let rt = runtime();
    rt.block_on(async {
        let dir = tempfile::tempdir().expect("gateway dir");
        let gw = spawn(dir.path()).await.expect("spawns gateway");
        let key = ed25519_dalek::SigningKey::from_bytes(&[0x55; 32]);
        let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
        let paired = pair_secret(&gw.first_contact(), &key, "phone", gw.mint_pairing_secret())
            .await
            .expect("pairs");
        let writer = gw.client(paired.token);

        let k_backup = [0x99; 32];
        let slot = DiscoverySlot {
            v: DISCOVERY_VERSION,
            slot: 0,
            updated_ms: 1_800_000_000_000,
            active: true,
            gw: gw.endpoint_id,
            relay_custom: true,
            relay: Some("https://relay.selfhosted.example/".to_owned()),
            addrs: vec![gw.addr.to_string()],
        };

        // Sign a CD2 packet backdated 14 days on the phone, then keep only its opaque bytes.
        let now_us = build_discovery_slot_packet(&k_backup, &slot)
            .expect("current packet")
            .timestamp()
            .as_u64();
        let fourteen_days_us: u64 = 14 * 86_400 * 1_000_000;
        let backdated_ts = now_us.saturating_sub(fourteen_days_us).into();
        let raw_packet = build_discovery_slot_packet_with_nonce(
            &k_backup,
            [0x24; 24],
            &slot,
            Some(backdated_ts),
        )
        .expect("builds 14-day backdated CD2 packet")
        .as_bytes()
        .to_vec();

        // Phone uploads opaque SignedPacket bytes; gateway holds zero signing/decryption keys.
        writer
            .put_discovery_packet(&vault, 0, raw_packet)
            .await
            .expect("stores opaque discovery packet");

        // Fresh local Pkarr relay simulates expired DHT; gateway re-announces blindly.
        let relay = tokio::task::spawn_blocking(LocalPkarrRelay::spawn)
            .await
            .expect("spawns local pkarr relay");
        let gw_pkarr = pkarr_client_with_relays(&[relay.url.as_str()]).expect("gw pkarr");
        let republished = republish_discovery_once(gw.shared(), &gw_pkarr)
            .await
            .expect("republishes");
        assert_eq!(republished, 1);

        // Fresh reader holding only `k_backup` resolves and decrypts the slot.
        let reader_pkarr = pkarr_client_with_relays(&[relay.url.as_str()]).expect("reader pkarr");
        let resolved = resolve_discovery_slot(&k_backup, 0, &reader_pkarr)
            .await
            .expect("resolves slot");
        assert_eq!(resolved, Some(slot.clone()));

        let all = resolve_all_discovery_slots(&k_backup, &reader_pkarr)
            .await
            .expect("resolves all slots");
        assert_eq!(all, vec![slot]);

        let _ = tokio::task::spawn_blocking(move || drop(relay)).await;
        gw.shutdown().await;
    });
}

/// Hides the lazy BlobSet and interrupts a range download once.
struct InterruptingStore {
    id: String,
    objects: BTreeMap<Name, Vec<u8>>,
    hidden_blob_set: Name,
    fail_after_fetches: usize,
    fetches: AtomicUsize,
    tripped: AtomicBool,
}

impl Store for InterruptingStore {
    fn gateway_id(&self) -> &str {
        &self.id
    }

    fn incarnation(&self) -> std::result::Result<[u8; 16], StoreError> {
        Ok([0x41; 16])
    }

    fn head(&self) -> std::result::Result<Option<Head>, StoreError> {
        Ok(None)
    }

    fn set_head(
        &self,
        _name: &Name,
        _prev: Option<&Name>,
        _taken_at_ms: u64,
        _writes: u64,
    ) -> std::result::Result<Head, StoreError> {
        Err(StoreError::Unreachable("read-only test store".to_owned()))
    }

    fn snapshots(&self) -> std::result::Result<Vec<SnapshotEntry>, StoreError> {
        Ok(Vec::new())
    }

    fn exists(&self, names: &[Name]) -> std::result::Result<Vec<Name>, StoreError> {
        Ok(names
            .iter()
            .copied()
            .filter(|n| *n == self.hidden_blob_set || !self.objects.contains_key(n))
            .collect())
    }

    fn bundle(
        &self,
        _parts: &[Outgoing],
    ) -> std::result::Result<Vec<(Name, FrameAnswer)>, StoreError> {
        Err(StoreError::Unreachable("read-only test store".to_owned()))
    }

    fn get(&self, name: &Name, sink: &mut dyn Write) -> std::result::Result<u64, StoreError> {
        if *name == self.hidden_blob_set {
            return Err(StoreError::Missing(*name));
        }
        let count = self.fetches.fetch_add(1, Ordering::SeqCst);
        if self.fail_after_fetches > 0
            && count >= self.fail_after_fetches
            && !self.tripped.swap(true, Ordering::SeqCst)
        {
            return Err(StoreError::Unreachable(
                "simulated mid-restore drop".to_owned(),
            ));
        }
        let Some(bytes) = self.objects.get(name) else {
            return Err(StoreError::Missing(*name));
        };
        sink.write_all(bytes).map_err(StoreError::Io)?;
        Ok(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
    }

    fn list(
        &self,
        _after: Option<&Name>,
        _limit: usize,
    ) -> std::result::Result<Vec<ObjectEntry>, StoreError> {
        Ok(Vec::new())
    }

    fn held(
        &self,
        _after: Option<&Name>,
        _limit: usize,
    ) -> std::result::Result<Vec<HeldEntry>, StoreError> {
        Ok(Vec::new())
    }

    fn delete(
        &self,
        _names: &[Name],
        _head_root: Option<&Name>,
    ) -> std::result::Result<Deleted, StoreError> {
        Err(StoreError::Unreachable("read-only test store".to_owned()))
    }

    fn undo(&self, _names: Option<&[Name]>) -> std::result::Result<u64, StoreError> {
        Err(StoreError::Unreachable("read-only test store".to_owned()))
    }
}

/// Records restore independently of lazy BlobSet reads, with verified range resume.
#[test]
fn records_restore_before_a_missing_blob_set_is_visited() {
    let gw = gateway();
    let dir = tempfile::tempdir().expect("phone dir");
    let phone1 = phone(dir.path());
    pair(&phone1, &gw);
    for i in 0..12 {
        note(
            &phone1,
            &format!("Note {i}"),
            &format!("body payload {i} {}", "x".repeat(512)),
        );
    }
    drain(&phone1, at_home());
    let (head_name, head_root) = decode_gateway_head_root(&gw);

    // Keep authenticated Records available while the lazy BlobSet is missing.
    let reader = read_gateway_client(&gw);
    let mut all_objects = BTreeMap::new();
    for obj in gw.objects(&vault_id()) {
        if let Ok(bytes) = gw
            .runtime
            .block_on(reader.get(&vault_id(), &obj.name, None))
        {
            all_objects.insert(Name::from_bytes(*obj.name.as_bytes()), bytes.to_vec());
        }
    }
    let store_a = InterruptingStore {
        id: "store-a".to_owned(),
        objects: all_objects,
        hidden_blob_set: head_root.blob_set_root.name,
        fail_after_fetches: 3,
        fetches: AtomicUsize::new(0),
        tripped: AtomicBool::new(false),
    };
    let stores: [&dyn Store; 1] = [&store_a];

    let backup_keys = keys().backup;
    let restore = Restore::open(&backup_keys, &stores, &head_name)
        .expect("Records open independently of the missing BlobSet");

    let out_dir = tempfile::tempdir().expect("restore out dir");
    let out_file = out_dir.path().join("vault.db");
    let partial_file = out_file.with_extension("db.restore-partial");

    // The first range download is interrupted once.
    let first = restore.records(&out_file);
    assert!(first.is_err(), "the injected range read was interrupted");
    assert!(
        partial_file.exists() || !out_file.exists(),
        "interruption never installs an incomplete vault"
    );
    restore
        .records(&out_file)
        .expect("verified range restore resumes");

    // Reopen through Vault::open and verify all 12 notes + lazy entries().
    let reopened = Vault::open(&out_file).expect("restored vault opens");
    let listed = centraid_domain::read::Reader::open(&out_file)
        .expect("opens reader")
        .run(
            &centraid_domain::apps::notes::LIST,
            &centraid_domain::read::Args::new(),
        )
        .expect("lists notes");
    assert_eq!(listed.rows.len(), 12);
    reopened.close().expect("closes");

    assert!(
        restore.entries().is_err(),
        "the missing blob set is reported after records are usable"
    );
}

/// 4. Dropped `PairKind::Claim` reply recovery with client-generated bearer token:
///    exact retry returns `Paired` at the SAME `writer_epoch` (no double bump)
///    and the locally generated token authenticates immediately.
#[test]
fn dropped_claim_reply_recovery_with_client_generated_bearer_token() {
    let rt = runtime();
    rt.block_on(async {
        let dir = tempfile::tempdir().expect("gateway dir");
        let gw = spawn(dir.path()).await.expect("spawns gateway");
        let key = ed25519_dalek::SigningKey::from_bytes(&[0x66; 32]);
        let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
        let first_phone = pair_secret(
            &gw.first_contact(),
            &key,
            "phone-old",
            gw.mint_pairing_secret(),
        )
        .await
        .expect("initial pair");
        assert_eq!(first_phone.epoch, 1);

        // New phone generates 32-byte Token locally and persists it BEFORE sending Claim.
        let persisted_token = generate_token().expect("generates 32-byte token");
        let token_hash = persisted_token.hash();
        let client = gw.first_contact();
        let nonce = client.nonce().await.expect("nonce").nonce;
        let claim_req = PairRequest {
            vault_id: vault,
            label: "phone-new".to_owned(),
            kind: PairKind::Claim,
            nonce,
            token_hash,
            secret: None,
            claim: Some(ClaimBody {
                epoch: 2,
                head_seen: None,
                signature: sign_claim(&key, &gw.endpoint_id, 2, None, &nonce, &token_hash),
            }),
            read: None,
        };

        // First send commits at gateway; simulate reply dropped on the wire.
        let committed = client
            .pair_with_token(&claim_req, persisted_token)
            .await
            .expect("first claim commits");
        assert_eq!(committed.epoch, 2);
        let _ = committed;

        // Client retries the exact signed PairRequest; gateway returns same epoch without bumping.
        let retried = client
            .pair_with_token(&claim_req, persisted_token)
            .await
            .expect("exact retry succeeds");
        assert_eq!(retried.epoch, 2, "retry must not double-bump writer_epoch");
        assert_eq!(retried.token_hash, token_hash);

        // Locally persisted token authenticates immediately.
        let authed = gw.client(persisted_token);
        let state = authed
            .head_state(&vault, &gw.endpoint_id)
            .await
            .expect("locally generated token authenticates");
        assert_eq!(state.epoch, 2);

        gw.shutdown().await;
    });
}

/// 5. Search index rebuild durability on restore/reopen:
///    removing the derived `<stem>.index.db` sidecar (as on a fresh restore)
///    and reopening rebuilds the index durably through `Vault::open` +
///    `resume_rebuild` so search finds every recovered record.
///    (Mid-batch `ready = 0` / `built_through_n` crash-resume is also verified
///    directly inside `crates/vault/src/index.rs`.)
#[test]
fn interrupted_search_index_rebuild_durability() {
    let dir = tempfile::tempdir().expect("vault dir");
    let phone1 = phone(dir.path());
    note(&phone1, "Alpha Ledger", "quarterly tax filing");
    note(&phone1, "Beta Recipe", "sourdough starter hydration");
    note(&phone1, "Gamma Travel", "kyoto autumn itinerary");
    drop(phone1);

    let vault_path = dir.path().join("vault.db");
    let index_path = dir.path().join("vault.index.db");
    let _ = std::fs::remove_file(&index_path);
    let _ = std::fs::remove_file(dir.path().join("vault.index.db-wal"));
    let _ = std::fs::remove_file(dir.path().join("vault.index.db-shm"));

    let reopened = Vault::open(&vault_path).expect("reopens after missing index");
    reopened
        .commit(|tx| {
            centraid_vault::index::resume_rebuild(tx.connection(), 1_800_000_000_001)?;
            Ok(())
        })
        .expect("resumes rebuild after reopen");

    for term in ["quarterly", "sourdough", "kyoto"] {
        let req = centraid_search::SearchRequest::new("note", term, 10);
        let hits = reopened
            .read(|conn| {
                let door = centraid_search::SqliteDoor::open(conn, reopened.words())
                    .expect("opens search door");
                let answer =
                    centraid_search::Search::query(&door, &centraid_search::Principal::Owner, &req)
                        .expect("runs search");
                Ok(match answer {
                    centraid_search::Answer::Data { page, .. } => page.rows.len(),
                    centraid_search::Answer::Denied { .. } => 0,
                })
            })
            .expect("reads search");
        assert_eq!(hits, 1, "expected 1 hit for {term}");
    }
    reopened.close().expect("closes reopened");
}

#[test]
fn an_offline_original_phone_is_fenced_without_losing_its_unpublished_edit() {
    let gw = gateway();
    let dir1 = tempfile::tempdir().expect("phone 1 dir");
    let phone1 = phone(dir1.path());
    pair(&phone1, &gw);
    note(&phone1, "Shared base", "in s1");
    drain(&phone1, at_home());
    note(
        &phone1,
        "Only on the original phone",
        "the unpublished edit survives takeover",
    );
    let before = phone1
        .with_vault(|vault| Ok(vault.read(centraid_vault::clock::writes_and_written_at)?.0))
        .expect("original writes");
    let new_dir = tempfile::tempdir().expect("new phone dir");
    let restored = restore_as_asked(new_dir.path(), restore_request(gw.payload(), true));
    assert_eq!(restored.vaults.len(), 1);
    let restored_path = PathBuf::from(&restored.vaults[0].path);
    let restored_phone = reopen(&restored_path);
    note(
        &restored_phone,
        "Only on the replacement phone",
        "the authoritative branch",
    );
    drain(&restored_phone, at_home());
    let standing = gw.writer(&vault_id());
    let held = gw.held(&vault_id());
    assert!(
        try_drain(&phone1, at_home()).is_err(),
        "the superseded writer cannot drain"
    );
    assert_eq!(gw.writer(&vault_id()), standing);
    assert_eq!(
        gw.held(&vault_id()),
        held,
        "a stale phone uploads no objects"
    );
    let after = phone1
        .with_vault(|vault| Ok(vault.read(centraid_vault::clock::writes_and_written_at)?.0))
        .expect("preserved writes");
    assert_eq!(before, after);
    let notes = phone1
        .with_vault(|vault| {
            Ok(vault.read(|connection| {
                Ok(centraid_vault::testdoor::live_entities_titled(
                    connection,
                    "Only on the original phone",
                ))
            })?)
        })
        .expect("preserved note");
    assert_eq!(notes, 1);
}
