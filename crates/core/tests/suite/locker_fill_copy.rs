//! The sealed copy the iPhone's fill extension fills from (#1301): it is always true of the vault or not
//! there, holds nothing filling does not need, and what the extension leaves beside it is written once.

use crate::common;
use crate::locker_fill::*;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_fill::backup::{Backup, Judge};
use centraid_core::locker_fill::copy::InCopy;
use centraid_core::locker_fill::keeper::Keeper;
use centraid_core::locker_fill::{About, Desk, Keep, Kept, Made, Refusal, Standing};
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::file::fill_copy::{FillFolder, FillKey};
use centraid_vault::stage::{Stage, set_hook};
use centraid_vault::testdoor;
use serde_json::json;
use wire::LockerFillBox as Box_;
use wire::LockerFillCopied as Said;
use wire::locker_fill_request::Kind as Ask;

const KEY: [u8; 32] = [0x5a; 32];
const NEXT_KEY: [u8; 32] = [0x6b; 32];
const ORIGIN: &str = "https://harbour-rail.example";
const FERRY: &str = "https://ferry.example";

/// The app on the phone and the extension, over the one folder they share.
struct Both {
    app: Phone,
    folder: tempfile::TempDir,
}

struct Filler {
    copy: Arc<InCopy>,
    desk: Desk,
}

impl Filler {
    fn open(&self, ask: &Ask) -> Result<String, Refusal> {
        let id = started(&self.desk, ask);
        self.copy.take_key(&KEY);
        self.desk.open(&id).map(|()| id)
    }

    fn opened(&self, ask: &Ask) -> String {
        self.open(ask).expect("the copy opens")
    }
}

fn works(now_ms: i64) -> Backup {
    Backup::Works {
        from_ms: now_ms - 60_000,
        until_ms: now_ms + 60_000,
    }
}

impl Both {
    fn new() -> Self {
        Self::judged(|_, now_ms| works(now_ms))
    }

    fn judged(judge: Judge) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let app = Phone::with(|mut config| {
            config.filling = Keeper::at(folder.path(), judge);
            config
        });
        let both = Self { app, folder };
        assert_eq!(both.say(&KEY), Said::Kept);
        both
    }

    fn told(&self, said: wire::LockerFillCopy) -> Said {
        let asked = wire::request::Kind::LockerFill(wire::LockerFillRequest {
            kind: Some(Ask::Copy(said)),
        });
        match common::ask(&self.app.handle, asked) {
            wire::response::Kind::LockerFill(answer) => answer.copied(),
            _ => panic!("a fill request is answered as one"),
        }
    }

    fn say(&self, key: &[u8]) -> Said {
        self.told(wire::LockerFillCopy {
            key: key.to_vec(),
            off: false,
        })
    }

    fn copy(&self) -> PathBuf {
        self.folder.path().join("copy")
    }

    fn filler(&self) -> Filler {
        let copy = InCopy::at(self.folder.path());
        Filler {
            desk: Desk::over(Arc::clone(&copy)),
            copy,
        }
    }

    fn left(&self) -> Vec<PathBuf> {
        fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.folder.path().join("waiting"), &mut found);
        found.sort();
        found
    }

    fn run(&self, name: &str, input: &serde_json::Value) {
        common::command(&self.app.handle, name, input, &format!("{name}:{input}"));
    }

    fn command(&self, name: &str, input: &serde_json::Value) {
        self.run(name, input);
        self.is_true(name);
    }

    /// The copy offers exactly what the vault does, with the same secrets.
    fn is_true(&self, after: &str) {
        let filler = self.filler();
        let app = self.app.desk();
        let copied = offered(&filler.desk, &|ask| filler.opened(ask));
        assert_eq!(copied, offered(&app, &|ask| opened(&app, ask)), "{after}");
        assert_eq!(self.say(&KEY), Said::Kept);
    }
}

type Offered = (
    Vec<(String, String, String, bool, String, bool)>,
    Vec<String>,
);

fn offered(desk: &Desk, open: &dyn Fn(&Ask) -> String) -> Offered {
    let ask = fill_at(HERE, &[Box_::Username, Box_::Password, Box_::Code]);
    let logins = desk.logins(&open(&ask)).expect("listed");
    let rows = [(true, &logins.here), (false, &logins.others)];
    let logins = rows
        .into_iter()
        .flat_map(|(here, list)| list.iter().map(move |login| (here, login)))
        .map(|(here, login)| {
            let answer = filled(desk.fill(&open(&ask), &login.item_id, true));
            (
                login.title.clone(),
                login.account.clone(),
                login.address.clone(),
                here,
                answer.password,
                !answer.code.is_empty(),
            )
        })
        .collect();
    let id = open(&Ask::PasskeyUse(passkey_use(SITE, ORIGIN)));
    let passkeys = desk
        .passkeys(&id)
        .expect("listed")
        .into_iter()
        .map(|passkey| passkey.passkey_id)
        .collect();
    (logins, passkeys)
}

#[test]
fn every_change_to_locker_is_in_the_copy_once_it_is_kept() {
    let both = Both::new();
    let app = &both.app;
    both.is_true("an empty Locker");
    let rail = app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    both.is_true("a login");
    let version = || edit_version(&app.vault(), &rail);
    let mut changed = app.sealed(&rail, "password", OTHER);
    changed["changed"] = json!(true);
    both.command(
        "locker.edit_item",
        &json!({
            "item_id": rail, "title": "Harbour Rail and Sea", "expected_rev": version(),
            "fields": [
                changed,
                { "field_key": "username", "value": "alexandra" },
                { "field_key": "url", "value": FERRY },
            ],
        }),
    );
    both.command("entity.trash", &json!({ "id": rail }));
    assert!(offered_nothing(&both));
    both.command("entity.restore", &json!({ "id": rail }));
    both.command(
        "locker.set_passkey",
        &json!({
            "item_id": rail, "passkey_id": item(9), "rp_id": SITE, "credential_id": "AAAA",
            "user_name": "alex", "algorithm": "ES256",
            "private_key": app.sealed_for(&item(9), "not a key").0,
            "key_id": app.sealed_for(&item(9), "not a key").1,
        }),
    );
    both.command(
        "locker.remove_passkey",
        &json!({ "item_id": rail, "passkey_id": item(9) }),
    );
    let coded = item(2);
    app.add(
        &coded,
        "Codes only",
        &[
            json!({ "field_key": "url", "value": HERE }),
            app.sealed(&coded, "otp_seed", CODE_KEY),
        ],
    );
    both.is_true("a login with a code");
    both.command("entity.trash", &json!({ "id": coded }));
    both.command("entity.purge", &json!({ "id": coded }));
    assert_eq!(app.count(testdoor::locker_items), 1);
}

fn offered_nothing(both: &Both) -> bool {
    let filler = both.filler();
    let (logins, passkeys) = offered(&filler.desk, &|ask| filler.opened(ask));
    logins.is_empty() && passkeys.is_empty()
}

thread_local! {
    static WATCHED: RefCell<(PathBuf, Vec<bool>)> = RefCell::default();
}

fn watch_the_copy(stage: Stage) -> std::io::Result<()> {
    if matches!(stage, Stage::BeforeCommit | Stage::Committed) {
        WATCHED.with_borrow_mut(|(copy, seen)| seen.push(copy.exists()));
    }
    Ok(())
}

fn seen_while(both: &Both, run: impl FnOnce()) -> Vec<bool> {
    WATCHED.set((both.copy(), Vec::new()));
    set_hook(Some(watch_the_copy));
    run();
    set_hook(None);
    WATCHED.take().1
}

#[test]
fn a_kill_at_any_point_of_a_change_leaves_no_copy_and_never_an_old_password() {
    let both = Both::new();
    let rail = both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let edit = |password: &str| {
        let mut changed = both.app.sealed(&rail, "password", password);
        changed["changed"] = json!(true);
        let version = edit_version(&both.app.vault(), &rail);
        json!({ "item_id": rail, "expected_rev": version, "fields": [changed] })
    };
    let changed = edit(OTHER);
    let seen = seen_while(&both, || both.run("locker.edit_item", &changed));
    assert_eq!(seen, [false, false], "it goes first and comes back last");
    let trash = json!({ "id": rail });
    for name in ["entity.trash", "entity.restore"] {
        assert_eq!(seen_while(&both, || both.run(name, &trash)), [false, false]);
    }
    let note = json!({ "title": "A note", "body": "words" });
    assert_eq!(
        seen_while(&both, || both.run("note.create", &note)),
        [true, true],
        "a change that is not Locker's leaves the copy alone"
    );

    let refused = edit(NEW);
    set_hook(Some(|stage| match stage {
        Stage::BeforeCommit => Err(std::io::Error::other("the disk is gone")),
        _ => Ok(()),
    }));
    let answer =
        both.app
            .handle
            .command("locker.edit_item", &refused, "refused at the last moment");
    set_hook(None);
    assert!(answer.is_err());
    assert_eq!(both.app.password(&rail), OTHER);
    both.is_true("a change that was rolled back");
}

#[test]
fn a_missing_or_half_written_copy_offers_nothing_and_asks_for_the_app() {
    let both = Both::new();
    both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let whole = std::fs::read(both.copy()).expect("a copy");
    let filler = both.filler();
    assert_eq!(filler.desk.standing(), Standing::Ready);
    for cut in [0, 3, 6, 40, whole.len() - 1] {
        std::fs::write(both.copy(), &whole[..cut]).expect("cut short");
        if filler.desk.standing() == Standing::Ready {
            assert!(matches!(filler.open(&both_boxes()), Err(Refusal::NotReady)));
        } else {
            assert!(filler.desk.start(&both_boxes()).expect("answers").is_none());
        }
    }
    std::fs::remove_file(both.copy()).expect("removed");
    assert_eq!(filler.desk.standing(), Standing::NotReady);
    std::fs::write(both.copy(), &whole).expect("whole again");
    let id = started(&filler.desk, &both_boxes());
    assert!(matches!(filler.desk.open(&id), Err(Refusal::NotReady)));
    filler.copy.take_key(&NEXT_KEY);
    assert!(matches!(filler.desk.open(&id), Err(Refusal::NotReady)));
    filler.copy.take_key(b"short");
    assert!(matches!(filler.desk.open(&id), Err(Refusal::NotReady)));

    std::fs::write(both.copy(), &whole[..40]).expect("cut short");
    assert_eq!(both.say(&KEY), Said::Kept);
    both.is_true("the app came forward");
}

fn both_boxes() -> Ask {
    crate::locker_fill::both(HERE)
}

#[test]
fn a_copy_that_is_true_already_is_not_written_again() {
    use std::os::unix::fs::MetadataExt as _;
    let both = Both::new();
    both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let file = || std::fs::metadata(both.copy()).expect("a copy").ino();
    let kept = file();
    assert_eq!(both.say(&KEY), Said::Kept);
    assert_eq!(file(), kept);
    assert_eq!(both.say(&NEXT_KEY), Said::Kept);
    assert_ne!(file(), kept, "another key seals another copy");
}

#[test]
fn turning_filling_off_deletes_the_copy_its_key_and_what_waits_after_writing_it() {
    let off = |both: &Both, how: &str| match how {
        "the phone" => {
            let said = both.told(wire::LockerFillCopy {
                key: KEY.to_vec(),
                off: true,
            });
            assert_eq!(said, Said::Off);
        }
        _ => both
            .app
            .handle
            .device_core_write(
                "settings.locker-fill",
                Some(r#"{"v":1,"logins":false,"codes":false,"passkeys":false}"#),
            )
            .expect("kept"),
    };
    for how in ["the phone", "the switches"] {
        let both = Both::new();
        both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
        let filler = both.filler();
        let id = filler.opened(&save_at(FERRY, "alexr", OTHER));
        filler.desk.save(&id, &Keep::Decide).expect("left");
        let damaged = both.left()[0].with_file_name("019a1111-1111-7111-8111-111111111111.change");
        std::fs::write(damaged, b"not a change").expect("one that never can be read");
        off(&both, how);
        let left: Vec<_> = std::fs::read_dir(both.folder.path())
            .expect("reads")
            .collect();
        assert!(left.is_empty(), "{how}: {left:?}");
        assert_eq!(both.app.count(testdoor::locker_items), 2, "{how}");
        both.app.login(3, "Later", HERE, "alex", NEW);
        assert!(!both.copy().exists(), "{how}");
        if how == "the switches" {
            assert_eq!(both.say(&KEY), Said::Off);
            both.app
                .handle
                .device_core_write("settings.locker-fill", None)
                .expect("on again");
            assert!(!both.copy().exists());
        }
        assert_eq!(both.say(&[]), Said::NewKey);
        assert_eq!(both.say(&NEXT_KEY), Said::Kept);
        assert!(both.copy().exists());
    }
}

#[test]
fn a_key_the_phone_lost_is_answered_with_a_new_one_and_the_old_copy_is_gone() {
    let both = Both::new();
    both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    assert!(both.copy().exists());
    assert_eq!(both.say(&[]), Said::NewKey);
    assert!(!both.copy().exists());
    assert_eq!(both.say(&[1; 31]), Said::NewKey);
}

#[test]
fn an_open_fill_cannot_outlive_a_vault_switch_or_password_change() {
    for switch in [false, true] {
        let both = Both::new();
        let rail = both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
        let filler = both.filler();
        let id = filler.opened(&both_boxes());
        assert_eq!(filler.desk.logins(&id).expect("one match").here.len(), 1);
        if switch {
            both.app.handle.filling().bring_forward(None);
            assert!(!both.copy().exists());
        } else {
            let mut changed = both.app.sealed(&rail, "password", OTHER);
            changed["changed"] = json!(true);
            both.run(
                "locker.edit_item",
                &json!({
                    "item_id":rail, "expected_rev":edit_version(&both.app.vault(), &rail),
                    "fields":[changed],
                }),
            );
        }
        assert!(
            filler.desk.fill(&id, &rail, false).is_err(),
            "switch={switch}"
        );
        assert!(both.left().is_empty());
        if !switch {
            let id = filler.opened(&both_boxes());
            let fresh = filled(filler.desk.fill(&id, &rail, false));
            assert!(fresh.password == OTHER);
        }
    }
}

#[test]
fn a_delayed_check_or_save_cannot_cross_a_copy_replacement_or_revocation() {
    let both = Both::new();
    let filler = both.filler();
    let desk = &filler.desk;
    let pending = started(desk, &both_boxes());
    filler.copy.take_key(&KEY);
    both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    assert!(desk.open(&pending).is_err());
    assert!(desk.view(&pending).is_none());
    let next = started(desk, &both_boxes());
    assert!(desk.open(&next).is_err());
    filler.copy.take_key(&KEY);
    desk.end(&next);
    let replacement = started(desk, &both_boxes());
    assert!(desk.open(&replacement).is_err());

    let id = filler.opened(&save_at(FERRY, "other", OTHER));
    let off = both.told(wire::LockerFillCopy {
        key: KEY.to_vec(),
        off: true,
    });
    assert_eq!(off, Said::Off);
    assert!(desk.save(&id, &Keep::Decide).is_err());
    assert!(desk.view(&id).is_none());
    assert!(both.left().is_empty());
    assert_eq!(both.app.count(testdoor::locker_items), 1);
}

#[test]
fn a_failed_copy_replacement_cannot_leave_revoked_logins_available() {
    let both = Both::new();
    let item = both.app.login(1, "Rail", HERE, "alex", PASSWORD);
    let filler = both.filler();
    let id = filler.opened(&both_boxes());
    let staging = both.copy().with_extension("half");
    std::fs::create_dir(&staging).expect("block the replacement");
    let settings = |logins| {
        let value = centraid_core::locker_fill::Allowed {
            logins,
            codes: false,
            passkeys: true,
        };
        both.app
            .handle
            .device_core_write("settings.locker-fill", Some(&value.kept()))
            .expect("settings saved");
    };
    settings(true);
    assert!(filler.desk.view(&id).is_some_and(|view| view.opened));
    settings(false);
    assert!(filler.desk.fill(&id, &item, false).is_err());
    assert!(filler.desk.start(&both_boxes()).expect("checked").is_none());
    assert!(both.left().is_empty());
    std::fs::remove_dir(staging).expect("release the replacement");
    both.app.handle.settle_filling();
    assert!(filler.desk.start(&both_boxes()).expect("checked").is_none());
    settings(true);
    let fresh = filler.opened(&both_boxes());
    assert!(filler.desk.fill(&fresh, &item, false).is_ok());
}

#[test]
fn a_copy_that_cannot_be_retired_refuses_the_change_in_permission() {
    let both = Both::new();
    std::fs::remove_file(both.copy()).expect("take down the copy");
    std::fs::create_dir(both.copy()).expect("block removal");
    let answer = both.app.handle.device_core_write(
        "settings.locker-fill",
        Some(r#"{"v":1,"logins":false,"codes":false,"passkeys":true}"#),
    );
    assert!(answer.is_err());
    assert!(both.app.desk().allowed().logins);
}

#[test]
fn a_failed_save_can_retry_only_while_its_own_request_is_live() {
    let both = Both::new();
    let filler = both.filler();
    let desk = &filler.desk;
    let id = filler.opened(&save_at(HERE, "alex", NEW));
    let waiting = both.folder.path().join("waiting");
    std::fs::write(&waiting, b"busy").expect("block saving");
    assert!(desk.save(&id, &Keep::AsNew).is_err());
    assert!(desk.view(&id).is_some_and(|view| view.opened));
    std::fs::remove_file(waiting).expect("free the folder");
    assert!(matches!(desk.save(&id, &Keep::AsNew), Ok(Kept::Saved)));
    assert!(desk.save(&id, &Keep::AsNew).is_err());
    assert_eq!(both.left().len(), 1);
}

#[test]
fn an_import_of_five_thousand_logins_fills_only_the_matching_site() {
    use std::fmt::Write as _;

    let both = Both::new();
    let handle = &both.app.handle;
    let mut csv = String::from("name,url,username,password,note\n");
    for index in 1..5_000 {
        writeln!(
            csv,
            "Entry {index},https://site-{index}.example,user-{index},{OTHER},"
        )
        .expect("row");
    }
    writeln!(csv, "Harbour Rail,{HERE},alex,{PASSWORD},").expect("last");
    let path = both.app.dir.path().join("temporary.csv");
    std::fs::write(&path, csv).expect("sample");
    handle
        .locker_import_read(&path, "logins.csv")
        .expect("read");
    assert!(!path.exists());
    let input = handle.locker_import_sealed().expect("sealed");
    let kept = common::command(handle, "locker.import", &input, "five thousand");
    assert_eq!(kept["created_ids"].as_array().expect("items").len(), 5_000);
    assert_eq!(both.app.count(testdoor::locker_items), 5_000);
    let filler = both.filler();
    let id = filler.opened(&both_boxes());
    let logins = filler.desk.logins(&id).expect("logins");
    assert_eq!((logins.here.len(), logins.others.len()), (1, 4_999));
    let matched = &logins.here[0].item_id;
    let answer = filled(filler.desk.fill(&id, matched, false));
    assert!(answer.password == PASSWORD);
    let desk = both.app.desk();
    let id = opened(&desk, &both_boxes());
    let direct = desk.logins(&id).expect("vault");
    assert_eq!((direct.here.len(), direct.others.len()), (1, 4_999));
    assert!(direct.here[0].item_id == *matched);
    let bytes = std::fs::metadata(both.copy()).expect("copy").len();
    eprintln!("qa-metric locker logins=5000 matches=1 copy_bytes={bytes}");
}

#[test]
fn a_vault_that_is_erased_takes_its_copy_its_key_and_what_waits() {
    let both = Both::new();
    both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let filler = both.filler();
    let id = filler.opened(&save_at(FERRY, "alexr", OTHER));
    filler.desk.save(&id, &Keep::Decide).expect("left");
    let vault = both.app.handle.vault_hex();
    both.app.handle.filling().erased(vault.as_deref());
    assert!(!both.copy().exists() && both.left().is_empty());
    assert_eq!(both.say(&KEY), Said::NewKey, "the key is never used again");
    assert_eq!(both.say(&KEY), Said::NewKey);
    assert!(!both.copy().exists());
    assert_eq!(both.say(&NEXT_KEY), Said::Kept);
}

#[test]
fn a_switch_that_is_off_leaves_its_secrets_out_of_the_copy() {
    let both = Both::new();
    let app = &both.app;
    app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let vault_desk = app.desk();
    made(&vault_desk, passkey_new(SITE, ORIGIN, "alex"));
    let set = |kept: &str| {
        app.handle
            .device_core_write("settings.locker-fill", Some(kept))
            .expect("kept");
        inside(&both)
    };
    let all = inside(&both);
    assert_eq!(cells(&all), (1, 1));
    let passkeys = set(r#"{"v":1,"logins":false,"codes":true,"passkeys":true}"#);
    assert_eq!(cells(&passkeys), (0, 1));
    assert_eq!(passkeys["logins"], json!([]));
    let logins = set(r#"{"v":1,"logins":true,"codes":false,"passkeys":false}"#);
    assert_eq!(cells(&logins), (1, 0));
    let filler = both.filler();
    assert!(
        filler
            .desk
            .start(&Ask::PasskeyNew(passkey_new(SITE, ORIGIN, "alex")))
            .expect("answers")
            .is_none()
    );
}

fn inside(both: &Both) -> serde_json::Value {
    let key = FillKey::of(&KEY).expect("a key");
    let plain = FillFolder::at(both.folder.path())
        .read_copy(&key)
        .expect("a copy");
    serde_json::from_slice(&plain).expect("JSON")
}

fn cells(copied: &serde_json::Value) -> (usize, usize) {
    let logins = copied["logins"].as_array().expect("a list");
    let passwords = logins
        .iter()
        .filter(|login| login["password"].is_string())
        .count();
    let passkeys = copied["passkeys"].as_array().expect("a list").len();
    (passwords, passkeys)
}

#[test]
fn a_phone_that_fills_through_the_copy_fills_no_codes_and_copies_no_code_key() {
    let both = Both::new();
    let app = &both.app;
    let coded = item(2);
    app.add(
        &coded,
        "Harbour Rail",
        &[
            json!({ "field_key": "url", "value": HERE }),
            app.sealed(&coded, "password", PASSWORD),
            app.sealed(&coded, "otp_seed", CODE_KEY),
        ],
    );
    app.add(
        &item(3),
        "Codes only",
        &[app.sealed(&item(3), "otp_seed", CODE_KEY)],
    );
    let copied = inside(&both);
    assert_eq!(cells(&copied), (1, 0));
    assert!(copied["logins"][0].get("code").is_none());
    assert!(!copied.to_string().contains("Codes only"));

    let filler = both.filler();
    for desk in [&filler.desk, &app.desk()] {
        assert!(!desk.fills_codes() && !desk.allowed().codes);
        let only = desk.start(&fill_at(HERE, &[Box_::Code])).expect("answers");
        assert!(only.is_none());
    }
    let id = filler.opened(&fill_at(HERE, &[Box_::Password, Box_::Code]));
    let answer = filled(filler.desk.fill(&id, &coded, false));
    assert_eq!(
        (answer.password.as_str(), answer.code.as_str()),
        (PASSWORD, "")
    );

    app.handle
        .device_core_write(
            "settings.locker-fill",
            Some(r#"{"v":1,"logins":false,"codes":true,"passkeys":false}"#),
        )
        .expect("kept");
    assert!(
        !both.copy().exists(),
        "codes alone are nothing to fill here"
    );
    assert!(Phone::new().desk().fills_codes());
}

#[test]
fn the_copy_says_nothing_without_its_key_and_holds_nothing_filling_does_not_need() {
    let both = Both::new();
    let app = &both.app;
    let rail = item(1);
    app.add(
        &rail,
        "Harbour Rail",
        &[
            json!({ "field_key": "url", "value": HERE }),
            json!({ "field_key": "username", "value": "alex" }),
            app.sealed(&rail, "notes", "PRIVATE-note"),
            app.sealed(&rail, "password", PASSWORD),
        ],
    );
    let card = item(2);
    common::command(
        &app.handle,
        "locker.add_item",
        &json!({
            "item_id": card, "type": "card", "title": "PRIVATE-card",
            "fields": [
                { "field_key": "cardholder", "value": "PRIVATE-holder" },
                app.sealed(&card, "card_number", "4000056655665556"),
                app.sealed(&card, "pin", "8264"),
            ],
        }),
        "a card",
    );
    let mut changed = app.sealed(&rail, "password", OTHER);
    changed["changed"] = json!(true);
    both.run(
        "locker.edit_item",
        &json!({
            "item_id": rail, "expected_rev": edit_version(&app.vault(), &rail), "fields": [changed],
        }),
    );
    let filler = both.filler();
    let id = filler.opened(&save_at(FERRY, "alexr", NEW));
    filler.desk.save(&id, &Keep::Decide).expect("left");

    let sealed = [vec![both.copy()], both.left()].concat();
    assert_eq!(sealed.len(), 2);
    for file in sealed {
        let bytes = std::fs::read(&file).expect("reads");
        for part in [
            "arbour",
            "erry",
            "alex",
            "FILL-SECRET",
            "lk1:",
            "PRIVATE",
            "example",
        ] {
            assert!(
                !common::contains(&bytes, part.as_bytes()),
                "{part} in {}",
                file.display()
            );
        }
    }
    let copied = inside(&both).to_string();
    assert!(copied.contains("Harbour Rail") && copied.contains("alex"));
    for part in [
        "PRIVATE",
        "FILL-SECRET",
        "lk1:",
        "4000056655665556",
        "8264",
        "card",
    ] {
        assert!(!copied.contains(part), "{part} in the copy");
    }
}

#[test]
fn what_the_extension_keeps_changes_no_vault_and_is_written_once_by_the_app() {
    let both = Both::new();
    let app = &both.app;
    let rail = app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let filler = both.filler();
    let desk = &filler.desk;
    let files = || {
        ["vault.db", "vault.db-wal", "vault.state.db"]
            .map(|name| std::fs::read(app.vault().with_file_name(name)).unwrap_or_default())
    };
    let before = (files(), std::fs::read(both.copy()).expect("a copy"));

    let id = filler.opened(&both_boxes());
    assert_eq!(filled(desk.fill(&id, &rail, false)).password, PASSWORD);
    let ferry = save_at(FERRY, "alexr", OTHER);
    let id = filler.opened(&ferry);
    assert_eq!(desk.save(&id, &Keep::Decide).expect("left"), Kept::Saved);
    let id = filler.opened(&ferry);
    assert_eq!(desk.save(&id, &Keep::Decide).expect("known"), Kept::Already);
    let id = filler.opened(&save_at(HERE, "alex", NEW));
    assert!(matches!(desk.save(&id, &Keep::Decide), Ok(Kept::Choose(_))));
    assert_eq!(
        desk.save(&id, &Keep::Over(rail.clone())).expect("left"),
        Kept::Saved
    );
    let id = filler.opened(&both_boxes());
    assert_eq!(filled(desk.fill(&id, &rail, false)).password, NEW);
    let id = filler.opened(&Ask::PasskeyNew(passkey_new(SITE, ORIGIN, "alex")));
    let Made::Ready(first) = desk.make_passkey(&id).expect("made") else {
        panic!("nothing was excluded");
    };
    let use_ask = Ask::PasskeyUse(passkey_use(SITE, ORIGIN));
    let id = filler.opened(&use_ask);
    let held = desk.passkeys(&id).expect("listed");
    assert_eq!(held.len(), 1);
    let signed = desk.sign_in(&id, &held[0].passkey_id).expect("signs");
    assert!(accepts(&first, &signed, SITE));
    assert_eq!(signed.authenticator_data[32], 0x1d);
    assert_eq!(
        (files(), std::fs::read(both.copy()).expect("a copy")),
        before
    );
    assert_eq!(both.left().len(), 7);

    let copies: Vec<_> = both
        .left()
        .into_iter()
        .map(|file| (std::fs::read(&file).expect("reads"), file))
        .collect();
    let state = || {
        (
            app.count(testdoor::locker_items),
            app.count(testdoor::locker_passkeys),
            app.password(&rail),
            edit_version(&app.vault(), &rail),
        )
    };
    assert_eq!(both.say(&KEY), Said::Kept);
    assert!(both.left().is_empty());
    let kept = state();
    assert_eq!((kept.0, kept.1, kept.2.as_str()), (2, 1, NEW));
    assert!(earlier_passwords(app, &rail).contains(&PASSWORD.to_owned()));
    for (bytes, file) in copies {
        std::fs::write(file, bytes).expect("a kill before the file was removed");
    }
    assert_eq!(both.say(&KEY), Said::Kept);
    assert!(both.left().is_empty());
    assert_eq!(state(), kept);
    let id = filler.opened(&use_ask);
    let signed = desk.sign_in(&id, &held[0].passkey_id).expect("signs");
    assert!(accepts(&first, &signed, SITE));
}

#[test]
fn what_was_left_for_an_item_that_changed_or_went_is_a_login_of_its_own() {
    let both = Both::new();
    let app = &both.app;
    let rail = app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let club = app.login(2, "Ferry Club", FERRY, "alexr", PASSWORD);
    let filler = both.filler();
    let id = filler.opened(&save_at(HERE, "alex", NEW));
    let over = Keep::Over(rail.clone());
    filler.desk.save(&id, &over).expect("left");
    let id = filler.opened(&Ask::PasskeyNew(passkey_new(
        "ferry.example",
        FERRY,
        "alexr",
    )));
    filler.desk.make_passkey(&id).expect("left");
    let mut changed = app.sealed(&rail, "password", OTHER);
    changed["changed"] = json!(true);
    both.run(
        "locker.edit_item",
        &json!({
            "item_id": rail, "expected_rev": edit_version(&app.vault(), &rail), "fields": [changed],
        }),
    );
    both.run("entity.trash", &json!({ "id": club }));

    let look = |filler: &Filler| {
        let id = filler.opened(&both_boxes());
        let here = filler.desk.logins(&id).expect("listed").here;
        assert_eq!(here.len(), 2);
        here.iter()
            .map(|login| {
                let id = filler.opened(&both_boxes());
                let answer = filled(filler.desk.fill(&id, &login.item_id, false));
                (login.item_id == rail, answer.password)
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    let expected = [(true, OTHER.to_owned()), (false, NEW.to_owned())].into();
    assert_eq!(look(&filler), expected, "the password changed later stays");
    assert_eq!(both.say(&KEY), Said::Kept);
    assert_eq!(look(&filler), expected);
    assert_eq!(app.count(testdoor::locker_items), 4);
    let id = filler.opened(&Ask::PasskeyUse(passkey_use("ferry.example", FERRY)));
    assert_eq!(filler.desk.passkeys(&id).expect("listed").len(), 1);
}

#[test]
fn a_change_that_cannot_be_read_waits_and_stops_no_other() {
    let both = Both::new();
    let filler = both.filler();
    for address in ["https://one.example", "https://two.example"] {
        let id = filler.opened(&save_at(address, "alex", NEW));
        filler.desk.save(&id, &Keep::Decide).expect("left");
    }
    let waiting = both.left();
    std::fs::write(&waiting[0], b"not a change").expect("damaged");
    assert_eq!(both.say(&KEY), Said::Kept);
    assert_eq!(both.left(), waiting[..1]);
    assert_eq!(both.app.count(testdoor::locker_items), 1);
}

#[test]
fn uses_stop_being_noted_long_before_a_login_could_not_be_kept() {
    let both = Both::new();
    let rail = both.app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let filler = both.filler();
    let used = || {
        let id = filler.opened(&both_boxes());
        filled(filler.desk.fill(&id, &rail, false));
        both.left().len()
    };
    assert_eq!(used(), 1);
    let one = both.left().remove(0);
    for n in 0..98 {
        let another = one.with_file_name(format!("019a1111-1111-7111-8111-{n:012}.change"));
        std::fs::copy(&one, another).expect("another beside it");
    }
    assert_eq!(used(), 100);
    assert_eq!(used(), 100);
    let id = filler.opened(&save_at(FERRY, "alexr", OTHER));
    assert_eq!(
        filler.desk.save(&id, &Keep::Decide).expect("left"),
        Kept::Saved
    );
    assert_eq!(both.left().len(), 101);
}

#[test]
fn a_refused_check_in_the_extension_is_counted_where_lockers_is() {
    let both = Both::new();
    let filler = both.filler();
    let id = started(&filler.desk, &both_boxes());
    assert_eq!(filler.desk.refused(&id).expect("counted"), 1);
    assert_eq!(filler.desk.refused(&id).expect("counted"), 2);
    assert!(both.app.desk().refusals().expect("reads").1.is_none());
    assert_eq!(both.say(&KEY), Said::Kept);
    let (count, at) = both.app.desk().refusals().expect("reads");
    assert_eq!(count, 2);
    assert!(at.is_some());
    assert_eq!(filler.desk.refusals().expect("reads"), (0, None));
}

#[test]
fn a_phone_that_names_no_folder_keeps_no_copy() {
    let app = Phone::new();
    app.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let asked = wire::request::Kind::LockerFill(wire::LockerFillRequest {
        kind: Some(Ask::Copy(wire::LockerFillCopy {
            key: KEY.to_vec(),
            off: false,
        })),
    });
    let wire::response::Kind::LockerFill(answer) = common::ask(&app.handle, asked) else {
        panic!("a fill request is answered as one");
    };
    assert_eq!(answer.copied(), Said::Unspecified);
}

#[test]
fn the_iphone_makes_a_passkey_only_while_the_backup_works_and_always_signs_in() {
    let gateway = common::gateway();
    let both = Both::judged(|status, now_ms| {
        if status.destinations.is_empty() {
            Backup::Off
        } else if status.last_snapshot_ms.is_some() {
            works(now_ms)
        } else {
            Backup::Stopped
        }
    });
    let new = Ask::PasskeyNew(passkey_new(SITE, ORIGIN, "alex"));
    let refused = |standing: Backup| {
        let filler = both.filler();
        let id = filler.opened(&new);
        let Some(About::PasskeyNew { backup, .. }) = filler.desk.view(&id).map(|view| view.about)
        else {
            panic!("the ask is for a new passkey");
        };
        assert_eq!(backup, Some(standing));
        let made = filler.desk.make_passkey(&id).expect("answers");
        assert!(matches!(made, Made::BackUpFirst(why) if why == standing));
        assert!(both.left().is_empty());
    };
    refused(Backup::Off);
    let paired = common::pair(&both.app.handle, &gateway);
    refused(Backup::Stopped);
    common::drain(&both.app.handle, common::at_home());

    let filler = both.filler();
    let id = filler.opened(&new);
    let Made::Ready(made) = filler.desk.make_passkey(&id).expect("made") else {
        panic!("the backup works");
    };
    assert_eq!(made.authenticator_data[32], 0x5d);
    assert_eq!(both.say(&KEY), Said::Kept);

    common::ask(
        &both.app.handle,
        wire::request::Kind::ForgetDestination(wire::ForgetDestinationRequest {
            gateway_id: paired.destination.expect("a gateway").gateway_id,
        }),
    );
    refused(Backup::Off);
    let id = filler.opened(&Ask::PasskeyUse(passkey_use(SITE, ORIGIN)));
    let held = filler.desk.passkeys(&id).expect("listed");
    let signed = filler
        .desk
        .sign_in(&id, &held[0].passkey_id)
        .expect("signs");
    assert!(accepts(&made, &signed, SITE));
    assert_eq!(signed.authenticator_data[32], 0x1d);
}

#[test]
fn a_passkey_made_last_is_offered_before_one_used_earlier() {
    let both = Both::new();
    let desk = both.app.desk();
    made(&desk, passkey_new(SITE, ORIGIN, "alex"));
    let ask = Ask::PasskeyUse(passkey_use(SITE, ORIGIN));
    let id = opened(&desk, &ask);
    let first = desk.passkeys(&id).expect("listed")[0].passkey_id.clone();
    desk.sign_in(&id, &first).expect("signs");
    made(&desk, passkey_new(SITE, ORIGIN, "alex"));
    let copied = both.filler();
    for (desk, id) in [
        (&desk, opened(&desk, &ask)),
        (&copied.desk, copied.opened(&ask)),
    ] {
        let held = desk.passkeys(&id).expect("listed");
        assert_eq!(held.len(), 2);
        assert_eq!(held[1].passkey_id, first);
    }
}
