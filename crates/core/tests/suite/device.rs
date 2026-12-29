//! The device store (app-plane §10): the key registry, drafts, the deep link and the share-in
//! inbox. Exercise the route mapping and the actual writes to a newly founded vault.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use centraid_core::CoreError;
use centraid_core::device::inbox::{self, Fate, Filer, Route};
use centraid_core::device::open_url::{self, Refused};
use centraid_core::device::registry::{self, DEVICE_KEYS, KeyError};
use centraid_core::device::{Checked, MemoryStore};
use serde_json::{Value, json};

fn drain(inbox: &Path, filer: &dyn Filer) -> inbox::Report {
    inbox::drain(inbox, filer, || Ok(())).expect("drain")
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>, ext: &[&str]) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !matches!(
                entry.file_name().to_str(),
                Some("target" | "build" | ".gradle" | "node_modules")
            ) {
                walk(&path, found, ext);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ext.contains(&e))
        {
            found.push(path);
        }
    }
}

fn quoted(line: &str) -> Option<&str> {
    let start = line.find('"')? + 1;
    let end = line[start..].find('"')? + start;
    Some(&line[start..end])
}

#[test]
fn every_key_is_listed_once() {
    let mut seen = BTreeSet::new();
    for decl in DEVICE_KEYS {
        assert!(
            seen.insert((decl.name, decl.prefix)),
            "{} is listed twice",
            decl.name
        );
        assert!(
            matches!(
                decl.d,
                "D1" | "D2"
                    | "D3"
                    | "D4"
                    | "D6"
                    | "D7"
                    | "D8"
                    | "D9"
                    | "D10"
                    | "D11"
                    | "D12"
                    | "D13"
            ),
            "{} names no device-store row",
            decl.name
        );
    }
}

#[test]
fn an_unlisted_key_and_a_json_value_without_v_are_refused() {
    assert_eq!(
        registry::check("mystery", "x"),
        Err(KeyError::Unlisted("mystery".into()))
    );
    assert_eq!(
        registry::check("draft.v1.note", "not json"),
        Err(KeyError::NotJson("draft.v1.note".into()))
    );
    assert_eq!(
        registry::check("draft.v1.note", r#"{"kind":"note"}"#),
        Err(KeyError::Version("draft.v1.note".into()))
    );
    assert_eq!(
        registry::check("draft.v1.note", r#"{"v":2}"#),
        Err(KeyError::Version("draft.v1.note".into()))
    );
    assert!(registry::check("draft.v1.note", r#"{"v":1}"#).is_ok());
    assert!(registry::check("recovery-seed", "abcd").is_ok());
    let store = Checked::new(MemoryStore::default());
    assert!(store.put("mystery", "x").is_err());
    assert!(store.put("view.v1.calendar", r#"{"lens":"week"}"#).is_err());
    assert!(
        store
            .put("view.v1.calendar", r#"{"v":1,"lens":"week"}"#)
            .is_ok()
    );
}

#[test]
fn notification_active_owner_is_a_registered_shell_settings_marker() {
    let key = "centraid.notification.active-vault";
    let declaration = registry::find(key).expect("the notification owner key is registered");
    assert_eq!(declaration.owner, registry::Owner::Shell);
    assert_eq!(declaration.place, registry::Place::Settings);
    assert_eq!(declaration.shape, registry::Shape::Opaque);

    let settings = Checked::new(MemoryStore::default());
    settings
        .put(key, "vault-owner-a")
        .expect("the owner marker stores");
    assert_eq!(
        settings
            .get(key)
            .expect("the owner marker reads")
            .as_deref(),
        Some("vault-owner-a")
    );
    settings.delete(key).expect("the owner marker clears");
    assert_eq!(
        settings.get(key).expect("the marker reads after clear"),
        None
    );
}

#[test]
fn every_key_the_rust_side_names_is_in_the_registry() {
    let mut files = Vec::new();
    walk(&root().join("crates/screens/src"), &mut files, &["rs"]);
    walk(&root().join("crates/core/src"), &mut files, &["rs"]);
    let mut checked = 0;
    for file in files {
        let rel = file
            .strip_prefix(root())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if rel.contains("/strings/") || rel.ends_with("registry.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines() {
            let line = line.trim();
            let Some(rest) = line
                .strip_prefix("pub const ")
                .or_else(|| line.strip_prefix("pub(crate) const "))
                .or_else(|| line.strip_prefix("const "))
            else {
                continue;
            };
            let Some((name, value)) = rest.split_once(": &str = ") else {
                continue;
            };
            let in_secrets = rel.ends_with("custody/secrets.rs") && line.starts_with("pub const ");
            let is_key = name.ends_with("_KEY") || name == "KEY" || in_secrets;
            if !is_key {
                continue;
            }
            let value = quoted(value).unwrap_or_else(|| panic!("{rel}: {line}"));
            let probe = if name.ends_with("PREFIX") {
                format!("{value}x")
            } else {
                value.to_owned()
            };
            assert!(
                registry::find(&probe).is_some(),
                "{rel}: `{name}` = \"{value}\" is not in the device-key registry"
            );
            checked += 1;
        }
    }
    assert!(checked >= 20, "the scan found only {checked} keys");
}

#[test]
fn malformed_ics_dates_and_extreme_alarm_durations_are_refused_without_panicking() {
    let malformed =
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:ééééTaééé\r\nEND:VEVENT\r\nEND:VCALENDAR";
    assert!(
        inbox::parse_ics_events(malformed).is_empty(),
        "a non-ASCII date must not be sliced as UTF-8 byte offsets"
    );

    let extreme = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20260615T180000Z\r\nBEGIN:VALARM\r\nTRIGGER:P9223372036854775807W\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let events = inbox::parse_ics_events(extreme);
    assert_eq!(events.len(), 1);
    assert!(events[0].get("reminders").is_none());
}

#[test]
fn every_alert_of_an_ics_event_is_read_before_or_after_its_start() {
    let file = |start: &str, triggers: &[&str]| {
        let alarms: String = triggers
            .iter()
            .map(|at| format!("BEGIN:VALARM\r\nTRIGGER:{at}\r\nEND:VALARM\r\n"))
            .collect();
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n{start}\r\n{alarms}END:VEVENT\r\nEND:VCALENDAR"
        );
        inbox::parse_ics_events(&text).remove(0)["reminders"].clone()
    };
    assert_eq!(
        file(
            "DTSTART:20260615T180000Z",
            &["-PT15M", "PT0S", "-P1D", "PT5M", "-PT15M"]
        ),
        json!([1440, 15, 0])
    );
    assert_eq!(
        file(
            "DTSTART;VALUE=DATE:20260615",
            &["-PT15H", "PT12H", "PT0S", "P1D"]
        ),
        json!([1440, 540, -180])
    );
}

#[test]
fn ics_projection_keeps_uid_sequence_and_reports_unsupported_batch_semantics() {
    let publish = "BEGIN:VCALENDAR\r\nMETHOD:PUBLISH\r\nBEGIN:VEVENT\r\nUID:stable-1\r\nSEQUENCE:7\r\nDTSTART:20260615T180000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20260616T180000Z\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let calendar = inbox::parse_ics_calendar(publish);
    assert_eq!(calendar.method.as_deref(), Some("PUBLISH"));
    assert_eq!(calendar.events.len(), 2);
    assert_eq!(calendar.events[0]["uid"], "stable-1");
    assert_eq!(calendar.events[0]["sequence"], "7");
    assert!(calendar.events[1].get("uid").is_none());
    assert_eq!(calendar.invalid_event_count, 0);

    let recurrence = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:stable-1\r\nDTSTART:20260615T180000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:stable-1\r\nRECURRENCE-ID:20260616T180000Z\r\nDTSTART:20260616T180000Z\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let calendar = inbox::parse_ics_calendar(recurrence);
    assert_eq!(calendar.unsupported_recurrence_id_count, 1);
    assert_eq!(calendar.duplicate_uid_count, 1);

    let invalid = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:bad-start\r\nDTSTART:not-a-date\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let calendar = inbox::parse_ics_calendar(invalid);
    assert_eq!(calendar.invalid_event_count, 1);

    let method = inbox::parse_ics_calendar(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nDTSTART:20260615T180000Z\r\nEND:VEVENT\r\nEND:VCALENDAR",
    );
    assert_eq!(method.method.as_deref(), Some("REQUEST"));

    let tzid_with_seconds = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:tzid-sec\r\nDTSTART;TZID=America/New_York:20260615T093045\r\nDTEND;TZID=America/New_York:20260615T101530\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let tzid = inbox::parse_ics_calendar(tzid_with_seconds);
    assert_eq!(tzid.events.len(), 1);
    assert_eq!(tzid.events[0]["starts"], "2026-06-15T09:30:45");
    assert_eq!(tzid.events[0]["ends"], "2026-06-15T10:15:30");
    assert_eq!(tzid.events[0]["zone"], "America/New_York");
}

#[test]
fn every_store_the_shells_name_is_in_the_registry() {
    let mut files = Vec::new();
    walk(&root().join("mobile"), &mut files, &["kt", "swift"]);
    let mut checked = 0;
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for line in text.lines() {
            let marker = line.contains("FILE") || line.contains("PREFS") || line.contains("Key =");
            if !marker {
                continue;
            }
            if let Some(name) = quoted(line).filter(|name| name.starts_with("centraid.")) {
                assert!(
                    registry::find(name).is_some(),
                    "{}: shell store `{name}` is not in the device-key registry",
                    file.display()
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 4, "the scan found only {checked} stores");
}

#[test]
fn a_link_names_a_kind_and_an_id_and_nothing_else() {
    let open =
        open_url::parse("centraid://open/event/0192f0a0-0000-7000-8000-000000000001").unwrap();
    assert_eq!((open.kind.as_str(), open.app), ("event", "calendar"));
    assert_eq!(
        open.room_key(),
        "event/0192f0a0-0000-7000-8000-000000000001"
    );
    assert_eq!(open_url::parse(&open.url()).unwrap(), open);
    assert_eq!(open_url::parse("https://x"), Err(Refused::NotOurs));
    assert_eq!(
        open_url::parse("centraid://share/note/x"),
        Err(Refused::NotOpen)
    );
    assert_eq!(
        open_url::parse("centraid://open/nonsense/x"),
        Err(Refused::UnknownKind("nonsense".into()))
    );
    assert_eq!(
        open_url::parse("centraid://open/note/"),
        Err(Refused::BadId)
    );
    assert_eq!(
        open_url::parse("centraid://open/note/a/b"),
        Err(Refused::BadId)
    );
    assert_eq!(
        open_url::parse("centraid://open/note/A B"),
        Err(Refused::BadId)
    );
}

#[derive(Default)]
struct Recorder {
    commands: Mutex<Vec<(String, Value)>>,
    staged: Mutex<Vec<String>>,
    known: Mutex<BTreeSet<String>>,
    fail: Mutex<bool>,
    partial: bool,
}

impl Filer for Recorder {
    fn recipient(&self) -> (String, i64) {
        ("one".to_owned(), 1)
    }

    fn command(&self, name: &str, input: &Value, _: &str) -> Result<inbox::Completion, String> {
        if *self.fail.lock().unwrap() {
            return Err("the vault is busy".into());
        }
        if let Some(id) = input.get("id").and_then(Value::as_str) {
            self.known.lock().unwrap().insert(id.to_owned());
        }
        self.commands
            .lock()
            .unwrap()
            .push((name.to_owned(), input.clone()));
        Ok(if self.partial {
            inbox::Completion::Partial
        } else {
            inbox::Completion::Complete
        })
    }

    fn stage(&self, path: &Path, media_type: &str) -> Result<(String, u64), String> {
        self.staged.lock().unwrap().push(media_type.to_owned());
        Ok((
            format!("hash-of-{}", path.file_name().unwrap().to_string_lossy()),
            path.metadata().unwrap().len(),
        ))
    }

    fn exists(&self, id: &str) -> Result<bool, String> {
        Ok(self.known.lock().unwrap().contains(id))
    }
}

fn share(inbox: &Path, uuid: &str, kind: &str, mime: &str, name: &str, at: i64, payload: &[u8]) {
    let dir = inbox.join(uuid);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("payload"), payload).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        json!({ "v": 1, "type": kind, "uti_or_mime": mime, "name": name, "from_app": "Safari", "received_at": at })
            .to_string(),
    )
    .unwrap();
}

const U1: &str = "0192f0a0-0000-7000-8000-000000000001";
const U2: &str = "0192f0a0-0000-7000-8000-000000000002";
const U3: &str = "0192f0a0-0000-7000-8000-000000000003";

#[test]
fn each_inbox_item_is_filed_through_the_mapping_with_its_arrival() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(
        inbox,
        U1,
        "text",
        "text/plain",
        "",
        1,
        b"Buy flour\nand eggs",
    );
    share(inbox, U2, "file", "image/jpeg", "loaf.jpg", 2, b"jpegbytes");
    share(inbox, U3, "file", "application/pdf", "tax.pdf", 3, b"%PDF");
    share(
        inbox,
        "a-vcf",
        "file",
        "text/vcard",
        "friends.vcf",
        4,
        b"BEGIN:VCARD",
    );
    share(
        inbox,
        "a-csv",
        "file",
        "text/csv",
        "people.csv",
        5,
        b"Name,Email\nAna,a@b.c\n",
    );
    share(
        inbox,
        "a-bank",
        "file",
        "text/csv",
        "bank.csv",
        6,
        b"Date,Description,Amount\n",
    );
    share(
        inbox,
        "a-password-export",
        "file",
        "text/csv",
        "passwords.csv",
        7,
        b"Name,URL,Username,Password\nExample,https://example.com,member,pw\n",
    );
    share(
        inbox,
        "an-ics",
        "file",
        "text/calendar",
        "party.ics",
        8,
        b"BEGIN:VCALENDAR\r\nMETHOD:PUBLISH\r\nBEGIN:VEVENT\r\nUID:party-1\r\nSEQUENCE:2\r\nSUMMARY:Party\r\nDTSTART:20260615T180000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    share(
        inbox,
        "a-link",
        "url",
        "text/uri-list",
        "",
        9,
        b"https://example.com/loaf",
    );
    let filer = Recorder::default();

    let report = drain(inbox, &filer);

    let fates: Vec<_> = report
        .items
        .iter()
        .map(|(id, fate)| (id.as_str(), fate.clone()))
        .collect();
    assert_eq!(
        fates,
        [
            (U1, Fate::Filed(Route::Note)),
            (U2, Fate::Filed(Route::Photo)),
            (U3, Fate::Filed(Route::Document)),
            ("a-vcf", Fate::Filed(Route::Vcard)),
            ("a-csv", Fate::Filed(Route::CsvPeople)),
            (
                "a-bank",
                Fate::Kept("Open Money or Locker to import this and choose which column is which.")
            ),
            (
                "a-password-export",
                Fate::Kept("Open Money or Locker to import this and choose which column is which.")
            ),
            ("an-ics", Fate::Filed(Route::Ics)),
            ("a-link", Fate::Filed(Route::Note)),
        ]
    );
    let commands = filer.commands.lock().unwrap();
    let names: Vec<_> = commands.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "note.import",
            "photo.add",
            "document.add",
            "person.import_vcf",
            "person.import_csv",
            "event.import_ics",
            "note.import",
        ]
    );
    let arrivals: Vec<_> = commands
        .iter()
        .map(|(_, input)| input["arrived_via"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        arrivals,
        ["share", "share", "share", "vcard", "csv", "ics", "share"]
    );
    assert_eq!(
        commands[1].1["id"], U2,
        "the item's own uuid is the photo's id"
    );
    assert_eq!(commands[1].1["blob"], "hash-of-payload");
    assert_eq!(commands[1].1["media_type"], "image/jpeg");
    assert_eq!(commands[2].1["title"], "tax");
    assert_eq!(commands[5].1["events"].as_array().unwrap().len(), 1);
    assert_eq!(commands[5].1["events"][0]["uid"], "party-1");
    assert_eq!(commands[5].1["events"][0]["sequence"], "2");
    assert_eq!(
        commands[0].1["files"][0]["text"],
        "---\ntitle: \"Buy flour\"\n---\nBuy flour\nand eggs"
    );
    assert_eq!(commands[1].1["size"], 9);
    assert_eq!(commands[2].1["size"], 4);
    drop(commands);

    assert!(!inbox.join(U1).exists() && !inbox.join(U2).exists());
    assert!(
        inbox.join("a-bank").exists(),
        "an item the mapping cannot file stays"
    );
    assert!(!inbox.join("an-ics").exists());
}

#[test]
fn draining_twice_files_nothing_twice() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(inbox, U2, "file", "image/png", "a.png", 1, b"png");
    let filer = Recorder::default();
    drain(inbox, &filer);
    assert_eq!(filer.commands.lock().unwrap().len(), 1);

    share(inbox, U2, "file", "image/png", "a.png", 1, b"png");
    let again = drain(inbox, &filer);
    assert_eq!(again.items, [(U2.to_owned(), Fate::Already)]);
    assert_eq!(filer.commands.lock().unwrap().len(), 1);
    assert!(
        !inbox.join(U2).exists(),
        "a drained folder that came back is deleted"
    );
}

#[test]
fn a_photo_the_vault_already_holds_is_not_filed_again_after_a_crash_before_the_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(inbox, U2, "file", "image/png", "a.png", 1, b"png");
    let filer = Recorder::default();
    filer.known.lock().unwrap().insert(U2.to_owned());
    let report = drain(inbox, &filer);
    assert_eq!(report.filed(), 1);
    assert!(filer.commands.lock().unwrap().is_empty());
    assert!(filer.staged.lock().unwrap().is_empty());
}

#[test]
fn a_refused_filing_keeps_the_item_for_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(inbox, U1, "text", "text/plain", "", 1, b"hello");
    let filer = Recorder::default();
    *filer.fail.lock().unwrap() = true;
    let report = drain(inbox, &filer);
    assert_eq!(report.kept(), 1);
    assert!(inbox.join(U1).exists());
    *filer.fail.lock().unwrap() = false;
    assert_eq!(drain(inbox, &filer).filed(), 1);
    assert!(!inbox.join(U1).exists());
}

#[test]
fn overlapping_drains_skip_only_the_item_being_filed() {
    struct First<'a>(&'a Path);

    impl Filer for First<'_> {
        fn recipient(&self) -> (String, i64) {
            ("one".to_owned(), 1)
        }

        fn command(&self, name: &str, _: &Value, key: &str) -> Result<inbox::Completion, String> {
            assert_eq!(name, "note.import");
            assert_eq!(key, format!("share-in:{U1}"));
            let next = Recorder::default();
            let overlap = drain(&self.0.join("."), &next);
            assert_eq!(
                overlap.items,
                [(U2.to_owned(), Fate::Filed(Route::Document))]
            );
            assert_eq!(next.commands.lock().unwrap().len(), 1);
            assert!(self.0.join(U1).join("payload").exists());
            assert!(!self.0.join(U2).exists());
            Ok(inbox::Completion::Complete)
        }

        fn stage(&self, _: &Path, _: &str) -> Result<(String, u64), String> {
            panic!("the second drain already filed the document")
        }

        fn exists(&self, _: &str) -> Result<bool, String> {
            panic!("the second drain already filed the document")
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(inbox, U1, "text", "text/plain", "", 1, b"first");
    share(inbox, U2, "file", "application/pdf", "two.pdf", 2, b"%PDF");
    let report = drain(inbox, &First(inbox));
    assert_eq!(report.items, [(U1.to_owned(), Fate::Filed(Route::Note))]);
    let ledger: Value =
        serde_json::from_slice(&std::fs::read(inbox.join("drained.json")).unwrap()).unwrap();
    assert_eq!(ledger["uuids"], json!([U2, U1]));
    assert!(inbox::list(inbox).unwrap().is_empty());
}

#[test]
fn cancelling_share_in_stops_between_items_and_keeps_unprocessed_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(inbox, U1, "text", "text/plain", "", 1, b"first");
    share(inbox, U2, "text", "text/plain", "", 2, b"second");
    let filer = Recorder::default();
    let mut checks = 0;
    let result = inbox::drain(inbox, &filer, || {
        checks += 1;
        if checks == 2 {
            Err(CoreError::Cancelled { request_id: 41 })
        } else {
            Ok(())
        }
    });
    assert!(matches!(
        result,
        Err(CoreError::Cancelled { request_id: 41 })
    ));
    assert!(!inbox.join(U1).exists(), "the completed first item settles");
    assert!(
        inbox.join(U2).exists(),
        "cancellation leaves the next item intact"
    );
    assert_eq!(filer.commands.lock().unwrap().len(), 1);
}

#[test]
fn drained_ledger_writes_v1_and_preserves_unreadable_ledgers_and_pending_shares() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path();
    share(inbox, U1, "text", "text/plain", "", 1, b"hello");
    let filer = Recorder::default();
    assert_eq!(drain(inbox, &filer).filed(), 1);

    let ledger: Value =
        serde_json::from_str(&std::fs::read_to_string(inbox.join("drained.json")).unwrap())
            .unwrap();
    assert_eq!(ledger["v"], 1);
    assert_eq!(ledger["uuids"], json!([U1]));

    share(inbox, U2, "text", "text/plain", "", 2, b"pending");
    for invalid in [
        json!([U2]),
        json!({"uuids":[U2]}),
        json!({"v":2,"uuids":[U2]}),
        json!({"v":1,"uuids":[42]}),
    ] {
        let path = inbox.join("drained.json");
        std::fs::write(&path, invalid.to_string()).unwrap();
        assert!(inbox::drain(inbox, &filer, || Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid.to_string());
        assert!(inbox.join(U2).is_dir());
        assert_eq!(filer.commands.lock().unwrap().len(), 1);
    }
    std::fs::write(inbox.join("drained.json"), ledger.to_string()).unwrap();
    assert_eq!(drain(inbox, &filer).filed(), 1);
}

#[test]
fn a_real_inbox_drains_to_the_right_apps_once() {
    use centraid_api_proto::core_v1 as wire;
    use centraid_domain::apps::{docs, notes, photos};
    use centraid_domain::read::{Args, Reader};
    let temp = tempfile::tempdir().expect("temporary phone");
    let phone = crate::common::phone(&temp.path().join("data"));
    let dir = temp.path().join("inbox");
    let inbox = &dir;
    let drain = || deliver(&phone, inbox);
    share(inbox, U1, "text", "text/plain", "", 1, b"Pie for Friday");
    share(
        inbox,
        U2,
        "file",
        "image/png",
        "lake.png",
        2,
        include_bytes!("../../../../assets/assist/bundle-health/blue.png"),
    );
    share(
        inbox,
        U3,
        "file",
        "application/pdf",
        "Read me.pdf",
        3,
        b"%PDF-1.4\n%%EOF",
    );
    share(
        inbox,
        "0192f0a0-0000-7000-8000-000000000004",
        "url",
        "text/plain",
        "",
        4,
        b"https://example.invalid/a/path?one=two",
    );
    share(
        inbox,
        "0192f0a0-0000-7000-8000-000000000005",
        "text",
        "text/plain",
        "",
        5,
        b"Pie for Friday\nDifferent filling",
    );
    share(
        inbox,
        "0192f0a0-0000-7000-8000-000000000006",
        "text",
        "text/plain",
        "",
        6,
        &vec![b'a'; 70 * 1024],
    );
    share(
        inbox,
        "0192f0a0-0000-7000-8000-000000000007",
        "file",
        "audio/wav",
        "bad.png",
        7,
        b"wrong media",
    );
    let items = drain();
    let reader = Reader::open(temp.path().join("data/vault.db")).expect("inbox vault");
    let args = Args::new();
    let notes = reader.run(&notes::LIST, &args).unwrap().rows;
    assert_eq!(notes.len(), 3, "{items:?}");
    assert!(notes.iter().all(|note| note.parent_id.is_none()));
    assert_eq!(
        notes
            .iter()
            .filter(|note| note.title == "Pie for Friday")
            .count(),
        2
    );
    assert!(
        notes
            .iter()
            .any(|note| note.title == "https://example.invalid/a/path?one=two")
    );
    assert!(
        reader
            .run(&notes::NOTEBOOKS, &args)
            .unwrap()
            .rows
            .is_empty()
    );
    assert_eq!(
        reader.run(&photos::LIBRARY_COUNT, &args).unwrap().rows[0].count,
        1
    );
    assert_eq!(reader.run(&docs::LIBRARY_COUNT, &args).unwrap().rows, [1]);
    assert_eq!(items.len(), 7);
    assert!(
        items[..5]
            .iter()
            .all(|i| i.fate == wire::ShareInFate::Filed as i32),
        "{items:?}"
    );
    for retry in [&items[5..], drain().as_slice()] {
        assert_eq!(retry.len(), 2);
        for item in retry {
            assert_eq!(item.fate, wire::ShareInFate::Kept as i32);
            assert!(inbox.join(&item.uuid).join("payload").exists());
        }
    }
}

#[test]
fn invalid_contact_files_are_kept_alongside_rejected_events() {
    use centraid_api_proto::core_v1 as wire;
    let temp = tempfile::tempdir().expect("temporary phone");
    let phone = crate::common::phone(&temp.path().join("data"));
    let dir = temp.path().join("inbox");
    let files: &[(&str, &str, &[u8])] = &[
        ("valid.vcf", "text/vcard", b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Lake Place\r\nEMAIL:lake@sample.invalid\r\nEND:VCARD\r\n"),
        ("valid.csv", "text/csv", b"Name,Email\nBrook Falls,brook@sample.invalid\n"),
        ("valid.ics", "text/calendar", b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:lunch@sample.invalid\r\nDTSTART:20270321T120000Z\r\nSUMMARY:Picnic\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"),
        ("repeated.ics", "text/calendar", b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:lunch@sample.invalid\r\nDTSTART:20270321T120000Z\r\nSUMMARY:Picnic\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"),
        ("missing.vcf", "text/vcard", b"No card here"),
        ("header.csv", "text/csv", b"Name,Email\n"),
        ("no-uid.ics", "text/calendar", b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20270321T120000Z\r\nSUMMARY:Odd\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"),
    ];
    for (i, (name, mime, bytes)) in files.iter().enumerate() {
        share(
            &dir,
            &format!("0192f0a0-0000-7000-8000-00000000001{i}"),
            "file",
            mime,
            name,
            i64::try_from(i).unwrap(),
            bytes,
        );
    }
    let items = deliver(&phone, &dir);
    assert_eq!(items.len(), files.len());
    for (i, item) in items.iter().enumerate() {
        let expected = if i < 4 {
            wire::ShareInFate::Filed
        } else {
            wire::ShareInFate::Kept
        };
        assert_eq!(item.fate, expected as i32, "{:?}", items);
        assert_eq!(dir.join(&item.uuid).join("payload").exists(), i >= 4);
    }
}

fn deliver(
    handle: &centraid_core::Handle,
    inbox: &Path,
) -> Vec<centraid_api_proto::core_v1::ShareInItem> {
    share_report(handle, inbox).items
}

fn share_report(
    handle: &centraid_core::Handle,
    inbox: &Path,
) -> centraid_api_proto::core_v1::ShareInResponse {
    use centraid_api_proto::core_v1 as wire;
    let response = crate::common::ask(
        handle,
        wire::request::Kind::ShareIn(wire::ShareInRequest {
            inbox_dir: inbox.display().to_string(),
        }),
    );
    let wire::response::Kind::ShareIn(report) = response else {
        panic!("share report")
    };
    report
}

#[test]
fn retry_notices_distinguish_partial_success_from_a_prior_failure() {
    let temp = tempfile::tempdir().unwrap();
    let inbox = temp.path().join("inbox");
    let payload = b"BEGIN:VCARD\nFN:Maple\nEND:VCARD\nBEGIN:VCARD\n";
    share(&inbox, U1, "file", "text/vcard", "maple.vcf", 1, payload);
    let busy = Recorder::default();
    *busy.fail.lock().unwrap() = true;
    let first = drain(&inbox, &busy);
    assert!(!first.notice.is_empty());
    assert!(drain(&inbox, &busy).notice.is_empty());

    let phone = crate::common::phone(&temp.path().join("data"));
    let partial = share_report(&phone, &inbox);
    assert_ne!(partial.notice, first.notice);
    assert_eq!(partial.notice, partial.items[0].detail);
    assert!(partial.notice.contains("contacts"));
    assert!(share_report(&phone, &inbox).notice.is_empty());
    assert_eq!(imported(&phone, "person").len(), 1);
    assert_eq!(
        std::fs::read(inbox.join(U1).join("payload")).unwrap(),
        payload
    );
}

#[test]
fn cancellation_defers_the_partial_notice_until_its_owner_returns() {
    let temp = tempfile::tempdir().unwrap();
    let inbox = temp.path().join("inbox");
    share(&inbox, U1, "file", "text/vcard", "one.vcf", 1, b"contact");
    let filer = Recorder {
        partial: true,
        ..Recorder::default()
    };
    let cancelled = inbox::drain(&inbox, &filer, || {
        if filer.commands.lock().unwrap().is_empty() {
            Ok(())
        } else {
            Err(CoreError::Cancelled { request_id: 41 })
        }
    });
    assert!(matches!(cancelled, Err(CoreError::Cancelled { .. })));
    // The owner and durable result can be read even when payload access is unavailable.
    let payload = inbox.join(U1).join("payload");
    let held = temp.path().join("held");
    std::fs::rename(&payload, &held).unwrap();
    let other = crate::common::phone(&temp.path().join("other"));
    let report = share_report(&other, &inbox);
    assert!(report.notice.is_empty() && report.items[0].detail.is_empty());
    assert!(drain(&inbox, &filer).notice.contains("contacts"));
    std::fs::rename(&held, &payload).unwrap();
    assert!(drain(&inbox, &filer).notice.is_empty());
    assert_eq!(filer.commands.lock().unwrap().len(), 1);
}

#[test]
fn notices_remember_each_item_even_when_several_share_the_same_sentence() {
    let temp = tempfile::tempdir().unwrap();
    let inbox = temp.path();
    let pending = |id| share(inbox, id, "file", "text/csv", "sample.csv", 1, b"Amount");
    pending(U1);
    let original = std::fs::read(inbox.join(U1).join("manifest.json")).unwrap();
    // An older phone recorded this failure before the core took over reporting.
    std::fs::write(inbox.join(U1).join(".reported"), b"").unwrap();
    let filer = Recorder::default();
    assert!(drain(inbox, &filer).notice.is_empty());
    pending(U2);
    let first = drain(inbox, &filer);
    assert_eq!(first.kept(), 2);
    assert_eq!(first.notice.lines().count(), 1);
    assert!(drain(inbox, &filer).notice.is_empty());
    pending(U3);
    assert_eq!(drain(inbox, &filer).notice, first.notice);
    assert!(drain(inbox, &filer).notice.is_empty());
    assert_eq!(
        std::fs::read(inbox.join(U1).join("manifest.json")).unwrap(),
        original
    );
    assert_eq!(
        std::fs::read(inbox.join(U1).join("payload")).unwrap(),
        b"Amount"
    );
}

fn imported(handle: &centraid_core::Handle, kind: &str) -> Vec<(String, String)> {
    use centraid_domain::apps::entity;
    use centraid_domain::read::{Args, Reader};

    let reader = Reader::open(handle.path()).expect("inbox vault");
    let owner = reader
        .run(&centraid_domain::apps::people::SELF_ID, &Args::new())
        .unwrap()
        .rows
        .remove(0)
        .0;
    reader
        .run(&entity::BY_KIND_RECENT, &Args::new().text("kind", kind))
        .unwrap()
        .rows
        .into_iter()
        .filter(|row| row.id != owner)
        .map(|row| (row.title, row.id))
        .collect()
}

#[test]
fn partial_contact_files_and_interrupted_events_survive_retry_after_reopen() {
    use centraid_api_proto::core_v1 as wire;

    let temp = tempfile::tempdir().expect("temporary phone");
    let database = temp.path().join("data/vault.db");
    let phone = crate::common::phone(&temp.path().join("data"));
    let inbox = temp.path().join("inbox");
    const NEIGHBOR: &str = "0192f0a0-0000-7000-8000-000000000004";
    share(
        &inbox,
        NEIGHBOR,
        "file",
        "text/vcard",
        "separate.vcf",
        0,
        b"BEGIN:VCARD\r\nFN:Meadow Stand\r\nEND:VCARD\r\n",
    );
    let files = [
        (
            U1,
            "text/vcard",
            "contacts.vcf",
            concat!(
                "\u{feff}BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Lake P\r\n lace\r\nEMAIL:lake@sample.invalid\r\nEND:VCARD\r\n",
                "BEGIN:VCARD\r\nFN:Missing End\r\n",
            ),
        ),
        (
            U2,
            "text/csv",
            "contacts.csv",
            "Name,Email\nBrook Falls,\n,orphan@sample.invalid\n",
        ),
        (
            U3,
            "text/calendar",
            "weekly.ics",
            concat!(
                "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:lost@sample.invalid\r\nSUMMARY:Missing End\r\n",
                "BEGIN:VEVENT\r\nUID:visit@sample.invalid\r\nSUMMARY:Weekly Visit\r\nDTSTART:20270321T120000Z\r\n",
                "RRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
            ),
        ),
    ];
    for (id, mime, name, body) in files {
        share(&inbox, id, "file", mime, name, 1, body.as_bytes());
    }
    let check = |handle: &centraid_core::Handle, first: bool| {
        let report = share_report(handle, &inbox);
        let items = report.items;
        assert_eq!(items.len(), files.len() + usize::from(first));
        if first {
            let notices: Vec<_> = report.notice.lines().collect();
            assert_eq!(notices.len(), 2);
            assert!(notices[0].contains("contacts") && notices[1].contains("events"));
            let item = items
                .iter()
                .find(|i| i.uuid == NEIGHBOR)
                .expect("separate file");
            assert_eq!(item.fate(), wire::ShareInFate::Filed);
            assert!(!inbox.join(NEIGHBOR).exists());
        } else {
            assert!(report.notice.is_empty());
        }
        for (id, _, _, body) in files {
            let item = items.iter().find(|i| i.uuid == id).expect("receipt");
            assert_eq!(item.fate(), wire::ShareInFate::Kept, "{item:?}");
            let noun = if id == U3 { "events" } else { "contacts" };
            assert!(
                item.detail.contains(noun) && item.detail.contains("rest"),
                "{item:?}"
            );
            assert_eq!(
                std::fs::read(inbox.join(id).join("payload")).unwrap(),
                body.as_bytes()
            );
        }
        let mut rows = imported(handle, "person");
        rows.extend(imported(handle, "event"));
        rows.sort();
        rows
    };
    let ids = check(&phone, true);
    assert_eq!(
        ids.iter()
            .map(|(title, _)| title.as_str())
            .collect::<Vec<_>>(),
        ["Brook Falls", "Lake Place", "Meadow Stand", "Weekly Visit"]
    );
    assert_eq!(check(&phone, false), ids);
    drop(phone);
    let other = crate::common::phone_with(&temp.path().join("other"), |config| {
        config.with_seed(crate::common::seed(), 1)
    });
    let receipts = deliver(&other, &inbox);
    assert_eq!(receipts.len(), files.len());
    assert!(
        receipts
            .iter()
            .all(|item| item.fate() == wire::ShareInFate::Kept && item.detail.is_empty()),
        "{receipts:?}"
    );
    assert!(imported(&other, "person").is_empty());
    assert!(imported(&other, "event").is_empty());
    assert_eq!(check(&crate::common::reopen(&database), false), ids);
}

#[test]
fn an_interrupted_partial_import_keeps_the_original_without_resurrecting_trash() {
    use centraid_api_proto::core_v1 as wire;
    use centraid_vault::clock::{FixedClock, SeededIds};
    use std::sync::Arc;

    let temp = tempfile::tempdir().expect("temporary phone");
    let clock = Arc::new(FixedClock::frozen());
    let phone = crate::common::phone_with(&temp.path().join("data"), |config| {
        config.with_clock(clock.clone(), Arc::new(SeededIds::new("partial")))
    });
    let inbox = temp.path().join("inbox");
    let contact = b"BEGIN:VCARD\nFN:Garden Walk\nEND:VCARD\nBEGIN:VCARD\n";
    let event = b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:visit\nDTSTART:20270112\nSUMMARY:Visit\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART:20270201\nEND:VEVENT\nEND:VCALENDAR";
    share(&inbox, U1, "file", "text/vcard", "one.vcf", 1, contact);
    share(&inbox, U2, "file", "text/calendar", "one.ics", 2, event);
    for interrupted in [true, false] {
        let items = deliver(&phone, &inbox);
        assert_eq!(items.len(), 2);
        assert!(
            items
                .iter()
                .all(|i| i.fate() == wire::ShareInFate::Kept && i.detail.contains("rest")),
            "{items:?}"
        );
        if interrupted {
            for kind in ["person", "event"] {
                let rows = imported(&phone, kind);
                assert_eq!(rows.len(), 1);
                crate::common::command(&phone, "entity.trash", &json!({"id":rows[0].1}), kind);
            }
            for id in [U1, U2] {
                std::fs::rename(
                    inbox.join(id).join("partial"),
                    inbox.join(id).join("recipient"),
                )
                .unwrap();
            }
        }
    }
    let uid = centraid_vault::commands::event::ics_uid_key("visit");
    let known = || {
        phone
            .with_vault(|vault| Ok(vault.recall_key(&uid)?.is_some()))
            .unwrap()
    };
    assert!(known());
    clock.advance_days(29);
    crate::common::command(&phone, "task.add", &json!({"title":"Tomorrow"}), "later");
    clock.advance_days(2);
    share(&inbox, U3, "text", "text/plain", "", 3, b"Another share");
    let items = deliver(&phone, &inbox);
    assert_eq!(
        items
            .iter()
            .filter(|i| i.fate() == wire::ShareInFate::Filed)
            .count(),
        1
    );
    assert_eq!(
        std::fs::read(inbox.join(U1).join("payload")).unwrap(),
        contact
    );
    assert_eq!(
        std::fs::read(inbox.join(U2).join("payload")).unwrap(),
        event
    );
    assert!(!known());
    assert!(
        deliver(&phone, &inbox)
            .iter()
            .all(|item| item.fate() == wire::ShareInFate::Kept)
    );
    assert!(imported(&phone, "person").is_empty());
    assert!(imported(&phone, "event").is_empty());
}

#[test]
fn a_fully_unreadable_share_can_be_retried_after_correction() {
    use centraid_api_proto::core_v1 as wire;

    let temp = tempfile::tempdir().unwrap();
    let phone = crate::common::phone(&temp.path().join("data"));
    let inbox = temp.path().join("inbox");
    share(
        &inbox,
        U1,
        "file",
        "text/vcard",
        "test.vcf",
        1,
        b"BEGIN:VCARD\n",
    );
    assert_eq!(deliver(&phone, &inbox)[0].fate(), wire::ShareInFate::Kept);
    std::fs::write(
        inbox.join(U1).join("payload"),
        b"BEGIN:VCARD\nFN:Maple\nEND:VCARD\n",
    )
    .unwrap();
    assert_eq!(deliver(&phone, &inbox)[0].fate(), wire::ShareInFate::Filed);
    assert_eq!(imported(&phone, "person")[0].0, "Maple");
    assert!(!inbox.join(U1).exists());
}

#[test]
fn contacts_over_the_limit_leave_the_file_and_only_the_allowed_cards() {
    use centraid_api_proto::core_v1 as wire;
    let temp = tempfile::tempdir().unwrap();
    let phone = crate::common::phone(&temp.path().join("data"));
    let inbox = temp.path().join("inbox");
    let csv = format!(
        "Name,Email\n{}Last,last@sample.invalid\n",
        "Maple,maple@sample.invalid\n".repeat(20_000)
    );
    share(
        &inbox,
        U1,
        "file",
        "text/csv",
        "many.csv",
        1,
        csv.as_bytes(),
    );
    let receipt = deliver(&phone, &inbox).remove(0);
    assert_eq!(receipt.fate(), wire::ShareInFate::Kept);
    assert!(receipt.detail.contains("rest"), "{receipt:?}");
    assert_eq!(
        std::fs::read_to_string(inbox.join(U1).join("payload")).unwrap(),
        csv
    );
    let people = imported(&phone, "person");
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].0, "Maple");
}

#[test]
fn unsafe_calendar_shares_refuse_the_whole_file_even_when_a_row_is_unreadable() {
    let temp = tempfile::tempdir().unwrap();
    let inbox = temp.path();
    let filer = Recorder::default();
    let unsafe_rows = [
        "METHOD:REQUEST",
        "METHOD:",
        "METHOD:PUBLISH\nBEGIN:VEVENT\nUID:broken\nEND:VCALENDAR\nBEGIN:VCALENDAR\nMETHOD:CANCEL\nBEGIN:VEVENT\nUID:other\nDTSTART:20270102\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:broken\nBEGIN:VALARM\nmEtHoD:REQUEST\nMETHOD:PUBLISH",
        "BEGIN:VEVENT\nUID:visit\nEND:VEVENT",
        "BEGIN:VEVENT\nUID:other\nRECURRENCE-ID:20270101",
    ];
    for (index, unsafe_row) in unsafe_rows.iter().enumerate() {
        let contents = format!(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:visit\nDTSTART:20270101\nEND:VEVENT\n{unsafe_row}\nEND:VCALENDAR"
        );
        share(
            inbox,
            &index.to_string(),
            "file",
            "text/calendar",
            "test.ics",
            1,
            contents.as_bytes(),
        );
    }
    assert_eq!(drain(inbox, &filer).kept(), unsafe_rows.len());
    assert!(filer.commands.lock().unwrap().is_empty());
}

#[test]
fn a_calendar_boundary_ends_an_interrupted_event_without_filing_it() {
    let calendar = inbox::parse_ics_calendar(concat!(
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:broken\nDTSTART:20270101\nBEGIN:VALARM\n",
        "END:VCALENDAR\nBEGIN:VCALENDAR\nMETHOD:PUBLISH\nEND:VEVENT\n",
        "BEGIN:VEVENT\nUID:visit\nDTSTART:20270102\nEND:VEVENT\nEND:VCALENDAR",
    ));
    assert_eq!(calendar.invalid_event_count, 1);
    assert_eq!(calendar.method.as_deref(), Some("PUBLISH"));
    assert_eq!(calendar.events.len(), 1);
    assert_eq!(calendar.events[0]["uid"], "visit");
}

#[test]
fn retrying_a_name_only_contact_after_commit_does_not_duplicate_or_change_owner() {
    use centraid_api_proto::core_v1 as wire;
    use centraid_domain::apps::entity;
    use centraid_domain::read::{Args, Reader};
    let temp = tempfile::tempdir().expect("temporary phone");
    let database = temp.path().join("phone/vault.db");
    let phone = crate::common::phone(&temp.path().join("phone"));
    let inbox = temp.path().join("inbox");
    let publish = || {
        share(
            &inbox,
            U1,
            "file",
            "text/vcard",
            "one.vcf",
            1,
            b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Mango Heights\r\nEND:VCARD\r\n",
        )
    };
    let file = |phone: &centraid_core::Handle| {
        let items = deliver(phone, &inbox);
        assert_eq!(items.len(), 1);
        items[0].fate()
    };
    let ids = || {
        Reader::open(&database)
            .expect("vault")
            .run(&entity::BY_KIND_RECENT, &Args::new().text("kind", "person"))
            .unwrap()
            .rows
            .into_iter()
            .filter(|r| r.title == "Mango Heights")
            .map(|r| r.id)
            .collect::<Vec<_>>()
    };
    publish();
    assert_eq!(file(&phone), wire::ShareInFate::Filed);
    let expected = ids();
    assert_eq!(expected.len(), 1);
    let owner = phone.vault_hex().unwrap();
    drop(phone);
    std::fs::remove_file(inbox.join("drained.json")).unwrap();
    publish();
    let recipient = inbox.join(U1).join("recipient");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let phone = crate::common::reopen(&database);
    for marker in [
        format!("different {now}"),
        format!("{owner} 0"),
        "damaged".to_owned(),
    ] {
        std::fs::write(&recipient, &marker).unwrap();
        assert_eq!(file(&phone), wire::ShareInFate::Kept);
        assert_eq!(std::fs::read_to_string(&recipient).unwrap(), marker);
        assert_eq!(ids(), expected);
    }
    std::fs::write(&recipient, format!("{owner} {now}")).unwrap();
    assert_eq!(file(&phone), wire::ShareInFate::Filed);
    assert_eq!(ids(), expected);
    assert!(!inbox.join(U1).exists());
    publish();
    assert_eq!(file(&phone), wire::ShareInFate::Already);
    assert_eq!(ids(), expected);
}
