use crate::common;

use std::collections::BTreeSet;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::PlaintextHash;
use centraid_vault::backup::state::{LocalBytes, LocalSource};
use centraid_vault::clock::{FixedClock, SeededIds};
use common::*;

fn releasable(phone: &centraid_core::Handle) -> wire::ReleasableResponse {
    let wire::response::Kind::Releasable(answer) = ask(
        phone,
        wire::request::Kind::Releasable(wire::ReleasableRequest { limit: 10 }),
    ) else {
        panic!("release eligibility")
    };
    answer
}

#[test]
fn a_shared_still_never_releases_a_live_photo_before_its_motion_is_confirmed() {
    check_shared_still(["plain#still", "live#still"], false);
}

#[test]
fn review_live_first() {
    check_shared_still(["live#still", "plain#still"], false);
}

#[test]
fn review_release_total_includes_items_outside_the_page() {
    let _alone = crate::common::backup_memory_lock();
    check_shared_still(["plain#still", "live#still"], true);
}

fn check_shared_still(references: [&str; 2], check_page: bool) {
    const NOW: i64 = 1_800_000_000_000;
    let home = gateway();
    home.spawned.set_clock(NOW);
    let dir = tempfile::tempdir().expect("phone directory");
    let phone = phone_with(dir.path(), |config| {
        config.with_clock(
            Arc::new(FixedClock::at(NOW)),
            Arc::new(SeededIds::new("shared-live-photo-release")),
        )
    });
    pair(&phone, &home);
    let still = bytes_of("a still shared by plain and live photos", 16_000);
    let motion = bytes_of("the Live Photo motion clip", 24_000);
    let still_stage = stage(&phone, owned("image/jpeg", &still), &still);
    let motion_stage = stage(&phone, owned("video/quicktime", &motion), &motion);
    let still_hash = PlaintextHash::from_hex(&still_stage.content_hash).expect("still hash");
    let motion_hash = PlaintextHash::from_hex(&motion_stage.content_hash).expect("motion hash");
    let (plain, live) = phone
        .with_vault(|vault| {
            Ok(centraid_vault::testdoor::seed_shared_live_photo(
                vault,
                (still_hash, still.len() as u64),
                (motion_hash, motion.len() as u64),
                NOW - 60 * 86_400_000,
            )?)
        })
        .expect("paired photo records");
    let ledger = state(phone.path());
    for reference in references {
        ledger
            .put_local(&LocalBytes {
                hash: still_hash,
                source: LocalSource::Os,
                os_ref: Some(reference.to_owned()),
                edited: false,
            })
            .expect("native still locator");
    }
    drain(&phone, at_home());
    let wire::response::Kind::CheckBackup(checked) = ask(
        &phone,
        wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            ..Default::default()
        }),
    ) else {
        panic!("checked backup")
    };
    assert_eq!(checked.devices.len(), 1);
    assert_eq!(
        checked.devices[0].verdict,
        wire::device_check::Verdict::Opens as i32,
        "{checked:?}"
    );
    assert_eq!(
        ledger
            .photo_owner_for_hash(&still_hash)
            .expect("first owner"),
        Some(plain)
    );
    assert_eq!(
        ledger
            .photo_owners_for_hash(&still_hash)
            .expect("all owners"),
        vec![plain, live]
    );
    assert!(ledger.entity_complete(&plain).expect("plain complete"));
    ledger
        .mark_blob_confirmed(&motion_hash, false)
        .expect("withdraw unproven motion receipt");
    assert!(
        !ledger
            .entity_complete(&live)
            .expect("Live Photo incomplete")
    );
    let incomplete = status(&phone);
    assert_eq!((incomplete.photos_held, incomplete.photos_total), (1, 2));
    let held = releasable(&phone);
    assert!(
        held.items.is_empty(),
        "a shared still must not bypass its incomplete Live Photo parent: {held:?}"
    );
    ledger
        .put_local(&LocalBytes {
            hash: motion_hash,
            source: LocalSource::Os,
            os_ref: Some("live#motion".to_owned()),
            edited: false,
        })
        .expect("native motion locator");
    ledger
        .mark_blob_confirmed(&motion_hash, true)
        .expect("verified motion receipt");
    let complete = status(&phone);
    assert_eq!((complete.photos_held, complete.photos_total), (2, 2));
    let released = releasable(&phone);
    let references: BTreeSet<_> = released
        .items
        .iter()
        .map(|item| item.os_ref.as_str())
        .collect();
    assert_eq!(
        references,
        BTreeSet::from(["plain#still", "live#still", "live#motion"]),
        "{released:?}"
    );
    assert_eq!(
        released.total_bytes,
        (still.len() * 2 + motion.len()) as u64
    );
    if check_page {
        let wire::response::Kind::Releasable(page) = ask(
            &phone,
            wire::request::Kind::Releasable(wire::ReleasableRequest { limit: 1 }),
        ) else {
            panic!("release eligibility")
        };
        assert!(page.items.len() < released.items.len());
        assert_eq!(page.total_bytes, released.total_bytes);
    }
    let checked_head = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway")
        .checked_head;
    for n in 0..67 {
        command(
            &phone,
            "note.create",
            &serde_json::json!({"title":format!("Unrelated note {n}"),"body":"unrelated","format":"plain"}),
            &format!("unrelated-note-{n}"),
        );
        drain(
            &phone,
            wire::DrainRequest {
                records_only: true,
                ..at_home()
            },
        );
    }
    assert_ne!(
        ledger
            .paired_gateway()
            .expect("ledger")
            .expect("paired gateway")
            .conf
            .map(|c| c.0),
        checked_head
    );
    let after_edits = releasable(&phone);
    assert_eq!(after_edits.items, released.items);
    assert_eq!(after_edits.total_bytes, released.total_bytes);
    let checked = ledger
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    let checked_root = checked.checked_head.unwrap();
    let unknown_root = centraid_media::sealed::Name::from_bytes([0x5a; 32]);
    ledger
        .set_checked(
            &checked.gateway_id,
            &unknown_root,
            checked.checked_bytes,
            NOW,
        )
        .unwrap();
    assert!(releasable(&phone).items.is_empty());
    ledger
        .set_checked(
            &checked.gateway_id,
            &checked_root,
            checked.checked_bytes,
            NOW - 7 * 86_400_000 - 1,
        )
        .unwrap();
    assert!(releasable(&phone).items.is_empty());
    ledger
        .set_checked(
            &checked.gateway_id,
            &checked_root,
            checked.checked_bytes,
            NOW,
        )
        .unwrap();
    assert_eq!(releasable(&phone).items, released.items);
    ledger
        .mark_blob_confirmed(&motion_hash, false)
        .expect("withdraw motion receipt again");
    assert!(
        releasable(&phone).items.is_empty(),
        "a present locator alone never confirms a Live Photo"
    );
    ledger.mark_blob_confirmed(&motion_hash, true).unwrap();
    assert_eq!(releasable(&phone).items, released.items);
    ledger.clear_check(&checked.gateway_id).unwrap();
    assert!(releasable(&phone).items.is_empty());
}

fn back_up_old_movie(phone: &centraid_core::Handle, bytes: &[u8]) {
    let staged = stage(
        phone,
        library("video/mp4", "old-movie", bytes, false),
        bytes,
    );
    command(
        phone,
        "follow.camera_roll",
        &serde_json::json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},
            "records":[{"external_id":"old-movie","device_id":"this-phone","size":bytes.len(),
            "fields":{"blob":staged.content_hash,"media_type":"video/mp4","form":"video","taken_at":"2019-01-01T00:00:00.000Z"}}],"complete":false
        }),
        "follow-test",
    );
    let pass = drain(phone, at_home());
    if !pass.need_bytes.is_empty() {
        stage(
            phone,
            library("video/mp4", "old-movie", bytes, false),
            bytes,
        );
    }
    drain(phone, at_home());
    assert!(
        state(phone.path())
            .blob_confirmed(&PlaintextHash::of(bytes))
            .unwrap()
    );
}

#[test]
fn a_failed_check_after_a_good_one_releases_nothing_even_for_intact_files() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    pair(&phone, &home);
    let movie = bytes_of("intact movie", 20000);
    back_up_old_movie(&phone, &movie);
    let other = bytes_of("lost photograph", 12000);
    let staged = stage(&phone, owned("image/jpeg", &other), &other);
    add_asset(&phone, &staged, "photo");
    drain(&phone, at_home());
    let check = || {
        let wire::response::Kind::CheckBackup(result) = ask(
            &phone,
            wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
                rule: wire::TransferRule::WifiOnly as i32,
                ..Default::default()
            }),
        ) else {
            panic!("check response")
        };
        result.devices[0].verdict
    };
    assert_eq!(check(), wire::device_check::Verdict::Opens as i32);
    assert_eq!(releasable(&phone).items.len(), 1);
    home.spawned
        .lose(
            &vault_id(),
            &chunk_of(&other, 0, centraid_media::sealed::Class::Originals),
        )
        .unwrap();
    assert_eq!(check(), wire::device_check::Verdict::MissingFiles as i32);
    let ledger = state(phone.path());
    let hash = PlaintextHash::of(&movie);
    assert!(ledger.blob_confirmed(&hash).unwrap());
    assert!(!ledger.blob_was_checked(&hash).unwrap());
    assert!(
        ledger
            .paired_gateway()
            .unwrap()
            .unwrap()
            .checked_ms
            .is_none()
    );
    assert!(releasable(&phone).items.is_empty());
}

#[test]
fn excluded_video_not_proved_by_latest_check() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let phone = phone(dir.path());
    pair(&phone, &home);
    let bytes = bytes_of("only camera copy", 20000);
    back_up_old_movie(&phone, &bytes);
    let _ = ask(
        &phone,
        wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            ..Default::default()
        }),
    );
    assert_eq!(
        releasable(&phone).items.len(),
        1,
        "the complete check provably holds this video"
    );
    drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    home.spawned
        .lose(
            &vault_id(),
            &chunk_of(&bytes, 0, centraid_media::sealed::Class::Originals),
        )
        .unwrap();
    let wire::response::Kind::CheckBackup(checked) = ask(
        &phone,
        wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
            exclude_videos: true,
            rule: wire::TransferRule::WifiOnly as i32,
            ..Default::default()
        }),
    ) else {
        panic!()
    };
    assert_eq!(
        checked.devices[0].verdict,
        wire::device_check::Verdict::Opens as i32
    );
    assert_eq!(checked.devices[0].files_held, 0);
    state(phone.path()).set_exclude_videos(false).unwrap();
    let offered = releasable(&phone);
    assert!(
        offered.items.is_empty(),
        "offered for deletion with no remaining backup: {offered:?}"
    );
}
