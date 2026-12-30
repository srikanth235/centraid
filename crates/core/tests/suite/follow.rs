use std::path::Path;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::{Value, json};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

fn open(path: &Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let handle = Core::open(CoreConfig::new(path).with_seed(seed, 0).with_clock(
        std::sync::Arc::new(FixedClock::at(NOW)),
        std::sync::Arc::new(SeededIds::new("follow-restart")),
    ))
    .expect("the core opens");
    handle
        .with_vault(|vault| {
            // Reopening a founded vault refuses a second founding; the vault stays as it was.
            let _ = vault.found("Household", "Ada");
            Ok(())
        })
        .expect("the test vault is founded once");
    handle
        .open_own_bytes(path.with_extension("bytes"))
        .expect("the test core has its normal content store");
    handle
}

fn call(handle: &Handle, request: wire::FollowRequest) -> wire::FollowResponse {
    match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Follow(request)),
        })
        .expect("the core answers")
        .kind
    {
        Some(wire::response::Kind::Follow(response)) => response,
        other => panic!("unexpected response {other:?}"),
    }
}

pub(crate) fn enrol_store(handle: &Handle, system: &str) -> wire::ShellEffect {
    assert_eq!(
        call(
            handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Enrol as i32,
                system: system.to_owned(),
                ..Default::default()
            }
        )
        .asked,
        1
    );
    match handle
        .next_event(Duration::from_millis(100))
        .expect("the event queue reads")
        .expect("the core asks for a store read")
        .kind
    {
        Some(wire::event::Kind::Effect(effect)) => effect,
        other => panic!("unexpected event {other:?}"),
    }
}

#[test]
fn health_enrolment_asks_only_for_what_health_shows() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.db"));
    let effect = enrol_store(&handle, "health");
    let Some(wire::shell_effect::Kind::StoreRead(request)) = effect.kind else {
        panic!("expected a Health read");
    };
    assert_eq!(
        request.chosen,
        [
            "steps",
            "sleep_min",
            "active_energy_kcal",
            "exercise_min",
            "resting_hr_bpm",
            "weight_kg",
            "blood_pressure",
            "glucose_mmol",
            "body_temp_c",
            "workouts",
        ]
    );
}

#[test]
fn health_resumes_the_workout_cursor_regardless_of_the_readings_origins_sort_order() {
    for (workouts, readings) in [
        ("health-connect:workouts", "health-connect:readings"),
        ("healthkit", "healthkit-readings"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let handle = open(&path);
        let mut ask = enrol_store(&handle, "health");
        for cursor in ["first", "second"] {
            let result = pass_store(
                &handle,
                "health",
                &ask,
                json!({
                    "workouts": {
                        "origin": {"ref": workouts, "label":"Health", "cursor": cursor},
                        "records": [], "complete": false, "gone": []
                    },
                    "readings": {
                        "origin": {"ref": readings, "label":"Health"},
                        "records": [], "complete": false
                    }
                }),
            );
            assert!(!result.stale && !result.declined, "{result:?}");
            handle.resume_follow();
            ask = next_store_read(&handle, "health");
            let Some(wire::shell_effect::Kind::StoreRead(read)) = &ask.kind else {
                panic!("expected a Health read");
            };
            assert!(!read.ask_permission);
            assert_eq!(read.cursor, cursor, "{workouts}");
        }
        drop(handle);
        let reopened = open(&path);
        reopened.resume_follow();
        let Some(wire::shell_effect::Kind::StoreRead(read)) =
            next_store_read(&reopened, "health").kind
        else {
            panic!("expected a Health read after restart");
        };
        assert!(!read.ask_permission);
        assert_eq!(read.cursor, "second", "{workouts}");
    }
}

fn enrol(handle: &Handle) -> wire::ShellEffect {
    enrol_store(handle, "contacts")
}

pub(crate) fn drain_events(handle: &Handle) {
    while handle
        .next_event(Duration::ZERO)
        .expect("the event queue reads")
        .is_some()
    {}
}

fn next_effect(handle: &Handle) -> wire::ShellEffect {
    loop {
        let event = handle
            .next_event(Duration::from_millis(100))
            .expect("the event queue reads")
            .expect("the core sends the queued read")
            .kind;
        if let Some(wire::event::Kind::Effect(effect)) = event {
            return effect;
        }
    }
}

pub(crate) fn next_store_read(handle: &Handle, system: &str) -> wire::ShellEffect {
    loop {
        let effect = next_effect(handle);
        if let Some(wire::shell_effect::Kind::StoreRead(read)) = effect.kind.as_ref()
            && read.system == system
        {
            return effect;
        }
    }
}

fn pass(handle: &Handle, ask: &wire::ShellEffect, input_json: String) -> wire::FollowResponse {
    call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "contacts".to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json,
            ..Default::default()
        },
    )
}

pub(crate) fn pass_store(
    handle: &Handle,
    system: &str,
    ask: &wire::ShellEffect,
    input_json: Value,
) -> wire::FollowResponse {
    call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: system.to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: input_json.to_string(),
            ..Default::default()
        },
    )
}

fn stage_pdf(handle: &Handle) -> String {
    let bytes = b"files follow content";
    let stage = |kind| {
        let response = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("staging succeeds");
        let Some(wire::response::Kind::Stage(response)) = response.kind else {
            panic!("stage answered with another response");
        };
        response.kind.expect("stage response has a kind")
    };
    let wire::stage_response::Kind::Begun(begun) = stage(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: "application/pdf".to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("stage begins");
    };
    let wire::stage_response::Kind::Chunked(_) =
        stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
    else {
        panic!("stage chunk is accepted");
    };
    let wire::stage_response::Kind::Handle(staged) =
        stage(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("stage ends with a handle");
    };
    staged.content_hash
}

fn put_device(handle: &Handle, key: &str, value: &str) {
    handle
        .device()
        .expect("the device store opens")
        .put(key, value)
        .expect("the core owns this device key");
}

#[test]
fn shell_device_requests_cannot_read_keychain_or_write_core_follow_state() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = open(&dir.path().join("vault.db"));

    let read_recovery_seed = handle.call(&wire::Request {
        kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
            kind: Some(wire::device_request::Kind::Get(wire::DeviceGet {
                key: "recovery-seed".to_owned(),
            })),
        })),
    });
    assert!(read_recovery_seed.is_err(), "Keychain reads stay private");

    let read_follow_snapshot = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
                kind: Some(wire::device_request::Kind::Get(wire::DeviceGet {
                    key: "follow.contacts".to_owned(),
                })),
            })),
        })
        .expect("documented Core device snapshots remain readable");
    assert!(matches!(
        read_follow_snapshot.kind,
        Some(wire::response::Kind::Device(_))
    ));

    for kind in [
        wire::device_request::Kind::Put(wire::DevicePut {
            key: "follow.contacts".to_owned(),
            value: r#"{"v":1}"#.to_owned(),
        }),
        wire::device_request::Kind::Delete(wire::DeviceDelete {
            key: "follow.contacts".to_owned(),
        }),
    ] {
        assert!(
            handle
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
                        kind: Some(kind),
                    })),
                })
                .is_err(),
            "native callers cannot write Core-owned follow snapshots"
        );
    }
}

fn file_records(count: usize, blob: &str) -> Vec<Value> {
    (0..count)
        .map(|index| {
            let external_id = format!("file/{index:04}.pdf");
            json!({
                "external_id": external_id,
                "size": 20,
                "fields": {
                    "title": format!("File {index:04}"),
                    "blob": blob,
                    "media_type": "application/pdf",
                    "stat": "20:1"
                }
            })
        })
        .collect()
}

macro_rules! files_answer {
    (
        $cursor:expr,
        $gone:expr,
        $walk_complete:expr,
        $fingerprint:expr,
        $records:expr,
        $complete:expr,
        $has_more:expr,
        $native_cursor:expr,
        $folder:expr $(,)?
    ) => {{
        let gone: &[String] = $gone;
        let records: Vec<Value> = $records;
        json!({
            "snapshots": [{
                "walk_id": $cursor.walk_id,
                "walk_complete": $walk_complete,
                "walk_fingerprint": $fingerprint,
                "gone": gone,
                "has_more": $has_more,
                "origin": {
                    "ref": $cursor.r#ref,
                    "label": "Documents",
                    "fills": $folder,
                    "device_id": "this-phone",
                    "cursor": $native_cursor
                },
                "records": records,
                "complete": $complete
            }]
        })
    }};
}

fn file_folder(handle: &Handle) -> String {
    handle
        .command(
            "container.create",
            &json!({"kind":"folder","title":"Documents"}),
            "files-test-folder",
        )
        .expect("the folder is created")
        .output["id"]
        .as_str()
        .expect("the folder has an ID")
        .to_owned()
}

fn read_file_sources(handle: &Handle, reference: &str) -> Vec<String> {
    let reader = centraid_domain::read::Reader::open(handle.path()).expect("reader opens");
    let mut cursor: Option<String> = None;
    let mut ids = Vec::new();
    loop {
        let args = centraid_domain::read::Args::new().text("ref", reference);
        let args = cursor
            .as_ref()
            .map_or(args.clone(), |after| args.after(after.clone()));
        let page = reader
            .run(&centraid_domain::apps::entity::FILE_SOURCE_IDS, &args)
            .expect("source IDs are readable");
        ids.extend(page.rows.into_iter().map(|row| row.external_id));
        let Some(next) = page.next else { break };
        cursor = Some(next);
    }
    ids
}

fn snapshot(title: &str) -> String {
    json!({
        "origin": {"ref": "icloud", "label": "iCloud", "device_id": "this-phone"},
        "records": [{
            "external_id": "contact-1",
            "device_id": "this-phone",
            "fields": {"title": title}
        }],
        "complete": false
    })
    .to_string()
}

fn title(handle: &Handle) -> Option<String> {
    let reader = centraid_domain::read::Reader::open(handle.path()).expect("reader opens");
    reader
        .run(
            &centraid_domain::apps::entity::BY_KIND_RECENT,
            &centraid_domain::read::Args::new().text("kind", "person"),
        )
        .expect("the title reads")
        .rows
        .into_iter()
        .find(|row| row.title == "First Name" || row.title == "Updated Name")
        .map(|row| row.title)
}

#[test]
fn the_first_follow_pass_after_a_restart_does_not_replay_the_previous_invoke_key() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let path = dir.path().join("vault.sqlite3");
    {
        let handle = open(&path);
        let ask = enrol(&handle);
        let response = pass(&handle, &ask, snapshot("First Name"));
        assert!(!response.declined);
        assert_eq!(title(&handle).as_deref(), Some("First Name"));
    }
    let handle = open(&path);
    let ask = enrol(&handle);
    let response = pass(&handle, &ask, snapshot("Updated Name"));
    assert!(
        !response.declined,
        "{}: {}",
        response.sentence, response.output_json
    );
    assert_eq!(title(&handle).as_deref(), Some("Updated Name"));
}

#[test]
fn changing_between_full_and_limited_access_replaces_the_pending_read_once() {
    use wire::FollowGrant::{Granted, Limited};
    for system in ["contacts", "reminders", "calendar", "camera_roll", "health"] {
        let dir = tempfile::tempdir().expect("a vault directory");
        let handle = open(&dir.path().join("vault.sqlite3"));
        let observe = |grant: wire::FollowGrant| {
            call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::ObserveAccess as i32,
                    access: [(system.to_owned(), grant as i32)].into_iter().collect(),
                    ..Default::default()
                },
            )
            .asked
        };
        let mut pending = enrol_store(&handle, system);
        for (previous, next) in [(Granted, Limited), (Limited, Granted)] {
            assert_eq!(observe(next), 1, "{system}");
            assert_eq!(observe(next), 0, "{system}");
            let replaced = next_store_read(&handle, system);
            let Some(wire::shell_effect::Kind::StoreRead(read)) = &replaced.kind else {
                panic!("expected a replacement read");
            };
            assert!(!read.ask_permission);
            let late = call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Pass as i32,
                    system: system.to_owned(),
                    ask_id: pending.effect_id,
                    grant: previous as i32,
                    ..Default::default()
                },
            );
            assert!(late.stale, "{system}");
            pending = replaced;
        }
    }
}

#[test]
fn a_limited_read_cannot_trash_missing_records_even_if_marked_complete() {
    use wire::FollowGrant::{Granted, Limited};
    for system in ["contacts", "reminders", "calendar"] {
        let dir = tempfile::tempdir().expect("a vault directory");
        let handle = open(&dir.path().join("vault.sqlite3"));
        let ask = enrol_store(&handle, system);
        let record = |id: &str| {
            if system == "calendar" {
                calendar_event(id, "2026-11-26")
            } else {
                json!({ "external_id": id, "fields": { "title": id } })
            }
        };
        let send = |ask: &wire::ShellEffect, grant: wire::FollowGrant, records: Value| {
            let response = call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Pass as i32,
                    system: system.to_owned(),
                    ask_id: ask.effect_id,
                    grant: grant as i32,
                    input_json: json!({
                        "origin": { "ref": "phone", "label": "Phone" },
                        "records": records,
                        "complete": true
                    })
                    .to_string(),
                    ..Default::default()
                },
            );
            assert!(
                !response.declined && !response.stale,
                "{system}: {response:?}"
            );
            serde_json::from_str::<Value>(&response.output_json).expect("pass results")
        };
        let all = send(
            &ask,
            Granted,
            json!([record("One"), record("Two"), record("Three")]),
        );
        assert_eq!(all["added"], 3, "{system}: {all}");
        // A calendar range is never an inventory of a whole calendar.
        let complete_deletions = i32::from(system != "calendar");
        for (grant, expected) in [(Limited, 0), (Granted, complete_deletions)] {
            call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Trigger as i32,
                    system: system.to_owned(),
                    ..Default::default()
                },
            );
            let ask = next_store_read(&handle, system);
            let result = send(&ask, grant, json!([record("One"), record("Two")]));
            assert_eq!(result["trashed"], expected, "{system}: {result}");
        }
    }
}

#[test]
fn a_reopened_enrollment_resumes_once_and_coalesces_triggers_while_reading() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let path = dir.path().join("vault.sqlite3");
    {
        let handle = open(&path);
        let ask = enrol(&handle);
        let response = pass(&handle, &ask, snapshot("First Name"));
        assert!(!response.declined);
    }

    // The screen shelf calls this when the restored vault becomes foreground. The enrollment
    // lives in the vault's device state, while the pending ask is deliberately in-memory.
    let handle = open(&path);
    handle.resume_follow();
    let first = next_store_read(&handle, "contacts");
    let ask_id = first.effect_id;
    let Some(wire::shell_effect::Kind::StoreRead(first_read)) = first.kind else {
        panic!("resumption asks for a store read");
    };
    assert!(
        !first_read.ask_permission,
        "restored enrollment is permission-free"
    );

    // Repeated app-return/store triggers during a pending read coalesce to one follow-up.
    for _ in 0..6 {
        handle.resume_follow();
    }
    assert!(
        handle
            .next_event(Duration::ZERO)
            .expect("the event queue reads")
            .is_none(),
        "an in-flight read is not duplicated"
    );
    let first = wire::ShellEffect {
        effect_id: ask_id,
        kind: Some(wire::shell_effect::Kind::StoreRead(first_read)),
    };
    let response = pass(&handle, &first, snapshot("Updated Name"));
    assert!(!response.declined, "{}", response.sentence);
    assert_eq!(
        response.asked, 1,
        "one queued refresh is sent after the pass"
    );
    let queued = next_store_read(&handle, "contacts");
    let Some(wire::shell_effect::Kind::StoreRead(queued_read)) = &queued.kind else {
        panic!("the coalesced follow-up is a store read");
    };
    assert!(!queued_read.ask_permission);
    assert_eq!(title(&handle).as_deref(), Some("Updated Name"));
    let settled = pass(&handle, &queued, snapshot("Updated Name"));
    assert!(!settled.stale && !settled.declined);
    assert_eq!(settled.asked, 0);
}

#[test]
fn a_failed_merge_clears_asking_and_reports_a_plain_sentence() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol(&handle);
    let response = pass(&handle, &ask, "{".to_owned());
    assert!(response.declined);
    assert_eq!(
        response.sentence,
        "Couldn’t read from your phone. Try again."
    );
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "contacts".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the follow status is present");
    assert!(!status.asking);
}

#[test]
fn a_failed_merge_sends_a_queued_ask() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let initial = enrol(&handle);
    let first_pass = pass(&handle, &initial, snapshot("First Name"));
    assert!(!first_pass.declined);
    drain_events(&handle);
    assert_eq!(
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "contacts".to_owned(),
                ..Default::default()
            }
        )
        .asked,
        1
    );
    let ask = next_effect(&handle);
    assert_eq!(
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "contacts".to_owned(),
                ..Default::default()
            }
        )
        .asked,
        0
    );
    let response = pass(&handle, &ask, "{".to_owned());
    assert!(response.declined);
    assert_eq!(response.asked, 1);
    let _queued = next_effect(&handle);
}

#[test]
fn one_calendar_answer_merges_every_snapshot_and_reports_partial_reads() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "calendar");
    let event = |external_id: &str, title: &str| {
        json!({
            "origin": {
                "ref": format!("calendar:{external_id}"),
                "label": title,
                "color": "teal"
            },
            "records": [{
                "external_id": external_id,
                "fields": {
                    "title": title,
                    "starts": "2026-03-02T09:00:00",
                    "ends": "2026-03-02T10:00:00",
                    "zone": "Europe/Paris"
                }
            }],
            "complete": false
        })
    };
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "calendar".to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Limited as i32,
            input_json: json!({ "snapshots": [event("home", "Home"), event("work", "Work")] })
                .to_string(),
            ..Default::default()
        },
    );
    assert!(!response.declined);
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "calendar".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the follow status is present");
    assert!(status.read);
    assert_eq!(status.count, 2);
    assert!(status.incomplete);
    let reader = centraid_domain::read::Reader::open(handle.path()).expect("reader opens");
    let origins = reader
        .run(
            &centraid_domain::apps::entity::FOLLOWED_STORES,
            &centraid_domain::read::Args::new().text("system", "calendar"),
        )
        .expect("followed origins are readable");
    let refs: Vec<_> = origins
        .rows
        .into_iter()
        .map(|origin| origin.r#ref)
        .collect();
    assert!(refs.contains(&"calendar:home".to_owned()));
    assert!(refs.contains(&"calendar:work".to_owned()));
}

#[test]
fn one_reminders_answer_keeps_each_list_origin_and_parent_membership() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "reminders");
    let list_snapshot = |ref_id: &str, label: &str, external_id: &str, title: &str| {
        json!({
            "origin": {"ref": ref_id, "label": label},
            "records": [{
                "external_id": external_id,
                "fields": {"title": title, "status": "open", "done_at": null}
            }],
            "complete": true
        })
    };
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "reminders".to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: json!({
                "snapshots": [
                    list_snapshot("list:work", "Work", "reminder-work", "Send invoice"),
                    list_snapshot("list:home", "Home", "reminder-home", "Buy milk")
                ]
            })
            .to_string(),
            ..Default::default()
        },
    );
    assert!(!response.declined, "{}", response.sentence);
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "reminders".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the follow status is present");
    assert!(status.read);
    assert_eq!(status.count, 2);

    let reader = centraid_domain::read::Reader::open(handle.path()).expect("reader opens");
    let origins = reader
        .run(
            &centraid_domain::apps::entity::FOLLOWED_STORES,
            &centraid_domain::read::Args::new().text("system", "phone_reminders"),
        )
        .expect("reminder origins are readable");
    assert_eq!(origins.rows.len(), 2);
    for origin in origins.rows {
        let list = origin.fills.expect("each origin fills its own list");
        let tasks = reader
            .run(
                &centraid_domain::apps::reminders::IN_LIST,
                &centraid_domain::read::Args::new().text("list_id", &list),
            )
            .expect("list tasks are readable");
        assert_eq!(tasks.rows.len(), 1);
        let expected_title = if origin.r#ref == "list:work" {
            "Send invoice"
        } else {
            "Buy milk"
        };
        assert_eq!(tasks.rows[0].title, expected_title);
    }
}

#[test]
fn a_limited_camera_roll_answer_with_no_cursor_yet_lands() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "camera_roll");
    let page = json!({
        "origin": {"ref": "camera-roll", "label": "Photos", "cursor": ""},
        "records": [],
        "complete": true
    });
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Limited as i32,
            input_json: page.to_string(),
            ..Default::default()
        },
    );
    assert!(!response.declined, "{}", response.sentence);
}

#[test]
fn camera_roll_pages_merge_then_continue_from_the_committed_cursor() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "camera_roll");
    let first_page = json!({
        "origin": {"ref": "camera-roll", "label": "Camera roll", "cursor": "page-2"},
        "records": [{
            "external_id": "photo-1",
            "size": 5,
            "fields": {
                "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "media_type": "image/jpeg",
                "taken_at": "2025-07-01T10:00:00.000Z"
            }
        }],
        "complete": false
    });
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: first_page.to_string(),
            ..Default::default()
        },
    );
    assert!(!response.declined);
    assert_eq!(response.asked, 1);
    let next = next_store_read(&handle, "camera_roll");
    let read = match next.kind.expect("the next effect has a kind") {
        wire::shell_effect::Kind::StoreRead(read) => read,
        other => panic!("unexpected effect {other:?}"),
    };
    assert_eq!(read.cursor, "page-2");
    let final_page = json!({
        "origin": {"ref": "camera-roll", "label": "Camera roll", "cursor": "done"},
        "records": [],
        "complete": true
    });
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".to_owned(),
            ask_id: next.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: final_page.to_string(),
            ..Default::default()
        },
    );
    assert!(!response.declined);
    assert_eq!(response.asked, 0);
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the follow status is present");
    assert!(status.enrolled);
    assert!(status.read);
    assert_eq!(status.count, 1);
    assert!(!status.incomplete);
}

#[test]
fn a_new_backup_record_reads_the_photo_library_from_its_beginning_once() {
    use centraid_vault::backup::state::{DeviceState, LibraryRead};
    let dir = tempfile::tempdir().expect("a vault directory");
    let path = dir.path().join("vault.sqlite3");
    let handle = open(&path);
    let page = |cursor: &str, complete: bool| {
        json!({
            "origin": {"ref": "camera-roll", "label": "Camera roll", "cursor": cursor},
            "records": [],
            "metadata_only": true,
            "complete": complete
        })
    };
    let asked = |effect: &wire::ShellEffect| match effect.kind.as_ref().expect("a kind") {
        wire::shell_effect::Kind::StoreRead(read) => read.cursor.clone(),
        other => panic!("unexpected effect {other:?}"),
    };
    let trigger = || {
        drain_events(&handle);
        let request = wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        };
        assert_eq!(call(&handle, request).asked, 1);
        next_store_read(&handle, "camera_roll")
    };
    let read = || {
        DeviceState::open_beside(&path)
            .expect("the ledger")
            .library_read()
            .expect("reads")
    };
    let first = enrol_store(&handle, "camera_roll");
    assert_eq!(asked(&first), "");
    assert!(!pass_store(&handle, "camera_roll", &first, page("now", true)).declined);
    assert_eq!(read(), LibraryRead::Whole);
    let in_flight = trigger();
    assert_eq!(asked(&in_flight), "now", "only what changed is read");

    let ledger = DeviceState::path_for(&path);
    for suffix in ["", "-wal", "-shm"] {
        let mut file = ledger.clone().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    assert!(!pass_store(&handle, "camera_roll", &in_flight, page("later", true)).declined);
    assert_eq!(
        read(),
        LibraryRead::Never,
        "a page of changes is not a full read"
    );

    let again = trigger();
    assert_eq!(asked(&again), "", "the new record has not seen the library");
    assert!(!pass_store(&handle, "camera_roll", &again, page("half", false)).declined);
    assert_eq!(read(), LibraryRead::Begun);
    let rest = next_store_read(&handle, "camera_roll");
    assert_eq!(asked(&rest), "half", "it goes on from there");
    assert!(!pass_store(&handle, "camera_roll", &rest, page("end", true)).declined);
    assert_eq!(read(), LibraryRead::Whole);
    assert_eq!(asked(&trigger()), "end");
}

#[test]
fn changed_camera_bytes_keep_the_original_and_inherit_its_moment() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let record = |hash: &str, motion: &str, taken_at: &str| {
        json!({"external_id":"photo-1","device_id":"this-phone","size":5,
            "fields":{"blob":hash,"motion_blob":motion,"motion_size":5,
                "media_type":"image/jpeg","title":"Camera caption","taken_at":taken_at,
                "lat":12.0,"lon":77.0,"offset_min":330}})
    };
    let pass =
        |records: Value, key: &str| {
            let outcome = handle.command("follow.camera_roll", &json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},
            "records":records,"complete":false
        }), key).expect("the camera roll merges");
            assert_eq!(
                outcome.status,
                centraid_vault::CommandStatus::Executed,
                "{:?}",
                outcome.reason
            );
        };
    let rows = || {
        handle
            .with_vault(|vault| Ok(centraid_vault::testdoor::camera_photos(vault)?))
            .expect("photographs")
    };
    let original = record(
        &"aa".repeat(32),
        &"cc".repeat(32),
        "2025-07-01T10:00:00.000Z",
    );
    pass(json!([original.clone()]), "camera-original");
    let before = rows().remove(0);
    let rendered = record(
        &"bb".repeat(32),
        &"dd".repeat(32),
        "2026-01-01T12:00:00.000Z",
    );
    pass(json!([rendered.clone()]), "camera-rendition");
    let after = rows();
    assert_eq!(after.len(), 2);
    assert_eq!(
        after[0], before,
        "the original facts and revision stay unchanged"
    );
    assert_eq!(after[1].edited_from.as_deref(), Some(before.id.as_str()));
    assert_eq!(after[1].taken_at, before.taken_at);
    assert_eq!(after[1].effective_at, before.effective_at);
    assert_eq!(after[1].title, before.title);
    pass(json!([rendered]), "camera-rendition-reoffered");
    assert_eq!(rows().len(), 2, "a re-offered rendition commits once");
    pass(json!([original]), "camera-rendition-reverted");
    assert_eq!(rows().len(), 2, "a reverted rendition reuses its ancestor");
    let current = handle
        .with_vault(|vault| {
            Ok(centraid_vault::testdoor::camera_source_photo(
                vault, "photo-1",
            )?)
        })
        .expect("the current source");
    assert_eq!(current.as_deref(), Some(before.id.as_str()));
}

#[test]
fn an_initial_camera_original_is_the_rendered_photographs_source() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "camera_roll");
    let response = pass_store(
        &handle,
        "camera_roll",
        &ask,
        json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","cursor":"done"},
            "records":[
                {"external_id":"photo-1#camera","size":5,"fields":{"blob":"aa".repeat(32),"media_type":"image/jpeg","taken_at":"2025-07-01T10:00:00.000Z"}},
                {"external_id":"photo-1","size":5,"fields":{"blob":"bb".repeat(32),"media_type":"image/jpeg","taken_at":"2026-01-01T12:00:00.000Z"}}
            ],"complete":true
        }),
    );
    assert!(!response.declined, "{}", response.sentence);
    let photos = handle
        .with_vault(|vault| Ok(centraid_vault::testdoor::camera_photos(vault)?))
        .expect("the paired photographs");
    assert_eq!(photos.len(), 2);
    assert_ne!(photos[0].id, photos[1].id);
    assert_eq!(
        photos[1].edited_from.as_deref(),
        Some(photos[0].id.as_str())
    );
    assert_eq!(photos[1].taken_at, photos[0].taken_at);
}

#[test]
fn explicit_full_access_deletion_cancels_discovery_and_its_late_stream() {
    use centraid_vault::backup::state::DeviceState;
    let dir = tempfile::tempdir().expect("a vault directory");
    let path = dir.path().join("vault.sqlite3");
    let handle = open(&path);
    let ask = enrol_store(&handle, "camera_roll");
    let response = pass_store(
        &handle,
        "camera_roll",
        &ask,
        json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","cursor":"discovered"},
            "records":[{"external_id":"photo-1","version_token":"version-1","fields":{
                "media_type":"image/jpeg","form":"image","paired_roles":[
                    {"role":"original","os_ref":"photo-1","media_type":"image/jpeg"},
                    {"role":"camera_original","os_ref":"photo-1#camera","media_type":"image/jpeg"}
                ]}}],"metadata_only":true,"complete":true
        }),
    );
    assert!(!response.declined, "{}", response.sentence);
    let ledger = DeviceState::open_beside(&path).expect("the discovery ledger");
    let candidate = ledger.discovery_candidates(1).expect("candidate").remove(0);
    let source_key = format!(
        "{}:photo-1",
        candidate
            .origin_id
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let stage = |kind| {
        let response = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    ..Default::default()
                })),
            })
            .expect("stage response");
        let Some(wire::response::Kind::Stage(response)) = response.kind else {
            panic!("stage response")
        };
        response.kind.expect("stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) = stage(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: "image/jpeg".to_owned(),
            byte_size: 5,
            source: wire::StageSource::OsLibrary as i32,
            os_ref: "photo-1".to_owned(),
            source_key: source_key.clone(),
            version_token: "version-1".to_owned(),
            paired_role: "original".to_owned(),
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("the native stream opens")
    };
    stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
        staging_id: begun.staging_id.clone(),
        seq: 0,
        payload: b"photo".to_vec(),
    }));
    for grant in [wire::FollowGrant::Limited, wire::FollowGrant::Granted] {
        drain_events(&handle);
        assert_eq!(
            call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Trigger as i32,
                    system: "camera_roll".to_owned(),
                    ..Default::default()
                }
            )
            .asked,
            1
        );
        let next = next_store_read(&handle, "camera_roll");
        let response=call(&handle,wire::FollowRequest{verb:wire::FollowVerb::Pass as i32,system:"camera_roll".to_owned(),ask_id:next.effect_id,grant:grant as i32,input_json:json!({"origin":{"ref":"camera-roll","label":"Camera roll","cursor":"deleted"},"records":[],"gone":["photo-1"],"metadata_only":true,"complete":true}).to_string(),..Default::default()});
        assert!(!response.declined, "{}", response.sentence);
        assert_eq!(
            ledger
                .candidate_by_source_key(&source_key)
                .expect("candidate")
                .is_some(),
            grant == wire::FollowGrant::Limited
        );
    }
    assert!(
        handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(wire::stage_request::Kind::End(wire::StageEnd {
                        staging_id: begun.staging_id
                    })),
                    ..Default::default()
                }))
            })
            .is_err(),
        "the deleted source's stream is cancelled"
    );
    assert!(
        ledger
            .discovery_parts(&source_key, "version-1")
            .expect("late parts")
            .is_empty()
    );
    assert_eq!(
        ledger
            .blob_status()
            .expect("discovery status")
            .discovery_pending,
        0
    );
    let photos = handle
        .with_vault(|vault| {
            Ok(vault
                .read(|connection| Ok(centraid_vault::testdoor::photo_ids(connection)))?
                .len())
        })
        .expect("photographs");
    assert_eq!(
        photos, 0,
        "a deleted candidate cannot be revived by a late StageEnd"
    );
}

#[test]
fn camera_roll_deferred_cursor_keeps_good_assets_moving_without_a_hot_loop() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "camera_roll");
    let deferred_cursor = "ios2:scan-after-good;deferred=oversize-asset";
    let page_with_good_asset = json!({
        "origin": {"ref": "camera-roll", "label": "Camera roll", "cursor": deferred_cursor},
        "records": [{
            "external_id": "good-after-oversize",
            "size": 5,
            "fields": {
                "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "media_type": "image/jpeg",
                "taken_at": "2025-07-02T10:00:00.000Z"
            }
        }],
        "complete": false,
        "has_more": true
    });
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".to_owned(),
            ask_id: ask.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: page_with_good_asset.to_string(),
            ..Default::default()
        },
    );
    assert!(
        !response.declined,
        "{}: {}",
        response.sentence, response.output_json
    );
    assert_eq!(
        response.asked, 1,
        "the cursor advanced, so the current scan continues"
    );
    let next = next_store_read(&handle, "camera_roll");
    let read = match next.kind.expect("the next effect has a kind") {
        wire::shell_effect::Kind::StoreRead(read) => read,
        other => panic!("unexpected effect {other:?}"),
    };
    assert_eq!(read.cursor, deferred_cursor);

    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the status is present");
    assert!(status.incomplete && status.more, "{status:?}");

    // The native page has reached the end of the current scan but still carries an oversize
    // asset in its bounded deferred-ID set. It makes no cursor progress and must wait for a later
    // foreground retry instead of spinning on the same item.
    let retry_later = json!({
        "origin": {"ref": "camera-roll", "label": "Camera roll", "cursor": deferred_cursor},
        "records": [],
        "complete": false,
        "has_more": false
    });
    let response = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".to_owned(),
            ask_id: next.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: retry_later.to_string(),
            ..Default::default()
        },
    );
    assert!(!response.declined);
    assert_eq!(
        response.asked, 0,
        "deferred items are not retried in a hot loop"
    );
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the status is present");
    assert_eq!(
        status.count, 1,
        "the successfully staged later item remains filed once"
    );
    assert!(
        status.incomplete && !status.more,
        "the deferred asset remains visible as incomplete"
    );

    drain_events(&handle);
    assert_eq!(
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "camera_roll".to_owned(),
                ..Default::default()
            }
        )
        .asked,
        1
    );
    let retry = next_store_read(&handle, "camera_roll");
    let read = match retry.kind.expect("the foreground retry has a kind") {
        wire::shell_effect::Kind::StoreRead(read) => read,
        other => panic!("unexpected effect {other:?}"),
    };
    assert_eq!(
        read.cursor, deferred_cursor,
        "the oversize ID was not forgotten"
    );
}

#[test]
fn files_cleanup_proves_all_source_id_pages_and_preserves_mass_loss_doubt() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let folder = file_folder(&handle);
    let blob = stage_pdf(&handle);
    drain_events(&handle);
    let enroll = enrol_store(&handle, "files");
    let seeded = files_answer!(
        &wire::ShellFolderCursor {
            r#ref: "/Documents".to_owned(),
            ..Default::default()
        },
        &[],
        true,
        "tree-empty-proof",
        file_records(60, &blob),
        true,
        false,
        "native-at-end",
        &folder,
    );
    let seeded_result = pass_store(&handle, "files", &enroll, seeded);
    assert!(!seeded_result.declined, "{}", seeded_result.sentence);
    assert_eq!(read_file_sources(&handle, "/Documents").len(), 60);

    let trigger = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(trigger.asked, 1);
    let first_proof = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(first_read)) = first_proof.kind.as_ref() else {
        panic!("Files ask carries a store read");
    };
    let first_cursor = first_read.folder_cursors[0].clone();
    assert_eq!(
        wire::ShellFolderReadPhase::try_from(first_cursor.phase).unwrap(),
        wire::ShellFolderReadPhase::ProveGone
    );
    assert_eq!(first_cursor.known_external_ids.len(), 50);
    assert!(first_cursor.known_external_ids_more);
    let first_page = files_answer!(
        &first_cursor,
        &first_cursor.known_external_ids,
        true,
        "tree-empty-proof",
        Vec::new(),
        false,
        false,
        &first_cursor.cursor,
        &folder,
    );
    let first_result = pass_store(&handle, "files", &first_proof, first_page);
    assert!(!first_result.declined, "{}", first_result.sentence);
    assert_eq!(first_result.asked, 1);
    assert_eq!(read_file_sources(&handle, "/Documents").len(), 60);

    let second_proof = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(second_read)) = second_proof.kind.as_ref() else {
        panic!("Files second page carries a store read");
    };
    let second_cursor = second_read.folder_cursors[0].clone();
    assert_eq!(second_cursor.walk_id, first_cursor.walk_id);
    assert_eq!(second_cursor.known_external_ids.len(), 10);
    assert!(!second_cursor.known_external_ids_more);
    let second_page = files_answer!(
        &second_cursor,
        &second_cursor.known_external_ids,
        true,
        "tree-empty-proof",
        Vec::new(),
        false,
        false,
        &second_cursor.cursor,
        &folder,
    );
    let second_result = pass_store(&handle, "files", &second_proof, second_page);
    assert!(!second_result.declined, "{}", second_result.sentence);
    assert_eq!(second_result.asked, 1);

    let import = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(import_read)) = import.kind.as_ref() else {
        panic!("the content phase carries a store read");
    };
    let import_cursor = import_read.folder_cursors[0].clone();
    assert_eq!(
        wire::ShellFolderReadPhase::try_from(import_cursor.phase).unwrap(),
        wire::ShellFolderReadPhase::Import
    );
    assert_eq!(import_cursor.walk_fingerprint, "tree-empty-proof");
    let empty_provider = files_answer!(
        &import_cursor,
        &[],
        true,
        "tree-empty-proof",
        Vec::new(),
        true,
        false,
        "native-at-end",
        &folder,
    );
    let final_result = pass_store(&handle, "files", &import, empty_provider);
    assert!(!final_result.declined, "{}", final_result.sentence);
    assert_eq!(final_result.asked, 0);
    assert_eq!(read_file_sources(&handle, "/Documents").len(), 60);
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("Files status is present");
    assert_eq!(status.doubted, 60);
    assert!(status.incomplete, "mass loss stays visible as incomplete");
}

#[test]
fn files_metadata_failure_or_changed_tree_cannot_authorize_cleanup() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let folder = file_folder(&handle);
    let blob = stage_pdf(&handle);
    drain_events(&handle);
    let enroll = enrol_store(&handle, "files");
    let seeded = files_answer!(
        &wire::ShellFolderCursor {
            r#ref: "/Documents".to_owned(),
            ..Default::default()
        },
        &[],
        true,
        "unused",
        file_records(2, &blob),
        true,
        false,
        "native-at-end",
        &folder,
    );
    assert!(!pass_store(&handle, "files", &enroll, seeded).declined);

    let trigger = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(trigger.asked, 1);
    let proof = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(proof_read)) = proof.kind.as_ref() else {
        panic!("Files ask carries a store read");
    };
    let proof_cursor = proof_read.folder_cursors[0].clone();

    let failed_walk = files_answer!(
        &proof_cursor,
        &[],
        false,
        "tree-v1",
        Vec::new(),
        false,
        false,
        &proof_cursor.cursor,
        &folder,
    );
    let incomplete_walk = pass_store(&handle, "files", &proof, failed_walk);
    assert_eq!(
        incomplete_walk.asked, 1,
        "bounded safe import follows the proof: {incomplete_walk:?}"
    );
    assert_eq!(read_file_sources(&handle, "/Documents").len(), 2);
    let import = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(import_read)) = import.kind.as_ref() else {
        panic!("an incomplete proof may still advance safe content");
    };
    let import_cursor = import_read.folder_cursors[0].clone();
    assert_eq!(
        wire::ShellFolderReadPhase::try_from(import_cursor.phase).unwrap(),
        wire::ShellFolderReadPhase::Import
    );
    assert_eq!(import_cursor.walk_fingerprint, "tree-v1");
    let safe_import = files_answer!(
        &import_cursor,
        &[],
        false,
        "tree-v1",
        file_records(3, &blob),
        false,
        false,
        &import_cursor.cursor,
        &folder,
    );
    let imported = pass_store(&handle, "files", &import, safe_import);
    assert!(!imported.declined, "{}", imported.sentence);
    assert_eq!(read_file_sources(&handle, "/Documents").len(), 3);
    let failed_status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("Files status is present");
    assert!(failed_status.incomplete);

    let trigger = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(trigger.asked, 1);
    let proof = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(proof_read)) = proof.kind.as_ref() else {
        panic!("Files ask carries a store read");
    };
    let proof_cursor = proof_read.folder_cursors[0].clone();
    let valid_proof = files_answer!(
        &proof_cursor,
        &proof_cursor.known_external_ids,
        true,
        "tree-v1",
        Vec::new(),
        false,
        false,
        &proof_cursor.cursor,
        &folder,
    );
    assert_eq!(pass_store(&handle, "files", &proof, valid_proof).asked, 1);
    let import = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(import_read)) = import.kind.as_ref() else {
        panic!("Files content phase carries a store read");
    };
    let import_cursor = import_read.folder_cursors[0].clone();
    let changed_tree = files_answer!(
        &import_cursor,
        &[],
        true,
        "tree-v2",
        Vec::new(),
        true,
        false,
        "native-at-end",
        &folder,
    );
    let changed = pass_store(&handle, "files", &import, changed_tree);
    assert!(
        changed.declined,
        "a changed metadata tree is refused before deletion"
    );
    assert_eq!(read_file_sources(&handle, "/Documents").len(), 3);
}

#[test]
fn a_partial_folder_answer_cannot_apply_a_complete_deletion_proof() {
    use wire::FollowGrant::{Granted, Limited};
    for (proof_grant, import_grant, complete) in [
        (Granted, Granted, false),
        (Granted, Limited, true),
        (Limited, Granted, true),
        (Granted, Granted, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let handle = open(&dir.path().join("vault.sqlite3"));
        let seed = picked_folder("A", None, file_records(2, &stage_pdf(&handle)));
        assert!(!choose_folders(&handle, vec![seed]).declined);
        let home = file_origins(&handle).remove(0).fills.unwrap();
        handle.resume_follow();
        for (phase, grant) in [
            (wire::ShellFolderReadPhase::ProveGone, proof_grant),
            (wire::ShellFolderReadPhase::Import, import_grant),
        ] {
            let ask = next_store_read(&handle, "files");
            let Some(wire::shell_effect::Kind::StoreRead(read)) = &ask.kind else {
                panic!("a walk")
            };
            let cursor = &read.folder_cursors[0];
            assert_eq!(cursor.phase(), phase);
            let proof = phase == wire::ShellFolderReadPhase::ProveGone;
            let gone = if proof {
                vec!["file/0000.pdf".to_owned()]
            } else {
                vec![]
            };
            let page = files_answer!(
                cursor,
                &gone,
                true,
                "same-tree",
                Vec::new(),
                !proof && complete,
                false,
                &cursor.cursor,
                &home
            );
            let response = call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Pass as i32,
                    system: "files".into(),
                    ask_id: ask.effect_id,
                    grant: grant as i32,
                    input_json: page.to_string(),
                    ..Default::default()
                },
            );
            assert!(!response.declined);
        }
        let expected_removal = proof_grant == Granted && import_grant == Granted && complete;
        let live = centraid_domain::read::Reader::open(handle.path())
            .unwrap()
            .run(
                &centraid_domain::apps::entity::BY_KIND_RECENT,
                &centraid_domain::read::Args::new().text("kind", "document"),
            )
            .unwrap()
            .rows;
        assert_eq!(live.len(), if expected_removal { 1 } else { 2 });
        let status = call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Status as i32,
                system: "files".into(),
                ..Default::default()
            },
        )
        .status
        .unwrap();
        assert_eq!(status.incomplete, !expected_removal);
    }
}

#[test]
fn a_files_cursor_from_another_installation_is_not_reused() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let folder = file_folder(&handle);
    let blob = stage_pdf(&handle);
    drain_events(&handle);
    let enroll = enrol_store(&handle, "files");
    let mut seed = files_answer!(
        &wire::ShellFolderCursor {
            r#ref: "/Documents".to_owned(),
            ..Default::default()
        },
        &[],
        true,
        "unused",
        file_records(1, &blob),
        true,
        false,
        "cursor-from-old-install",
        &folder,
    );
    seed["snapshots"][0]["origin"]["device_id"] = json!("old-install");
    assert!(!pass_store(&handle, "files", &enroll, seed).declined);
    put_device(&handle, "install-id", "new-install");

    drain_events(&handle);
    let trigger = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(trigger.asked, 1);
    let read = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(read)) = read.kind.as_ref() else {
        panic!("Files asks for a fresh install-scoped walk");
    };
    assert_eq!(read.folder_cursors[0].cursor, "");
    assert_eq!(
        wire::ShellFolderReadPhase::try_from(read.folder_cursors[0].phase).unwrap(),
        wire::ShellFolderReadPhase::ProveGone
    );
}

#[test]
fn files_restart_between_proof_and_import_discards_cleanup_authority() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let path = dir.path().join("vault.sqlite3");
    let (folder, old_import, fingerprint) = {
        let handle = open(&path);
        let folder = file_folder(&handle);
        let blob = stage_pdf(&handle);
        drain_events(&handle);
        let enroll = enrol_store(&handle, "files");
        let seeded = files_answer!(
            &wire::ShellFolderCursor {
                r#ref: "/Documents".to_owned(),
                ..Default::default()
            },
            &[],
            true,
            "unused",
            file_records(1, &blob),
            true,
            false,
            "native-at-end",
            &folder,
        );
        assert!(!pass_store(&handle, "files", &enroll, seeded).declined);
        let trigger = call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "files".to_owned(),
                ..Default::default()
            },
        );
        assert_eq!(trigger.asked, 1);
        let proof = next_store_read(&handle, "files");
        let Some(wire::shell_effect::Kind::StoreRead(proof_read)) = proof.kind.as_ref() else {
            panic!("Files ask carries a store read");
        };
        let proof_cursor = proof_read.folder_cursors[0].clone();
        let fingerprint = "stable-tree".to_owned();
        let response = files_answer!(
            &proof_cursor,
            &proof_cursor.known_external_ids,
            true,
            &fingerprint,
            Vec::new(),
            false,
            false,
            &proof_cursor.cursor,
            &folder,
        );
        assert_eq!(pass_store(&handle, "files", &proof, response).asked, 1);
        let old_import = next_store_read(&handle, "files");
        (folder, old_import, fingerprint)
    };

    let reopened = open(&path);
    let response = call(
        &reopened,
        wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(response.asked, 1);
    let fresh = next_store_read(&reopened, "files");
    let Some(wire::shell_effect::Kind::StoreRead(fresh_read)) = fresh.kind.as_ref() else {
        panic!("reopened Files ask carries a store read");
    };
    let fresh_cursor = fresh_read.folder_cursors[0].clone();
    assert_eq!(
        wire::ShellFolderReadPhase::try_from(fresh_cursor.phase).unwrap(),
        wire::ShellFolderReadPhase::ProveGone,
        "reopen starts a fresh proof, never reuses Import approval"
    );
    assert_ne!(fresh_cursor.walk_fingerprint, fingerprint);
    let stale = pass_store(
        &reopened,
        "files",
        &old_import,
        files_answer!(
            &fresh_cursor,
            &[],
            true,
            &fingerprint,
            Vec::new(),
            true,
            false,
            "native-at-end",
            &folder,
        ),
    );
    assert!(stale.stale, "the previous process's import answer is stale");
    assert_eq!(read_file_sources(&reopened, "/Documents").len(), 1);
}

fn two_followed_folders(handle: &Handle) -> (String, String) {
    let documents = file_folder(handle);
    let archive = handle
        .command(
            "container.create",
            &json!({"kind":"folder","title":"Archive"}),
            "files-test-archive-folder",
        )
        .expect("the second folder is created")
        .output["id"]
        .as_str()
        .expect("the second folder has an ID")
        .to_owned();
    drain_events(handle);
    let enroll = enrol_store(handle, "files");
    let enrolled = call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "files".to_owned(),
            ask_id: enroll.effect_id,
            grant: wire::FollowGrant::Granted as i32,
            input_json: json!({
                "snapshots": [
                    {"origin":{"ref":"/Documents","label":"Documents","fills":documents},"records":[],"complete":true},
                    {"origin":{"ref":"/Archive","label":"Archive","fills":archive},"records":[],"complete":true}
                ]
            }).to_string(),
            ..Default::default()
        },
    );
    assert!(!enrolled.declined, "{}", enrolled.sentence);

    (documents, archive)
}

#[test]
fn a_retired_files_origin_drops_its_pending_proof_before_the_next_folder_runs() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let (documents, archive) = two_followed_folders(&handle);
    drain_events(&handle);
    assert_eq!(
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "files".to_owned(),
                ..Default::default()
            }
        )
        .asked,
        1
    );
    let retired_ask = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(read)) = retired_ask.kind.as_ref() else {
        panic!("the current folder receives a cursor")
    };
    assert_eq!(read.folder_cursors[0].r#ref, "/Archive");

    handle
        .command(
            "follow.stop",
            &json!({"system":"files","ref":"/Archive"}),
            "files-stop-archive",
        )
        .expect("the in-flight folder is retired");
    let stale = pass_store(
        &handle,
        "files",
        &retired_ask,
        files_answer!(
            &read.folder_cursors[0],
            &[],
            true,
            "retired-tree",
            Vec::new(),
            false,
            false,
            &read.folder_cursors[0].cursor,
            &archive,
        ),
    );
    assert!(
        stale.declined || stale.stale,
        "a retired origin cannot complete its old proof: {stale:?}"
    );

    drain_events(&handle);
    assert_eq!(
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "files".to_owned(),
                ..Default::default()
            }
        )
        .asked,
        1
    );
    let next = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(read)) = next.kind.as_ref() else {
        panic!("the remaining folder receives the next cursor")
    };
    assert_eq!(read.folder_cursors[0].r#ref, "/Documents");
    let proof = files_answer!(
        &read.folder_cursors[0],
        &[],
        true,
        "documents-tree",
        Vec::new(),
        false,
        false,
        &read.folder_cursors[0].cursor,
        &documents,
    );
    assert_eq!(pass_store(&handle, "files", &next, proof).asked, 1);
    let import = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(import_read)) = import.kind.as_ref() else {
        panic!("the remaining folder proceeds to import")
    };
    assert_eq!(
        wire::ShellFolderReadPhase::try_from(import_read.folder_cursors[0].phase).unwrap(),
        wire::ShellFolderReadPhase::Import
    );
    let final_page = files_answer!(
        &import_read.folder_cursors[0],
        &[],
        true,
        "documents-tree",
        Vec::new(),
        true,
        false,
        "documents-end",
        &documents,
    );
    assert!(!pass_store(&handle, "files", &import, final_page).declined);
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("Files status is present");
    assert!(
        !status.incomplete,
        "the retired proof did not poison the next folder"
    );
}

#[test]
fn stop_following_prevents_new_camera_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.sqlite3");
    let handle = open(&path);
    let ask = enrol_store(&handle, "camera_roll");
    let pass = pass_store(
        &handle,
        "camera_roll",
        &ask,
        json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","cursor":"discovered"},
            "records":[{"external_id":"photo-1","version_token":"v1","fields":{
                "media_type":"image/jpeg","form":"image","paired_roles":[{"role":"original","os_ref":"photo-1","media_type":"image/jpeg"}]
            }}],"metadata_only":true,"complete":true
        }),
    );
    assert!(!pass.declined, "{pass:?}");
    let reply = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::RollRefs(wire::RollRefsRequest {
                after: String::new(),
                limit: 50,
            })),
        })
        .unwrap();
    let Some(wire::response::Kind::RollRefs(refs)) = reply.kind else {
        panic!("roll references")
    };
    assert_eq!(
        refs.os_refs,
        ["photo-1"],
        "metadata-only rows are eligible for deletion review"
    );

    let origin = hex::encode(&blake3::hash(b"camera-roll").as_bytes()[..16]);
    let begin = wire::StageBegin {
        media_type: "image/jpeg".into(),
        os_ref: "photo-1".into(),
        byte_size: 7,
        source_key: format!("{origin}:photo-1"),
        version_token: "v1".into(),
        paired_role: "original".into(),
        source: wire::StageSource::OsLibrary as i32,
        ..Default::default()
    };
    let stage = |message| {
        handle.call(&wire::Request {
            kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                kind: Some(message),
                ..Default::default()
            })),
        })
    };
    let Some(wire::response::Kind::Stage(wire::StageResponse {
        kind: Some(wire::stage_response::Kind::Begun(staged)),
    })) = stage(wire::stage_request::Kind::Begin(begin.clone().into()))
        .expect("camera read starts")
        .kind
    else {
        panic!("staging id")
    };
    stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
        staging_id: staged.staging_id.clone(),
        seq: 0,
        payload: b"picture".to_vec(),
    }))
    .expect("photo bytes started");
    let stop = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Stop as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    );
    assert!(!stop.declined, "{stop:?}");
    assert!(
        stage(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: staged.staging_id
        }))
        .is_err()
    );
    assert!(stage(wire::stage_request::Kind::Begin(begin.into())).is_err());
    let result = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Drain(wire::DrainRequest {
                rule: wire::TransferRule::WifiOnly as i32,
                ..Default::default()
            })),
        })
        .unwrap();
    let Some(wire::response::Kind::Drain(drained)) = result.kind else {
        panic!()
    };
    assert!(
        drained.need_bytes.is_empty(),
        "still asked for {:?}",
        drained.need_bytes
    );
}

fn stage_answer(handle: &Handle, kind: wire::stage_request::Kind) -> wire::stage_response::Kind {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                kind: Some(kind),
                owner_vault_id: String::new(),
            })),
        })
        .expect("staging answers");
    let Some(wire::response::Kind::Stage(response)) = response.kind else {
        panic!("a stage response");
    };
    response.kind.expect("stage kind")
}

fn held_begin(bytes: &[u8]) -> wire::StageBegin {
    wire::StageBegin {
        media_type: "image/jpeg".to_owned(),
        byte_size: bytes.len() as u64,
        source: wire::StageSource::Owned as i32,
        held_hash: blake3::hash(bytes).as_bytes().to_vec(),
        ..Default::default()
    }
}

fn answered_held(handle: &Handle, begin: wire::StageBegin) -> bool {
    match stage_answer(handle, wire::stage_request::Kind::Begin(begin.into())) {
        wire::stage_response::Kind::Handle(held) => {
            assert!(held.already_held);
            true
        }
        wire::stage_response::Kind::Begun(begun) => {
            stage_answer(
                handle,
                wire::stage_request::Kind::Abort(wire::StageAbort {
                    staging_id: begun.staging_id,
                }),
            );
            false
        }
        other => panic!("unexpected stage answer {other:?}"),
    }
}

fn follow_a_photographed_contact(handle: &Handle, bytes: &[u8]) -> String {
    let wire::stage_response::Kind::Begun(begun) = stage_answer(
        handle,
        wire::stage_request::Kind::Begin(held_begin(bytes).into()),
    ) else {
        panic!("a photo the vault does not hold is staged");
    };
    stage_answer(
        handle,
        wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }),
    );
    let wire::stage_response::Kind::Handle(staged) = stage_answer(
        handle,
        wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }),
    ) else {
        panic!("a handle");
    };
    let ask = enrol(handle);
    let done = pass(
        handle,
        &ask,
        json!({
            "origin": {"ref": "icloud", "label": "iCloud", "device_id": "this-phone"},
            "records": [{
                "external_id": "contact-1",
                "device_id": "this-phone",
                "fields": {
                    "title": "Grace Hopper",
                    "avatar": staged.content_hash
                },
                "size": bytes.len()
            }],
            "complete": true
        })
        .to_string(),
    );
    assert!(!done.declined, "{}", done.sentence);
    handle
        .with_vault(|vault| {
            Ok(vault.holds_avatar(
                blake3::hash(bytes).as_bytes(),
                i64::try_from(bytes.len()).expect("fits"),
            )?)
        })
        .expect("the vault reads")
        .then_some(())
        .expect("the followed contact names the photo");
    staged.content_hash
}

#[test]
fn a_contact_photo_the_vault_holds_is_answered_at_the_begin() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.db"));
    let photo = b"one contact photo".to_vec();
    let hash = follow_a_photographed_contact(&handle, &photo);

    assert!(answered_held(&handle, held_begin(&photo)));

    let mut longer = held_begin(&photo);
    longer.byte_size += 1;
    assert!(!answered_held(&handle, longer));
    assert!(!answered_held(&handle, held_begin(b"a changed photo")));

    let elsewhere = tempfile::tempdir().unwrap();
    let other = open(&elsewhere.path().join("vault.db"));
    assert!(!answered_held(&other, held_begin(&photo)));

    let stored = handle
        .bytes()
        .expect("a store")
        .store()
        .path_for(centraid_blobs::ContentHash::parse_hex(&hash).expect("a hash"));
    std::fs::write(&stored, b"one contact phot0").expect("corrupts");
    assert!(!answered_held(&handle, held_begin(&photo)));
    std::fs::remove_file(&stored).expect("removes");
    assert!(!answered_held(&handle, held_begin(&photo)));
}

#[test]
fn a_held_photo_survives_the_trash_and_is_asked_for_again_after_a_purge() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.db"));
    let photo = b"one contact photo".to_vec();
    follow_a_photographed_contact(&handle, &photo);
    let person = centraid_domain::read::Reader::open(handle.path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::BY_KIND_RECENT,
            &centraid_domain::read::Args::new().text("kind", "person"),
        )
        .expect("the people read")
        .rows
        .into_iter()
        .find(|row| row.title == "Grace Hopper")
        .expect("the contact")
        .id;
    let run = |name: &str| {
        let outcome = handle
            .command(name, &json!({ "id": person }), name)
            .expect("the command runs");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "{:?}",
            outcome.reason
        );
    };
    run("entity.trash");
    assert!(answered_held(&handle, held_begin(&photo)));
    run("entity.purge");
    assert!(!answered_held(&handle, held_begin(&photo)));
}

#[test]
fn a_held_hash_is_only_for_owned_bytes_of_a_known_size() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.db"));
    let mut library = held_begin(b"photo");
    library.source = wire::StageSource::OsLibrary as i32;
    library.os_ref = "photo-1".to_owned();
    let mut unsized_one = held_begin(b"photo");
    unsized_one.byte_size = 0;
    let mut short = held_begin(b"photo");
    short.held_hash.truncate(8);
    for begin in [library, unsized_one, short] {
        assert!(
            handle
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                        kind: Some(wire::stage_request::Kind::Begin(begin.into())),
                        owner_vault_id: String::new(),
                    })),
                })
                .is_err()
        );
    }
}

#[test]
fn a_camera_roll_ask_names_its_vault() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.db"));
    let ask = enrol_store(&handle, "camera_roll");
    let Some(wire::shell_effect::Kind::StoreRead(read)) = ask.kind else {
        panic!("a camera roll read");
    };
    let vault = handle
        .with_vault(|vault| Ok(vault.vault_id()?))
        .expect("the vault reads");
    assert_eq!(Some(read.vault_id), vault);
}

fn calendar_read(effect: &wire::ShellEffect) -> &wire::ShellStoreRead {
    match effect.kind.as_ref() {
        Some(wire::shell_effect::Kind::StoreRead(read)) => read,
        other => panic!("unexpected effect {other:?}"),
    }
}

fn calendar_event(external_id: &str, day: &str) -> Value {
    json!({ "external_id": external_id, "fields": {
        "title": external_id, "starts": format!("{day}T09:00"), "ends": format!("{day}T10:00"),
        "timing": "floating", "rule": null } })
}

fn calendar_answer(records: Vec<Value>, gone: &[&str]) -> Value {
    let mut snapshot =
        json!({ "origin": { "ref": "calendar:home", "label": "Home" }, "records": records });
    if !gone.is_empty() {
        snapshot["gone"] = json!(gone);
    }
    json!({ "snapshots": [snapshot] })
}

fn calendar_pass(
    handle: &Handle,
    ask: &wire::ShellEffect,
    grant: wire::FollowGrant,
    input: Value,
) -> wire::FollowResponse {
    call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "calendar".to_owned(),
            ask_id: ask.effect_id,
            grant: grant as i32,
            input_json: input.to_string(),
            ..Default::default()
        },
    )
}

fn calendar_again(handle: &Handle) -> wire::ShellEffect {
    drain_events(handle);
    call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Enrol as i32,
            system: "calendar".to_owned(),
            ..Default::default()
        },
    );
    next_store_read(handle, "calendar")
}

fn browse_calendar(handle: &Handle, first: &str, last: &str, zone: &str) -> u32 {
    call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            system: "calendar".to_owned(),
            calendar_window: Some(wire::ShellCalendarWindow {
                first_day: first.to_owned(),
                last_day: last.to_owned(),
                zone: zone.to_owned(),
            }),
            ..Default::default()
        },
    )
    .asked
}

#[test]
fn calendar_browsing_coalesces_dates_and_refreshes_both_home_and_the_visible_window() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let browse = |day: &str| browse_calendar(&handle, day, day, "Asia/Kolkata");
    assert_eq!(browse("2021-03-20"), 0);
    let first = enrol_store(&handle, "calendar");
    assert!(calendar_read(&first).ask_permission);
    assert_eq!(browse("2020-07-04"), 0);
    assert_eq!(browse("2016-01-04"), 0);
    let pass = |ask: &wire::ShellEffect, records| {
        let answer = calendar_pass(
            &handle,
            ask,
            wire::FollowGrant::Granted,
            calendar_answer(records, &[]),
        );
        assert!(!answer.declined && !answer.stale, "{answer:?}");
        answer.asked
    };
    assert_eq!(pass(&first, vec![calendar_event("home", "2026-11-28")]), 1);
    let old = next_store_read(&handle, "calendar");
    let read = calendar_read(&old);
    assert!(!read.ask_permission);
    let view = read.calendar_window.as_ref().unwrap();
    assert_eq!(
        (&*view.first_day, &*view.last_day),
        ("2015-12-21", "2016-01-18")
    );
    assert!(known(&old).is_empty());
    assert_eq!(pass(&old, vec![calendar_event("old", "2016-01-04")]), 0);
    assert_eq!(browse("2016-01-07"), 0);
    assert_eq!(
        browse_calendar(&handle, "2032-01-01", "2032-12-31", "Asia/Kolkata"),
        1
    );
    let future = next_store_read(&handle, "calendar");
    assert!(known(&future).is_empty());
    let mut snapshot = calendar_answer(
        vec![calendar_event("future", "2032-02-29")],
        &["old", "home"],
    );
    snapshot["snapshots"][0]["complete"] = json!(true);
    let reply = calendar_pass(&handle, &future, wire::FollowGrant::Granted, snapshot);
    assert!(
        !reply.declined && !reply.stale && reply.asked == 0,
        "{reply:?}"
    );
    assert_eq!(live_events(&handle), ["future", "home", "old"]);
    assert_eq!(
        browse_calendar(&handle, "2032-02-29", "2032-02-29", "America/New_York"),
        1
    );
    let shifted = next_store_read(&handle, "calendar");
    assert_eq!(known(&shifted), ["future"]);
    assert_eq!(pass(&shifted, Vec::new()), 0);
    assert_eq!(
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "calendar".to_owned(),
                ..Default::default()
            }
        )
        .asked,
        1
    );
    let home = next_store_read(&handle, "calendar");
    assert_eq!(known(&home), ["home"]);
    assert_eq!(pass(&home, Vec::new()), 1);
    let visible = next_store_read(&handle, "calendar");
    assert_eq!(known(&visible), ["future"]);
    assert!(!calendar_read(&visible).ask_permission);
    assert_eq!(pass(&visible, Vec::new()), 0);
    assert_eq!(live_events(&handle), ["future", "home", "old"]);
}

#[test]
fn calendar_range_refresh_preserves_a_member_edit_and_rejects_a_late_revoked_answer() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let first = enrol_store(&handle, "calendar");
    let pass = |ask: &wire::ShellEffect, input| {
        calendar_pass(&handle, ask, wire::FollowGrant::Granted, input)
    };
    pass(&first, calendar_answer(vec![], &[]));
    let browse = |day: &str| browse_calendar(&handle, day, day, "UTC");
    assert_eq!(browse("2001-01-01"), 1);
    let old = next_store_read(&handle, "calendar");
    let mut event = calendar_event("phone", "2001-01-01");
    pass(&old, calendar_answer(vec![event.clone()], &[]));
    let id = centraid_domain::read::Reader::open(handle.path())
        .unwrap()
        .run(
            &centraid_domain::apps::entity::BY_KIND_RECENT,
            &centraid_domain::read::Args::new().text("kind", "event"),
        )
        .unwrap()
        .rows[0]
        .id
        .clone();
    let edit = handle
        .command("event.edit", &json!({"id": id, "title":"Mine"}), "edit")
        .unwrap();
    assert_eq!(
        edit.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        edit.reason
    );
    assert_eq!(browse("2040-10-02"), 1);
    let later = next_store_read(&handle, "calendar");
    assert_eq!(browse("2001-01-01"), 0);
    assert_eq!(pass(&later, calendar_answer(vec![], &[])).asked, 1);
    let reread = next_store_read(&handle, "calendar");
    event["fields"]["title"] = json!("Source change");
    event["fields"]["location"] = json!("Leeds");
    assert!(!pass(&reread, calendar_answer(vec![event], &[])).declined);
    assert_eq!(live_events(&handle), ["Mine"]);
    let amended = centraid_domain::read::Reader::open(handle.path())
        .unwrap()
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &centraid_domain::read::Args::new().text("id", &id),
        )
        .unwrap();
    assert_eq!(amended.rows[0].location.as_deref(), Some("Leeds"));
    assert_eq!(browse("2031-01-01"), 1);
    let pending = next_store_read(&handle, "calendar");
    let observe = |grant: wire::FollowGrant| {
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::ObserveAccess as i32,
                access: [("calendar".to_owned(), grant as i32)].into(),
                ..Default::default()
            },
        )
    };
    observe(wire::FollowGrant::Refused);
    assert!(pass(&pending, calendar_answer(vec![], &["phone"])).stale);
    assert_eq!(browse("1999-11-15"), 0);
    assert_eq!(live_events(&handle), ["Mine"]);
    assert_eq!(observe(wire::FollowGrant::Granted).asked, 1);
    let resumed = next_store_read(&handle, "calendar");
    assert!(!calendar_read(&resumed).ask_permission);
    assert_eq!(pass(&resumed, calendar_answer(Vec::new(), &[])).asked, 1);
    let view = next_store_read(&handle, "calendar");
    assert_eq!(
        calendar_read(&view)
            .calendar_window
            .as_ref()
            .unwrap()
            .first_day,
        "1999-11-01"
    );
}
fn calendar_status(handle: &Handle) -> wire::FollowStatus {
    call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "calendar".to_owned(),
            ..Default::default()
        },
    )
    .status
    .expect("the follow status is present")
}

fn known(effect: &wire::ShellEffect) -> Vec<String> {
    calendar_read(effect)
        .calendar_known
        .iter()
        .flat_map(|calendar| calendar.external_ids.clone())
        .collect()
}

fn live_events(handle: &Handle) -> Vec<String> {
    let mut titles: Vec<String> = centraid_domain::read::Reader::open(handle.path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::BY_KIND_RECENT,
            &centraid_domain::read::Args::new().text("kind", "event"),
        )
        .expect("the events read")
        .rows
        .into_iter()
        .map(|row| row.title)
        .collect();
    titles.sort();
    titles
}

#[test]
fn a_calendar_ask_names_the_followed_events_the_window_should_hold() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let first = enrol_store(&handle, "calendar");
    assert!(calendar_read(&first).calendar_known.is_empty());
    let mut series = calendar_event("series", "2020-01-06");
    series["fields"]["rule"] = json!("FREQ=WEEKLY");
    calendar_pass(
        &handle,
        &first,
        wire::FollowGrant::Granted,
        calendar_answer(
            vec![
                calendar_event("soon", "2026-11-28"),
                calendar_event("old", "2026-01-05"),
                calendar_event("far", "2027-06-01"),
                series,
            ],
            &[],
        ),
    );
    let next = calendar_again(&handle);
    assert_eq!(
        calendar_read(&next).calendar_known[0].r#ref,
        "calendar:home"
    );
    assert_eq!(known(&next), ["series", "soon"]);
    assert!(!calendar_status(&handle).incomplete);
}

#[test]
fn only_a_granted_read_that_proves_a_deletion_trashes_an_event() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let first = enrol_store(&handle, "calendar");
    let both = || {
        vec![
            calendar_event("kept", "2026-11-28"),
            calendar_event("deleted", "2026-11-29"),
        ]
    };
    calendar_pass(
        &handle,
        &first,
        wire::FollowGrant::Granted,
        calendar_answer(both(), &[]),
    );
    for grant in [
        wire::FollowGrant::Cancelled,
        wire::FollowGrant::Unavailable,
        wire::FollowGrant::Refused,
        wire::FollowGrant::Restricted,
        wire::FollowGrant::Limited,
    ] {
        let ask = calendar_again(&handle);
        calendar_pass(
            &handle,
            &ask,
            grant,
            calendar_answer(Vec::new(), &["deleted"]),
        );
        assert_eq!(live_events(&handle), ["deleted", "kept"], "{grant:?}");
    }
    let ask = calendar_again(&handle);
    calendar_pass(
        &handle,
        &ask,
        wire::FollowGrant::Granted,
        calendar_answer(vec![calendar_event("kept", "2026-11-28")], &[]),
    );
    assert_eq!(live_events(&handle), ["deleted", "kept"]);

    let ask = calendar_again(&handle);
    calendar_pass(
        &handle,
        &ask,
        wire::FollowGrant::Granted,
        calendar_answer(vec![calendar_event("kept", "2026-11-28")], &["deleted"]),
    );
    assert_eq!(live_events(&handle), ["kept"]);
    assert!(!calendar_status(&handle).incomplete);

    let ask = calendar_again(&handle);
    assert_eq!(known(&ask), ["kept"]);
    calendar_pass(
        &handle,
        &ask,
        wire::FollowGrant::Granted,
        calendar_answer(both(), &[]),
    );
    assert_eq!(live_events(&handle), ["deleted", "kept"]);
}

#[test]
fn an_event_the_member_restored_is_not_asked_about_again() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let first = enrol_store(&handle, "calendar");
    calendar_pass(
        &handle,
        &first,
        wire::FollowGrant::Granted,
        calendar_answer(vec![calendar_event("deleted", "2026-11-29")], &[]),
    );
    let ask = calendar_again(&handle);
    calendar_pass(
        &handle,
        &ask,
        wire::FollowGrant::Granted,
        calendar_answer(Vec::new(), &["deleted"]),
    );
    assert!(live_events(&handle).is_empty());
    let trashed = centraid_domain::read::Reader::open(handle.path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::calendar::TRASH,
            &centraid_domain::read::Args::new(),
        )
        .expect("the trash reads")
        .rows;
    let restored = handle
        .command("entity.restore", &json!({ "id": trashed[0].id }), "restore")
        .expect("the command runs");
    assert_eq!(
        restored.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        restored.reason
    );
    assert_eq!(live_events(&handle), ["deleted"]);
    assert!(known(&calendar_again(&handle)).is_empty());
}

#[test]
fn an_unchanged_calendar_of_five_hundred_events_is_one_list_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let first = enrol_store(&handle, "calendar");
    let all = || {
        (0..500)
            .map(|n| calendar_event(&format!("e{n:03}"), "2026-11-28"))
            .collect::<Vec<_>>()
    };
    calendar_pass(
        &handle,
        &first,
        wire::FollowGrant::Granted,
        calendar_answer(all(), &[]),
    );
    let ask = calendar_again(&handle);
    assert_eq!(known(&ask).len(), 500);
    let response = calendar_pass(
        &handle,
        &ask,
        wire::FollowGrant::Granted,
        calendar_answer(all(), &[]),
    );
    let output: Value = serde_json::from_str(&response.output_json).expect("output");
    assert_eq!(output["unchanged"], 500);
    assert_eq!(output["trashed"], 0);
}

#[test]
fn a_calendar_event_the_vault_refuses_is_said_to_be_unread() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let handle = open(&dir.path().join("vault.sqlite3"));
    let ask = enrol_store(&handle, "calendar");
    let mut bad = calendar_event("bad", "2026-11-28");
    bad["fields"]["timing"] = json!("all-day");
    bad["fields"]["zone"] = json!("UTC");
    calendar_pass(
        &handle,
        &ask,
        wire::FollowGrant::Granted,
        calendar_answer(vec![calendar_event("good", "2026-11-28"), bad], &[]),
    );
    let status = calendar_status(&handle);
    assert_eq!(status.count, 1);
    assert!(status.incomplete);
}

const PHONE_STORES: [&str; 5] = ["contacts", "calendar", "reminders", "health", "camera_roll"];

fn store_answer(system: &str, cursor: &str) -> Value {
    match system {
        "contacts" => serde_json::from_str(&snapshot("First Name")).expect("the contact answer"),
        "calendar" => calendar_answer(vec![calendar_event("dentist", "2026-11-28")], &[]),
        "reminders" => json!({ "snapshots": [{
            "origin": { "ref": "list:home", "label": "Home" },
            "records": [{ "external_id": "milk",
                "fields": { "title": "Buy milk", "status": "open", "done_at": null } }],
            "complete": true
        }] }),
        "health" => {
            let origin =
                json!({ "system": "health", "ref": "store:apple-health", "cursor": cursor });
            json!({
                "workouts": { "origin": { "ref": "store:apple-health", "label": "Apple Health" },
                    "records": [], "complete": false },
                "totals": { "origin": origin,
                    "days": [{ "day": "2026-11-25", "metric": "steps", "value": 8000 }] }
            })
        }
        _ => json!({
            "origin": { "ref": "camera-roll", "label": "Camera roll", "cursor": cursor },
            "records": [{ "external_id": "photo-1", "version_token": "version-1", "fields": {
                "media_type": "image/jpeg", "form": "image", "paired_roles": [
                    { "role": "original", "os_ref": "photo-1", "media_type": "image/jpeg" }] } }],
            "metadata_only": true, "complete": true
        }),
    }
}

fn vault_writes(handle: &Handle) -> i64 {
    handle
        .with_vault(|vault| Ok(vault.read(centraid_vault::clock::writes_and_written_at)?.0))
        .expect("the write counter reads")
}

fn origin_marks(handle: &Handle, system: &str) -> (Option<String>, Option<String>) {
    let origin = centraid_domain::read::Reader::open(handle.path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::FOLLOWED_STORES,
            &centraid_domain::read::Args::new().text("system", system),
        )
        .expect("the origin reads")
        .rows
        .remove(0);
    (origin.cursor, origin.read_at)
}

#[test]
fn a_launch_that_finds_nothing_new_in_any_phone_store_is_no_edit_of_the_vault() {
    let dir = tempfile::tempdir().expect("a vault directory");
    let path = dir.path().join("vault.sqlite3");
    {
        let handle = open(&path);
        for system in PHONE_STORES {
            drain_events(&handle);
            let ask = enrol_store(&handle, system);
            let response = pass_store(&handle, system, &ask, store_answer(system, "first"));
            assert!(!response.declined, "{system}: {}", response.sentence);
        }
        assert!(vault_writes(&handle) > 0);
    }

    let handle = open(&path);
    let before = vault_writes(&handle);
    for system in PHONE_STORES {
        drain_events(&handle);
        call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: system.to_owned(),
                ..Default::default()
            },
        );
        let ask = next_store_read(&handle, system);
        let response = pass_store(&handle, system, &ask, store_answer(system, "second"));
        assert!(!response.declined, "{system}: {}", response.sentence);
        assert_eq!(vault_writes(&handle), before, "{system} counted as an edit");
    }
    for system in ["health", "camera_roll"] {
        let (cursor, read_at) = origin_marks(&handle, system);
        assert_eq!(cursor.as_deref(), Some("second"), "{system}");
        assert!(read_at.is_some(), "{system}");
    }
}

fn assert_read_current(handle: &Handle, system: &str, ask_id: u64, expected: bool) {
    assert_ne!(ask_id, 0);
    let response = call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: system.to_owned(),
            ask_id,
            ..Default::default()
        },
    );
    assert_eq!(response.stale, !expected, "{system} ask {ask_id}");
    assert_eq!(
        response.status.unwrap().asking,
        expected,
        "{system} ask {ask_id}"
    );
}

fn pending_effects(handle: &Handle) -> Vec<wire::ShellEffect> {
    let mut effects = Vec::new();
    while let Some(event) = handle.next_event(Duration::ZERO).unwrap() {
        if let Some(wire::event::Kind::Effect(effect)) = event.kind {
            effects.push(effect);
        }
    }
    effects
}

#[test]
fn permission_preflight_is_exact_non_consuming_and_invalidated_before_delivery() {
    use wire::FollowVerb::{Enrol, Status, Stop};
    use wire::shell_effect::Kind::StoreRead;

    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    for system in PHONE_STORES.into_iter().chain(["files"]) {
        drain_events(&handle);
        let request = |verb: wire::FollowVerb| {
            call(
                &handle,
                wire::FollowRequest {
                    verb: verb as i32,
                    system: system.to_owned(),
                    ..Default::default()
                },
            )
        };
        let first = enrol_store(&handle, system);
        let status = request(Status).status.unwrap();
        assert!(status.asking && !status.enrolled);
        // Both sides of the permission sheet must validate before the first grant exists.
        assert_read_current(&handle, system, first.effect_id, true);
        let other = if system == "contacts" {
            "calendar"
        } else {
            "contacts"
        };
        assert_read_current(&handle, other, first.effect_id, false);
        assert_read_current(&handle, system, first.effect_id, true);
        assert_eq!(request(Enrol).asked, 1);
        assert_read_current(&handle, system, first.effect_id, false);
        assert_eq!(request(Enrol).asked, 1);
        let reads: Vec<_> = pending_effects(&handle)
            .into_iter()
            .filter(|e| matches!(e.kind, Some(StoreRead(_))))
            .collect();
        assert_eq!(reads.len(), 1, "{system} delivered an obsolete prompt");
        assert_read_current(&handle, system, reads[0].effect_id, true);
        assert!(!request(Stop).declined);
        assert_read_current(&handle, system, reads[0].effect_id, false);
        assert_eq!(request(Enrol).asked, 1);
        assert!(!request(Stop).declined);
        assert!(
            !pending_effects(&handle)
                .iter()
                .any(|e| matches!(e.kind, Some(StoreRead(_))))
        );
    }
}

#[test]
fn blocking_access_disarms_observers_and_regrant_starts_one_fresh_read_and_watch() {
    use wire::FollowGrant::{Granted, Refused, Restricted};
    use wire::FollowVerb::{ObserveAccess, Pass, Trigger};
    use wire::shell_effect::Kind::{PhoneWatch, StoreRead};

    for system in PHONE_STORES {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.sqlite3");
        {
            let handle = open(&path);
            let first = enrol_store(&handle, system);
            assert!(!pass_store(&handle, system, &first, store_answer(system, "first")).declined);
        }

        // On a denied launch the native observer may have failed to register.
        let handle = open(&path);
        let trigger = || {
            call(
                &handle,
                wire::FollowRequest {
                    verb: Trigger as i32,
                    system: system.to_owned(),
                    ..Default::default()
                },
            )
        };
        let access = |grant: wire::FollowGrant| {
            call(
                &handle,
                wire::FollowRequest {
                    verb: ObserveAccess as i32,
                    access: [(system.to_owned(), grant as i32)].into_iter().collect(),
                    ..Default::default()
                },
            )
        };
        assert_eq!(trigger().asked, 1);
        let initial = next_store_read(&handle, system);
        assert!(
            !call(
                &handle,
                wire::FollowRequest {
                    verb: Pass as i32,
                    system: system.to_owned(),
                    ask_id: initial.effect_id,
                    grant: Refused as i32,
                    ..Default::default()
                }
            )
            .stale
        );
        assert_eq!(trigger().asked, 0);
        let off = pending_effects(&handle);
        assert!(
            matches!(off.as_slice(), [wire::ShellEffect { kind: Some(PhoneWatch(w)), .. }] if !w.on && w.system == system),
            "{system}"
        );
        // Revoke again before either queued effect can reach the OS, then regrant.
        assert_eq!(access(Granted).asked, 1);
        assert_eq!(access(Restricted).asked, 0);
        assert_eq!(access(Granted).asked, 1);
        assert_eq!(access(Granted).asked, 0);
        let fresh = pending_effects(&handle);
        let [stop, start, read] = fresh.as_slice() else {
            panic!("{system} should deliver just one stop, start and read. Got {fresh:?}");
        };
        assert!(matches!(&stop.kind, Some(PhoneWatch(w)) if !w.on && w.system == system));
        assert!(matches!(&start.kind, Some(PhoneWatch(w)) if w.on && w.system == system));
        assert!(
            matches!(&read.kind, Some(StoreRead(r)) if !r.ask_permission && r.system == system)
        );
        assert_read_current(&handle, system, initial.effect_id, false);
        assert_read_current(&handle, system, read.effect_id, true);
        let answer = pass_store(&handle, system, read, store_answer(system, "second"));
        assert!(!answer.declined && !answer.stale, "{system}");
        assert_read_current(&handle, system, read.effect_id, false);
        assert!(
            pending_effects(&handle).is_empty(),
            "{system} registered twice"
        );
    }
}

#[test]
fn disconnecting_one_folder_replaces_queued_reads_and_watches_with_only_live_grants() {
    use wire::shell_effect::Kind::{PhoneWatch, ReleaseGrant, StoreRead};
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    two_followed_folders(&handle);
    let request = |verb: wire::FollowVerb, input_json: String| {
        call(
            &handle,
            wire::FollowRequest {
                verb: verb as i32,
                system: "files".to_owned(),
                input_json,
                ..Default::default()
            },
        )
    };
    assert_eq!(request(wire::FollowVerb::Trigger, String::new()).asked, 1);
    assert!(
        !request(
            wire::FollowVerb::Stop,
            json!({"ref":"/Archive"}).to_string()
        )
        .declined
    );
    let effects = pending_effects(&handle);
    let [release, watch, read] = effects.as_slice() else {
        panic!("only the live folder's watch and read survive the release. Got {effects:?}");
    };
    assert!(matches!(&release.kind, Some(ReleaseGrant(g)) if g.r#ref == "/Archive"));
    assert!(matches!(&watch.kind, Some(PhoneWatch(w)) if w.on && w.folder_refs == ["/Documents"]));
    assert!(
        matches!(&read.kind, Some(StoreRead(r)) if !r.ask_permission && r.folder_refs == ["/Documents"] && r.folder_cursors[0].r#ref == "/Documents")
    );
    assert_read_current(&handle, "files", read.effect_id, true);
}

#[test]
fn a_superseded_phone_stops_reads_and_cannot_restart_them_by_reopening_its_vault() {
    use crate::common as backup;
    use wire::shell_effect::Kind::PhoneWatch;

    let remote = backup::gateway();
    let old = tempfile::tempdir().unwrap();
    let handle = backup::phone(old.path());
    backup::pair(&handle, &remote);
    drain_events(&handle);
    let first = enrol(&handle);
    assert!(!pass(&handle, &first, snapshot("First Name")).declined);
    backup::drain(&handle, backup::at_home());
    drain_events(&handle);
    handle.resume_follow();
    let pending = next_store_read(&handle, "contacts");
    assert_read_current(&handle, "contacts", pending.effect_id, true);

    let new = tempfile::tempdir().unwrap();
    assert_eq!(backup::restore(new.path(), &remote).vaults.len(), 1);
    let refused = backup::try_drain(&handle, backup::at_home()).unwrap_err();
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved);
    assert!(backup::status(&handle).frozen);
    let stopped = pending_effects(&handle);
    assert!(
        matches!(stopped.as_slice(), [wire::ShellEffect { kind: Some(PhoneWatch(w)), .. }] if !w.on && w.system == "contacts")
    );
    assert_read_current(&handle, "contacts", pending.effect_id, false);
    assert!(pass(&handle, &pending, snapshot("Updated Name")).stale);
    handle.resume_follow();
    assert!(pending_effects(&handle).is_empty());
    handle.close();

    let fresh = backup::reopen(&old.path().join("vault.db"));
    fresh.resume_follow();
    for grant in [wire::FollowGrant::Restricted, wire::FollowGrant::Granted] {
        let response = call(
            &fresh,
            wire::FollowRequest {
                verb: wire::FollowVerb::ObserveAccess as i32,
                access: [("contacts".to_owned(), grant as i32)]
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
        );
        assert_eq!(response.asked, 0);
    }
    assert!(pending_effects(&fresh).is_empty());
    assert_eq!(title(&fresh).as_deref(), Some("First Name"));
}

fn picked_folder(reference: &str, previous: Option<&str>, records: Vec<Value>) -> Value {
    let mut origin = json!({"ref":reference, "label":"Documents", "cursor":"picked"});
    if let Some(previous) = previous {
        origin["previous_ref"] = json!(previous);
    }
    json!({"origin":origin, "records":records, "complete":true, "walk_id":"",
           "walk_complete":true, "walk_fingerprint":"picked", "has_more":false, "gone":[]})
}

fn choose_folders(handle: &Handle, snapshots: Vec<Value>) -> wire::FollowResponse {
    drain_events(handle);
    let ask = enrol_store(handle, "files");
    pass_store(handle, "files", &ask, json!({"snapshots": snapshots}))
}

fn stop_folders(handle: &Handle) {
    let response = call(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Stop as i32,
            system: "files".to_owned(),
            ..Default::default()
        },
    );
    assert!(!response.declined, "{}", response.sentence);
}

fn file_origins(handle: &Handle) -> Vec<centraid_domain::apps::entity::FollowedStoreRow> {
    centraid_domain::read::Reader::open(handle.path())
        .unwrap()
        .run(
            &centraid_domain::apps::entity::FILES_FOLLOWED,
            &centraid_domain::read::Args::new(),
        )
        .unwrap()
        .rows
}

#[test]
fn reconnecting_files_rotates_the_grant_and_keeps_the_folder_document_and_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.sqlite3");
    let handle = open(&path);
    let blob = stage_pdf(&handle);
    let first = picked_folder("folder-A", None, file_records(2, &blob));
    assert!(!choose_folders(&handle, vec![first]).declined);
    let original = file_origins(&handle).remove(0);
    let docs = |handle: &Handle, kind: &str| {
        centraid_domain::read::Reader::open(handle.path())
            .unwrap()
            .run(
                &centraid_domain::apps::entity::BY_KIND_RECENT,
                &centraid_domain::read::Args::new().text("kind", kind),
            )
            .unwrap()
            .rows
    };
    let documents = docs(&handle, "document");
    let file = documents
        .iter()
        .find(|d| d.title == "File 0000")
        .unwrap()
        .id
        .clone();
    let discarded = &documents
        .iter()
        .find(|d| d.title == "File 0001")
        .unwrap()
        .id;
    stop_folders(&handle);
    let trash = handle
        .command("entity.trash", &json!({"id":discarded}), "discard")
        .unwrap();
    assert_eq!(trash.status, centraid_vault::CommandStatus::Executed);
    for (id, title) in [
        (&file, "My title"),
        (original.fills.as_ref().unwrap(), "My folder"),
    ] {
        let edit = handle
            .command("entity.retitle", &json!({"id":id,"title":title}), title)
            .unwrap();
        assert_eq!(
            edit.status,
            centraid_vault::CommandStatus::Executed,
            "{:?}",
            edit.reason
        );
    }
    handle.close();

    let handle = open(&path);
    for (old, new) in [("folder-A", "folder-B"), ("folder-B", "folder-C")] {
        let files = if new == "folder-B" {
            file_records(3, &blob)
        } else {
            // A complete picker page cannot stand in for the deletion proof.
            vec![]
        };
        let answer = choose_folders(&handle, vec![picked_folder(new, Some(old), files)]);
        assert!(!answer.declined && !answer.stale, "{answer:?}");
        let origins = file_origins(&handle);
        assert_eq!(origins.len(), 1);
        assert_eq!(origins[0].id, original.id);
        assert_eq!(origins[0].fills, original.fills);
        assert_eq!(origins[0].r#ref, new);
        assert!(origins[0].retired_at.is_none());
        assert_eq!(docs(&handle, "folder").len(), 1);
        assert_eq!(docs(&handle, "folder")[0].title, "My folder");
        let documents = docs(&handle, "document");
        assert_eq!(documents.len(), 2);
        assert!(
            documents
                .iter()
                .any(|d| d.id == file && d.title == "My title")
        );
        assert!(documents.iter().any(|d| d.title == "File 0002"));
        assert!(
            !documents
                .iter()
                .any(|d| &d.id == discarded || d.title == "File 0001")
        );
        assert_eq!(read_file_sources(&handle, new).len(), 3);
        assert!(read_file_sources(&handle, old).is_empty());
        handle.resume_follow();
        let read = next_store_read(&handle, "files");
        assert!(
            matches!(read.kind,Some(wire::shell_effect::Kind::StoreRead(r)) if r.folder_refs == [new] && r.folder_cursors[0].r#ref==new)
        );
        stop_folders(&handle);
        assert!(file_origins(&handle)[0].retired_at.is_some());
        assert_read_current(&handle, "files", read.effect_id, false);
    }
}

#[test]
fn reconnecting_files_never_guesses_by_name_or_reuses_invalid_or_repeated_grants() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let pick = |new: &str, old: Option<&str>| picked_folder(new, old, vec![]);
    assert!(!choose_folders(&handle, vec![pick("old", None)]).declined);
    stop_folders(&handle);
    let before = file_origins(&handle);
    let mut unsafe_page = pick("new", Some("old"));
    unsafe_page["gone"] = json!(["prior-file"]);
    for attempts in [
        vec![unsafe_page],
        vec![pick("old", Some("old"))],
        vec![pick("new", Some(""))],
        vec![pick("new", Some("old")), pick("other", Some("old"))],
        vec![pick("new", Some("old")), pick("old", None)],
    ] {
        let answer = choose_folders(&handle, attempts);
        assert!(answer.declined, "{answer:?}");
        assert_eq!(file_origins(&handle), before);
        assert!(
            !call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Status as i32,
                    system: "files".to_owned(),
                    ..Default::default()
                }
            )
            .status
            .unwrap()
            .enrolled
        );
    }
    let accepted = choose_folders(
        &handle,
        vec![pick("fixed", Some("old")), pick("other", None)],
    );
    assert!(!accepted.declined, "{accepted:?}");
    let rows = file_origins(&handle);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].fills, rows[1].fills);
    assert_eq!(rows[0].fills, before[0].fills);
    assert_eq!(rows[0].label, rows[1].label);
    stop_folders(&handle);
    let stopped = file_origins(&handle);
    assert!(choose_folders(&handle, vec![pick("other", Some("fixed"))]).declined);
    assert_eq!(file_origins(&handle), stopped);

    put_device(&handle, "install-id", "other-install");
    let fresh = choose_folders(
        &handle,
        vec![pick("new", Some("missing")), pick("next", Some("fixed"))],
    );
    assert!(!fresh.declined, "{fresh:?}");
    let connected = file_origins(&handle);
    assert_eq!(connected.len(), 4);
    assert!(stopped.iter().all(|row| connected.contains(row)));
    let homes: std::collections::BTreeSet<_> = connected.iter().map(|row| &row.fills).collect();
    assert_eq!(homes.len(), connected.len());
}

#[test]
fn a_trashed_folder_is_left_alone_when_the_same_source_is_picked_again() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let blob = stage_pdf(&handle);
    let initial = picked_folder("old", None, file_records(1, &blob));
    assert!(!choose_folders(&handle, vec![initial]).declined);
    stop_folders(&handle);
    let id = file_origins(&handle).remove(0).fills.unwrap();
    let trashed = handle
        .command("entity.trash", &json!({"id":id}), "trash-folder")
        .unwrap();
    assert_eq!(trashed.status, centraid_vault::CommandStatus::Executed);
    let before = file_origins(&handle).remove(0);
    let fresh = picked_folder("new", Some("old"), file_records(1, &blob));
    let answer = choose_folders(&handle, vec![fresh]);
    assert!(!answer.declined, "{answer:?}");
    let rows = file_origins(&handle);
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&before));
    let after = rows.iter().find(|r| r.r#ref == "new").unwrap();
    assert!(after.retired_at.is_none());
    assert_ne!(after.id, before.id);
    assert_ne!(after.fills.as_ref(), Some(&id));
    assert_eq!(read_file_sources(&handle, "new").len(), 1);
}

#[test]
fn a_picker_never_reads_an_unavailable_existing_folder_or_accepts_its_ref() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    assert!(!choose_folders(&handle, vec![picked_folder("A", None, vec![])]).declined);
    handle.resume_follow();
    let refresh = next_store_read(&handle, "files");
    let failed = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "files".into(),
            ask_id: refresh.effect_id,
            grant: wire::FollowGrant::Unavailable as i32,
            ..Default::default()
        },
    );
    assert_eq!(failed.asked, 0);
    let first = file_origins(&handle).remove(0);
    for invalid in [
        vec![],
        vec![picked_folder("A", None, vec![])],
        vec![
            picked_folder("B", None, vec![]),
            picked_folder("A", None, vec![]),
        ],
    ] {
        assert!(choose_folders(&handle, invalid).declined);
        assert_eq!(file_origins(&handle), std::slice::from_ref(&first));
    }
    drain_events(&handle);
    let picker = enrol_store(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(read)) = &picker.kind else {
        panic!("a picker")
    };
    assert_eq!(read.folder_refs, ["A"]);
    assert!(read.ask_permission && read.folder_cursors.is_empty());
    let added = picked_folder("B", None, file_records(1, &stage_pdf(&handle)));
    let reply = pass_store(&handle, "files", &picker, json!({"snapshots":[added]}));
    assert!(!reply.declined && reply.asked == 0, "{reply:?}");
    assert_eq!(read_file_sources(&handle, "B").len(), 1);
    assert_eq!(file_origins(&handle)[0], first);
    let status = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "files".into(),
            ..Default::default()
        },
    )
    .status
    .unwrap();
    assert!(status.incomplete);
    assert_eq!(status.blocked(), wire::FollowGrant::Unspecified);
}

#[test]
fn cancelling_the_picker_restarts_an_interrupted_walk_with_fresh_deletion_proof() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let seed = picked_folder("A", None, file_records(1, &stage_pdf(&handle)));
    assert!(!choose_folders(&handle, vec![seed]).declined);
    handle.resume_follow();
    let ask = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(first)) = &ask.kind else {
        panic!("a walk")
    };
    drain_events(&handle);
    let picker = enrol_store(&handle, "files");
    assert!(pass_store(&handle, "files", &ask, json!({})).stale);
    let cancelled = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "files".into(),
            ask_id: picker.effect_id,
            grant: wire::FollowGrant::Cancelled as i32,
            ..Default::default()
        },
    );
    assert_eq!(cancelled.asked, 1);
    let fresh = next_store_read(&handle, "files");
    let Some(wire::shell_effect::Kind::StoreRead(again)) = &fresh.kind else {
        panic!("a walk")
    };
    let cursor = &again.folder_cursors[0];
    assert!(!again.ask_permission);
    assert_eq!(cursor.phase(), wire::ShellFolderReadPhase::ProveGone);
    assert_ne!(cursor.walk_id, first.folder_cursors[0].walk_id);
    assert_eq!(cursor.known_external_ids, ["file/0000.pdf"]);
    let origin = file_origins(&handle).remove(0);
    let mut page = files_answer!(
        cursor,
        &[],
        true,
        "same-tree",
        Vec::new(),
        false,
        false,
        &cursor.cursor,
        origin.fills.as_ref().unwrap()
    );
    page["snapshots"][0]["origin"]["previous_ref"] = json!("other");
    assert!(pass_store(&handle, "files", &fresh, page).declined);
    assert_eq!(file_origins(&handle), [origin]);
}

#[test]
fn reconnecting_files_alongside_another_folder_requires_a_fresh_manual_choice() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let (documents, archive) = two_followed_folders(&handle);
    assert!(
        !call(
            &handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Stop as i32,
                system: "files".to_owned(),
                input_json: json!({"ref":"/Archive"}).to_string(),
                ..Default::default()
            }
        )
        .declined
    );
    let before = file_origins(&handle);
    for manual in [false, true] {
        drain_events(&handle);
        let ask = if manual {
            enrol_store(&handle, "files")
        } else {
            handle.resume_follow();
            next_store_read(&handle, "files")
        };
        let Some(wire::shell_effect::Kind::StoreRead(read)) = &ask.kind else {
            panic!("a Files read")
        };
        assert_eq!(read.folder_refs, ["/Documents"]);
        let mut reply = if manual {
            assert!(read.folder_cursors.is_empty());
            json!({"snapshots":[]})
        } else {
            let cursor = &read.folder_cursors[0];
            assert_eq!(cursor.r#ref, "/Documents");
            files_answer!(
                cursor,
                &[],
                true,
                "docs-tree",
                Vec::new(),
                false,
                false,
                &cursor.cursor,
                &documents
            )
        };
        reply["snapshots"]
            .as_array_mut()
            .unwrap()
            .push(picked_folder("new-archive", Some("/Archive"), vec![]));
        let answer = pass_store(&handle, "files", &ask, reply);
        if !manual {
            assert!(answer.declined);
            assert_eq!(file_origins(&handle), before);
            continue;
        }
        assert!(!answer.declined, "{answer:?}");
        let rows = file_origins(&handle);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].r#ref, "/Documents");
        assert_eq!(rows[0].fills.as_ref(), Some(&documents));
        assert_eq!(rows[1].r#ref, "new-archive");
        assert_eq!(rows[1].fills.as_ref(), Some(&archive));
        assert!(rows.iter().all(|r| r.retired_at.is_none()));
    }
}

#[test]
fn files_picker_requires_progress_before_it_schedules_another_page() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    for (cursor, complete, more) in [
        ("", false, json!(true)),
        ("   ", false, json!(true)),
        ("after", true, json!(true)),
        ("after", false, json!("yes")),
    ] {
        let mut first = picked_folder("page", None, vec![]);
        first["has_more"] = more;
        first["origin"]["cursor"] = json!(cursor);
        first["complete"] = json!(complete);
        let reply = choose_folders(&handle, vec![first]);
        assert!(reply.declined && reply.asked == 0, "{reply:?}");
        assert!(file_origins(&handle).is_empty());
        assert!(pending_effects(&handle).is_empty());
    }
}

#[test]
fn two_picked_folders_continue_their_own_walks_and_a_stuck_cursor_stops() {
    use wire::ShellFolderReadPhase::{Import, ProveGone};
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let folders = ["A", "B"].map(|reference| {
        let mut picked = picked_folder(reference, None, vec![]);
        picked["origin"]["cursor"] = json!(format!("after-{reference}"));
        picked["complete"] = json!(false);
        picked["has_more"] = json!(true);
        picked
    });
    let started = choose_folders(&handle, folders.to_vec());
    assert!(!started.declined && started.asked == 1, "{started:?}");
    for origin in file_origins(&handle) {
        for phase in [ProveGone, Import] {
            let ask = next_store_read(&handle, "files");
            let Some(wire::shell_effect::Kind::StoreRead(read)) = &ask.kind else {
                panic!("a folder page")
            };
            assert!(!read.ask_permission);
            let [cursor] = read.folder_cursors.as_slice() else {
                panic!("one cursor for each read")
            };
            assert_eq!(cursor.r#ref, origin.r#ref);
            assert_eq!(cursor.cursor, format!("after-{}", origin.r#ref));
            assert_eq!(cursor.phase(), phase);
            let stuck = origin.r#ref == "B" && phase == Import;
            let page = files_answer!(
                cursor,
                &[],
                true,
                "same-tree",
                Vec::new(),
                false,
                stuck,
                &cursor.cursor,
                origin.fills.as_ref().unwrap()
            );
            let reply = pass_store(&handle, "files", &ask, page);
            assert_eq!(reply.declined, stuck, "{reply:?}");
            assert_eq!(reply.asked, u32::from(!stuck), "{reply:?}");
        }
    }
    assert!(
        !pending_effects(&handle)
            .iter()
            .any(|e| matches!(e.kind, Some(wire::shell_effect::Kind::StoreRead(_))))
    );
}

#[test]
fn disconnecting_an_unrelated_folder_restarts_the_interrupted_live_walk() {
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let picks = ["A", "B", "C"].map(|reference| {
        let mut page = picked_folder(reference, None, vec![]);
        page["complete"] = json!(false);
        page["has_more"] = json!(true);
        page
    });
    assert_eq!(choose_folders(&handle, picks.to_vec()).asked, 1);
    let cursor = |effect: wire::ShellEffect| {
        let Some(wire::shell_effect::Kind::StoreRead(read)) = effect.kind else {
            panic!("a Files read")
        };
        read.folder_cursors.into_iter().next().unwrap()
    };
    let first = next_store_read(&handle, "files");
    let before = cursor(first.clone());
    assert_eq!(before.r#ref, "A");
    let stop = call(
        &handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Stop as i32,
            system: "files".into(),
            input_json: json!({"ref":"B"}).to_string(),
            ..Default::default()
        },
    );
    assert!(!stop.declined);
    assert!(pass_store(&handle, "files", &first, json!({})).stale);
    let after = cursor(next_store_read(&handle, "files"));
    assert_eq!(after.r#ref, before.r#ref);
    assert_ne!(after.walk_id, before.walk_id);
    assert_eq!(after.phase(), wire::ShellFolderReadPhase::ProveGone);
}

#[test]
fn one_change_refreshes_all_connected_folders() {
    check_folder_refresh(None, false);
}

#[test]
fn a_burst_during_a_folder_walk_causes_one_more_complete_refresh() {
    check_folder_refresh(None, true);
}

#[test]
fn an_unavailable_folder_does_not_hide_updates_in_other_connected_folders() {
    check_folder_refresh(Some(wire::FollowGrant::Unavailable), false);
}

#[test]
fn refusing_access_stops_the_whole_folder_refresh() {
    check_folder_refresh(Some(wire::FollowGrant::Refused), true);
    check_folder_refresh(Some(wire::FollowGrant::Restricted), true);
}

fn check_folder_refresh(failed: Option<wire::FollowGrant>, burst: bool) {
    use wire::FollowGrant::{Refused, Restricted, Unavailable};
    use wire::ShellFolderReadPhase::{Import, ProveGone};
    let dir = tempfile::tempdir().unwrap();
    let handle = open(&dir.path().join("vault.sqlite3"));
    let names = ["Archive", "Documents", "Saffron"];
    let roots = names.map(|r| picked_folder(r, None, vec![]));
    let first = choose_folders(&handle, roots.to_vec());
    assert!(!first.declined && first.asked == 0);
    let blob = stage_pdf(&handle);
    let files = file_records(65, &blob);
    let request = |verb| {
        call(
            &handle,
            wire::FollowRequest {
                verb: verb as i32,
                system: "files".into(),
                ..Default::default()
            },
        )
    };
    assert_eq!(request(wire::FollowVerb::Trigger).asked, 1);
    let mut proofs = Vec::new();
    let mut landed = 0;
    for step in 0..24 {
        let ask = next_store_read(&handle, "files");
        let Some(wire::shell_effect::Kind::StoreRead(read)) = &ask.kind else {
            panic!("a Files request")
        };
        assert!(!read.ask_permission);
        let [cursor] = read.folder_cursors.as_slice() else {
            panic!("one folder at a time")
        };
        if cursor.phase() == ProveGone && !cursor.known_external_ids_more {
            proofs.push(cursor.r#ref.clone());
        }
        if burst && step == 0 {
            for _ in 0..12 {
                assert_eq!(request(wire::FollowVerb::Trigger).asked, 0);
            }
        }
        let answer = if let Some(grant) = failed.filter(|_| step == 0) {
            call(
                &handle,
                wire::FollowRequest {
                    verb: wire::FollowVerb::Pass as i32,
                    system: "files".into(),
                    ask_id: ask.effect_id,
                    grant: grant as i32,
                    ..Default::default()
                },
            )
        } else {
            let import = cursor.phase() == Import;
            let start = landed;
            if import && cursor.r#ref == "Saffron" {
                landed = (start + 64).min(files.len());
            }
            let more = start < landed && landed < files.len();
            let next = if start < landed {
                format!("after-{landed}")
            } else {
                cursor.cursor.clone()
            };
            let origin = file_origins(&handle)
                .into_iter()
                .find(|o| o.r#ref == cursor.r#ref)
                .unwrap();
            let page = files_answer!(
                cursor,
                &[],
                true,
                "unchanged",
                files[start..landed].to_vec(),
                import && !more,
                more,
                next,
                origin.fills.unwrap()
            );
            pass_store(&handle, "files", &ask, page)
        };
        assert!(!answer.declined && !answer.stale, "{answer:?}");
        if answer.asked == 0 {
            break;
        }
    }
    let status = request(wire::FollowVerb::Status).status.unwrap();
    assert!(!status.asking && !status.more, "{status:?}");
    if matches!(failed, Some(Refused | Restricted)) {
        assert_eq!(proofs, ["Archive"]);
        assert_eq!(request(wire::FollowVerb::Trigger).asked, 0);
        return;
    }
    assert_eq!(proofs, names.repeat(if burst { 2 } else { 1 }));
    assert_eq!(read_file_sources(&handle, "Saffron").len(), 65);
    assert_eq!(status.incomplete, failed == Some(Unavailable), "{status:?}");
}

#[test]
fn temporary_folder_failures_report_partial_access_in_every_order() {
    use wire::FollowGrant::{Refused, Restricted, Unavailable, Unspecified};
    use wire::ShellFolderReadPhase::Import;
    for denied in [Refused, Restricted] {
        let dir = tempfile::tempdir().unwrap();
        let handle = open(&dir.path().join("vault.sqlite3"));
        let roots = ["A", "B", "C"].map(|name| picked_folder(name, None, vec![]));
        assert!(!choose_folders(&handle, roots.to_vec()).declined);
        let origins = file_origins(&handle);
        let request = |verb| {
            call(
                &handle,
                wire::FollowRequest {
                    verb: verb as i32,
                    system: "files".into(),
                    ..Default::default()
                },
            )
        };
        for (failed, grant) in [
            ("A", Unavailable),
            ("B", Unavailable),
            ("C", Unavailable),
            ("ABC", Unavailable),
            ("", Unavailable),
            ("C", denied),
        ] {
            assert_eq!(request(wire::FollowVerb::Trigger).asked, 1);
            for _ in 0..6 {
                let ask = next_store_read(&handle, "files");
                let Some(wire::shell_effect::Kind::StoreRead(read)) = &ask.kind else {
                    panic!("a Files read")
                };
                let cursor = &read.folder_cursors[0];
                let reply = if failed.contains(cursor.r#ref.as_str()) {
                    call(
                        &handle,
                        wire::FollowRequest {
                            verb: wire::FollowVerb::Pass as i32,
                            system: "files".into(),
                            grant: grant as i32,
                            ask_id: ask.effect_id,
                            ..Default::default()
                        },
                    )
                } else {
                    let origin = origins.iter().find(|o| o.r#ref == cursor.r#ref).unwrap();
                    let data = files_answer!(
                        cursor,
                        &[],
                        true,
                        "same-tree",
                        Vec::new(),
                        cursor.phase() == Import,
                        false,
                        &cursor.cursor,
                        origin.fills.as_ref().unwrap()
                    );
                    pass_store(&handle, "files", &ask, data)
                };
                assert!(!reply.declined && !reply.stale, "{reply:?}");
                if reply.asked == 0 {
                    break;
                }
            }
            let status = request(wire::FollowVerb::Status).status.unwrap();
            assert!(!status.asking && !status.more, "{status:?}");
            if grant == Unavailable {
                assert_eq!(status.incomplete, !failed.is_empty(), "{failed} {status:?}");
                assert_eq!(
                    status.blocked(),
                    if failed == "ABC" {
                        Unavailable
                    } else {
                        Unspecified
                    },
                    "{failed} {status:?}"
                );
            } else {
                assert_eq!(status.blocked(), denied);
                assert_eq!(request(wire::FollowVerb::Trigger).asked, 0);
            }
        }
    }
}
