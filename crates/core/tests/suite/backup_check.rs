//! CHECK MY BACKUP, AND THE READ-BACK THAT WITHDRAWS A CLAIM, THROUGH THE CORE'S DOORS AGAINST A
//! REAL GATEWAY (#1188, B6, ruling 18; #1209 §6.2 step 7, §7).
//!
//! Each test states what the check says about one device, by counts and verdicts, never by how
//! long it took. The vault is read before and after: a check never touches it.

use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::rules::state::State;
use centraid_media::sealed::{self, Class, PlaintextHash};
use centraid_vault::file::protection::Protection;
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

#[test]
fn an_encrypted_phones_backup_opens() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let _protection = Protection::mount(dir.path(), [7; 32]).expect("mounts");
    let home = dir.path().join("vault");
    let phone = phone(&home);
    pair(&phone, &gateway);
    photos(&phone, 2);
    drain(&phone, at_home());
    assert!(
        !std::fs::read(home.join("vault.db"))
            .expect("reads")
            .starts_with(b"SQLite format 3")
    );

    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
    assert_eq!((device.files_held, device.files_opened), (2, 2));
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

#[test]
fn photos_still_on_their_way_are_not_missing_from_the_backup() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    photos(&phone, 2);
    drain(&phone, at_home());
    let late = bytes_of("a photograph taken later", 40_000);
    let staged = stage(&phone, owned("image/heic", &late), &late);
    add_asset(&phone, &staged, "photo");
    drain(
        &phone,
        wire::DrainRequest {
            records_only: true,
            ..at_home()
        },
    );
    assert!(!originals_backed_up(&phone), "the third photo waits");

    let answer = check(&phone, at_home_check());
    let device = only(&answer);
    assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
    assert_eq!(
        (device.files_held, device.files_missing),
        (2, 0),
        "{device:?}"
    );
    drain(&phone, at_home());
    assert!(originals_backed_up(&phone), "and it is still sent");
}

#[test]
fn a_check_asked_while_a_pass_runs_goes_first_and_the_next_pass_sends_the_rest() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    photos(&phone, 2);
    drain(&phone, at_home());
    for index in 0..12 {
        let bytes = bytes_of(&format!("a later photograph {index}"), 900_000);
        let staged = stage(&phone, owned("image/heic", &bytes), &bytes);
        add_asset(&phone, &staged, "photo");
    }

    std::thread::scope(|scope| {
        let pass = scope.spawn(|| try_drain(&phone, at_home()));
        for _ in 0..3 {
            let answer = check(&phone, at_home_check());
            let device = only(&answer);
            assert_eq!(device.verdict, Verdict::Opens as i32, "{device:?}");
            assert_eq!(device.files_missing, 0, "{device:?}");
        }
        let _ = pass.join().expect("the pass ends");
    });
    drain(&phone, at_home());
    assert!(originals_backed_up(&phone));
    let answer = check(&phone, at_home_check());
    assert_eq!(only(&answer).files_held, 14, "{answer:?}");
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
    add_asset(&phone, &excluded_stage, "video");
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
    assert!(!ledger.blob_was_checked(&small_hash).unwrap());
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
    let conf = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway")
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
        ledger
            .paired_gateway()
            .expect("ledger")
            .expect("paired gateway")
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

#[test]
fn a_clean_gateway_restart_preserves_the_successful_check_and_media_receipts() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    pair(&handle, &home);
    let body = bytes_of("durable original", 24000);
    let staged = stage(&handle, owned("image/jpeg", &body), &body);
    add_asset(&handle, &staged, "photo");
    drain(&handle, at_home());
    let answer = check(&handle, at_home_check());
    assert_eq!(only(&answer).verdict, Verdict::Opens as i32);
    let ledger = state(handle.path());
    let before = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    let home = home.restart();
    drain(&handle, at_home());
    let after = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    assert_eq!(after.conf, before.conf);
    assert_eq!(after.checked_head, before.checked_head);
    assert_eq!(after.checked_ms, before.checked_ms);
    assert!(ledger.blob_confirmed(&PlaintextHash::of(&body)).unwrap());
    assert_eq!(home.spawned.shared().store().knobs().exists_asked(), (0, 0));
    assert!(
        home.spawned.shared().store().knobs().get_names().len()
            <= centraid_vault::backup::engine::SAMPLE_CHUNKS
    );
}

#[test]
fn note_videos_stay_included_but_a_metered_check_never_opens_them() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    pair(&handle, &home);
    let bytes = bytes_of("explicit note video", 48000);
    let staged = stage(&handle, owned("video/mp4", &bytes), &bytes);
    let note = command(
        &handle,
        "note.create",
        &json!({"title":"Video","body":"Attached","format":"plain"}),
        "video-check-note",
    );
    command(
        &handle,
        "note.asset_add",
        &json!({"id":note["id"],"blob":staged.content_hash,"media_type":"video/mp4","name":"video.mp4"}),
        "video-check-attachment",
    );
    drain(&handle, at_home());
    let wifi = check(
        &handle,
        wire::CheckBackupRequest {
            exclude_videos: true,
            ..at_home_check()
        },
    );
    assert_eq!(only(&wifi).files_held, 1);
    let before = home.spawned.shared().store().knobs().get_names().len();
    let cellular = check(
        &handle,
        wire::CheckBackupRequest {
            rule: wire::TransferRule::WifiAndCellularPhotos as i32,
            metered: true,
            ..Default::default()
        },
    );
    assert_eq!(only(&cellular).verdict, Verdict::Opens as i32);
    assert_eq!(
        (only(&cellular).files_held, only(&cellular).files_opened),
        (0, 0)
    );
    let name = chunk_of(&bytes, 0, Class::Originals);
    let reads = home.spawned.shared().store().knobs().get_names();
    assert!(!reads[before..].contains(name.as_bytes()));
    assert!(
        !state(handle.path())
            .blob_was_checked(&PlaintextHash::of(&bytes))
            .unwrap()
    );
}

#[test]
fn only_a_check_for_this_gateway_can_replace_release_evidence() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    pair(&handle, &home);
    let photo = photos(&handle, 1);
    drain(&handle, at_home());
    let hash = PlaintextHash::of(&photo[0]);
    let ledger = state(handle.path());
    assert_eq!(
        only(&check(&handle, at_home_check())).verdict,
        Verdict::Opens as i32
    );
    let other = check(
        &handle,
        wire::CheckBackupRequest {
            gateway_id: "different".to_owned(),
            ..at_home_check()
        },
    );
    assert_eq!(only(&other).gateway_id, "different");
    assert_eq!(only(&other).verdict, Verdict::NotRun as i32);
    assert_eq!(only(&other).not_run, NotRun::NotPaired as i32);
    assert!(ledger.blob_was_checked(&hash).unwrap());
    assert!(
        ledger
            .paired_gateway()
            .unwrap()
            .unwrap()
            .checked_head
            .is_some()
    );
    let postponed = check(
        &handle,
        wire::CheckBackupRequest {
            metered: true,
            ..at_home_check()
        },
    );
    assert_eq!(only(&postponed).not_run, NotRun::WaitingForWifi as i32);
    assert!(!ledger.blob_was_checked(&hash).unwrap());
    assert!(
        ledger
            .paired_gateway()
            .unwrap()
            .unwrap()
            .checked_head
            .is_none()
    );
    assert!(ledger.blob_confirmed(&hash).unwrap());
}

#[test]
fn an_interrupted_verdict_neither_authorizes_release_nor_advances_sampling() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    pair(&handle, &home);
    photos(&handle, 1);
    drain(&handle, at_home());
    let ledger = state(handle.path());
    let gateway = || ledger.paired_gateway().unwrap().unwrap();
    let before = gateway().sample_counter;
    centraid_vault::testdoor::interrupt_backup_verdict(&ledger, true).unwrap();
    assert!(try_ask(&handle, wire::request::Kind::CheckBackup(at_home_check())).is_err());
    assert_eq!(gateway().sample_counter, before);
    assert!(gateway().checked_head.is_none());
    centraid_vault::testdoor::interrupt_backup_verdict(&ledger, false).unwrap();
    assert_eq!(
        only(&check(&handle, at_home_check())).verdict,
        Verdict::Opens as i32
    );
    assert_eq!(gateway().sample_counter, before + 1);
    assert!(gateway().checked_head.is_some());
}

/// The stored pieces of the newest backup's records, its root last.
fn records_of(phone: &centraid_core::Handle) -> Vec<centraid_gateway::rules::ids::Name> {
    use centraid_vault::backup::tree;
    let ledger = state(phone.path());
    let (newest, _) = ledger.paired_gateway().unwrap().unwrap().conf.unwrap();
    let plain = ledger.get_node(&newest).unwrap().unwrap();
    let root = centraid_media::sealed::records_ref(&keys().backup, &newest, &plain)
        .unwrap()
        .try_into()
        .unwrap();
    let mut names = Vec::new();
    tree::visit_records(&ledger, &root, tree::WalkMode::Records, &mut |piece| {
        names.push(centraid_gateway::rules::ids::Name::from_bytes(
            *piece.name.as_bytes(),
        ));
        Ok(true)
    })
    .unwrap();
    names.rotate_left(1);
    names
}

#[test]
fn a_damaged_newest_backup_is_said_until_a_fresh_copy_passes_its_check() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    photos(&phone, 2);
    drain(&phone, at_home());
    let row = |phone: &centraid_core::Handle| status(phone).destinations[0].clone();
    assert_eq!(row(&phone).checked_at_ms, 0);
    check(&phone, at_home_check());
    assert!(row(&phone).checked_at_ms > 0 && !row(&phone).newest_damaged);

    let records = records_of(&phone);
    for piece in [records.first().unwrap(), &records[records.len() / 2]] {
        gateway.spawned.corrupt(&vault_id(), piece).expect("rots");
    }
    let found = check(&phone, at_home_check());
    assert_eq!(only(&found).verdict, Verdict::WontOpen as i32, "{found:?}");
    assert!(row(&phone).newest_damaged);
    assert!(status(&phone).acked_at_ms.is_none(), "the claim is gone");

    gateway.cable().cut();
    check(&phone, at_home_check());
    assert!(row(&phone).newest_damaged, "no answer proves nothing");
    gateway.cable().mend();

    let file = phone.path().to_owned();
    phone.close();
    let phone = reopen(&file);
    assert!(
        row(&phone).newest_damaged,
        "it is still said after a restart"
    );
    drain(&phone, quietly());
    assert!(
        row(&phone).newest_damaged,
        "a pass that sends the pieces again is not a check"
    );

    let answer = drain(
        &phone,
        wire::DrainRequest {
            asked: true,
            ..at_home()
        },
    );
    assert_eq!(answer.stopped, wire::DrainStop::Empty as i32, "{answer:?}");
    assert!(!row(&phone).newest_damaged);
    assert!(status(&phone).acked_at_ms.is_some());
    assert_eq!(
        only(&check(&phone, at_home_check())).verdict,
        Verdict::Opens as i32
    );
}

#[test]
fn back_up_now_replaces_a_damaged_backup_by_itself() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let held = photos(&phone, 2);
    drain(&phone, at_home());
    gateway
        .spawned
        .corrupt(&vault_id(), &chunk_of(&held[0], 0, Class::Originals))
        .expect("a photo rots");
    gateway
        .spawned
        .corrupt(&vault_id(), records_of(&phone).first().unwrap())
        .expect("a record rots");
    check(&phone, at_home_check());
    assert!(status(&phone).destinations[0].newest_damaged);
    drain(
        &phone,
        wire::DrainRequest {
            asked: true,
            ..at_home()
        },
    );
    assert!(!status(&phone).destinations[0].newest_damaged);
    assert!(originals_backed_up(&phone));
}

#[test]
fn a_stop_ends_a_check_that_waits_for_a_read_and_finds_no_damage() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let bytes = bytes_of("a large photograph", 700_000);
    let staged = stage(&phone, owned("image/heic", &bytes), &bytes);
    add_asset(&phone, &staged, "photo");
    drain(&phone, at_home());
    assert!(originals_backed_up(&phone));
    let knobs = home.spawned.shared().store().knobs();
    let large: Vec<_> = home
        .objects(&vault_id())
        .iter()
        .filter(|record| record.size > 600_000)
        .map(|record| *record.name.as_bytes())
        .collect();
    assert!(!large.is_empty(), "the photograph is one large object");

    for over in [0, 600_000] {
        let before = knobs.get_names().len();
        knobs.slow_reads(over, 600_000);
        let checking = {
            let phone = phone.clone();
            std::thread::spawn(move || check(&phone, at_home_check()))
        };
        while knobs.get_names().len() == before
            || over > 0
                && !knobs.get_names()[before..]
                    .iter()
                    .any(|name| large.contains(name))
        {
            assert!(!checking.is_finished(), "it waits for the read");
            std::thread::yield_now();
        }
        check(
            &phone,
            wire::CheckBackupRequest {
                stop: true,
                ..Default::default()
            },
        );
        let answer = checking.join().expect("the check answers");
        assert_eq!(only(&answer).not_run, NotRun::Stopped as i32, "{answer:?}");
        assert!(originals_backed_up(&phone), "a stop is not damage");
    }

    knobs.slow_reads(0, 0);
    let answer = check(&phone, at_home_check());
    assert_eq!(only(&answer).verdict, Verdict::Opens as i32, "{answer:?}");
}
