//! Backup and recovery guarantees exercised through the phone protocol and real gateways.

use crate::common;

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
fn the_latest_member_edit_survives_repeated_backups_and_reopen() {
    use centraid_gateway::rules::state::State;

    let home = gateway();
    let original = tempfile::tempdir().unwrap();
    let first = phone(original.path());
    pair(&first, &home);
    note(&first, "baseline");
    drain(&first, at_home());
    let head = || {
        home.spawned
            .shared()
            .rules(|rules| Ok(rules.state.head(&vault_id())?.expect("head")))
            .expect("signed head")
    };
    let baseline = head();
    for _ in 0..3 {
        drain(&first, at_home());
    }
    assert_eq!(
        head().name,
        baseline.name,
        "idle backups preserve the checkpoint"
    );
    let mut previous = baseline;
    for i in 0..3 {
        note(&first, &format!("edit {i}"));
        drain(&first, at_home());
        let next = head();
        assert_eq!(next.epoch, previous.epoch);
        assert!(next.writes > previous.writes);
        assert_eq!(next.prev, Some(previous.name));
        previous = next;
    }
    let file = first.path().to_owned();
    drop(first);
    let reopened = reopen(&file);
    note(&reopened, "final edit after restart");
    drain(&reopened, at_home());
    assert!(head().writes > previous.writes);
    assert_eq!(head().prev, Some(previous.name));
    let new_dir = tempfile::tempdir().unwrap();
    let out = restore_as_asked(new_dir.path(), restore_request(home.payload(), true));
    assert_eq!(out.vaults.len(), 1, "{out:?}");
    assert!(out.unproven_newest.is_empty());
    assert_eq!(
        rows(std::path::Path::new(&out.vaults[0].path)),
        rows(&file),
        "the replacement phone recovers the latest member edit"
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
fn phrase_only_restore_reaches_the_single_populated_slot_zero() {
    use centraid_core::{Core, CoreConfig};
    use centraid_gateway::client::pkarr::{pkarr_client_with_relays, publish_discovery_slot};
    use centraid_gateway::rules::discovery::{DISCOVERY_VERSION, DiscoverySlot};
    use centraid_gateway::server::harness::LocalPkarrRelay;

    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let original = phone(dir.path());
    pair(&original, &home);
    note(&original, "reachable member edit");
    drain(&original, at_home());
    assert!(home.writer(&vault_id()).1.is_some());
    let relay = LocalPkarrRelay::spawn();
    let client = pkarr_client_with_relays(&[&relay.url]).unwrap();
    let addr = home.spawned.payload();
    let value = DiscoverySlot {
        v: DISCOVERY_VERSION,
        slot: 0,
        updated_ms: 1800000000000,
        active: true,
        gw: addr.gw,
        relay_custom: false,
        relay: addr.relay,
        addrs: addr.addrs,
    };
    home.runtime
        .block_on(publish_discovery_slot(
            keys().backup.k_backup(),
            &value,
            &client,
        ))
        .unwrap();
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
            assert_eq!(r.vaults.len(), 1, "slot zero did not restore");
            assert_eq!(
                rows(std::path::Path::new(&r.vaults[0].path)),
                rows(&dir.path().join("vault.db"))
            );
        }
        other => panic!("could not restore from slot zero: {other:?}"),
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
fn a_replacement_phone_keeps_its_writer_grant_across_offline_restart() {
    let home = gateway();
    let original = tempfile::tempdir().unwrap();
    let old = phone(original.path());
    let id = pair(&old, &home).destination.expect("gateway").gateway_id;
    note(&old, "baseline before replacement");
    drain(&old, at_home());
    let old_epoch = home.writer(&vault_id()).0;
    let dest = tempfile::tempdir().unwrap();
    let restored = restore_as_asked(dest.path(), restore_request(home.payload(), true));
    assert_eq!(restored.vaults.len(), 1);
    let file = std::path::PathBuf::from(&restored.vaults[0].path);
    let replacement_epoch = home.writer(&vault_id()).0;
    assert_eq!(replacement_epoch, old_epoch + 1);
    let ledger = state(&file);
    assert!(!ledger.gateway(&id).unwrap().unwrap().claim_owed);
    let fenced = try_drain(&old, at_home()).expect_err("the superseded phone is fenced");
    assert_eq!(fenced.code(), wire::ErrorCode::VaultMoved);
    assert!(status(&old).frozen);
    assert_eq!(
        state(old.path()).gateway(&id).unwrap().unwrap().moved_epoch,
        Some(replacement_epoch),
        "the superseded phone verifies its moved claim"
    );
    home.cable().cut();
    let first = reopen(&file);
    let before = home.writer(&vault_id()).1;
    note(&first, "created while the gateway is away");
    let pending = drain(&first, at_home());
    assert_eq!(
        pending.stopped,
        wire::DrainStop::Unreachable as i32,
        "{pending:?}"
    );
    assert!(status(&first).pending_writes > 0);
    assert_eq!(home.writer(&vault_id()).1, before);
    drop(first);
    home.cable().mend();
    let next = reopen(&file);
    let resumed = drain(&next, at_home());
    assert_eq!(
        resumed.stopped,
        wire::DrainStop::Empty as i32,
        "{resumed:?}"
    );
    assert_eq!(home.writer(&vault_id()).0, replacement_epoch);
    assert_ne!(home.writer(&vault_id()).1, before);
    assert_eq!(status(&next).pending_writes, 0);
    assert!(!ledger.gateway(&id).unwrap().unwrap().claim_owed);
    let before = home.writer(&vault_id()).1;
    note(&next, "new after restart");
    drain(&next, at_home());
    assert_ne!(
        home.writer(&vault_id()).1,
        before,
        "the restored phone continues publishing with its saved writer grant"
    );
    assert_eq!(home.writer(&vault_id()).0, replacement_epoch);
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
            .paired_gateway()
            .unwrap()
            .is_none()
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
