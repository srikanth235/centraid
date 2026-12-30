//! The iPhone's fill extension (#1301): the same pages over the sealed copy, in a process with no vault.

use super::locker_fill::turned_on;
use super::room_support::*;

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_fill::backup::{Backup, Judge};
use centraid_core::locker_fill::keeper::Keeper;
use centraid_core::rooms::RoomCtx as _;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::fill_host::FillHost;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;
use wire::LockerFillBox as Box_;
use wire::LockerFillCopied as Said;
use wire::locker_fill_answered::Kind as Answered;
use wire::locker_fill_call::Kind as Call;
use wire::locker_fill_request::Kind as Ask;
use wire::shell_effect_result::Outcome;
use wire::shell_fill_answer::Answer as Fill;

const HERE: &str = "https://harbour-rail.example/sign-in";
const PASSWORD: &str = "FILL-SECRET-one-4x9p";
const NEW: &str = "FILL-SECRET-new-3w5t";
const RAIL: &str = "019a1111-1111-7111-8111-000000000001";
const FERRY: &str = "019a1111-1111-7111-8111-000000000003";
const KEY: [u8; 32] = [0x5a; 32];
const EXTENSION: &str = include_str!("../../../../mobile/iosApp/FillExtension/RoomBlockView.swift");

struct Both {
    dir: tempfile::TempDir,
    app: Handle,
}

impl Both {
    fn new() -> Self {
        Self::judged(|_, now_ms| Backup::Works {
            from_ms: now_ms,
            until_ms: i64::MAX,
        })
    }

    fn judged(judge: Judge) -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let mut config = CoreConfig::new(dir.path().join("vault.db"))
            .for_fast_test()
            .with_seed(RecoveryPhrase::parse(WORDS).expect("a phrase").seed(), 0);
        config.filling = Keeper::at(dir.path().join("filling"), judge);
        let app = Core::open(config).expect("the core opens");
        app.with_vault(|vault| Ok(vault.found("Household", "Ada")?))
            .expect("the vault is founded");
        centraid_screens::attach(&app);
        app.locker_unlock().expect("Locker opens");
        for (id, title, address, account) in [
            (RAIL, "Harbour Rail", HERE, "alex@example.com"),
            (FERRY, "Ferry Club", "https://ferry.example", "alexr"),
        ] {
            let (value, key_id) = app
                .locker_seal_field(&field_id_of(id, "password"), PASSWORD)
                .expect("sealed");
            command(
                &app,
                "locker.add_item",
                json!({ "item_id": id, "type": "login", "title": title, "fields": [
                    { "field_key": "url", "value": address },
                    { "field_key": "username", "value": account },
                    { "field_key": "password", "value": value, "key_id": key_id },
                ] }),
                id,
            );
        }
        app.locker_lock().expect("Locker locks");
        let both = Self { dir, app };
        assert_eq!(both.say(), Said::Kept);
        both
    }

    fn say(&self) -> Said {
        let answer = self
            .app
            .call(&wire::Request {
                kind: Some(wire::request::Kind::LockerFill(wire::LockerFillRequest {
                    kind: Some(copy(&KEY)),
                })),
            })
            .expect("the key is heard");
        match answer.kind {
            Some(wire::response::Kind::LockerFill(answer)) => answer.copied(),
            other => panic!("not a fill answer: {other:?}"),
        }
    }

    fn extension(&self) -> Extension {
        Extension {
            host: FillHost::at(self.dir.path().join("filling")),
            shown: wire::RoomShown::default(),
            drawn: Vec::new(),
        }
    }

    fn password(&self, item: &str) -> String {
        self.app.locker_unlock().expect("Locker opens");
        let opened = self
            .app
            .locker_reveal_field(item, &field_id_of(item, "password"))
            .expect("opens")
            .to_string();
        self.app.locker_lock().expect("Locker locks");
        opened
    }
}

fn copy(key: &[u8]) -> Ask {
    Ask::Copy(wire::LockerFillCopy {
        key: key.to_vec(),
        off: false,
    })
}

struct Extension {
    host: FillHost,
    shown: wire::RoomShown,
    /// Every page that was drawn, for the blocks the phone has to know.
    drawn: Vec<wire::Room>,
}

impl Extension {
    fn call(&self, kind: Call) -> Answered {
        self.host
            .call(&wire::LockerFillCall {
                kind: Some(kind),
                hour_12: false,
            })
            .expect("the call is answered")
            .kind
            .expect("an answer has a kind")
    }

    fn fill(&self, ask: Ask) -> String {
        match self.call(Call::Fill(wire::LockerFillRequest { kind: Some(ask) })) {
            Answered::Fill(answer) => answer.room,
            other => panic!("not a fill answer: {other:?}"),
        }
    }

    fn room(&mut self, kind: wire::room_request::Kind) -> wire::RoomResponse {
        let answer = match self.call(Call::Room(wire::RoomRequest { kind: Some(kind) })) {
            Answered::Room(answer) => answer,
            other => panic!("not a room answer: {other:?}"),
        };
        for shown in &answer.shown {
            self.drawn.extend(shown.room.clone());
        }
        if let Some(shown) = answer.shown.last() {
            self.shown = shown.clone();
        }
        answer
    }

    fn open(&mut self, ask: Ask) -> String {
        let key = self.fill(ask);
        self.room(wire::room_request::Kind::Open(wire::RoomOpen {
            key,
            biometry: "face".to_owned(),
            ..Default::default()
        }));
        self.says()
    }

    fn says(&self) -> String {
        text(&self.shown)
    }

    fn send(&mut self, kind: wire::room_event::Kind) -> wire::RoomResponse {
        let instance = self.shown.instance;
        self.room(wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }))
    }

    fn tap(&mut self, selector: &str) -> wire::RoomResponse {
        self.send(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector.to_owned(),
            ..Default::default()
        }))
    }

    /// Tap, know the owner and say the key iOS gave for it, in the order the extension does.
    fn check(&mut self, selector: &str, key: &[u8]) -> Option<Fill> {
        let asked = self.tap(selector);
        let effect = owner_prompt(&asked).expect("the owner is checked");
        assert!(filled(&asked).is_none());
        self.fill(copy(key));
        let answered = self.send(wire::room_event::Kind::EffectResult(
            wire::ShellEffectResult {
                effect_id: effect,
                outcome: Some(Outcome::Owner(passed())),
            },
        ));
        filled(&answered)
    }
}

fn new_passkey() -> Ask {
    Ask::PasskeyNew(wire::LockerPasskeyNewAsk {
        client: client(),
        site: "harbour-rail.example".to_owned(),
        user_handle: b"alex".to_vec(),
        user_name: "alex@example.com".to_owned(),
        algorithms: vec![-7],
        ..Default::default()
    })
}

fn filled(response: &wire::RoomResponse) -> Option<Fill> {
    response
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::FillAnswer(answer)) => answer.answer.clone(),
            _ => None,
        })
}

fn at(address: &str) -> Option<wire::LockerFillPlace> {
    Some(wire::LockerFillPlace {
        address: address.to_owned(),
        ..Default::default()
    })
}

fn fill_at(address: &str) -> Ask {
    Ask::Fill(wire::LockerFillAsk {
        place: at(address),
        boxes: vec![Box_::Username as i32, Box_::Password as i32],
        all: false,
    })
}

fn save(username: &str, password: &str) -> Ask {
    Ask::Save(wire::LockerSaveAsk {
        place: at(HERE),
        username: username.to_owned(),
        password: password.to_owned(),
    })
}

/// What iOS states of a site: the hash, and that the site belongs to the page or app.
fn client() -> Option<wire::LockerPasskeyClient> {
    Some(wire::LockerPasskeyClient {
        client_data_hash: vec![7; 32],
        site_checked: true,
        ..Default::default()
    })
}

fn use_passkey() -> Ask {
    Ask::PasskeyUse(wire::LockerPasskeyUseAsk {
        client: client(),
        site: "harbour-rail.example".to_owned(),
        allow: Vec::new(),
        password_too: true,
    })
}

fn blocks(of: &[wire::RoomBlock], found: &mut Vec<String>) {
    for block in of {
        let Some(kind) = &block.kind else { continue };
        let name = format!("{kind:?}");
        let name = name.split('(').next().expect("a name").to_owned();
        found.push(name[..1].to_lowercase() + &name[1..]);
        if let wire::room_block::Kind::Section(section) = kind {
            blocks(&section.blocks, found);
        }
    }
}

#[test]
fn the_extension_fills_searches_keeps_and_signs_in_from_the_copy_alone() {
    let both = Both::new();
    let mut page = both.extension();

    let wall = page.open(fill_at("harbour-rail.example"));
    assert!(wall.contains("asks-now"), "{wall}");
    assert!(
        !wall.contains("Harbour Rail") && !wall.contains("alex@"),
        "{wall}"
    );
    let Some(Fill::Login(login)) = page.check("wall/unlock", &KEY) else {
        panic!("the one login for this place is filled");
    };
    assert_eq!(
        (login.username.as_str(), login.password.as_str()),
        ("alex@example.com", PASSWORD)
    );
    assert!(!page.says().contains("alex@"), "nothing stays on the page");

    page.open(fill_at("https://nowhere.example"));
    assert!(page.check("wall/unlock", &KEY).is_none());
    assert!(page.says().contains("Ferry Club") && page.says().contains("Harbour Rail"));
    page.tap(&format!("login/{FERRY}"));
    assert!(page.says().contains("“Ferry Club” is for ferry.example."));
    let answered = page.tap("confirm/yes");
    assert!(matches!(filled(&answered), Some(Fill::Login(login)) if login.username == "alexr"));

    let sheet = page.open(save("alex@example.com", NEW));
    assert!(sheet.contains("Save this login in Locker?") && !sheet.contains(NEW));
    assert!(page.check("save/save", &KEY).is_none());
    assert!(
        page.says()
            .contains("Change the password in “Harbour Rail”?")
    );
    assert!(matches!(
        filled(&page.tap("save/change")),
        Some(Fill::Saved(_))
    ));
    page.open(fill_at(HERE));
    assert!(
        matches!(page.check("wall/unlock", &KEY), Some(Fill::Login(login)) if login.password == NEW),
        "what was just kept is what is filled"
    );

    let sheet = page.open(new_passkey());
    assert!(sheet.contains("Create a passkey?"), "{sheet}");
    assert!(
        sheet.contains("Kept in Locker and in your backup."),
        "{sheet}"
    );
    let Some(Fill::PasskeyMade(made)) = page.check("passkey/create", &KEY) else {
        panic!("the passkey is made");
    };
    assert!(!made.attestation_object.is_empty());
    let wall = page.open(use_passkey());
    assert!(!wall.contains("alex@"), "{wall}");
    assert!(page.check("wall/unlock", &KEY).is_none());
    assert!(page.says().contains("Use a password instead"));
    let Some(Fill::PasskeySigned(signed)) = filled(&page.tap("passkey/sign-in")) else {
        panic!("signs in");
    };
    assert_eq!(signed.credential_id, made.credential_id);
    assert_eq!(signed.user_handle, b"alex");

    let kinds: std::collections::BTreeSet<String> = page
        .drawn
        .iter()
        .filter_map(|room| match &room.state {
            Some(wire::room::State::Ready(ready)) => Some(&ready.blocks),
            _ => None,
        })
        .fold(Vec::new(), |mut found, drawn| {
            blocks(drawn, &mut found);
            found
        })
        .into_iter()
        .collect();
    assert!(
        kinds.contains("wall") && kinds.contains("confirm"),
        "{kinds:?}"
    );
    for kind in kinds {
        assert!(
            EXTENSION.contains(&format!("case .{kind}(let")),
            "the extension draws no `{kind}`"
        );
    }

    assert_eq!(both.password(RAIL), PASSWORD, "the extension wrote nothing");
    assert_eq!(both.say(), Said::Kept);
    assert_eq!(both.password(RAIL), NEW, "the app writes what was kept");
}

#[test]
fn without_a_copy_or_its_key_the_page_says_to_open_centraid_and_offers_nothing() {
    let both = Both::new();
    let mut page = both.extension();
    page.open(fill_at(HERE));
    assert!(page.check("wall/unlock", b"").is_none());
    assert!(page.says().contains("Open Centraid"), "{}", page.says());
    assert!(!page.says().contains("Harbour Rail"));

    std::fs::remove_file(both.dir.path().join("filling").join("copy")).expect("the copy goes");
    let said = page.open(fill_at(HERE));
    assert!(said.contains("Open Centraid"), "{said}");
}

#[test]
fn leaving_ends_the_page_and_a_late_check_fills_nothing() {
    let both = Both::new();
    let mut page = both.extension();
    page.open(fill_at(HERE));
    let asked = page.tap("wall/unlock");
    let effect = owner_prompt(&asked).expect("the owner is checked");
    let left = page.room(wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
        phase: wire::room_lifecycle::Phase::Background as i32,
        ..Default::default()
    }));
    assert!(cancels_owner_prompt(&left, effect));
    page.fill(copy(&KEY));
    let late = page.send(wire::room_event::Kind::EffectResult(
        wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(Outcome::Owner(passed())),
        },
    ));
    assert!(late.effects.is_empty() && late.shown.is_empty());
}

#[test]
fn without_a_working_backup_the_page_makes_no_passkey_and_says_what_to_do_first() {
    let unpaired: (Judge, _) = (
        centraid_screens::backup::line::holds,
        "Turn on backup first",
    );
    let stopped: (Judge, _) = (|_, _| Backup::Stopped, "Backup needs a look first");
    for (judge, title) in [unpaired, stopped] {
        let both = Both::judged(judge);
        let mut page = both.extension();
        let said = page.open(new_passkey());
        assert!(said.contains(title), "{said}");
        assert!(
            said.contains("losing this phone would lose this passkey"),
            "{said}"
        );
        assert!(said.contains("Open Centraid, then Backup."), "{said}");
        assert!(!said.contains("Create passkey"), "{said}");
        assert!(EXTENSION.contains("case .empty(let"));
        let closed = page.tap("passkey/not-now");
        assert!(matches!(filled(&closed), Some(Fill::Ended(ended)) if !ended.already_here));
        page.open(fill_at(HERE));
        assert!(
            matches!(page.check("wall/unlock", &KEY), Some(Fill::Login(login)) if login.password == PASSWORD)
        );
    }
}

#[test]
fn the_page_that_turns_filling_on_has_no_switch_for_codes_where_the_phone_fills_none() {
    let both = Both::new();
    let opened = room_call(
        &both.app,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "settings/locker-fill".to_owned(),
            tab: "home".to_owned(),
            platform: "ios".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let page = turned_on(&both.app, &opened, wire::FollowGrant::Granted);
    assert!(page.contains("Usernames and passwords") && page.contains("Passkeys"));
    assert!(!page.contains("One-time codes") && !page.contains("field/codes"));
    assert!(page.contains("Open the login in Locker and copy its code."));

    let instance = opened.shown[0].instance;
    change_flag(&both.app, instance, "field/logins", false);
    assert!(both.dir.path().join("filling/copy").exists());
    change_flag(&both.app, instance, "field/passkeys", false);
    assert!(!both.dir.path().join("filling/copy").exists());
}
