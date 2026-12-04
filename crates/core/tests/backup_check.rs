//! CHECK MY BACKUP, AND THE READ-BACK THAT WITHDRAWS A CLAIM, THROUGH THE CORE'S DOORS AGAINST A
//! REAL GATEWAY (#1188, B6, ruling 18; #1209 §6.2 step 7, §7).
//!
//! Each test states what the check says about one device, by counts and verdicts, never by how
//! long it took. The vault is read before and after: a check never touches it.

mod common;

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::rules::state::State;
use centraid_media::sealed::{self, Class, PlaintextHash};
use serde_json::json;
use wire::device_check::{NotRun, Verdict};

use common::*;

fn photos(handle: &centraid_core::Handle, count: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|index| {
            let bytes = bytes_of(&format!("a photograph {index}"), 40_000);
            let staged = stage(handle, owned("image/heic", &bytes), &bytes);
            add_asset(handle, &staged, "photo");
            bytes
        })
        .collect()
}

fn check(
    handle: &centraid_core::Handle,
    request: wire::CheckBackupRequest,
) -> wire::CheckBackupResponse {
    match ask(handle, wire::request::Kind::CheckBackup(request)) {
        wire::response::Kind::CheckBackup(answer) => answer,
        other => panic!("not a check answer: {other:?}"),
    }
}

fn at_home_check() -> wire::CheckBackupRequest {
    wire::CheckBackupRequest {
        rule: wire::TransferRule::WifiOnly as i32,
        ..Default::default()
    }
}

fn only(answer: &wire::CheckBackupResponse) -> &wire::DeviceCheck {
    assert_eq!(answer.devices.len(), 1, "{answer:?}");
    &answer.devices[0]
}

fn originals_backed_up(handle: &centraid_core::Handle) -> bool {
    status(handle)
        .classes
        .iter()
        .find(|class| class.class == wire::BackupClass::Originals as i32)
        .is_some_and(|class| class.backed_up)
}

/// **A BACKUP THAT OPENS SAYS SO, WITH THE FILES IT HOLDS AND THE SAMPLE IT OPENED, AND THE VAULT
/// IS NOT TOUCHED.** The scratch copy is gone afterwards.
#[test]
fn a_backup_that_opens_is_counted_and_the_vault_is_left_alone() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("vault.db");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    photos(&phone, 5);
    drain(&phone, at_home());
    let before = rows(&path);

    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
    assert_eq!(device.files_held, 5, "{device:?}");
    assert_eq!(
        device.files_opened, 5,
        "every file is inside the sample: {device:?}"
    );
    assert_eq!((device.files_missing, device.files_damaged), (0, 0));
    assert_eq!(rows(&path), before, "a check never touches the vault");
    assert!(
        originals_backed_up(&phone),
        "an honest check withdraws nothing"
    );
    assert!(
        !phone.plane().scratch_dir().exists()
            || std::fs::read_dir(phone.plane().scratch_dir())
                .expect("lists")
                .next()
                .is_none(),
        "the spare copy is removed on every path out"
    );
}

/// **A DAMAGED CHUNK FAILS THE LINE AND IS OWED AGAIN**: the check names the file, the gateway
/// is told to free the damaged name, every claim for the device is withdrawn, and the next pass
/// sends the chunk again.
#[test]
fn a_damaged_chunk_fails_the_line_and_is_owed_again() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let held = photos(&phone, 3);
    drain(&phone, at_home());
    let chunk = chunk_of(&held[1], 0, Class::Originals);
    gateway
        .spawned
        .corrupt(&vault_id(), &chunk)
        .expect("a bit flips");

    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::DamagedFile as i32, "{device:?}");
    assert_eq!(device.files_damaged, 1, "{device:?}");
    assert!(!originals_backed_up(&phone), "the claim is withdrawn");

    // The next pass is a recovery pass: it frees the damaged name, sends the chunk again, and
    // the check is clean.
    let again = drain(&phone, at_home());
    assert_eq!(again.stopped, wire::DrainStop::Empty as i32, "{again:?}");
    assert!(originals_backed_up(&phone));
    assert_eq!(
        only(&check(&phone, at_home_check())).verdict,
        Verdict::Opens as i32
    );
}

/// **A CHUNK THE GATEWAY LOST IS A MISSING FILE**, counted by name, and sent again.
#[test]
fn a_chunk_the_gateway_lost_is_a_missing_file_and_is_sent_again() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let held = photos(&phone, 3);
    drain(&phone, at_home());
    gateway
        .spawned
        .lose(&vault_id(), &chunk_of(&held[0], 0, Class::Originals))
        .expect("the gateway loses it");

    let device = check(&phone, at_home_check());
    let device = only(&device);
    assert_eq!(device.verdict, Verdict::MissingFiles as i32, "{device:?}");
    assert_eq!(device.files_missing, 1);
    assert!(!originals_backed_up(&phone));
    let commits = gateway.spawned.commit_order().len();
    drain(&phone, at_home());
    assert_eq!(
        gateway.spawned.commit_order().len() - commits,
        1,
        "the lost chunk is the only object sent: nothing else was owed"
    );
    assert_eq!(
        only(&check(&phone, at_home_check())).verdict,
        Verdict::Opens as i32
    );
}

/// **A READ-BACK THAT FINDS A ROTTED CHUNK WITHDRAWS THE CLAIM** (E10): the pass samples what the
/// gateway is said to hold, and the one after it sends the chunk again.
#[test]
fn a_pass_reads_back_a_sample_and_finds_a_chunk_a_gateway_damaged() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let held = photos(&phone, 3);
    drain(&phone, at_home());
    // The first pass of a gateway does not read back until it is whole; this one is.
    let chunk = chunk_of(&held[2], 0, Class::Originals);
    gateway
        .spawned
        .corrupt(&vault_id(), &chunk)
        .expect("a bit flips");

    let gateway_id = state(phone.path()).gateways().expect("gateway")[0]
        .gateway_id
        .clone();
    state(phone.path())
        .set_readback_ms(&gateway_id, 0)
        .expect("the next background sample is due");
    drain(&phone, quietly());
    assert!(
        !originals_backed_up(&phone),
        "the read-back found it and withdrew the claim"
    );
    let mended = drain(&phone, quietly());
    assert_eq!(mended.stopped, wire::DrainStop::Empty as i32, "{mended:?}");
    assert!(originals_backed_up(&phone));
    assert_eq!(
        only(&check(&phone, at_home_check())).verdict,
        Verdict::Opens as i32
    );
}

/// **A DEVICE THAT CANNOT BE CHECKED SAYS WHY AND IS NO PASS**: a gateway that does not answer, a
/// rule that keeps files off a metered link, and too little room for the spare copy.
#[test]
fn a_device_that_cannot_be_checked_says_why_and_is_no_pass() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    photos(&phone, 2);
    drain(&phone, at_home());

    let metered = check(
        &phone,
        wire::CheckBackupRequest {
            metered: true,
            ..at_home_check()
        },
    );
    assert_eq!(
        only(&metered).not_run,
        NotRun::WaitingForWifi as i32,
        "{metered:?}"
    );

    phone.pretend_free_bytes(Some(0));
    let cramped = check(&phone, at_home_check());
    assert_eq!(
        only(&cramped).not_run,
        NotRun::NeedsSpace as i32,
        "{cramped:?}"
    );
    phone.pretend_free_bytes(None);

    gateway.cable().cut();
    let away = check(&phone, at_home_check());
    assert_eq!(only(&away).not_run, NotRun::DidNotAnswer as i32, "{away:?}");
    gateway.cable().mend();
    assert_eq!(
        only(&check(&phone, at_home_check())).verdict,
        Verdict::Opens as i32
    );
}

/// **A DEVICE NEVER BACKED UP HAS NOTHING TO OPEN.**
#[test]
fn a_device_never_backed_up_has_nothing_to_open() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let answer = check(&phone, at_home_check());
    assert_eq!(
        only(&answer).not_run,
        NotRun::NoBackupYet as i32,
        "{answer:?}"
    );
}

#[test]
fn a_check_uses_every_owner_and_preserves_unrelated_media_receipts() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("phone directory");
    let phone = phone(dir.path());
    let still = bytes_of("shared photo and note video bytes", 24_000);
    let staged = stage(&phone, owned("image/jpeg", &still), &still);
    let motion = bytes_of("the paired Live Photo motion", 32_000);
    let motion_stage = stage(&phone, owned("video/quicktime", &motion), &motion);
    let motion_hash = PlaintextHash::from_hex(&motion_stage.content_hash).expect("motion hash");
    command(
        &phone,
        "photo.add",
        &json!({
            "blob":staged.content_hash,
            "size":staged.byte_size,
            "media_type":"image/jpeg",
            "motion_blob":motion_stage.content_hash,
            "motion_size":motion_stage.byte_size,
        }),
        "paired-live-photo",
    );
    let note = command(
        &phone,
        "note.create",
        &json!({"title":"Shared original","body":"A video attachment","format":"plain"}),
        "shared-original-note",
    )["id"]
        .as_str()
        .expect("note id")
        .to_owned();
    command(
        &phone,
        "note.asset_add",
        &json!({"id":note,"blob":staged.content_hash,"name":"shared.mp4","media_type":"video/mp4"}),
        "attach-shared-video",
    );
    let excluded = bytes_of("a standalone note video", 48_000);
    let excluded_stage = stage(&phone, owned("video/mp4", &excluded), &excluded);
    command(
        &phone,
        "note.asset_add",
        &json!({"id":note,"blob":excluded_stage.content_hash,"name":"excluded.mp4","media_type":"video/mp4"}),
        "attach-excluded-video",
    );
    let gateway_id = pair(&phone, &gateway)
        .destination
        .expect("paired gateway")
        .gateway_id;
    drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    let still_hash = PlaintextHash::of(&still);
    let excluded_hash = PlaintextHash::of(&excluded);
    let ledger = state(phone.path());
    let confirmed = ledger
        .gateway(&gateway_id)
        .expect("gateway ledger")
        .expect("paired")
        .conf;
    let request = wire::CheckBackupRequest {
        exclude_videos: true,
        ..at_home_check()
    };
    let answer = check(&phone, request.clone());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
    assert_eq!((device.files_held, device.files_opened), (2, 2));
    assert!(ledger.blob_confirmed(&still_hash).expect("shared still"));
    assert!(ledger.blob_confirmed(&motion_hash).expect("paired motion"));
    assert!(
        !ledger
            .blob_confirmed(&excluded_hash)
            .expect("excluded video")
    );
    gateway
        .spawned
        .lose(&vault_id(), &chunk_of(&still, 0, Class::Originals))
        .expect("gateway loses shared chunk");
    let answer = check(&phone, request);
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::MissingFiles as i32, "{device:?}");
    assert_eq!((device.files_missing, device.files_held), (1, 1));
    assert!(!ledger.blob_confirmed(&still_hash).expect("lost still"));
    assert!(ledger.blob_confirmed(&motion_hash).expect("intact motion"));
    assert!(
        !ledger
            .blob_confirmed(&excluded_hash)
            .expect("excluded video")
    );
    assert_eq!(
        ledger
            .gateway(&gateway_id)
            .expect("gateway ledger")
            .expect("paired")
            .conf,
        confirmed,
        "one missing original never withdraws the records acknowledgement"
    );
}

#[test]
fn a_damaged_large_manifest_repairs_without_withdrawing_other_receipts() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("phone directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let small = photos(&phone, 1).remove(0);
    let large = bytes_of("a large original with a damaged manifest", 9 * 1024 * 1024);
    let staged = stage(&phone, owned("image/jpeg", &large), &large);
    add_asset(&phone, &staged, "photo");
    drain(&phone, at_home());
    let head = || {
        gateway
            .spawned
            .shared()
            .rules(|rules| Ok(rules.state.head(&vault_id())?.expect("signed head")))
            .expect("gateway head")
    };
    let original_head = head();
    let small_hash = PlaintextHash::of(&small);
    let large_hash = PlaintextHash::of(&large);
    let name = sealed::manifest_name(&keys().backup, &large_hash);
    gateway
        .spawned
        .corrupt(
            &vault_id(),
            &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
        )
        .expect("manifest ciphertext is damaged");
    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::DamagedFile as i32, "{device:?}");
    assert_eq!((device.files_damaged, device.files_held), (1, 1));
    let ledger = state(phone.path());
    assert!(
        ledger
            .blob_confirmed(&small_hash)
            .expect("intact small file")
    );
    assert!(
        !ledger
            .blob_confirmed(&large_hash)
            .expect("damaged large file")
    );
    let conf = ledger.gateways().expect("gateway")[0]
        .conf
        .map(|(name, _)| name);
    let repaired = drain(&phone, at_home());
    assert_eq!(
        repaired.stopped,
        wire::DrainStop::Empty as i32,
        "{repaired:?}"
    );
    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
    assert_eq!((device.files_held, device.files_opened), (2, 2));
    assert!(
        ledger
            .blob_confirmed(&large_hash)
            .expect("repaired large file")
    );
    assert_eq!(
        ledger.gateways().expect("gateway")[0]
            .conf
            .map(|(name, _)| name),
        conf
    );
    assert_eq!(
        head(),
        original_head,
        "repair never signs another records head"
    );
}

#[test]
fn a_check_pages_every_signed_blob_and_keeps_its_sample_bounded() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("phone directory");
    let phone = phone(dir.path());
    phone
        .with_vault(|vault| Ok(centraid_vault::testdoor::seed_backup_files(vault, 1_001)?))
        .expect("real fixture files");
    pair(&phone, &gateway);
    drain(&phone, at_home());
    let asked_before = gateway.spawned.exists_asked();
    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
    assert_eq!(device.files_held, 1_001);
    assert_eq!(
        device.files_opened,
        centraid_core::phone::check::SAMPLE_FILES as u64
    );
    assert_eq!(device.checked_bytes, 4 * device.files_opened);
    let asked_after = gateway.spawned.exists_asked();
    assert_eq!(
        (
            asked_after.0 - asked_before.0,
            asked_after.1 - asked_before.1
        ),
        (3, 1_001),
        "every required hash is checked in bounded metadata pages"
    );
    for index in [0_u32, 1_000] {
        gateway
            .spawned
            .lose(
                &vault_id(),
                &chunk_of(&index.to_be_bytes(), 0, Class::Originals),
            )
            .expect("a separated fixture chunk is lost");
    }
    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::MissingFiles as i32, "{device:?}");
    assert_eq!((device.files_missing, device.files_held), (2, 999));
    assert!(device.files_opened <= centraid_core::phone::check::SAMPLE_FILES as u64);
    let ledger = state(phone.path());
    for index in [0_u32, 1_000] {
        assert!(
            !ledger
                .blob_confirmed(&PlaintextHash::of(&index.to_be_bytes()))
                .expect("missing receipt")
        );
    }
    assert!(
        ledger
            .blob_confirmed(&PlaintextHash::of(&500_u32.to_be_bytes()))
            .expect("intact receipt")
    );
}
