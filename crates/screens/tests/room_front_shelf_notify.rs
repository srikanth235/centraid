//! Notification requests, child commits, and widget snapshots stay on the
//! foreground vault behind the production shelf routing path.

mod vault_support;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use centraid_api_proto::core_v1 as wire;
use centraid_core::vaults::Vaults as _;
use serde_json::{Value, json};
use vault_support::{Phone, lay_down, scratch};

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock is after the epoch")
            .as_millis(),
    )
    .expect("current time fits in i64")
}

fn notify(
    handle: &centraid_core::Handle,
    kind: Option<wire::notify_request::Kind>,
) -> wire::NotifyResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Notify(wire::NotifyRequest { kind })),
        })
        .expect("Notify is forwarded to the foreground child");
    match response.kind {
        Some(wire::response::Kind::Notify(answer)) => *answer,
        other => panic!("expected NotifyResponse, got {other:?}"),
    }
}

fn device_get(handle: &centraid_core::Handle, key: &str) -> Option<String> {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
                kind: Some(wire::device_request::Kind::Get(wire::DeviceGet {
                    key: key.to_owned(),
                })),
            })),
        })
        .expect("Device Get is forwarded to the foreground child");
    match response.kind {
        Some(wire::response::Kind::Device(answer)) => answer.found.then_some(answer.value),
        other => panic!("expected DeviceResponse, got {other:?}"),
    }
}

#[test]
fn shelf_launch_commit_and_widget_reads_use_the_foreground_child() {
    let dir = scratch();
    let vault_id = lay_down(&dir, "family", "Family");
    let prepare = centraid_screens::prepare_with_notify(
        Arc::new(centraid_screens::vault::default_prepare),
        Arc::new(centraid_screens::room::notify_words::Catalogue::default()),
        centraid_core::notify::Said::default(),
    );
    let mut phone = Phone::prepared(&dir, prepare);
    phone.keep_seed();
    phone.record_index(&vault_id, 0);
    phone.launch();
    assert_eq!(phone.holdings().foreground, vault_id);

    let front = phone.driver.handle.clone();
    let owner_vault_id = phone
        .shelf
        .core_of(&vault_id)
        .expect("foreground child is open")
        .device_vault_id();
    let first = notify(
        &front,
        Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
            pending_cap: 64,
            zone: "UTC".to_owned(),
            locale: "en".to_owned(),
        })),
    );
    assert!(first.schedule.expect("launch returns a set").all.is_empty());

    let now = now_ms();
    let event_id = "01900000-0000-7000-8000-000000009801";
    let start = centraid_vault::clock::format_iso_ms(now + DAY_MS);
    let added = front
        .command(
            "event.propose",
            &json!({
                "id": event_id,
                "title": "Shelf event",
                "starts": start,
                "timing": "zoned",
                "zone": "UTC",
                "reminders": [0]
            }),
            "shelf-notify-event",
        )
        .expect("the command is forwarded to the foreground child");
    assert_eq!(added.status, centraid_vault::CommandStatus::Executed);

    let mut pushed = None;
    for _ in 0..100 {
        let event = front
            .next_event(Duration::from_millis(20))
            .expect("front event queue stays open");
        if let Some(wire::event::Kind::Notify(set)) = event.and_then(|event| event.kind)
            && set.all.iter().any(|item| item.title == "Shelf event")
        {
            pushed = Some(set);
            break;
        }
    }
    let pushed = pushed.expect("foreground commit pushes its alert set");
    assert_eq!(pushed.all.len(), 1);

    let today: Value = serde_json::from_str(
        &device_get(&front, "widget.today").expect("current vault has a Today snapshot"),
    )
    .expect("Today snapshot is JSON");
    let health: Value = serde_json::from_str(
        &device_get(&front, "widget.health").expect("current vault has a Health snapshot"),
    )
    .expect("Health snapshot is JSON");
    assert_eq!(today["v"], 1);
    assert!(today["day"].as_str().is_some());
    assert_eq!(today["owner_vault_id"], owner_vault_id);
    assert_eq!(today["stale_sentence"], "Open Centraid to refresh");
    assert!(today["refresh_after_ms"].as_i64().is_some());
    assert_eq!(health["v"], 1);
    assert!(health["day"].as_str().is_some());
    assert_eq!(health["owner_vault_id"], owner_vault_id);
    assert_eq!(
        health["open"],
        format!("centraid://open/health?owner_vault_id={owner_vault_id}")
    );
    assert!(health["refresh_after_ms"].as_i64().is_some());
}

/// The shell says its zone as soon as the core is open, before the shelf has a vault in front
/// (`ShellModel.attach`): the vault the shelf then opens reads its Today in that zone, not UTC.
#[test]
fn a_zone_said_before_the_vault_opens_is_the_zone_its_today_is_read_in() {
    let dir = scratch();
    let vault_id = lay_down(&dir, "family", "Family");
    // The door and the vaults it opens are made ready as `centraid_screens::attach_with` does.
    let words = Arc::new(centraid_screens::room::notify_words::Catalogue::default());
    let said = centraid_core::notify::Said::default();
    let prepare = centraid_screens::prepare_with_notify(
        Arc::new(centraid_screens::vault::default_prepare),
        words.clone(),
        said.clone(),
    );
    let mut phone = Phone::prepared(&dir, prepare);
    phone.keep_seed();
    phone.record_index(&vault_id, 0);
    let front = phone.driver.handle.clone();
    front.attach_notify_sharing(words, said);
    // With no vault in front there is no set to answer (Unpaired); the shell ignores that.
    let _ = front.call(&wire::Request {
        kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                pending_cap: 64,
                zone: "Asia/Kolkata".to_owned(),
                locale: "en".to_owned(),
            })),
        })),
    });
    phone.launch();
    assert_eq!(phone.holdings().foreground, vault_id);

    // A day ahead is always tomorrow, wherever the member is, so the line is in the snapshot.
    let starts = now_ms() + DAY_MS;
    let added = front
        .command(
            "event.propose",
            &json!({
                "id": "01900000-0000-7000-8000-000000009802",
                "title": "Kolkata event",
                "starts": centraid_vault::clock::format_iso_ms(starts),
                "timing": "zoned",
                "zone": "UTC",
            }),
            "shelf-zone-event",
        )
        .expect("the command is forwarded to the foreground child");
    assert_eq!(added.status, centraid_vault::CommandStatus::Executed);
    // The snapshot is written when the commit's change event is pumped, so pump events until the
    // snapshot names the event: a bounded count of waits, never a quiet period that a loaded
    // machine can outlast.
    let mut snapshot = None;
    for _ in 0..1_000 {
        front
            .next_event(Duration::from_millis(20))
            .expect("front event queue stays open");
        snapshot = device_get(&front, "widget.today").filter(|text| text.contains("Kolkata event"));
        if snapshot.is_some() {
            break;
        }
    }
    let today: Value = serde_json::from_str(&snapshot.expect("current vault has a Today snapshot"))
        .expect("Today snapshot is JSON");
    let line = today["tomorrow"]
        .as_array()
        .and_then(|lines| lines.iter().find(|line| line["text"] == "Kolkata event"))
        .unwrap_or_else(|| panic!("tomorrow lists the event: {today}"));
    // India keeps +05:30 all year.
    let minute = (starts / 60_000 + 330).rem_euclid(1_440);
    let kolkata = format!("{:02}:{:02}", minute / 60, minute % 60);
    let words = centraid_screens::room::notify_words::Catalogue::default();
    assert_eq!(
        line["time"],
        centraid_core::device::widget::Words::time(&words, Some(&kolkata)),
        "{today}"
    );
}
