//! The pages over another app (#1301), driven through the core as a phone drives them.

use super::room_support::*;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::commands::locker::field_id_of;
use centraid_vault::{rusqlite, testdoor};
use serde_json::json;
use wire::LockerFillBox as Box_;
use wire::locker_fill_request::Kind as Ask;
use wire::shell_fill_answer::Answer as Fill;

const HERE: &str = "https://harbour-rail.example/sign-in";
const PASSWORD: &str = "FILL-SECRET-one-4x9p";
const NEW: &str = "FILL-SECRET-new-3w5t";
const RAIL: &str = "019a1111-1111-7111-8111-000000000001";
const WORK: &str = "019a1111-1111-7111-8111-000000000002";
const FERRY: &str = "019a1111-1111-7111-8111-000000000003";

struct Phone {
    _dir: tempfile::TempDir,
    handle: Handle,
}

impl Phone {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let handle = phone(dir.path(), "fill");
        Self { _dir: dir, handle }
    }

    fn with_logins() -> Self {
        let phone = Self::new();
        phone.handle.locker_unlock().expect("opens");
        for (id, title, address, account) in [
            (RAIL, "Harbour Rail", HERE, "alex@example.com"),
            (FERRY, "Ferry Club", "https://ferry.example", "alexr"),
        ] {
            phone.login(id, title, address, account);
        }
        phone.handle.locker_lock().expect("locks");
        phone
    }

    fn login(&self, id: &str, title: &str, address: &str, account: &str) {
        let (value, key_id) = self
            .handle
            .locker_seal_field(&field_id_of(id, "password"), PASSWORD)
            .expect("sealed");
        command(
            &self.handle,
            "locker.add_item",
            json!({ "item_id": id, "type": "login", "title": title, "fields": [
                { "field_key": "url", "value": address },
                { "field_key": "username", "value": account },
                { "field_key": "password", "value": value, "key_id": key_id },
            ] }),
            id,
        );
    }

    fn ask(&self, kind: Ask) -> wire::LockerFillResponse {
        let answer = self
            .handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::LockerFill(wire::LockerFillRequest {
                    kind: Some(kind),
                })),
            })
            .expect("answers");
        match answer.kind {
            Some(wire::response::Kind::LockerFill(answer)) => answer,
            other => panic!("not a fill answer: {other:?}"),
        }
    }

    fn page(&self, kind: Ask) -> Page<'_> {
        let room = self.ask(kind).room;
        assert!(room.starts_with("fill/"));
        let shown = first(room_call(
            &self.handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: room.clone(),
                tab: "fill".to_owned(),
                root: true,
                ..Default::default()
            }),
        ));
        assert!(shown.room.as_ref().expect("a room").secure);
        Page {
            phone: self,
            room,
            shown,
        }
    }

    fn count(&self, of: fn(&rusqlite::Connection) -> i64) -> i64 {
        self.handle
            .with_vault(|vault| Ok(vault.read(|connection| Ok(of(connection)))?))
            .expect("counts")
    }
}

/// The phone's own core: it holds no vault and sends what is about one to the vault in front.
struct InFront(Handle);

impl centraid_core::vaults::Vaults for InFront {
    fn foreground_id(&self) -> Option<String> {
        Some("fill".to_owned())
    }

    fn foreground_core(&self) -> Option<Handle> {
        Some(self.0.clone())
    }

    fn held(&self) -> Vec<centraid_core::vaults::HeldVault> {
        Vec::new()
    }

    fn core_of(&self, _: &str) -> Option<Handle> {
        None
    }

    fn awake(&self) -> Vec<Handle> {
        vec![self.0.clone()]
    }

    fn holdings(&self) -> wire::Holdings {
        wire::Holdings::default()
    }

    fn bring_to_front(&self, _: &str) -> bool {
        false
    }

    fn freeze(&self, _: &str, _: &str, _: u64) {}

    fn close_all(&self) {}
}

#[test]
fn the_phones_own_core_fills_from_the_vault_in_front() {
    let mut phone = Phone::with_logins();
    let shelf = tempfile::tempdir().expect("a directory");
    let front = centraid_core::Core::open(centraid_core::CoreConfig::fronting(
        centraid_core::ShelfConfig::new(shelf.path().join("shelf")),
    ))
    .expect("the phone's core opens");
    front.attach_vaults(std::sync::Arc::new(InFront(phone.handle.clone())));
    centraid_screens::attach(&front);
    phone.handle = front;
    let offered = phone.ask(Ask::Offered(wire::LockerFillOffered {
        place: at(HERE),
        boxes: vec![Box_::Password as i32],
        passkey: false,
    }));
    assert_eq!(offered.suggestion.expect("a suggestion").title, "Locker");
    let page = phone.page(fill_at(HERE, false));
    assert!(page.room.starts_with("fill/"));
}

struct Page<'a> {
    phone: &'a Phone,
    room: String,
    shown: wire::RoomShown,
}

impl Page<'_> {
    fn says(&self) -> String {
        text(&self.shown)
    }

    fn hears(&mut self, response: wire::RoomResponse) -> Option<Fill> {
        let answer = response
            .effects
            .iter()
            .find_map(|effect| match &effect.kind {
                Some(wire::shell_effect::Kind::FillAnswer(answer)) => answer.answer.clone(),
                _ => None,
            });
        if let Some(shown) = response.shown.into_iter().find(|shown| shown.tab == "fill") {
            self.shown = shown;
        }
        answer
    }

    fn tap(&mut self, selector: &str) -> Option<Fill> {
        let response = tap(&self.phone.handle, self.shown.instance, selector);
        self.hears(response)
    }

    fn check(&mut self, selector: &str, owner: wire::ShellOwner) -> Option<Fill> {
        let response = tap(&self.phone.handle, self.shown.instance, selector);
        let effect = owner_prompt(&response).expect("the owner is checked");
        self.hears(response);
        let response = owner_answer(&self.phone.handle, self.shown.instance, effect, owner);
        self.hears(response)
    }

    fn search(&mut self, words: &str) {
        if !self.says().contains("search/close") {
            self.tap("search");
        }
        let search = self
            .shown
            .room
            .as_ref()
            .and_then(|room| room.search.clone())
            .expect("the list is searched");
        let response = change_text_seq(
            &self.phone.handle,
            self.shown.instance,
            &search.selector_id,
            search.accepted_seq + 1,
            words,
        );
        self.hears(response);
    }
}

fn at(address: &str) -> Option<wire::LockerFillPlace> {
    Some(wire::LockerFillPlace {
        address: address.to_owned(),
        ..Default::default()
    })
}

fn fill_at(address: &str, all: bool) -> Ask {
    Ask::Fill(wire::LockerFillAsk {
        place: at(address),
        boxes: vec![Box_::Username as i32, Box_::Password as i32],
        all,
    })
}

fn save_at(address: &str, username: &str, password: &str) -> Ask {
    Ask::Save(wire::LockerSaveAsk {
        place: at(address),
        username: username.to_owned(),
        password: password.to_owned(),
    })
}

fn client() -> Option<wire::LockerPasskeyClient> {
    Some(wire::LockerPasskeyClient {
        challenge: b"a challenge".to_vec(),
        origin: "https://harbour-rail.example".to_owned(),
        ..Default::default()
    })
}

fn new_passkey(account: &str) -> Ask {
    Ask::PasskeyNew(wire::LockerPasskeyNewAsk {
        client: client(),
        site: "harbour-rail.example".to_owned(),
        site_name: "Harbour Rail".to_owned(),
        user_handle: account.as_bytes().to_vec(),
        user_name: account.to_owned(),
        display_name: account.to_owned(),
        algorithms: vec![-7],
        exclude: Vec::new(),
    })
}

fn use_passkey(password_too: bool) -> Ask {
    Ask::PasskeyUse(wire::LockerPasskeyUseAsk {
        client: client(),
        site: "harbour-rail.example".to_owned(),
        allow: Vec::new(),
        password_too,
    })
}

const NAMES: [&str; 5] = [
    "Harbour Rail",
    "alex@example.com",
    "Ferry Club",
    "alexr",
    PASSWORD,
];

#[test]
fn the_keyboard_and_the_wall_name_no_item() {
    let phone = Phone::with_logins();
    let offered = Ask::Offered(wire::LockerFillOffered {
        place: at(HERE),
        boxes: vec![Box_::Password as i32],
        passkey: false,
    });
    let suggestion = phone
        .ask(offered.clone())
        .suggestion
        .expect("something is offered");
    assert_eq!(suggestion.title, "Locker");
    assert_eq!(suggestion.subtitle, "harbour-rail.example");
    assert_eq!(suggestion.all_label, "All logins in Locker");
    assert!(
        phone
            .ask(Ask::Offered(wire::LockerFillOffered {
                place: at(HERE),
                ..Default::default()
            }))
            .suggestion
            .is_none()
    );
    let passkey = Ask::Offered(wire::LockerFillOffered {
        place: at(HERE),
        passkey: true,
        ..Default::default()
    });
    assert_eq!(phone.ask(passkey.clone()).suggestion, Some(suggestion));
    let no_site = Ask::Offered(wire::LockerFillOffered {
        place: at("localhost"),
        passkey: true,
        ..Default::default()
    });
    assert!(phone.ask(no_site).suggestion.is_none());

    let mut page = phone.page(fill_at(HERE, false));
    let wall = page.says();
    assert!(wall.contains("asks-now"), "{wall}");
    for name in NAMES {
        assert!(!wall.contains(name), "{wall}");
    }
    assert!(page.check("wall/unlock", cancelled()).is_none());
    let wall = page.says();
    assert!(!wall.contains("asks-now"), "{wall}");
    assert!(!wall.contains("failed unlock"), "{wall}");
    assert!(page.check("wall/unlock", refused()).is_none());
    assert!(page.says().contains("1 failed unlocks"), "{}", page.says());
    for name in NAMES {
        assert!(!page.says().contains(name));
    }

    phone
        .handle
        .device_core_write(
            "settings.locker-fill",
            Some(r#"{"v":1,"logins":false,"codes":false,"passkeys":true}"#),
        )
        .expect("kept");
    assert!(phone.ask(offered).suggestion.is_none());
    assert!(phone.ask(passkey).suggestion.is_some());
    assert!(phone.ask(fill_at(HERE, false)).room.is_empty());
}

#[test]
fn the_only_login_for_the_page_is_filled_after_the_check_and_the_page_ends() {
    let phone = Phone::with_logins();
    let mut page = phone.page(fill_at(HERE, false));
    let Some(Fill::Login(login)) = page.check("wall/unlock", passed()) else {
        panic!("the login is filled");
    };
    assert_eq!(login.username, "alex@example.com");
    assert_eq!(login.password, PASSWORD);
    assert!(!phone.handle.locker_unlocked());
    for name in NAMES {
        assert!(!page.says().contains(name));
    }
    let mut late = phone.page(fill_at(HERE, false));
    let response = tap(&phone.handle, late.shown.instance, "wall/unlock");
    let effect = owner_prompt(&response).expect("the owner is checked each time");
    late.hears(response);
    assert_eq!(
        phone.ask(Ask::End(wire::LockerFillEnd {
            room: late.room.clone(),
        })),
        wire::LockerFillResponse::default()
    );
    let after = owner_answer(&phone.handle, late.shown.instance, effect, passed());
    assert!(late.hears(after).is_none());
}

#[test]
fn choosing_a_login_for_another_address_names_both_first() {
    let phone = Phone::with_logins();
    phone.handle.locker_unlock().expect("opens");
    phone.login(
        WORK,
        "Harbour Rail, work",
        "https://www.harbour-rail.example",
        "alex@brightwater.example",
    );
    let mut page = phone.page(fill_at(HERE, false));
    assert!(
        page.says().contains("wall"),
        "an open Locker does not open this"
    );
    assert!(page.check("wall/unlock", passed()).is_none());
    let list = page.says();
    for words in [
        "Choose a login",
        "For harbour-rail.example",
        "alex@example.com",
        "Harbour Rail, work",
        "Other logins",
        "Ferry Club",
        "A login for another address asks before it is filled.",
    ] {
        assert!(list.contains(words), "{words} in {list}");
    }
    assert!(!list.contains(PASSWORD));

    page.search("ferr");
    assert!(page.says().contains("Ferry Club") && !page.says().contains("alex@example.com"));
    page.search("nothing like it");
    assert!(!page.says().contains("Ferry Club"));
    page.search("");
    assert!(page.tap(&format!("login/{FERRY}")).is_none());
    let asked = page.says();
    assert!(
        asked.contains("“Ferry Club” is for ferry.example."),
        "{asked}"
    );
    assert!(
        asked.contains("You are filling harbour-rail.example."),
        "{asked}"
    );
    assert!(page.tap("confirm/no").is_none());
    assert!(page.tap(&format!("login/{FERRY}")).is_none());
    let Some(Fill::Login(login)) = page.tap("confirm/yes") else {
        panic!("the login is filled once the member agreed");
    };
    assert_eq!(
        (login.username.as_str(), login.password.as_str()),
        ("alexr", PASSWORD)
    );

    let mut page = phone.page(fill_at(HERE, true));
    assert!(page.check("wall/unlock", passed()).is_none());
    let Some(Fill::Ended(ended)) = page.tap(&selector(&page.says(), "Cancel")) else {
        panic!("closing says so");
    };
    assert!(!ended.already_here);
}

fn selector(drawn: &str, label: &str) -> String {
    let line = drawn
        .lines()
        .find(|line| line.contains(&format!("\"{label}\"")))
        .unwrap_or_else(|| panic!("{label} is drawn: {drawn}"));
    let at = line.find('#').expect("a selector") + 1;
    line[at..]
        .split_whitespace()
        .next()
        .expect("a selector")
        .to_owned()
}

#[test]
fn a_long_list_is_drawn_in_part_and_searched_whole() {
    let phone = Phone::new();
    phone.handle.locker_unlock().expect("opens");
    for n in 0..130_u32 {
        phone.login(
            &format!("019a1111-1111-7111-8111-0000000{:05x}", n + 16),
            &format!("Club {n:03}"),
            &format!("https://club{n}.example"),
            "alex",
        );
    }
    let mut page = phone.page(fill_at(HERE, false));
    page.check("wall/unlock", passed());
    let list = page.says();
    assert!(list.contains("Club 099") && !list.contains("Club 100"));
    assert!(list.contains("Search to see the rest."));
    page.search("club 129");
    assert!(page.says().contains("Club 129"));
}

#[test]
fn a_login_is_saved_after_the_check_and_a_changed_one_asks() {
    let phone = Phone::with_logins();
    let mut page = phone.page(save_at("https://library.example/card", "2204 118", NEW));
    let sheet = page.says();
    for words in [
        "Save this login in Locker?",
        "Library",
        "library.example",
        "2204 118",
    ] {
        assert!(sheet.contains(words), "{words} in {sheet}");
    }
    assert!(!sheet.contains(NEW));
    page.tap("save/password/reveal");
    assert!(page.says().contains(NEW));
    page.tap("save/password/reveal");
    assert!(!page.says().contains(NEW));
    let items = phone.count(testdoor::locker_items);
    assert!(page.check("save/save", refused()).is_none());
    assert_eq!(phone.count(testdoor::locker_items), items);
    assert!(matches!(
        page.check("save/save", passed()),
        Some(Fill::Saved(_))
    ));
    assert_eq!(phone.count(testdoor::locker_items), items + 1);

    let mut page = phone.page(save_at(HERE, "alex@example.com", NEW));
    assert!(page.check("save/save", passed()).is_none());
    let asked = page.says();
    assert!(
        asked.contains("Change the password in “Harbour Rail”?"),
        "{asked}"
    );
    assert!(asked.contains("Save as a new login"));
    assert!(!asked.contains(NEW) && !asked.contains(PASSWORD));
    assert!(matches!(page.tap("save/change"), Some(Fill::Saved(_))));
    assert_eq!(phone.count(testdoor::locker_items), items + 1);
    phone.handle.locker_unlock().expect("opens");
    assert_eq!(
        *phone
            .handle
            .locker_reveal_field(RAIL, &field_id_of(RAIL, "password"))
            .expect("opens"),
        NEW
    );

    let mut page = phone.page(save_at(HERE, "alex@example.com", "FILL-SECRET-third"));
    page.check("save/save", passed());
    assert!(matches!(page.tap("save/not-now"), Some(Fill::Ended(_))));
    let mut page = phone.page(save_at(HERE, "alex@example.com", "FILL-SECRET-third"));
    page.check("save/save", passed());
    assert!(matches!(page.tap("save/new"), Some(Fill::Saved(_))));
    assert_eq!(phone.count(testdoor::locker_items), items + 2);
}

#[test]
fn a_passkey_is_created_and_chosen_by_account() {
    let phone = Phone::with_logins();
    let mut page = phone.page(new_passkey("alex@example.com"));
    let sheet = page.says();
    for words in [
        "Create a passkey?",
        "Next time you sign in to Harbour Rail with your face or finger, and no password.",
        "harbour-rail.example",
        "alex@example.com",
        "Kept in Locker.",
    ] {
        assert!(sheet.contains(words), "{words} in {sheet}");
    }
    assert!(!sheet.contains("backup"), "nothing backs this phone up");
    assert!(page.check("passkey/create", cancelled()).is_none());
    assert_eq!(phone.count(testdoor::locker_passkeys), 0);
    let Some(Fill::PasskeyMade(first)) = page.check("passkey/create", passed()) else {
        panic!("the passkey is made");
    };
    let mut page = phone.page(new_passkey("alex@brightwater.example"));
    assert!(matches!(
        page.check("passkey/create", passed()),
        Some(Fill::PasskeyMade(_))
    ));
    let mut again = new_passkey("alex@example.com");
    if let Ask::PasskeyNew(ask) = &mut again {
        ask.exclude = vec![first.credential_id.clone()];
    }
    let mut page = phone.page(again);
    assert!(matches!(
        page.check("passkey/create", passed()),
        Some(Fill::Ended(wire::ShellFillEnded { already_here: true }))
    ));

    let mut page = phone.page(use_passkey(true));
    assert!(!page.says().contains("alex@"));
    assert!(page.check("wall/unlock", passed()).is_none());
    let sheet = page.says();
    for words in [
        "Sign in to Harbour Rail?",
        "alex@example.com",
        "alex@brightwater.example",
        "Passkey, never used",
        "Use a password instead",
    ] {
        assert!(sheet.contains(words), "{words} in {sheet}");
    }
    let mine = sheet
        .lines()
        .find(|line| line.contains("\"alex@example.com\""))
        .map(|line| selector(line, "alex@example.com"))
        .expect("the row");
    page.tap(&mine);
    let Some(Fill::PasskeySigned(signed)) = page.tap("passkey/sign-in") else {
        panic!("signs in");
    };
    assert_eq!(signed.credential_id, first.credential_id);
    assert_eq!(signed.user_handle, b"alex@example.com");

    let mut page = phone.page(use_passkey(true));
    page.check("wall/unlock", passed());
    assert!(page.says().contains("Passkey, last used"));
    assert!(page.tap("passkey/password").is_none());
    assert!(page.says().contains("Choose a login"));
    assert!(matches!(
        page.tap(&format!("login/{RAIL}")),
        Some(Fill::Login(_))
    ));
}

#[test]
fn a_site_with_no_passkey_here_says_so() {
    let phone = Phone::with_logins();
    let mut page = phone.page(use_passkey(false));
    page.check("wall/unlock", passed());
    let sheet = page.says();
    assert!(sheet.contains("Locker has no passkey for harbour-rail.example."));
    assert!(!sheet.contains("Use a password instead"));
}

#[test]
fn leaving_the_app_ends_the_page_and_cancels_its_check() {
    let phone = Phone::with_logins();
    let home = open(&phone.handle, "home", true);
    let mut page = phone.page(fill_at(HERE, true));
    let response = tap(&phone.handle, page.shown.instance, "wall/unlock");
    let effect = owner_prompt(&response).expect("the owner is checked");
    page.hears(response);
    let left = background(&phone.handle);
    assert!(cancels_owner_prompt(&left, effect));
    let late = owner_answer(&phone.handle, page.shown.instance, effect, passed());
    assert!(late.shown.is_empty() && late.effects.is_empty());
    let back = foreground(&phone.handle);
    assert!(back.shown.iter().all(|shown| shown.tab != "fill"));
    assert!(back.shown.iter().any(|shown| shown.tab == home.tab));

    let mut page = phone.page(fill_at(HERE, true));
    page.check("wall/unlock", passed());
    assert!(page.says().contains("Ferry Club"));
    let next = phone.page(fill_at(HERE, true));
    assert!(!next.says().contains("Ferry Club"));
    let stale = tap(&phone.handle, page.shown.instance, &format!("login/{RAIL}"));
    assert!(stale.effects.is_empty());
}

#[test]
fn late_owner_replies_cannot_fill_the_next_request() {
    let phone = Phone::with_logins();
    let prompt = |page: &Page<'_>| {
        let asked = tap(&phone.handle, page.shown.instance, "wall/unlock");
        owner_prompt(&asked).expect("check")
    };
    for _ in 0..50 {
        let first = phone.page(fill_at(HERE, false));
        let previous = prompt(&first);
        let mut second = phone.page(fill_at("https://ferry.example", false));
        let current = prompt(&second);
        for _ in 0..2 {
            let late = owner_answer(&phone.handle, first.shown.instance, previous, passed());
            assert!(second.hears(late).is_none());
            assert!(!second.says().contains("Ferry Club"));
        }
        let accepted = owner_answer(&phone.handle, second.shown.instance, current, passed());
        let Some(Fill::Login(login)) = second.hears(accepted) else {
            panic!("the current check fills once");
        };
        assert!(login.username == "alexr");
        let duplicate = owner_answer(&phone.handle, second.shown.instance, current, passed());
        assert!(second.hears(duplicate).is_none());
        assert!(!phone.handle.locker_unlocked());
    }
    assert_eq!(phone.count(testdoor::locker_items), 2);
}

#[test]
fn a_page_left_alone_closes_when_an_open_locker_would() {
    let dir = tempfile::tempdir().expect("a directory");
    let clock = std::sync::Arc::new(centraid_vault::clock::FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "fill-idle", clock.clone());
    let phone = Phone { _dir: dir, handle };
    phone.handle.locker_unlock().expect("opens");
    phone.login(FERRY, "Ferry Club", "https://ferry.example", "alexr");
    phone.handle.locker_lock().expect("locks");
    let mut page = phone.page(fill_at(HERE, true));
    let response = tap(&phone.handle, page.shown.instance, "wall/unlock");
    let effect = owner_prompt(&response).expect("the owner is checked");
    let response = owner_answer(&phone.handle, page.shown.instance, effect, passed());
    assert_eq!(response.locks_in_ms, 300_000);
    page.hears(response);
    assert!(page.says().contains("Ferry Club"));
    for _ in 0..2 {
        clock.advance_ms(299_999);
        let still = lifecycle(&phone.handle, wire::room_lifecycle::Phase::Idle);
        assert!(still.shown.is_empty());
        assert_eq!(still.locks_in_ms, 1);
        page.search("ferry");
    }
    clock.advance_ms(300_000);
    let closed = lifecycle(&phone.handle, wire::room_lifecycle::Phase::Idle);
    page.hears(closed);
    assert!(
        page.says().contains("This page has closed."),
        "{}",
        page.says()
    );
    assert!(!page.says().contains("Ferry Club"));
}

pub(super) fn turned_on(
    handle: &Handle,
    response: &wire::RoomResponse,
    grant: wire::FollowGrant,
) -> String {
    let asked = response
        .effects
        .iter()
        .find(|effect| {
            matches!(
                &effect.kind,
                Some(wire::shell_effect::Kind::PermissionStatus(asked)) if asked.kind == "autofill"
            )
        })
        .expect("the phone is asked whether it fills from here");
    let answered = effect_answer(
        handle,
        response.shown[0].instance,
        asked.effect_id,
        wire::shell_effect_result::Outcome::Grant(wire::ShellGrant {
            grant: grant as i32,
        }),
    );
    text(&first(answered))
}

#[test]
fn the_page_that_turns_filling_on_says_how_and_when_it_is_and_keeps_its_switches() {
    use wire::FollowGrant as G;
    let phone = Phone::with_logins();
    let opened = |platform: &str| {
        room_call(
            &phone.handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: "settings/locker-fill".to_owned(),
                tab: "home".to_owned(),
                platform: platform.to_owned(),
                root: true,
                ..Default::default()
            }),
        )
    };
    let iphone = opened("ios");
    let page = turned_on(&phone.handle, &iphone, G::Refused);
    for words in [
        "Fill in other apps",
        "General, then AutoFill & Passwords",
        "2. Turn on Centraid",
        "Under “AutoFill from”",
        "This page says when it is on",
        "Usernames and passwords",
        "Passkeys",
    ] {
        assert!(page.contains(words), "{words} in {page}");
    }
    for key in ["open", "step/open"] {
        let settings = tap(&phone.handle, iphone.shown[0].instance, key);
        assert!(settings.effects.iter().any(|effect| matches!(
            &effect.kind,
            Some(wire::shell_effect::Kind::OpenSettings(open)) if open.system == "autofill"
        )));
    }
    let back = foreground(&phone.handle);
    let page = turned_on(&phone.handle, &back, G::Granted);
    assert!(page.contains("Fill from Locker") && !page.contains("Come back here"));
    assert!(!page.contains("Chrome"));
    assert!(page.contains("Passkeys"));

    let android = opened("android");
    let page = turned_on(&phone.handle, &android, G::Refused);
    assert!(page.contains("2. Choose Centraid") && !page.contains("AutoFill"));
    assert!(page.contains("Chrome has a switch of its own"));
    let page = turned_on(&phone.handle, &foreground(&phone.handle), G::Limited);
    assert!(page.contains("One-time codes") && !page.contains("Passkeys"));
    let page = turned_on(&phone.handle, &foreground(&phone.handle), G::Unavailable);
    assert!(page.contains("This phone can’t fill from Locker."));
    assert!(!page.contains("One-time codes"));

    let instance = opened("ios").shown[0].instance;
    assert!(!phone.ask(fill_at(HERE, false)).room.is_empty());
    change_flag(&phone.handle, instance, "field/logins", false);
    change_flag(&phone.handle, instance, "field/passkeys", false);
    assert!(phone.ask(fill_at(HERE, false)).room.is_empty());
    assert!(phone.ask(use_passkey(false)).room.is_empty());
    let instance = opened("ios").shown[0].instance;
    change_flag(&phone.handle, instance, "field/logins", true);
    assert!(!phone.ask(fill_at(HERE, false)).room.is_empty());
    assert!(phone.ask(use_passkey(false)).room.is_empty());
}

#[test]
fn settings_leads_to_filling_and_hears_the_answer_the_phone_gives_for_settings() {
    let phone = Phone::new();
    let settings = open(&phone.handle, "settings", true);
    let mut tapped = tap(&phone.handle, settings.instance, "row/locker-fill");
    assert_eq!(key_of(&tapped.shown[0]), "settings/locker-fill");
    tapped.shown[0].instance = settings.instance;
    let page = turned_on(&phone.handle, &tapped, wire::FollowGrant::Granted);
    assert!(page.contains("Fill from Locker"), "{page}");
}

#[test]
fn an_app_with_the_name_of_a_kept_one_is_asked_about_and_told_apart() {
    let phone = Phone::new();
    phone.handle.locker_unlock().expect("opens");
    phone.login(
        RAIL,
        "Harbour Rail",
        "androidapp://com.harbour.rail",
        "alex",
    );
    let mut page = phone.page(Ask::Fill(wire::LockerFillAsk {
        place: Some(wire::LockerFillPlace {
            address: HERE.to_owned(),
            app: "com.harbour.rail".to_owned(),
            app_name: "Harbour Rail".to_owned(),
            signers: vec![vec![7; 32]],
        }),
        boxes: vec![Box_::Password as i32],
        all: false,
    }));
    assert!(page.check("wall/unlock", passed()).is_none());
    assert!(
        !page.says().contains("harbour-rail.example"),
        "{}",
        page.says()
    );
    assert!(page.tap(&format!("login/{RAIL}")).is_none());
    let asked = page.says();
    assert!(
        asked.contains("is for an app called com.harbour.rail too, but Locker can’t tell that this is the same app."),
        "{asked}"
    );
}

#[test]
fn the_phone_is_given_the_browsers_it_may_believe() {
    let phone = Phone::new();
    let answer = phone.ask(Ask::Browsers(wire::LockerFillBrowsers {}));
    assert!(answer.browsers.contains("com.android.chrome"));
    assert!(answer.room.is_empty() && answer.suggestion.is_none());
}
