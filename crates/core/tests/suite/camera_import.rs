use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_vault::backup::state::{commits_on_this_thread, opens_on_this_thread};
use serde_json::json;

use crate::common::*;

const PAGE: usize = 500;

fn follow(handle: &Handle, request: wire::FollowRequest) -> wire::FollowResponse {
    let wire::response::Kind::Follow(answer) = ask(handle, wire::request::Kind::Follow(request))
    else {
        panic!("a follow answer")
    };
    answer
}

fn camera_read(handle: &Handle) -> u64 {
    loop {
        let event = handle
            .next_event(Duration::ZERO)
            .expect("the event queue reads")
            .expect("a camera roll read was asked");
        if let Some(wire::event::Kind::Effect(effect)) = event.kind
            && matches!(&effect.kind, Some(wire::shell_effect::Kind::StoreRead(read)) if read.system == "camera_roll")
        {
            return effect.effect_id;
        }
    }
}

fn discover(handle: &Handle, photos: usize) {
    let asked = follow(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Enrol as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(asked.asked, 1, "{asked:?}");
    for start in (0..photos).step_by(PAGE) {
        let end = (start + PAGE).min(photos);
        let records: Vec<_> = (start..end)
            .map(|n| {
                let id = format!("photo-{n:05}");
                json!({"external_id": id, "version_token": "v1", "fields": {
                    "media_type": "image/jpeg", "form": "image",
                    "taken_at": format!("2026-01-01T{:02}:{:02}:00.000Z", n / 60 % 24, n % 60),
                    "width": 640, "height": 480,
                    "paired_roles": [{"role": "original", "os_ref": id, "media_type": "image/jpeg"}]
                }})
            })
            .collect();
        let answer = follow(
            handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Pass as i32,
                system: "camera_roll".to_owned(),
                ask_id: camera_read(handle),
                grant: wire::FollowGrant::Granted as i32,
                input_json: json!({
                    "origin": {"ref": "camera-roll", "label": "Photos", "cursor": format!("p{end}")},
                    "metadata_only": true, "records": records,
                    "complete": end == photos, "has_more": end < photos
                })
                .to_string(),
                ..Default::default()
            },
        );
        assert!(!answer.declined, "{}", answer.sentence);
    }
}

fn read_original(handle: &Handle, need: &wire::NeedBytes, body: usize) -> wire::StageHandle {
    assert!(!need.derivatives_only, "{need:?}");
    assert_eq!(need.resume_offset, 0, "{need:?}");
    let bytes = bytes_of(&need.os_ref, body);
    stage(
        handle,
        wire::StageBegin {
            byte_size: bytes.len() as u64,
            source_key: need.source_key.clone(),
            version_token: need.version_token.clone(),
            paired_role: need.paired_role.clone(),
            stream_lane: need.stream_lane,
            quantum_bytes: need.quantum_bytes,
            ..library(&need.media_type, &need.os_ref, &bytes, false)
        },
        &bytes,
    )
}

fn draw(handle: &Handle, original: &wire::StageHandle, tier: &str) {
    let jpeg = bytes_of(&format!("{} {tier}", original.content_hash), 211);
    stage(
        handle,
        wire::StageBegin {
            tier: tier.to_owned(),
            ..thumb_of(original, &jpeg)
        },
        &jpeg,
    );
}

fn import(handle: &Handle, need: &wire::NeedBytes, body: usize) {
    let original = read_original(handle, need, body);
    draw(handle, &original, "thumb");
    draw(handle, &original, "preview");
}

fn photos(handle: &Handle) -> usize {
    handle
        .with_vault(|vault| Ok(centraid_vault::testdoor::camera_photos(vault)?.len()))
        .expect("the photos read")
}

fn vault_writes(handle: &Handle) -> i64 {
    handle
        .with_vault(|vault| Ok(vault.read(centraid_vault::clock::writes_and_written_at)?.0))
        .expect("the write count reads")
}

fn refs(answer: &wire::DrainResponse) -> Vec<String> {
    answer
        .need_bytes
        .iter()
        .map(|need| need.os_ref.clone())
        .collect()
}

#[derive(Debug, PartialEq)]
struct Pass {
    photos: usize,
    ledger_opens: usize,
    ledger_commits: usize,
    vault_commits: i64,
}

fn passes(library: usize, body: usize) -> Vec<Pass> {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    discover(&phone, library);
    let mut landed = 0;
    let mut read = std::collections::BTreeSet::new();
    let passes = (0..3)
        .map(|_| {
            let opens = opens_on_this_thread();
            let commits = commits_on_this_thread();
            let writes = vault_writes(&phone);
            let answer = drain(&phone, at_home());
            for need in &answer.need_bytes {
                assert!(read.insert(need.os_ref.clone()), "{need:?} was read twice");
                import(&phone, need, body);
            }
            landed += answer.need_bytes.len();
            assert_eq!(photos(&phone), landed, "a pass ends with its photos added");
            Pass {
                photos: answer.need_bytes.len(),
                ledger_opens: opens_on_this_thread() - opens,
                ledger_commits: commits_on_this_thread() - commits,
                vault_commits: vault_writes(&phone) - writes,
            }
        })
        .collect();
    let opens = opens_on_this_thread();
    let status = follow(
        &phone,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    );
    assert!(status.status.is_some());
    assert_eq!(
        opens_on_this_thread(),
        opens,
        "a status read opens no ledger"
    );
    passes
}

#[test]
fn a_group_of_photos_costs_the_same_few_commits_on_a_small_and_a_large_library() {
    for body in [3217, 5 * 1024 * 1024 + 1] {
        let mut small = passes(200, body);
        let mut large = passes(2_000, body);
        for first in [&mut small[0], &mut large[0]] {
            assert!(first.ledger_opens <= 1, "{first:?}");
            // 0 when a background thread left an open ledger in the pool first.
            first.ledger_opens = 0;
        }
        assert_eq!(small, large);
        for pass in &small[1..] {
            assert!(pass.photos >= 3, "{pass:?}");
            assert_eq!(pass.ledger_opens, 0, "{pass:?}");
            assert!(pass.ledger_commits <= 4, "{pass:?}");
            assert!(pass.vault_commits <= 2, "{pass:?}");
        }
    }
}

#[test]
fn a_kill_inside_a_group_loses_no_photo_and_adds_none_twice() {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    discover(&phone, 10);
    let first = drain(&phone, at_home());
    assert_eq!(refs(&first)[..2], ["photo-00009", "photo-00008"]);
    import(&phone, &first.need_bytes[0], 3217);
    import(&phone, &first.need_bytes[1], 3217);
    let third = read_original(&phone, &first.need_bytes[2], 3217);
    draw(&phone, &third, "thumb");
    assert_eq!(photos(&phone), 0, "the group is not committed yet");
    let path = phone.path().to_path_buf();
    drop(phone);

    let phone = reopen(&path);
    let again = drain(&phone, at_home());
    assert_eq!(refs(&again), refs(&first), "every photo is asked for again");
    for need in &again.need_bytes {
        import(&phone, need, 3217);
    }
    while let needs = drain(&phone, at_home()).need_bytes
        && !needs.is_empty()
    {
        for need in &needs {
            import(&phone, need, 3217);
        }
    }
    assert_eq!(photos(&phone), 10);
}

#[test]
fn a_photo_whose_previews_failed_holds_no_other_back_and_is_drawn_later() {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    discover(&phone, 4);
    let needs = drain(&phone, at_home()).need_bytes;
    assert_eq!(needs.len(), 3);
    import(&phone, &needs[0], 3217);
    let bare = read_original(&phone, &needs[1], 3217);
    import(&phone, &needs[2], 3217);
    assert_eq!(photos(&phone), 0);

    let next = drain(&phone, at_home()).need_bytes;
    assert_eq!(photos(&phone), 2);
    assert_eq!(next.len(), 1);
    assert!(next[0].derivatives_only, "{next:?}");
    assert_eq!(hex::encode(&next[0].content_hash), bare.content_hash);
    draw(&phone, &bare, "thumb");
    draw(&phone, &bare, "preview");
    assert_eq!(photos(&phone), 3);
}

#[test]
fn a_photo_that_cannot_be_read_waits_alone_and_the_rest_of_its_group_lands() {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    discover(&phone, 4);
    let needs = drain(&phone, at_home()).need_bytes;
    import(&phone, &needs[0], 3217);
    stage_frame(
        &phone,
        wire::stage_request::Kind::Failure(wire::StageFailure {
            source_key: needs[1].source_key.clone(),
            version_token: needs[1].version_token.clone(),
            paired_role: needs[1].paired_role.clone(),
            reason: wire::stage_failure::Reason::Unavailable as i32,
            ..Default::default()
        }),
    );
    assert_eq!(
        photos(&phone),
        1,
        "a failure settles what was read before it"
    );
    import(&phone, &needs[2], 3217);
    assert_eq!(refs(&drain(&phone, at_home())), ["photo-00000"]);
    assert_eq!(photos(&phone), 2);
}

#[test]
fn two_photos_with_the_same_bytes_land_in_one_group() {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    discover(&phone, 4);
    let needs = drain(&phone, at_home()).need_bytes;
    assert_eq!(needs.len(), 3);
    let same = needs[0].os_ref.clone();
    let twins: Vec<_> = needs
        .iter()
        .take(2)
        .map(|need| {
            let bytes = bytes_of(&same, 3217);
            stage(
                &phone,
                wire::StageBegin {
                    source_key: need.source_key.clone(),
                    version_token: need.version_token.clone(),
                    paired_role: need.paired_role.clone(),
                    stream_lane: need.stream_lane,
                    quantum_bytes: need.quantum_bytes,
                    ..library(&need.media_type, &need.os_ref, &bytes, false)
                },
                &bytes,
            )
        })
        .collect();
    assert_eq!(twins[0].content_hash, twins[1].content_hash);
    for twin in &twins {
        draw(&phone, twin, "thumb");
        draw(&phone, twin, "preview");
    }
    import(&phone, &needs[2], 3217);
    assert_eq!(refs(&drain(&phone, at_home())), ["photo-00000"]);
    assert_eq!(photos(&phone), 3);
}

#[test]
fn photos_come_in_while_the_backup_device_is_off_and_it_is_tried_once() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    discover(&phone, 40);
    home.cable().cut();
    let after = phone.gateway_tries();
    let unasked = wire::DrainRequest {
        reach_now: false,
        ..at_home()
    };
    let mut rounds = 0;
    loop {
        let answer = drain(&phone, unasked);
        assert_eq!(answer.stopped, wire::DrainStop::Unreachable as i32);
        assert!(
            answer.retry_after_ms > 0,
            "the next try is timed: {answer:?}"
        );
        if answer.need_bytes.is_empty() {
            break;
        }
        rounds += 1;
        for need in &answer.need_bytes {
            import(&phone, need, 512);
        }
    }
    assert_eq!(photos(&phone), 40);
    assert!(rounds >= 5, "{rounds}");
    assert_eq!(phone.gateway_tries() - after, 1);

    home.cable().mend();
    assert_eq!(
        drain(&phone, unasked).stopped,
        wire::DrainStop::Unreachable as i32
    );
    assert_eq!(phone.gateway_tries() - after, 1, "it waits its turn");
    let asked = drain(&phone, at_home());
    assert_ne!(asked.stopped, wire::DrainStop::Unreachable as i32);
    assert_eq!(asked.retry_after_ms, 0);
    assert_eq!(phone.gateway_tries() - after, 2);
}

#[test]
fn a_paused_backup_device_is_asked_again_until_it_takes_the_change() {
    use centraid_gateway::server::operator::{self, Verb};
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    assert_eq!(drain(&phone, at_home()).retry_after_ms, 0);
    let shared = home.spawned.shared();
    operator::run(shared, &vault_id(), Verb::Freeze, false).expect("freezes");
    discover(&phone, 1);
    import(&phone, &drain(&phone, at_home()).need_bytes[0], 512);
    let refused = drain(&phone, at_home());
    assert!(refused.retry_after_ms > 0, "{refused:?}");
    assert!(standing(&phone).destinations[0].reach_state == wire::DestinationReach::Frozen as i32);
    operator::run(shared, &vault_id(), Verb::Unfreeze, false).expect("unfreezes");
    let taken = drain(
        &phone,
        wire::DrainRequest {
            reach_now: false,
            ..at_home()
        },
    );
    assert_eq!(taken.stopped, wire::DrainStop::Empty as i32, "{taken:?}");
    assert_eq!(taken.retry_after_ms, 0);
}

#[test]
fn a_phone_that_does_not_know_whether_its_backup_device_answers_brings_photos_in_first() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let first = phone(dir.path());
    pair(&first, &home);
    drain(&first, at_home());
    discover(&first, 10);
    let file = first.path().to_owned();
    first.close();
    let phone = reopen(&file);
    let answer = drain(&phone, at_home());
    assert_eq!(answer.need_bytes.len(), 8);
    assert_eq!(phone.gateway_tries(), 0);
}

fn standing(handle: &Handle) -> wire::BackupStatusResponse {
    let wire::response::Kind::BackupStatus(status) = ask(
        handle,
        wire::request::Kind::BackupStatus(wire::BackupStatusRequest {}),
    ) else {
        panic!("a backup status")
    };
    status
}

struct Page {
    shown: wire::BackupStatusResponse,
}

impl Page {
    fn open(handle: &Handle) -> Self {
        Self {
            shown: standing(handle),
        }
    }

    fn agrees(&mut self, handle: &Handle, after: &str) {
        let mut told = false;
        while let Some(event) = handle.next_event(Duration::ZERO).expect("the queue reads") {
            told |= matches!(&event.kind, Some(wire::event::Kind::Change(change)) if change.table == "backup");
        }
        if told {
            self.shown = standing(handle);
        }
        assert_eq!(self.shown, standing(handle), "after {after}");
    }
}

#[test]
fn a_page_that_rereads_when_the_backup_moves_never_shows_an_older_standing() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    drain(&phone, at_home());
    let mut page = Page::open(&phone);
    page.agrees(&phone, "opening it");

    phone
        .command(
            "note.create",
            &json!({ "title": "Boat trip", "body": "", "format": "plain" }),
            "note-1",
        )
        .expect("a note is saved");
    page.agrees(&phone, "an edit");

    discover(&phone, 4);
    page.agrees(&phone, "new photos in the library");

    let needs = drain(&phone, at_home()).need_bytes;
    page.agrees(&phone, "a pass");
    for need in &needs {
        import(&phone, need, 3217);
        page.agrees(&phone, "a photo read");
    }
    assert_eq!(photos(&phone), needs.len());
}
