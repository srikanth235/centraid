use crate::common;

use std::path::Path;

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use common::*;

fn row<'a>(status: &'a wire::BackupStatusResponse, id: &str) -> &'a wire::Destination {
    status
        .destinations
        .iter()
        .find(|row| row.gateway_id == id)
        .unwrap_or_else(|| panic!("no row for {id} in {status:?}"))
}

fn id_of(phone: &centraid_core::Handle, gateway: &Gateway) -> String {
    pair(phone, gateway)
        .destination
        .expect("a destination")
        .gateway_id
}

fn photo(phone: &centraid_core::Handle, label: &str, size: usize) {
    let bytes = bytes_of(label, size);
    let staged = stage(phone, owned("image/heic", &bytes), &bytes);
    add_asset(phone, &staged, "photo");
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in std::fs::read_dir(from).expect("lists") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copies");
        }
    }
}

/// The gateway's data directory put back as it was when `older` was copied, served at the
/// address it had: a machine restored from yesterday's backup.
fn roll_back(gateway: Gateway, older: &Path) -> Gateway {
    let Gateway {
        runtime: asleep,
        dir,
        spawned,
    } = gateway;
    let addr = spawned.addr;
    asleep.block_on(spawned.shutdown());
    drop(asleep);
    for entry in std::fs::read_dir(dir.path()).expect("lists") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            std::fs::remove_dir_all(path).expect("removes");
        } else {
            std::fs::remove_file(path).expect("removes");
        }
    }
    copy_dir(older, dir.path());
    let runtime = runtime();
    let spawned = runtime
        .block_on(centraid_gateway::server::harness::spawn_on(
            dir.path(),
            addr,
        ))
        .expect("the older gateway starts where it was");
    Gateway {
        runtime,
        dir,
        spawned,
    }
}

#[test]
fn a_gateway_whose_head_went_backwards_reads_as_rolled_back_until_a_new_head_is_confirmed() {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let shaky = gateway();
    let shaky_id = id_of(&phone, &shaky);
    photo(&phone, "a photograph before yesterday", 40_000);
    drain(&phone, at_home());

    // YESTERDAY'S DATA DIRECTORY, copied while the gateway sat idle.
    let shaky = shaky.restart();
    let yesterday = tempfile::tempdir().expect("a directory");
    copy_dir(shaky.dir.path(), yesterday.path());

    // Today the phone publishes a newer checkpoint.
    command(
        &phone,
        "note.create",
        &json!({ "title": "Tides", "body": "high at six", "format": "plain" }),
        "note:tides",
    );
    let today = drain(&phone, at_home());
    assert_eq!(today.stopped, wire::DrainStop::Empty as i32, "{today:?}");
    let path = phone.path().to_owned();
    assert!(
        !row(&status(&phone), &shaky_id).rolled_back,
        "a gateway that kept up is not rolled back"
    );

    // THE MACHINE IS RESTORED FROM YESTERDAY, and is full, so the pass that finds its head gone
    // backwards cannot mend it. Nothing is claimed before a pass reads the head.
    let shaky = roll_back(shaky, yesterday.path());
    assert!(!row(&status(&phone), &shaky_id).rolled_back);
    shaky.spawned.fill_disk(true);
    let found = drain(&phone, at_home());
    assert_eq!(found.stopped, wire::DrainStop::Refused as i32, "{found:?}");
    let backwards = status(&phone);
    assert!(row(&backwards, &shaky_id).rolled_back, "{backwards:?}");

    assert!(
        state(&path)
            .gateway(&shaky_id)
            .expect("reads")
            .expect("paired")
            .regressed
    );

    // A NEW HEAD CONFIRMED THERE CLEARS IT.
    shaky.spawned.fill_disk(false);
    let mended = drain(&phone, quietly());
    assert_eq!(mended.stopped, wire::DrainStop::Empty as i32, "{mended:?}");
    let after = status(&phone);
    assert!(!row(&after, &shaky_id).rolled_back, "{after:?}");
    assert_eq!(
        row(&after, &shaky_id).reach_state,
        wire::DestinationReach::Ok as i32
    );
    assert!(
        conf_of(&path, &shaky_id).is_some(),
        "a head is confirmed again"
    );
}

#[test]
fn a_full_gateway_is_named_and_pending_items_resume_when_space_returns() {
    let backup = gateway();
    let dir = tempfile::tempdir().expect("directory");
    let phone = phone(dir.path());
    let id = id_of(&phone, &backup);
    photo(&phone, "a photograph for a full disk", 60_000);
    backup.spawned.fill_disk(true);
    let drained = drain(&phone, at_home());
    assert_eq!(
        drained.stopped,
        wire::DrainStop::Refused as i32,
        "{drained:?}"
    );
    assert!(backup.held(&vault_id()).is_empty());
    assert!(conf_of(phone.path(), &id).is_none());
    let behind = status(&phone);
    assert_eq!(
        row(&behind, &id).reach,
        wire::WaitReason::Refused as i32,
        "{behind:?}"
    );
    assert_eq!(
        row(&behind, &id).reach_state,
        wire::DestinationReach::Refused as i32
    );
    assert!(
        waiting(&behind, wire::WaitReason::Refused) > 0,
        "{:?}",
        behind.waiting
    );
    backup.spawned.fill_disk(false);
    let resumed = drain(&phone, quietly());
    assert_eq!(
        resumed.stopped,
        wire::DrainStop::Empty as i32,
        "{resumed:?}"
    );
    let backed = status(&phone);
    assert_eq!(backed.content_confirmed, backed.content_total, "{backed:?}");
    assert_eq!(
        row(&backed, &id).reach,
        wire::WaitReason::Unspecified as i32
    );
}

#[test]
fn a_refusal_is_read_as_the_reason_the_gateway_gave() {
    let backup = gateway();
    let dir = tempfile::tempdir().expect("directory");
    let phone = phone(dir.path());
    let id = id_of(&phone, &backup);
    photo(&phone, "a photograph for a size limit", 60_000);
    backup.spawned.refuse_as_too_large(true);
    let drained = drain(&phone, at_home());
    assert_eq!(
        drained.stopped,
        wire::DrainStop::Refused as i32,
        "{drained:?}"
    );
    let refused = status(&phone);
    assert_eq!(
        row(&refused, &id).reach,
        wire::WaitReason::TooLarge as i32,
        "a size limit is its own reason: {refused:?}"
    );
    assert!(
        waiting(&refused, wire::WaitReason::TooLarge) > 0,
        "{:?}",
        refused.waiting
    );
    assert_eq!(waiting(&refused, wire::WaitReason::Refused), 0);

    backup.cable().cut();
    drain(&phone, at_home());
    let silent = status(&phone);
    assert_eq!(
        row(&silent, &id).reach,
        wire::WaitReason::Gateway as i32,
        "the newest try got no answer, so that is the reason: {silent:?}"
    );
    assert_eq!(waiting(&silent, wire::WaitReason::TooLarge), 0);
    backup.cable().mend();
    backup.spawned.refuse_as_too_large(false);
    let taken = drain(&phone, at_home());
    assert_eq!(taken.stopped, wire::DrainStop::Empty as i32, "{taken:?}");
    assert_eq!(
        row(&status(&phone), &id).reach,
        wire::WaitReason::Unspecified as i32
    );
}

/// **THE DELETES A GATEWAY HOLDS ARE READ BACK AFTER A COLLECTION** (#1191, E6): the count and
/// the earliest purge are the gateway's own, on its clock, and an Undo clears them.
#[test]
fn a_collection_notes_the_deletes_the_gateway_is_holding_and_undo_clears_them() {
    let _guard = backup_memory_lock();
    const DAY_MS: i64 = 86_400_000;
    let backup = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let clock = std::sync::Arc::new(centraid_vault::clock::FixedClock::at(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock")
            .as_millis() as i64,
    ));
    let phone = phone_with(dir.path(), |config| {
        config.with_clock(
            clock.clone(),
            std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(
                clock.clone(),
            ))),
        )
    });
    let id = id_of(&phone, &backup);
    let write = |title: &str| {
        command(
            &phone,
            "note.create",
            &json!({ "title": title, "body": "a note", "format": "plain" }),
            &format!("note:{title}"),
        );
        drain(&phone, at_home());
    };
    write("Tides");
    write("Currents");
    let before = row(&status(&phone), &id).clone();
    assert_eq!((before.held_count, before.held_purge_at_ms), (0, 0));

    backup.spawned.advance_clock(2 * DAY_MS);
    clock.advance_ms(2 * DAY_MS);
    state(phone.path())
        .update_gateway_notes(&id, |notes| notes.collected_ms = 1)
        .expect("the last collection was long ago");
    write("Moons");
    let mut passes = 0;
    while state(phone.path())
        .gateway(&id)
        .expect("ledger")
        .expect("paired")
        .notes
        .collected_ms
        == 1
    {
        passes += 1;
        assert!(passes <= 40, "the collection walk finishes");
        drain(&phone, quietly());
    }

    let holds: Vec<_> = backup
        .objects(&vault_id())
        .into_iter()
        .filter_map(|object| object.hold)
        .collect();
    assert!(
        !holds.is_empty(),
        "retention deleted something the gateway now holds"
    );
    let held = row(&status(&phone), &id).clone();
    assert_eq!(held.held_count as usize, holds.len());
    assert_eq!(
        held.held_purge_at_ms,
        holds.iter().map(|hold| hold.purge_after_ms).min().unwrap()
    );
    assert_eq!(held.held_undoable, held.held_count);

    let wire::response::Kind::UndoHeld(undone) = ask(
        &phone,
        wire::request::Kind::UndoHeld(wire::UndoHeldRequest {
            gateway_id: id.clone(),
        }),
    ) else {
        panic!("an undo answers")
    };
    assert_eq!(undone.restored as usize, holds.len());
    let cleared = row(&status(&phone), &id).clone();
    assert_eq!((cleared.held_count, cleared.held_purge_at_ms), (0, 0));
}

#[test]
fn a_paired_gateway_with_no_snapshot_is_not_backed_up() {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let gw = gateway();
    let id = id_of(&phone, &gw);

    let before = status(&phone);
    let dest = row(&before, &id);
    assert!(
        dest.classes.iter().all(|c| !c.backed_up),
        "no class may be backed_up before a snapshot is confirmed: {:?}",
        dest.classes
    );
    assert!(
        before.classes.iter().all(|c| !c.backed_up),
        "aggregate classes must not be backed_up before a snapshot is confirmed: {:?}",
        before.classes
    );
}

#[test]
fn read_back_damage_drives_repairing_until_repaired() {
    let _guard = backup_memory_lock();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let gw = gateway();
    let id = id_of(&phone, &gw);
    photo(&phone, "a photograph for read-back damage", 40_000);
    let first = drain(&phone, at_home());
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    assert_eq!(
        row(&status(&phone), &id).reach_state,
        wire::DestinationReach::Ok as i32
    );

    // Corrupt every object held on the gateway so the next read-back is guaranteed to find damage.
    let vault = vault_id();
    for name in gw.held(&vault) {
        gw.spawned
            .corrupt(
                &vault,
                &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
            )
            .expect("a bit flips");
    }
    state(phone.path())
        .set_readback_ms(&id, 0)
        .expect("the next background sample is due");
    let found = drain(&phone, quietly());
    assert_eq!(found.stopped, wire::DrainStop::Empty as i32, "{found:?}");
    let after_damage = status(&phone);
    assert_eq!(
        row(&after_damage, &id).reach_state,
        wire::DestinationReach::Repairing as i32,
        "read-back damage must drive DestinationReach::Repairing: {after_damage:?}"
    );
    assert!(
        !row(&after_damage, &id).rolled_back,
        "damage is not rolled_back"
    );

    // The next pass repairs the damaged objects and clears Repairing back to Ok.
    let repaired = drain(&phone, quietly());
    assert_eq!(
        repaired.stopped,
        wire::DrainStop::Empty as i32,
        "{repaired:?}"
    );
    let after_repair = status(&phone);
    assert_eq!(
        row(&after_repair, &id).reach_state,
        wire::DestinationReach::Ok as i32,
        "clean repair must clear DestinationReach::Repairing: {after_repair:?}"
    );
}

#[test]
fn an_unreadable_checkpoint_refuses_both_claim_paths_without_publishing() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    let id = id_of(&phone, &home);
    drain(&phone, at_home());
    let ledger = state(phone.path());
    let mut paired = ledger.paired_gateway().unwrap().unwrap();
    paired.claim_owed = true;
    ledger.add_gateway(&paired).unwrap();
    home.spawned
        .corrupt(
            &vault_id(),
            &centraid_gateway::rules::ids::Name::from_bytes(*head_of(phone.path(), &id).as_bytes()),
        )
        .unwrap();
    for records_only in [true, false] {
        let result = drain(
            &phone,
            wire::DrainRequest {
                records_only,
                ..at_home()
            },
        );
        assert_eq!(
            result.stopped,
            wire::DrainStop::Refused as i32,
            "{result:?}"
        );
        let status = status(&phone);
        assert_eq!(
            row(&status, &id).reach,
            wire::WaitReason::RefusedOther as i32
        );
        let after = ledger.paired_gateway().unwrap().unwrap();
        assert!(after.claim_owed);
        assert_eq!(after.epoch, paired.epoch);
        assert_eq!(after.conf, paired.conf);
    }
}
