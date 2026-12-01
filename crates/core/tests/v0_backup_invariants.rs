//! Backup and recovery guarantees exercised through the phone protocol and real gateways.

mod common;

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use common::*;

fn note(handle: &centraid_core::Handle, title: &str) {
    command(
        handle,
        "note.create",
        &json!({ "title": title, "body": "a note", "format": "plain" }),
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

#[test]
fn recency_follows_latest_member_edit_when_replicas_see_different_backup_counts() {
    let (frequent, catchup) = (gateway(), gateway());
    let original = tempfile::tempdir().unwrap();
    let phone = phone(original.path());
    pair(&phone, &frequent);
    pair(&phone, &catchup);
    note(&phone, "baseline");
    drain(&phone, at_home());
    catchup.cable().cut();
    for i in 0..3 {
        note(&phone, &format!("edit {i}"));
        drain(&phone, at_home());
    }
    frequent.cable().cut();
    catchup.cable().mend();
    note(&phone, "final edit held only by catchup");
    drain(&phone, at_home());
    frequent.cable().mend();

    let order = |g: &Gateway| {
        use centraid_gateway::rules::state::State;
        g.spawned
            .shared()
            .rules(|rules| {
                let h = rules.state.head(&vault_id())?.unwrap();
                Ok((h.epoch, h.generation, h.writes))
            })
            .unwrap()
    };
    assert!(order(&frequent).1 > order(&catchup).1);
    let new_dir = tempfile::tempdir().unwrap();
    let out = restore_as_asked(new_dir.path(), restore_request(frequent.payload(), false));
    let got_latest =
        rows(std::path::Path::new(&out.vaults[0].path)) == rows(&original.path().join("vault.db"));
    assert!(out.unproven_newest.is_empty());
    assert!(
        got_latest,
        "the fresh phone should recover the last member edit"
    );
}

#[test]
fn manual_check_reports_what_it_read_for_a_large_original() {
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    pair(&p, &g);
    let bytes = bytes_of("large original", 9 * 1024 * 1024);
    let ingested = stage(&p, owned("image/heic", &bytes), &bytes);
    add_asset(&p, &ingested, "photo");
    drain(&p, at_home());
    let answer = ask(
        &p,
        wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            ..Default::default()
        }),
    );
    let wire::response::Kind::CheckBackup(check) = answer else {
        panic!("expected check")
    };
    let d = &check.devices[0];
    assert_eq!(d.checked_bytes, bytes.len() as u64);
    assert_eq!(d.files_sampled, 0);
    assert_eq!(d.files_held, 1);
    assert_eq!(d.files_opened, 1);
}

#[test]
fn phrase_only_restore_reaches_populated_second_slot() {
    use centraid_core::{Core, CoreConfig};
    use centraid_gateway::client::pkarr::{pkarr_client_with_relays, publish_discovery_slot};
    use centraid_gateway::rules::discovery::{DISCOVERY_VERSION, DiscoverySlot};
    use centraid_gateway::server::harness::LocalPkarrRelay;
    let (a, b) = (gateway(), gateway());
    let (empty, filled) = if a.spawned.endpoint_id.hex() < b.spawned.endpoint_id.hex() {
        (a, b)
    } else {
        (b, a)
    };
    let dir = tempfile::tempdir().unwrap();
    let original = phone(dir.path());
    pair(&original, &filled);
    note(&original, "reachable member edit");
    drain(&original, at_home());
    pair(&original, &empty);
    assert!(empty.writer(&vault_id()).1.is_none());
    assert!(filled.writer(&vault_id()).1.is_some());
    let relay = LocalPkarrRelay::spawn();
    let client = pkarr_client_with_relays(&[&relay.url]).unwrap();
    for (slot, gateway) in [(0, &empty), (1, &filled)] {
        let addr = gateway.spawned.payload();
        let value = DiscoverySlot {
            v: DISCOVERY_VERSION,
            slot,
            updated_ms: 1800000000000,
            active: true,
            gw: addr.gw,
            relay_custom: false,
            relay: addr.relay,
            addrs: addr.addrs,
        };
        filled
            .runtime
            .block_on(publish_discovery_slot(
                keys().backup.k_backup(),
                &value,
                &client,
            ))
            .unwrap();
    }
    let blank = tempfile::tempdir().unwrap();
    let new = Core::open(
        CoreConfig::new(blank.path().join("custody.db"))
            .opening_existing()
            .with_pkarr_relays(vec![relay.url.clone()]),
    )
    .unwrap();
    let out = try_ask(
        &new,
        wire::request::Kind::Restore(restore_request(String::new(), true)),
    );
    match out {
        Ok(wire::response::Kind::Restore(r)) => {
            assert_eq!(r.vaults.len(), 1, "populated second slot did not restore");
            assert_eq!(
                rows(std::path::Path::new(&r.vaults[0].path)),
                rows(&dir.path().join("vault.db"))
            );
        }
        other => panic!("could not restore from populated second slot: {other:?}"),
    }
}

#[test]
fn releasing_one_copy_keeps_its_other_library_location() {
    use centraid_vault::backup::naming::PlaintextHash;
    let folder = tempfile::tempdir().unwrap();
    let p = phone(folder.path());
    let bytes = b"the same photograph in two library items";
    let h = PlaintextHash::of(bytes);
    let owned_file = stage(&p, owned("image/heic", bytes), bytes);
    add_asset(&p, &owned_file, "photo");
    stage(&p, library("image/heic", "asset-one", bytes, false), bytes);
    stage(&p, library("image/heic", "asset-two", bytes, false), bytes);
    let ledger = state(&folder.path().join("vault.db"));
    assert_eq!(
        ledger
            .local_all(&h)
            .unwrap()
            .iter()
            .filter(|r| r.os_ref.is_some())
            .count(),
        2
    );
    let out = ask(
        &p,
        wire::request::Kind::Released(wire::ReleasedRequest {
            locators: vec![wire::ReleasedLocator {
                content_hash: h.as_bytes().to_vec(),
                os_ref: "asset-one".to_owned(),
            }],
            ..Default::default()
        }),
    );
    assert!(matches!(out, wire::response::Kind::Released(_)));
    let kept = ledger.local_all(&h).unwrap();
    assert_eq!(
        kept.iter().filter(|r| r.os_ref.is_some()).count(),
        1,
        "the member removed one of the two library items"
    );
}

#[test]
fn replacement_phone_can_keep_backing_up_to_returning_gateway_after_restart() {
    let (a, b) = (gateway(), gateway());
    let original = tempfile::tempdir().unwrap();
    let p = phone(original.path());
    pair(&p, &a);
    pair(&p, &b);
    note(&p, "baseline before replacement");
    drain(&p, at_home());
    let old_epoch = b.writer(&vault_id()).0;
    b.cable().cut();
    let dest = tempfile::tempdir().unwrap();
    let rr = restore_as_asked(dest.path(), restore_request(a.payload(), true));
    assert_eq!(rr.vaults.len(), 1);
    let file = std::path::PathBuf::from(&rr.vaults[0].path);
    let ledger = state(&file);
    let id = b.spawned.endpoint_id.hex();
    assert!(ledger.gateway(&id).unwrap().unwrap().claim_owed);
    b.cable().mend();
    let first = reopen(&file);
    drain(&first, at_home());
    assert!(b.writer(&vault_id()).0 > old_epoch);
    assert!(!ledger.gateway(&id).unwrap().unwrap().claim_owed);
    drop(first);
    let next = reopen(&file);
    let before = b.writer(&vault_id()).1;
    let a_before = a.writer(&vault_id()).1;
    note(&next, "new after restart");
    drain(&next, at_home());
    assert_ne!(
        a.writer(&vault_id()).1,
        a_before,
        "the restored phone had a new checkpoint"
    );
    assert_ne!(
        b.writer(&vault_id()).1,
        before,
        "the returning gateway must also receive the new checkpoint after restart"
    );
}

#[test]
fn stale_catalog_alongside_newer_intact_packs_stays_in_recovery() {
    use centraid_gateway::server::{Shared, system_clock};
    let g = gateway();
    let d = tempfile::tempdir().unwrap();
    let opcopy = tempfile::tempdir().unwrap();
    let p = phone(d.path());
    pair(&p, &g);
    note(&p, "checkpoint 1");
    drain(&p, at_home());
    let dir = g.spawned.data_dir();
    let records_before = g.objects(&vault_id()).len();
    rusqlite::Connection::open(dir.join("state.db"))
        .unwrap()
        .execute(
            "VACUUM INTO ?1",
            [opcopy.path().join("state.db").to_str().unwrap()],
        )
        .unwrap();
    let packs_before = g.spawned.shared().store().pack_files().unwrap().len();
    note(&p, "checkpoint 2");
    drain(&p, at_home());
    assert!(g.objects(&vault_id()).len() > records_before);
    assert!(g.spawned.shared().store().pack_files().unwrap().len() > packs_before);
    for (file, bytes) in g.files() {
        let rel = file.strip_prefix(dir).unwrap();
        if rel.starts_with("packs") || rel == std::path::Path::new("endpoint.key") {
            let target = opcopy.path().join(rel);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, bytes).unwrap();
        }
    }
    let op = Shared::open(opcopy.path(), system_clock()).unwrap();
    assert!(
        op.is_recovery_mode(),
        "an older nonempty catalog leaves later committed packs unindexed"
    );
    assert_eq!(
        centraid_gateway::server::sweeps::orphans_once(&op).unwrap(),
        0
    );
    let rebuilt = centraid_gateway::server::recovery::rebuild_catalog(&op).unwrap();
    assert!(rebuilt.heads_restored > 0);
    use centraid_gateway::rules::state::State;
    let head = op
        .rules(|gw| gw.state.head(&vault_id()).map_err(Into::into))
        .unwrap()
        .unwrap();
    assert_eq!(
        head.name.as_bytes(),
        g.writer(&vault_id()).1.unwrap().as_bytes()
    );
}

#[test]
fn a_saved_writer_grant_recovers_a_lost_pair_reply_without_moving_the_epoch() {
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    let payload = g.payload();
    let request = |handle: &centraid_core::Handle, saved| {
        let wire::response::Kind::PairPhone(reply) = ask(
            handle,
            wire::request::Kind::PairPhone(wire::PairRequest {
                payload: payload.clone(),
                credentials: Some(wire::WriterCredentials { saved }),
                ..Default::default()
            }),
        ) else {
            panic!("expected pair response")
        };
        reply
    };
    let initial = phone
        .call(&wire::Request {
            kind: Some(wire::request::Kind::PairPhone(wire::PairRequest {
                payload: payload.clone(),
                ..Default::default()
            })),
        })
        .expect("an ordinary request starts credential preparation");
    let Some(wire::response::Kind::PairPhone(prepared)) = initial.kind else {
        panic!("expected a prepare response");
    };
    assert!(prepared.destination.is_none());
    assert_eq!(prepared.credentials_to_store.len(), 1);
    assert!(
        state(&dir.path().join("vault.db"))
            .gateways()
            .unwrap()
            .is_empty()
    );
    let saved = prepared.credentials_to_store;
    let paired = request(&phone, saved.clone());
    assert_eq!(paired.tokens, saved);
    let epoch = g.writer(&vault_id()).0;
    drop(phone);
    let reloaded = reopen(&dir.path().join("vault.db"));
    let repeated = request(&reloaded, saved.clone());
    assert_eq!(repeated.tokens, saved);
    assert_eq!(g.writer(&vault_id()).0, epoch);
}
