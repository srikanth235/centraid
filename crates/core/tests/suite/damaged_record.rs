use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::phone::link::GatewayStore;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_gateway::server::harness::pair_read;
use centraid_media::sealed::Name;
use centraid_vault::backup::restore::Restore;
use centraid_vault::backup::state::{DeviceState, Gateway as Row};
use centraid_vault::backup::store::Store;
use centraid_vault::clock::{ClockIds, FixedClock};
use serde_json::json;

use common::*;

const DAY_MS: i64 = 86_400_000;

fn note(handle: &Handle, title: &str) {
    command(
        handle,
        "note.create",
        &json!({ "title": title, "body": "a note", "format": "plain" }),
        &format!("note:{title}"),
    );
}

fn now() -> Arc<FixedClock> {
    Arc::new(FixedClock::at(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock")
            .as_millis() as i64,
    ))
}

fn clocked(config: CoreConfig, clock: &Arc<FixedClock>) -> CoreConfig {
    config.with_clock(
        clock.clone(),
        Arc::new(ClockIds::new(Box::new(clock.clone()))),
    )
}

fn reopen_at(path: &Path, clock: &Arc<FixedClock>) -> Handle {
    let handle = Core::open(clocked(
        CoreConfig::new(path)
            .with_seed(seed(), 0)
            .with_pkarr_relays(Vec::new()),
        clock,
    ))
    .expect("the vault opens whatever its backup record is");
    handle
        .open_own_bytes(path.with_extension("bytes"))
        .expect("the store opens");
    hand_over_tokens(&handle);
    handle
}

fn damage(path: &Path) -> Vec<u8> {
    let record = DeviceState::path_for(path);
    let mut bytes = std::fs::read(&record).expect("the record is there");
    for byte in &mut bytes[..4096] {
        *byte = 0xa5;
    }
    std::fs::write(&record, &bytes).expect("writes");
    assert!(DeviceState::is_damaged(&record));
    bytes
}

fn aside(path: &Path) -> PathBuf {
    DeviceState::path_for(path).with_added_extension("damaged")
}

fn assert_restores(gateway: &Gateway, root: &Name, expected: &Rows, photo: &[u8]) {
    let keys = keys();
    let grant = gateway
        .runtime
        .block_on(pair_read(
            &gateway.spawned.first_contact(),
            keys.vault.identity.signing(),
            "test-reader",
        ))
        .expect("a read grant");
    let payload = gateway.spawned.payload();
    let store = GatewayStore::for_gateway(
        &Row::paired(
            payload.gw.hex(),
            payload.addrs.clone(),
            payload.relay.clone(),
            false,
            "a reader".to_owned(),
            1,
            0,
        ),
        grant.token,
        keys.vault.identity.signing(),
        gateway.runtime.handle(),
    )
    .expect("a store");
    let stores: [&dyn Store; 1] = [&store];
    let restore = Restore::open(&keys.backup, &stores, root).expect("the backup opens");
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("vault.db");
    restore.records(&file).expect("its records come back");
    assert_eq!(&rows(&file), expected, "row for row");
    let entry = restore
        .entries()
        .expect("its files are listed")
        .into_iter()
        .find(|entry| entry.h.as_bytes() == blake3::hash(photo).as_bytes())
        .expect("the photo is in it");
    let mut back = Vec::new();
    restore
        .blob_to(&entry, &mut back)
        .expect("the photo comes back");
    assert_eq!(back, photo);
}

type Rows = std::collections::BTreeMap<String, Vec<String>>;

fn refused_as(handle: &Handle, kind: wire::request::Kind) -> wire::ErrorCode {
    try_ask(handle, kind).expect_err("it is refused").code()
}

#[test]
fn a_damaged_backup_record_is_set_up_again_and_the_old_backup_stays_until_the_new_one_is_whole() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let clock = now();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone_with(dir.path(), |config| clocked(config, &clock));
    let path = phone.path().to_path_buf();
    let id = pair(&phone, &gateway)
        .destination
        .expect("paired")
        .gateway_id;
    note(&phone, "Before");
    let photo = bytes_of("the only copy but one", 300_000);
    let staged = stage(&phone, owned("image/heic", &photo), &photo);
    add_asset(&phone, &staged, "photo");
    drain(&phone, at_home());
    let (epoch, old_root) = gateway.writer(&vault_id());
    let old_root = old_root.expect("a backup");
    let backed_up = rows(&path);
    let held = gateway.held(&vault_id());
    drop(phone);
    let damaged = damage(&path);

    let phone = reopen_at(&path, &clock);
    for _ in 0..2 {
        let told = status(&phone);
        assert!(told.record_damaged, "{told:?}");
        assert!(told.destinations.is_empty());
        assert!(told.first_item_ms.is_some());
    }
    assert_eq!(
        refused_as(&phone, wire::request::Kind::Drain(at_home())),
        wire::ErrorCode::NoVault,
        "a pass has no gateway, and the vault is not blamed"
    );
    note(&phone, "While damaged");
    let added = bytes_of("a photo added while damaged", 50_000);
    let added_staged = stage(&phone, owned("image/heic", &added), &added);
    add_asset(&phone, &added_staged, "photo");
    let small = bytes_of("its preview", 2_000);
    stage(&phone, thumb_of(&added_staged, &small), &small);
    assert_eq!(
        std::fs::read(DeviceState::path_for(&path)).expect("reads"),
        damaged,
        "nothing changes by itself"
    );
    assert!(!aside(&path).exists());
    assert_eq!(gateway.writer(&vault_id()), (epoch, Some(old_root)));
    assert_eq!(gateway.held(&vault_id()), held);
    assert_restores(&gateway, &old_root, &backed_up, &photo);

    let mine = rows(&path);
    pair(&phone, &gateway);
    assert_eq!(rows(&path), mine, "the vault is untouched");
    assert_eq!(std::fs::read(aside(&path)).expect("kept"), damaged);
    let fresh = status(&phone);
    assert!(!fresh.record_damaged);
    assert_eq!(fresh.destinations.len(), 1);
    assert_eq!(
        fresh.acked_at_ms, None,
        "nothing is backed up yet: {fresh:?}"
    );
    assert_eq!(gateway.writer(&vault_id()), (epoch + 1, Some(old_root)));
    assert_restores(&gateway, &old_root, &backed_up, &photo);

    let late = bytes_of("a photo the phone cannot read just now", 40_000);
    let late_staged = stage(&phone, owned("image/heic", &late), &late);
    add_asset(&phone, &late_staged, "photo");
    let late_file = centraid_blobs::ByteStore::open(path.with_extension("bytes"))
        .expect("the store")
        .path_for(centraid_blobs::ContentHash::parse_hex(&late_staged.content_hash).expect("hash"));
    std::fs::write(&late_file, bytes_of("something else", 40_000)).expect("writes");
    for title in ["After", "Later"] {
        note(&phone, title);
        drain(&phone, at_home());
    }
    assert_ne!(gateway.writer(&vault_id()).1, Some(old_root));
    gateway.spawned.advance_clock(2 * DAY_MS);
    clock.advance_ms(2 * DAY_MS);
    collect(&phone, &id);
    assert!(status(&phone).destinations[0].behind_files > 0);
    assert!(gateway.held(&vault_id()).contains(&old_root));
    assert_restores(&gateway, &old_root, &backed_up, &photo);
    assert!(aside(&path).exists(), "the new backup is not whole yet");

    std::fs::write(&late_file, &late).expect("it can be read again");
    stage(&phone, owned("image/heic", &late), &late);
    drain(&phone, at_home());
    let whole = status(&phone);
    assert_eq!(whole.destinations[0].behind_files, 0, "{whole:?}");
    assert!(!aside(&path).exists(), "the damaged record goes");
    assert_eq!(
        state(&path).pinned_checkpoints(&id).expect("reads"),
        Vec::<Name>::new()
    );
    let new_root = gateway.writer(&vault_id()).1.expect("a backup");
    assert_restores(&gateway, &new_root, &rows(&path), &photo);
    collect(&phone, &id);
    assert!(
        !gateway.held(&vault_id()).contains(&old_root),
        "from here the old one is kept no longer than any other"
    );
}

fn collect(phone: &Handle, id: &str) {
    state(phone.path())
        .update_gateway_notes(id, |notes| notes.collected_ms = 1)
        .expect("the last collection was long ago");
    let mut passes = 0;
    while state(phone.path())
        .gateway(id)
        .expect("ledger")
        .expect("paired")
        .notes
        .collected_ms
        == 1
    {
        passes += 1;
        assert!(passes <= 40, "the collection walk finishes");
        drain(phone, quietly());
    }
}

#[test]
fn a_record_damaged_past_its_first_page_is_told_too() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let path = phone.path().to_path_buf();
    pair(&phone, &gateway);
    note(&phone, "Before");
    drain(&phone, at_home());
    drop(phone);
    let record = DeviceState::path_for(&path);
    let mut bytes = std::fs::read(&record).expect("the record is there");
    for byte in &mut bytes[4096..] {
        *byte = 0xa5;
    }
    std::fs::write(&record, &bytes).expect("writes");

    let phone = reopen(&path);
    assert!(status(&phone).record_damaged);
    pair(&phone, &gateway);
    assert!(!status(&phone).record_damaged);
    assert!(drain(&phone, at_home()).acked_at_ms.is_some());
}

#[test]
fn a_record_that_is_only_busy_is_not_called_damaged() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let other = state(phone.path());
    other
        .connection()
        .execute_batch("BEGIN EXCLUSIVE")
        .expect("another writer has it");
    let _ = try_ask(&phone, wire::request::Kind::Drain(at_home()));
    other
        .connection()
        .execute_batch("ROLLBACK")
        .expect("it lets go");
    let told = status(&phone);
    assert!(!told.record_damaged);
    assert_eq!(told.destinations.len(), 1);
    assert!(!aside(phone.path()).exists());
}

#[test]
fn a_phone_another_one_replaced_stays_replaced_when_its_record_is_damaged() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let old = phone(dir.path());
    let path = old.path().to_path_buf();
    pair(&old, &gateway);
    note(&old, "Before");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let new = reopen(&PathBuf::from(
        &restore(new_dir.path(), &gateway).vaults[0].path,
    ));
    note(&old, "Only on the old phone");
    drop(old);
    let damaged = damage(&path);
    let writer = gateway.writer(&vault_id());

    let old = reopen(&path);
    assert!(status(&old).record_damaged);
    let refused = refused_as(
        &old,
        wire::request::Kind::PairPhone(wire::PairRequest {
            payload: gateway.payload(),
            ..Default::default()
        }),
    );
    assert_eq!(refused, wire::ErrorCode::VaultMoved);
    assert_eq!(gateway.writer(&vault_id()), writer, "nothing was claimed");
    let told = status(&old);
    assert!(told.frozen && !told.record_damaged, "{told:?}");
    assert_eq!(std::fs::read(aside(&path)).expect("kept"), damaged);
    note(&new, "The new phone goes on");
    assert!(drain(&new, at_home()).acked_at_ms.is_some());
}

#[test]
fn a_pairing_that_fails_leaves_the_damaged_record_where_it_is() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let path = phone.path().to_path_buf();
    pair(&phone, &gateway);
    note(&phone, "Before");
    drain(&phone, at_home());
    drop(phone);
    let damaged = damage(&path);
    let phone = reopen(&path);
    gateway.cable().cut();
    try_ask(
        &phone,
        wire::request::Kind::PairPhone(wire::PairRequest {
            payload: gateway.payload(),
            ..Default::default()
        }),
    )
    .expect_err("nobody answers");
    assert!(status(&phone).record_damaged);
    assert!(!aside(&path).exists());
    assert_eq!(
        std::fs::read(DeviceState::path_for(&path)).expect("reads"),
        damaged
    );
}

#[test]
fn a_new_record_has_the_photo_library_read_again_without_waiting_for_a_change() {
    use crate::follow::{drain_events, enrol_store, next_store_read, pass_store};
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let path = phone.path().to_path_buf();
    pair(&phone, &gateway);
    note(&phone, "Before");
    drain(&phone, at_home());
    drain_events(&phone);
    let first = enrol_store(&phone, "camera_roll");
    let read_through = json!({
        "origin": {"ref": "camera-roll", "label": "Camera roll", "cursor": "now"},
        "records": [],
        "metadata_only": true,
        "complete": true
    });
    assert!(!pass_store(&phone, "camera_roll", &first, read_through).declined);
    drop(phone);
    damage(&path);

    let phone = reopen(&path);
    assert!(status(&phone).record_damaged);
    drain_events(&phone);
    pair(&phone, &gateway);
    let read = next_store_read(&phone, "camera_roll");
    let Some(wire::shell_effect::Kind::StoreRead(asked)) = read.kind else {
        panic!("a read of the library");
    };
    assert_eq!(asked.cursor, "", "from its beginning");
}
