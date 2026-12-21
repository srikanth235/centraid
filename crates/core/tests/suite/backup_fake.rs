use crate::common;

use std::path::Path;

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::rules::ids::Name as GatewayName;
use centraid_gateway::server::fake::{Condition, Fake, Options, Reseal};
use common::*;
use serde_json::json;

fn fake(runtime: &tokio::runtime::Runtime, data: &Path, condition: Condition) -> Fake {
    let mut options = Options::new(condition);
    options.name = "Office Mac".to_owned();
    runtime
        .block_on(Fake::start(data, options, None))
        .unwrap_or_else(|error| panic!("the fake gateway starts: {error}"))
}

fn note(phone: &centraid_core::Handle, title: &str) {
    command(
        phone,
        "note.create",
        &json!({ "title": title, "body": "a note", "format": "plain" }),
        &format!("note:{title}"),
    );
    drain(phone, at_home());
}

/// A phone that backed up `notes` times to a healthy fake over `data`, then the fake stopped: what
/// a tester has made before running a restore condition over the same directory.
fn backed_up(runtime: &tokio::runtime::Runtime, data: &Path, notes: usize) {
    let healthy = fake(runtime, data, Condition::Healthy);
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair_with(&phone, &healthy.mint_pairing().0.to_json());
    for at in 0..notes {
        note(&phone, &format!("Tides {at}"));
    }
    runtime.block_on(healthy.shutdown());
}

fn code_of(error: &centraid_core::CoreError) -> wire::ErrorCode {
    error.code()
}

/// `cargo xtask backup-fake damaged` (#1273): a gateway whose disk rots a piece after it said it
/// held it. The phone's read-back finds it before the pass ends and sends the piece again, so the
/// piece crosses the cable twice.
#[test]
fn a_piece_rotted_on_the_gateways_disk_is_found_by_the_read_back_and_sent_again() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    let fake = fake(&runtime, data.path(), Condition::Damaged);
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair_with(&phone, &fake.mint_pairing().0.to_json());
    for index in 0..3 {
        let bytes = bytes_of(&format!("a photograph {index}"), 150_000);
        let staged = stage(&phone, owned("image/heic", &bytes), &bytes);
        add_asset(&phone, &staged, "photo");
    }
    let sent_before = fake.gateway().cable().sent();
    let first = drain(&phone, at_home());
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    let id = state(phone.path())
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway")
        .gateway_id
        .clone();
    state(phone.path())
        .set_readback_ms(&id, 0)
        .expect("the next sample is due");
    drain(&phone, quietly());
    let mended = drain(&phone, quietly());
    assert_eq!(mended.stopped, wire::DrainStop::Empty as i32, "{mended:?}");
    assert!(
        fake.gateway().cable().sent() - sent_before >= 4 * 150_000,
        "three photographs and the one that rotted, sent again"
    );
    assert!(
        status(&phone)
            .classes
            .iter()
            .any(|row| row.class == wire::BackupClass::Originals as i32 && row.backed_up)
    );
}

/// `cargo xtask backup-fake restore-none`: every snapshot's root rotted, so no backup the gateway
/// holds opens.
#[test]
fn a_gateway_whose_every_snapshot_rotted_holds_no_backup_that_opens() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    backed_up(&runtime, data.path(), 2);
    let fake = fake(&runtime, data.path(), Condition::RestoreNone);
    let shelf = tempfile::tempdir().expect("a directory");
    let refused =
        try_restore(shelf.path(), &fake.mint_pairing().0.to_json()).expect_err("nothing opens");
    assert_eq!(
        code_of(&refused),
        wire::ErrorCode::BackupUnreadable,
        "{refused}"
    );
}

/// `cargo xtask backup-fake restore-older`: the newest snapshot's root rotted, an older one opens:
/// the restore offers it and restores nothing until the member chooses.
#[test]
fn a_gateway_whose_newest_snapshot_rotted_offers_the_older_one() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    backed_up(&runtime, data.path(), 2);
    let fake = fake(&runtime, data.path(), Condition::RestoreOlder);
    let shelf = tempfile::tempdir().expect("a directory");
    let offered = try_restore(shelf.path(), &fake.mint_pairing().0.to_json())
        .unwrap_or_else(|error| panic!("the restore was refused: {error}"));
    assert!(offered.vaults.is_empty(), "{offered:?}");
    assert_eq!(offered.older_offers.len(), 1, "{offered:?}");
}

/// `cargo xtask backup-fake restore-older` with one snapshot held cannot rot "only the newest":
/// it says why instead of rotting the only one.
#[test]
fn restore_older_over_one_snapshot_says_to_back_up_again() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    backed_up(&runtime, data.path(), 1);
    let mut options = Options::new(Condition::RestoreOlder);
    options.name = "Office Mac".to_owned();
    let refused = runtime
        .block_on(Fake::start(data.path(), options, None))
        .expect_err("one snapshot is not enough");
    assert!(refused.to_string().contains("one snapshot"), "{refused}");
}

/// `cargo xtask backup-fake restore-records` and `restore-photos`: reads answer late, and a
/// restore through them still brings the vault back (a one-millisecond delay stands for the
/// seconds a tester sets).
#[test]
fn a_gateway_that_answers_reads_late_still_restores_the_vault() {
    let _guard = backup_memory_lock();
    for condition in [Condition::RestoreRecords, Condition::RestorePhotos] {
        let runtime = runtime();
        let data = tempfile::tempdir().expect("a directory");
        backed_up(&runtime, data.path(), 1);
        let mut options = Options::new(condition);
        options.delay_ms = 1;
        options.big_bytes = 0;
        let fake = runtime
            .block_on(Fake::start(data.path(), options, None))
            .expect("starts");
        let shelf = tempfile::tempdir().expect("a directory");
        let restored = restore_from(shelf.path(), &fake);
        assert_eq!(restored.vaults.len(), 1, "{}", condition.name());
        fake.release();
    }
}

fn restore_from(shelf: &Path, fake: &Fake) -> wire::RestoreResponse {
    try_restore(shelf, &fake.mint_pairing().0.to_json())
        .unwrap_or_else(|error| panic!("the restore was refused: {error}"))
}

/// `cargo xtask backup-fake rolled-back`, `snapshot` then `rollback`: the data directory goes
/// back to an earlier moment while uploads are refused, so the phone's next pass finds the head
/// gone backwards and cannot mend it; `continue` lets the pass mend it.
#[test]
fn a_gateway_put_back_to_an_earlier_copy_reads_as_rolled_back_until_it_takes_uploads() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    let yesterday = tempfile::tempdir().expect("a directory");
    let first = fake(&runtime, data.path(), Condition::RolledBack);
    let addr = first.gateway().addr;
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let id = pair_with(&phone, &first.mint_pairing().0.to_json())
        .destination
        .expect("a destination")
        .gateway_id;
    note(&phone, "Tides 0");
    runtime.block_on(first.shutdown());
    centraid_gateway::server::fake::keep_copy(data.path(), yesterday.path()).expect("copies");

    let mut options = Options::new(Condition::RolledBack);
    options.bind = addr;
    let second = runtime
        .block_on(Fake::start(data.path(), options.clone(), None))
        .expect("starts again");
    note(&phone, "Tides 1");
    runtime.block_on(second.shutdown());
    centraid_gateway::server::fake::put_back(data.path(), yesterday.path()).expect("puts back");
    let third = runtime
        .block_on(Fake::start(data.path(), options, None))
        .expect("starts again");
    third.refuse_uploads();

    let found = drain(&phone, at_home());
    assert_eq!(found.stopped, wire::DrainStop::Refused as i32, "{found:?}");
    let row = |status: &wire::BackupStatusResponse| {
        status
            .destinations
            .iter()
            .find(|row| row.gateway_id == id)
            .expect("the device")
            .rolled_back
    };
    assert!(row(&status(&phone)));
    third.release();
    let mended = drain(&phone, quietly());
    assert_eq!(mended.stopped, wire::DrainStop::Empty as i32, "{mended:?}");
    assert!(!row(&status(&phone)));
}

/// A gateway its operator froze (`centraid-gateway vault <id8> freeze`) refuses every write as
/// `FROZEN`: the device reads as paused by whoever runs it, never as refusing the backup (#1273).
#[test]
fn a_gateway_its_operator_froze_reads_as_paused_and_not_as_refusing() {
    use centraid_gateway::server::operator::{self, Verb};
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    let first = fake(&runtime, data.path(), Condition::Healthy);
    let addr = first.gateway().addr;
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let id = pair_with(&phone, &first.mint_pairing().0.to_json())
        .destination
        .expect("a destination")
        .gateway_id;
    note(&phone, "Tides 0");
    runtime.block_on(first.shutdown());
    {
        let clock: centraid_gateway::server::Clock = std::sync::Arc::new(|| {
            i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("after the epoch")
                    .as_millis(),
            )
            .expect("fits")
        });
        let shared = centraid_gateway::server::Shared::open(data.path(), clock).expect("opens");
        let pairings = shared
            .rules(|gateway| gateway.pairings())
            .expect("pairings");
        let vault = pairings.first().expect("the phone's vault").vault.vault;
        operator::run(&shared, &vault, Verb::Freeze, false).expect("freezes");
    }
    let mut options = Options::new(Condition::Healthy);
    options.bind = addr;
    let second = runtime
        .block_on(Fake::start(data.path(), options, None))
        .expect("starts again");

    note(&phone, "Tides 1");
    let row = status(&phone)
        .destinations
        .into_iter()
        .find(|row| row.gateway_id == id)
        .expect("the device");
    assert_eq!(
        row.reach_state,
        wire::DestinationReach::Frozen as i32,
        "{row:?}"
    );
    assert_ne!(row.reach, wire::WaitReason::RefusedOther as i32, "{row:?}");
    runtime.block_on(second.shutdown());
}

/// A gateway that stopped answering keeps the time it last answered: a pass that finds it silent
/// does not make it "Reached just now" (#1273).
#[test]
fn a_gateway_that_stops_answering_keeps_the_time_it_last_answered() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    let healthy = fake(&runtime, data.path(), Condition::Healthy);
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let id = pair_with(&phone, &healthy.mint_pairing().0.to_json())
        .destination
        .expect("a destination")
        .gateway_id;
    note(&phone, "Tides 0");
    let seen = |phone: &centraid_core::Handle| {
        status(phone)
            .destinations
            .into_iter()
            .find(|row| row.gateway_id == id)
            .expect("the device")
            .last_seen_ms
    };
    let answered = seen(&phone);
    assert!(answered > 0);
    runtime.block_on(healthy.shutdown());
    std::thread::sleep(std::time::Duration::from_millis(5));

    note(&phone, "Tides 1");
    assert_eq!(seen(&phone), answered);
}

/// `cargo xtask backup-fake restore-newer --words ...`: the newest root says a newer schema than
/// this build writes, so the restore refuses with "from a newer build" and changes nothing.
#[test]
fn a_gateway_holding_a_newer_centraids_backup_refuses_a_restore_as_from_a_newer_build() {
    use centraid_vault::backup::naming::{Name, keys_from_root};
    use centraid_vault::backup::tree::{MAX_NODE_PLAINTEXT_BYTES, Node};

    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    backed_up(&runtime, data.path(), 1);
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("words")
        .seed();
    let keys = centraid_identity::derive::restore_vault_keys(&seed, 0).expect("derives");
    let backup = keys_from_root(keys.root.as_bytes(), &keys.identity.public().to_bytes());
    let mut options = Options::new(Condition::RestoreNewer);
    options.vault_key = Some(keys.identity.signing().clone());
    options.reseal = Some(Reseal(std::sync::Arc::new(move |name, object| {
        let plain = centraid_media::sealed::open_records_named_owned(
            &backup,
            &Name::from_bytes(*name.as_bytes()),
            object.to_vec(),
            MAX_NODE_PLAINTEXT_BYTES,
        )
        .map_err(|error| error.to_string())?;
        let Node::Root(mut root) = Node::decode(&plain).map_err(|error| error.to_string())? else {
            return Err("not a root".to_owned());
        };
        root.user_version += 1;
        let sealed = Node::Root(root)
            .seal(&backup)
            .map_err(|error| error.to_string())?;
        Ok((
            GatewayName::from_bytes(*sealed.name.as_bytes()),
            sealed.object,
        ))
    })));
    let fake = runtime
        .block_on(Fake::start(data.path(), options, None))
        .unwrap_or_else(|error| panic!("the fake gateway starts: {error}"));
    let shelf = tempfile::tempdir().expect("a directory");
    let refused = try_restore(shelf.path(), &fake.mint_pairing().0.to_json())
        .expect_err("a newer build's backup does not open");
    assert_eq!(
        code_of(&refused),
        wire::ErrorCode::BackupFromNewerBuild,
        "{refused}"
    );
}

/// `cargo xtask backup-fake moved-on --words ...` over a directory a phone already backed up to,
/// listening on every interface as the command does: the harness's own claim reaches the gateway
/// it runs, and a phone that pairs again to the vault is read-only at the next epoch.
#[test]
fn moved_on_over_a_directory_that_already_holds_a_backup_claims_the_vault() {
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().expect("a directory");
    backed_up(&runtime, data.path(), 1);
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("words")
        .seed();
    let keys = centraid_identity::derive::restore_vault_keys(&seed, 0).expect("derives");
    let mut options = Options::new(Condition::MovedOn);
    options.arm = centraid_gateway::server::fake::Arm::Now;
    options.bind = "0.0.0.0:0".parse().expect("an address");
    options.vault_key = Some(keys.identity.signing().clone());
    let fake = runtime
        .block_on(Fake::start(data.path(), options, None))
        .unwrap_or_else(|error| panic!("the fake gateway claims the vault: {error}"));
    assert!(fake.armed());
    let epoch = fake
        .gateway()
        .shared()
        .rules(|gateway| gateway.pairings())
        .expect("the gateway lists its pairings")[0]
        .vault
        .writer_epoch;
    assert_eq!(epoch, 2, "another phone took the next writer epoch");
}

#[test]
fn protected_phone_restores_under_a_different_device_key() {
    use centraid_vault::file::protection::Protection;
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().unwrap();
    let gateway = fake(&runtime, data.path(), Condition::Healthy);
    let source = tempfile::tempdir().unwrap();
    let _first = Protection::mount(source.path(), [1; 32]).unwrap();
    let phone = phone(&source.path().join("original"));
    pair_with(&phone, &gateway.mint_pairing().0.to_json());
    note(&phone, "Orchids");
    note(&phone, "Tides");
    let target = tempfile::tempdir().unwrap();
    let _second = Protection::mount(target.path(), [2; 32]).unwrap();
    let result = restore_from(target.path(), &gateway);
    assert_eq!(result.vaults.len(), 1);
    let file = Path::new(&result.vaults[0].path);
    assert!(!std::fs::read(file).unwrap().starts_with(b"SQLite format 3"));
    let vault = centraid_vault::Vault::open(file).unwrap();
    let titles = vault
        .read(|c| Ok(centraid_vault::testdoor::note_titles(c)))
        .unwrap();
    assert_eq!(titles, ["Orchids", "Tides"]);
}

#[test]
fn restore_cannot_replace_a_local_note_after_a_blocked_conversion() {
    use centraid_vault::file::protection::Protection;
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().unwrap();
    backed_up(&runtime, data.path(), 1);
    let gateway = fake(&runtime, data.path(), Condition::Healthy);
    let target = tempfile::tempdir().unwrap();
    let home = target.path().join(keys().home_name());
    let local = phone(&home);
    command(
        &local,
        "note.create",
        &json!({ "title": "Only here", "body": "local", "format": "plain" }),
        "local",
    );
    local.close();
    local.close_file().unwrap();
    let file = home.join("vault.db");
    let obstacle = home.join("vault.db.encrypting");
    std::fs::create_dir(&obstacle).unwrap();
    let before = std::fs::read(&file).unwrap();
    let partial = Protection::mount(target.path(), [7; 32]).unwrap();
    assert!(partial.skipped(&home));
    assert!(std::fs::read(&file).unwrap() == before);
    assert!(before.starts_with(b"SQLite format 3"));
    let refused = try_restore(target.path(), &gateway.mint_pairing().0.to_json())
        .expect_err("a pending conversion must block the restore");
    assert!(
        matches!(refused, centraid_core::CoreError::Unavailable { .. }),
        "{refused}"
    );
    assert!(std::fs::read(&file).unwrap() == before);
    drop(partial);
    std::fs::remove_dir(obstacle).unwrap();
    let _guard = Protection::mount(target.path(), [7; 32]).unwrap();
    let vault = centraid_vault::Vault::open(&file).unwrap();
    let titles = vault
        .read(|c| Ok(centraid_vault::testdoor::note_titles(c)))
        .unwrap();
    assert_eq!(titles, ["Only here"]);
}

#[test]
fn restore_replaces_damaged_encrypted_database_and_reopens_under_the_device_secret() {
    use centraid_vault::file::protection::Protection;
    let _guard = backup_memory_lock();
    let runtime = runtime();
    let data = tempfile::tempdir().unwrap();
    backed_up(&runtime, data.path(), 1);
    let gateway = fake(&runtime, data.path(), Condition::Healthy);
    let target = tempfile::tempdir().unwrap();
    let guard = Protection::mount(target.path(), [7; 32]).unwrap();
    let home = target.path().join(keys().home_name());
    std::fs::create_dir_all(&home).unwrap();
    let file = home.join("vault.db");
    let broken = centraid_vault::Vault::create(&file).unwrap();
    broken.found("Original", "Owner").unwrap();
    broken.finish().unwrap();
    let mut data = std::fs::read(&file).unwrap();
    data[..4096].fill(0xa5);
    std::fs::write(&file, data).unwrap();
    let result = restore_from(target.path(), &gateway);
    assert_eq!(Path::new(&result.vaults[0].path), file);
    drop(guard);
    assert!(centraid_vault::Vault::open(&file).is_err());
    let _mounted = Protection::mount(target.path(), [7; 32]).unwrap();
    let restored = centraid_vault::Vault::open(file).unwrap();
    let titles = restored
        .read(|c| Ok(centraid_vault::testdoor::note_titles(c)))
        .unwrap();
    assert_eq!(titles, ["Tides 0"]);
}
