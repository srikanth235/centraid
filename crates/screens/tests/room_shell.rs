//! The shell frame on rooms: Home, Settings and Backup, with their text snapshots, driven through
//! a door that answers the backup status and keeps the device store in memory.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::room::selector::Act;
use centraid_screens::room::shell::{self, APPEARANCE_KEY, DETAILS_KEY, UNITS_KEY};
use centraid_screens::room::{Done, Door, Move, Refused, Rooms, snapshot};

const NOW: i64 = 1_795_687_200_000;

#[derive(Default)]
struct Phone {
    status: Mutex<Option<wire::BackupStatusResponse>>,
    device: Mutex<BTreeMap<String, String>>,
    failing: Mutex<bool>,
    reader_path: Option<PathBuf>,
    _dir: Option<tempfile::TempDir>,
}

impl Phone {
    fn readable() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("vault.db");
        let vault = centraid_vault::Vault::create(&path).expect("vault");
        vault.found("Centraid", "Owner").expect("founded vault");
        let mut device = BTreeMap::new();
        device.insert("welcome.seen".to_owned(), "1".to_owned());
        Self {
            status: Mutex::new(None),
            device: Mutex::new(device),
            failing: Mutex::new(false),
            reader_path: Some(path),
            _dir: Some(dir),
        }
    }
}

impl Door for Phone {
    fn undo_generation(&self) -> u64 {
        0
    }

    fn act(&self, _: &Act) -> Result<Done, Refused> {
        Err(Refused("no actions here".into()))
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("nothing to undo".into()))
    }

    fn now_ms(&self) -> i64 {
        NOW
    }

    fn reader(&self) -> Result<centraid_domain::read::Reader, Refused> {
        self.reader_path
            .as_ref()
            .ok_or_else(|| Refused("reader unavailable in this fixture".into()))
            .and_then(|path| {
                centraid_domain::read::Reader::open(path)
                    .map_err(|error| Refused(error.to_string()))
            })
    }

    fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
        match &request.kind {
            Some(wire::request::Kind::BackupStatus(_)) => {
                if *self.failing.lock().unwrap() {
                    return Err(Refused("The core could not be asked.".into()));
                }
                let status = self.status.lock().unwrap().clone().unwrap_or_default();
                Ok(wire::Response {
                    kind: Some(wire::response::Kind::BackupStatus(status)),
                })
            }
            _ => Err(Refused("unexpected".into())),
        }
    }

    fn device_get(&self, key: &str) -> Option<String> {
        self.device.lock().unwrap().get(key).cloned()
    }

    fn device_put(&self, key: &str, value: &str) -> Result<(), Refused> {
        self.device
            .lock()
            .unwrap()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }
}

fn tap(id: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: id.to_owned(),
        })),
    }
}

fn pick(id: &str, option: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: id.to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Option(option.to_owned())),
        })),
    }
}

fn paired() -> wire::BackupStatusResponse {
    wire::BackupStatusResponse {
        acked_at_ms: Some(NOW - 5 * 60_000),
        last_snapshot_ms: Some(NOW - 5 * 60_000),
        destinations: vec![wire::Destination {
            gateway_id: "g1".into(),
            label: "Kitchen laptop".into(),
            last_seen_ms: NOW - 60_000,
            last_ack_ms: NOW - 5 * 60_000,
            ..wire::Destination::default()
        }],
        content_total: 1240,
        content_confirmed: 1240,
        ..wire::BackupStatusResponse::default()
    }
}

#[test]
fn home_is_a_placeholder_room_with_the_band_and_two_tiles() {
    let phone = Phone::readable();
    *phone.status.lock().unwrap() = Some(paired());
    let mut rooms = Rooms::new(shell::registry());
    let home = rooms.open(&phone, "home", "home", true).unwrap();
    snapshot::assert_room("shell_home", &home.room);
}

#[test]
fn settings_shows_the_choices_the_device_keeps_and_saves_a_pick() {
    let phone = Phone::default();
    *phone.status.lock().unwrap() = Some(paired());
    let mut rooms = Rooms::new(shell::registry());
    let settings = rooms
        .open(&phone, "settings", "home", true)
        .expect("settings opens directly for the choice persistence check");
    snapshot::assert_room("shell_settings", &settings.room);

    let dark = rooms
        .event(
            &phone,
            settings.instance,
            &pick("choice/appearance", "dark"),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        phone.device.lock().unwrap()[APPEARANCE_KEY],
        r#"{"v":1,"value":"dark"}"#
    );
    snapshot::assert_room("shell_settings_dark", &dark.room);

    rooms
        .event(&phone, settings.instance, &pick("choice/units", "metric"))
        .expect("the units choice is handled");
    assert_eq!(
        phone.device.lock().unwrap()[UNITS_KEY],
        r#"{"v":1,"value":"metric"}"#
    );
}

#[test]
fn settings_says_so_when_a_pick_could_not_be_kept() {
    struct Refusing(Phone);
    impl Door for Refusing {
        fn undo_generation(&self) -> u64 {
            self.0.undo_generation()
        }

        fn act(&self, a: &Act) -> Result<Done, Refused> {
            self.0.act(a)
        }
        fn undo(&self) -> Result<Done, Refused> {
            self.0.undo()
        }
        fn now_ms(&self) -> i64 {
            NOW
        }
        fn call(&self, r: &wire::Request) -> Result<wire::Response, Refused> {
            self.0.call(r)
        }
        fn device_put(&self, _: &str, _: &str) -> Result<(), Refused> {
            Err(Refused("disk".into()))
        }
    }
    let phone = Refusing(Phone::default());
    let mut rooms = Rooms::new(shell::registry());
    let settings = rooms.open(&phone, "settings", "home", true).unwrap();
    let shown = rooms
        .event(&phone, settings.instance, &pick("choice/units", "metric"))
        .unwrap()
        .unwrap();
    let line = shown.room.status_line.unwrap();
    assert!(line.refused);
    assert_eq!(line.sentence, "Couldn't save your units. Try again.");
}

#[test]
fn back_from_settings_returns_to_home_where_it_was() {
    let phone = Phone::readable();
    *phone.status.lock().unwrap() = Some(paired());
    let mut rooms = Rooms::new(shell::registry());
    let home = rooms.open(&phone, "home", "home", true).unwrap();
    let settings = rooms
        .event(&phone, home.instance, &tap("tile/settings"))
        .unwrap()
        .unwrap();
    let back = rooms
        .event(&phone, settings.instance, &tap("back"))
        .unwrap()
        .unwrap();
    assert_eq!((back.instance, back.movement), (home.instance, Move::Pop));
}

#[test]
fn settings_reads_as_the_board_and_its_backup_rows_go_somewhere() {
    let phone = Phone::default();
    *phone.status.lock().unwrap() = Some(paired());
    let mut rooms = Rooms::new(shell::registry());
    let _home = rooms.open(&phone, "home", "home", true).unwrap();
    let settings = rooms.open(&phone, "settings", "home", false).unwrap();
    assert_eq!(settings.room.kind, wire::RoomKind::PushedPage as i32);
    let rendered = snapshot::render(&settings.room);
    for once in ["\"Appearance\"", "\"Units\""] {
        assert_eq!(
            rendered.matches(once).count(),
            1,
            "{once} twice: {rendered}"
        );
    }
    for row in [
        "#row/details \"Show details on the lock screen\"",
        "#row/download \"Download settings\"",
        "#row/export \"Export everything\"",
        "#row/recovery-key \"Show recovery key\"",
        "#row/version \"Version\"",
    ] {
        assert!(rendered.contains(row), "{row} is missing: {rendered}");
    }

    rooms.take_effects();
    rooms
        .event(&phone, settings.instance, &tap("row/export"))
        .unwrap();
    let opened: Vec<String> = rooms
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect.kind {
            Some(wire::shell_effect::Kind::OpenScreen(open)) => {
                open.route.map(|route| route.screen)
            }
            _ => None,
        })
        .collect();
    assert_eq!(opened, ["home.export"]);

    let details = rooms
        .event(&phone, settings.instance, &tap("row/details"))
        .unwrap()
        .expect("the row opens Show details");
    assert_eq!(details.room.key, "settings/details");
    assert!(
        !phone.device.lock().unwrap().contains_key(DETAILS_KEY),
        "opening the sheet changes nothing"
    );
}

fn flip(id: &str, on: bool) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: id.to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Flag(on)),
        })),
    }
}

#[test]
fn show_details_is_a_sheet_with_the_switch_and_a_sample_each_way() {
    let phone = Phone::default();
    let mut rooms = Rooms::new(shell::registry());
    let _settings = rooms.open(&phone, "settings", "home", true).unwrap();
    let details = rooms
        .open(&phone, "settings/details", "home", false)
        .unwrap();
    assert_eq!(details.room.kind, wire::RoomKind::Sheet as i32);
    snapshot::assert_room("shell_settings_details", &details.room);

    rooms
        .event(&phone, details.instance, &flip("field/details", false))
        .unwrap();
    assert_eq!(
        phone.device.lock().unwrap()[DETAILS_KEY],
        r#"{"v":1,"value":"off"}"#
    );
}
