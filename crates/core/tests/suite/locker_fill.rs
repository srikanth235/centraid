//! Filling in other apps (#1301): what the desk gives, what it asks first, what it keeps, and what it
//! never does before the owner check. Every passkey answer is read and verified by another library.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::config::StorageKey;
use centraid_core::locker_fill::{Allowed, Desk, Filled, Keep, Kept, Login, Made, Refusal};
use centraid_core::rooms::RoomCtx as _;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::clock::{FixedClock, SeededIds};
use centraid_vault::commands::locker::field_id_of;
use centraid_vault::testdoor;
use ring::digest::{SHA256, digest};
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use serde_json::json;
use wire::LockerFillBox as Box_;
use wire::locker_fill_request::Kind as Ask;
use zeroize::Zeroizing;

const HERE: &str = "https://harbour-rail.example/sign-in";
const SITE: &str = "harbour-rail.example";
const PASSWORD: &str = "FILL-SECRET-one-4x9p";
const OTHER: &str = "FILL-SECRET-two-7k2m";
const NEW: &str = "FILL-SECRET-new-3w5t";
const CODE_KEY: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

struct Phone {
    dir: tempfile::TempDir,
    handle: Handle,
}

fn vault_of(dir: &Path) -> PathBuf {
    dir.join("one").join("vault.db")
}

impl Phone {
    fn new() -> Self {
        Self::with(|config| config)
    }

    fn with(configure: impl FnOnce(CoreConfig) -> CoreConfig) -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let handle = common::phone_with(&dir.path().join("one"), configure);
        let phone = Self { dir, handle };
        phone.open_locker();
        phone
    }

    fn vault(&self) -> PathBuf {
        vault_of(self.dir.path())
    }

    fn open_locker(&self) {
        self.handle.locker_unlock().expect("Locker opens");
    }

    fn desk(&self) -> Desk {
        self.handle.locker_fill().expect("a vault is there")
    }

    fn sealed(&self, item: &str, key: &str, plain: &str) -> serde_json::Value {
        let (value, key_id) = self
            .handle
            .locker_seal_field(&field_id_of(item, key), plain)
            .expect("sealed");
        json!({ "field_key": key, "value": value, "key_id": key_id })
    }

    fn login(&self, n: u8, title: &str, address: &str, account: &str, password: &str) -> String {
        let id = item(n);
        self.add(
            &id,
            title,
            &[
                json!({ "field_key": "url", "value": address }),
                json!({ "field_key": "username", "value": account }),
                self.sealed(&id, "password", password),
            ],
        );
        id
    }

    fn add(&self, id: &str, title: &str, fields: &[serde_json::Value]) {
        common::command(
            &self.handle,
            "locker.add_item",
            &json!({ "item_id": id, "type": "login", "title": title, "fields": fields }),
            &format!("add:{id}"),
        );
    }

    fn password(&self, item: &str) -> String {
        self.handle
            .locker_reveal_field(item, &field_id_of(item, "password"))
            .expect("opens")
            .to_string()
    }

    fn count(&self, of: fn(&rusqlite::Connection) -> i64) -> i64 {
        of(&centraid_vault::Vault::read_only(self.vault()).expect("reads"))
    }

    fn filler(&self) -> Handle {
        filler(&self.vault(), common::seed(), None).expect("opens to fill")
    }
}

fn filler(
    vault: &Path,
    seed: centraid_core::Seed,
    storage: Option<[u8; 32]>,
) -> centraid_core::Result<Handle> {
    let mut config = CoreConfig::new(vault).opening_existing().with_seed(seed, 0);
    config.fill_only = Some(StorageKey(storage.map(Zeroizing::new)));
    Core::open(config)
}

fn item(n: u8) -> String {
    format!("019a1111-1111-7111-8111-0000000000{n:02x}")
}

fn at(address: &str) -> Option<wire::LockerFillPlace> {
    Some(wire::LockerFillPlace {
        address: address.to_owned(),
        ..Default::default()
    })
}

fn fill_at(address: &str, boxes: &[Box_]) -> Ask {
    Ask::Fill(wire::LockerFillAsk {
        place: at(address),
        boxes: boxes.iter().map(|one| *one as i32).collect(),
        all: false,
    })
}

fn both(address: &str) -> Ask {
    fill_at(address, &[Box_::Username, Box_::Password])
}

fn save_at(address: &str, username: &str, password: &str) -> Ask {
    Ask::Save(wire::LockerSaveAsk {
        place: at(address),
        username: username.to_owned(),
        password: password.to_owned(),
    })
}

fn client(origin: &str) -> Option<wire::LockerPasskeyClient> {
    Some(wire::LockerPasskeyClient {
        challenge: b"a challenge".to_vec(),
        origin: origin.to_owned(),
        ..Default::default()
    })
}

fn passkey_new(site: &str, origin: &str, account: &str) -> wire::LockerPasskeyNewAsk {
    wire::LockerPasskeyNewAsk {
        client: client(origin),
        site: site.to_owned(),
        site_name: "Harbour Rail".to_owned(),
        user_handle: b"user-1".to_vec(),
        user_name: account.to_owned(),
        display_name: "Alex".to_owned(),
        algorithms: vec![-8, -7],
        exclude: Vec::new(),
    }
}

fn passkey_use(site: &str, origin: &str) -> wire::LockerPasskeyUseAsk {
    wire::LockerPasskeyUseAsk {
        client: client(origin),
        site: site.to_owned(),
        allow: Vec::new(),
        password_too: true,
    }
}

fn started(desk: &Desk, ask: &Ask) -> String {
    desk.start(ask).expect("starts").expect("is allowed")
}

fn opened(desk: &Desk, ask: &Ask) -> String {
    let id = started(desk, ask);
    desk.open(&id).expect("the owner was checked");
    id
}

fn ids(list: &[Login]) -> Vec<&str> {
    list.iter().map(|login| login.item_id.as_str()).collect()
}

fn filled(answer: Result<Filled, Refusal>) -> wire::ShellFillLogin {
    match answer.expect("fills") {
        Filled::Ready(login) => login,
        Filled::AskFirst(login) => panic!("asked about {}", login.title),
    }
}

fn made(desk: &Desk, ask: wire::LockerPasskeyNewAsk) -> wire::ShellPasskeyMade {
    let id = opened(desk, &Ask::PasskeyNew(ask));
    match desk.make_passkey(&id).expect("made") {
        Made::Ready(made) => made,
        Made::Already => panic!("nothing was excluded"),
    }
}

/// Reads the public key out of the attestation object by hand and checks the signature with `ring`.
fn accepts(made: &wire::ShellPasskeyMade, signed: &wire::ShellPasskeySigned, site: &str) -> bool {
    let data =
        &made.attestation_object[made.attestation_object.len() - made.authenticator_data.len()..];
    let key = &data[data.len() - 77..];
    assert_eq!(key[..10], [0xa5, 1, 2, 3, 0x26, 0x20, 1, 0x21, 0x58, 0x20]);
    let mut point = vec![4];
    point.extend_from_slice(&key[10..42]);
    point.extend_from_slice(&key[45..]);
    let mut bytes = signed.authenticator_data.clone();
    bytes.extend_from_slice(digest(&SHA256, &signed.client_data_json).as_ref());
    signed.authenticator_data[..32] == *digest(&SHA256, site.as_bytes()).as_ref()
        && signed.credential_id == made.credential_id
        && UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
            .verify(&bytes, &signed.signature)
            .is_ok()
}

#[test]
fn nothing_is_read_before_the_owner_check_even_while_locker_is_open() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let desk = phone.desk();
    let id = started(&desk, &both(HERE));
    assert!(!desk.view(&id).expect("in hand").opened);
    assert!(matches!(desk.logins(&id), Err(Refusal::Closed)));
    assert!(matches!(desk.fill(&id, &rail, true), Err(Refusal::Closed)));
    let id = started(&desk, &save_at(HERE, "alex", NEW));
    assert!(matches!(
        desk.save(&id, &Keep::Decide),
        Err(Refusal::Closed)
    ));
    let origin = "https://harbour-rail.example";
    let id = started(&desk, &Ask::PasskeyNew(passkey_new(SITE, origin, "alex")));
    assert!(matches!(desk.make_passkey(&id), Err(Refusal::Closed)));
    let id = started(&desk, &Ask::PasskeyUse(passkey_use(SITE, origin)));
    assert!(matches!(desk.passkeys(&id), Err(Refusal::Closed)));
    assert!(matches!(desk.sign_in(&id, &item(9)), Err(Refusal::Closed)));

    let id = opened(&desk, &both(HERE));
    desk.end(&id);
    assert!(desk.view(&id).is_none());
    assert!(matches!(desk.fill(&id, &rail, true), Err(Refusal::Ended)));
    let first = opened(&desk, &both(HERE));
    let second = started(&desk, &both(HERE));
    assert!(matches!(desk.logins(&first), Err(Refusal::Ended)));
    assert!(matches!(desk.logins(&second), Err(Refusal::Closed)));
}

#[test]
fn an_ask_left_alone_is_dropped_and_drawing_its_page_again_is_not_use() {
    let clock = Arc::new(FixedClock::at(1_700_000_000_000));
    let phone = Phone::with(|config| {
        config.with_clock(clock.clone(), Arc::new(SeededIds::new("fill-idle")))
    });
    let id = phone.login(1, "Harbour Rail", HERE, "alex@example.com", PASSWORD);
    let desk = phone.desk();
    let ask = opened(&desk, &both(HERE));
    clock.advance_ms(299_999);
    assert!(desk.view(&ask).is_some() && desk.logins(&ask).is_ok());
    assert_eq!(desk.closes_in_ms(), 1);
    desk.touch();
    clock.advance_ms(299_999);
    assert!(desk.logins(&ask).is_ok());
    clock.advance_ms(1);
    assert_eq!(desk.closes_in_ms(), 0);
    assert!(matches!(desk.fill(&ask, &id, true), Err(Refusal::Ended)));
    clock.set_ms(1_700_000_000_000);
    desk.touch();
    assert!(
        desk.view(&ask).is_none(),
        "a clock set back revives nothing"
    );
}

#[test]
fn a_login_kept_here_is_given_and_one_kept_elsewhere_is_asked_about_first() {
    let phone = Phone::new();
    let rail = phone.login(
        1,
        "Harbour Rail",
        "https://harbour-rail.example",
        "alex",
        PASSWORD,
    );
    let ferry = phone.login(2, "Ferry Club", "https://ferry.example", "alexr", OTHER);
    let look = phone.login(
        3,
        "Look-alike",
        "https://harbour-rаil.example",
        "alex",
        OTHER,
    );
    let desk = phone.desk();
    let id = opened(&desk, &both(HERE));
    let logins = desk.logins(&id).expect("listed");
    assert_eq!(ids(&logins.here), [rail.as_str()]);
    assert_eq!(ids(&logins.others), [ferry.as_str(), look.as_str()]);
    assert_eq!(logins.others[0].address, "ferry.example");
    assert!(logins.others[1].address.starts_with("xn--"));

    for other in [&ferry, &look] {
        let Ok(Filled::AskFirst(asked)) = desk.fill(&id, other, false) else {
            panic!("a login for another address was given without asking");
        };
        assert_eq!(asked.item_id, *other);
    }
    let answer = filled(desk.fill(&id, &ferry, true));
    assert_eq!(
        (answer.username.as_str(), answer.password.as_str()),
        ("alexr", OTHER)
    );
    assert!(desk.view(&id).is_none());

    let id = opened(&desk, &both(HERE));
    let answer = filled(desk.fill(&id, &rail, false));
    assert_eq!(
        (answer.username.as_str(), answer.password.as_str()),
        ("alex", PASSWORD)
    );
    assert_eq!(phone.count(testdoor::locker_items_used), 2);

    for unread in ["not an address", "https://", "https://a b.example/"] {
        let id = opened(&desk, &both(unread));
        assert_eq!(desk.view(&id).expect("in hand").place.shown(), "");
        assert!(desk.logins(&id).expect("listed").here.is_empty());
        assert!(matches!(
            desk.fill(&id, &rail, false),
            Ok(Filled::AskFirst(_))
        ));
    }
}

#[test]
fn only_the_boxes_a_page_has_are_filled() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let coded = item(2);
    phone.add(
        &coded,
        "Codes only",
        &[
            json!({ "field_key": "url", "value": HERE }),
            phone.sealed(&coded, "otp_seed", CODE_KEY),
        ],
    );
    let desk = phone.desk();
    let id = opened(&desk, &fill_at(HERE, &[Box_::Password]));
    assert_eq!(
        ids(&desk.logins(&id).expect("listed").here),
        [rail.as_str()]
    );
    assert_eq!(
        filled(desk.fill(&id, &rail, false)),
        wire::ShellFillLogin {
            password: PASSWORD.to_owned(),
            ..Default::default()
        }
    );
    let id = opened(&desk, &fill_at(HERE, &[Box_::Code]));
    assert_eq!(
        ids(&desk.logins(&id).expect("listed").here),
        [coded.as_str()]
    );
    assert!(matches!(desk.fill(&id, &rail, false), Err(Refusal::Gone)));
    let answer = filled(desk.fill(&id, &coded, false));
    assert_eq!(answer.code.len(), 6);
    assert!(answer.code.bytes().all(|b| b.is_ascii_digit()));
    assert!(answer.username.is_empty() && answer.password.is_empty());
}

#[test]
fn a_switch_that_is_off_starts_nothing_and_an_unreadable_one_counts_as_off() {
    let phone = Phone::new();
    let desk = phone.desk();
    let origin = "https://harbour-rail.example";
    let new = Ask::PasskeyNew(passkey_new(SITE, origin, "alex"));
    let set = |kept: &str| {
        phone
            .handle
            .device_core_write("settings.locker-fill", Some(kept))
            .expect("kept");
    };
    set(&Allowed {
        logins: false,
        codes: true,
        passkeys: false,
    }
    .kept());
    assert!(desk.start(&both(HERE)).expect("answers").is_none());
    assert!(
        desk.start(&save_at(HERE, "a", NEW))
            .expect("answers")
            .is_none()
    );
    assert!(desk.start(&new).expect("answers").is_none());
    let id = started(&desk, &fill_at(HERE, &[Box_::Password, Box_::Code]));
    assert!(matches!(
        desk.view(&id).expect("in hand").about,
        centraid_core::locker_fill::About::Fill { boxes, .. } if boxes.code && !boxes.password
    ));
    set(r#"{"v":1,"logins":"yes"}"#);
    for ask in [&both(HERE), &fill_at(HERE, &[Box_::Code]), &new] {
        assert!(desk.start(ask).expect("answers").is_none());
    }
}

#[test]
fn a_login_is_kept_new_left_alone_or_changed_only_once_chosen() {
    let phone = Phone::new();
    let desk = phone.desk();
    let id = opened(&desk, &save_at(HERE, " alex ", PASSWORD));
    assert_eq!(desk.save(&id, &Keep::Decide).expect("kept"), Kept::Saved);
    assert_eq!(phone.count(testdoor::locker_items), 1);

    let id = opened(&desk, &both(HERE));
    let logins = desk.logins(&id).expect("listed");
    let [rail] = logins.here.as_slice() else {
        panic!("one login is kept for this address");
    };
    assert_eq!(
        (rail.title.as_str(), rail.account.as_str()),
        ("Harbour Rail", "alex")
    );
    assert_eq!(phone.password(&rail.item_id), PASSWORD);

    let id = opened(&desk, &save_at(HERE, "ALEX", PASSWORD));
    assert_eq!(desk.save(&id, &Keep::Decide).expect("kept"), Kept::Already);
    let id = opened(&desk, &save_at(HERE, "alex", NEW));
    assert_eq!(
        desk.save(&id, &Keep::Decide).expect("answers"),
        Kept::Choose(vec![rail.clone()])
    );
    assert_eq!(phone.password(&rail.item_id), PASSWORD);
    assert_eq!(phone.count(testdoor::locker_items), 1);

    let before: i64 = edit_version(&phone.vault(), &rail.item_id);
    assert_eq!(
        desk.save(&id, &Keep::Over(rail.item_id.clone()))
            .expect("kept"),
        Kept::Saved
    );
    assert_eq!(phone.password(&rail.item_id), NEW);
    assert_eq!(phone.count(testdoor::locker_items), 1);
    assert!(edit_version(&phone.vault(), &rail.item_id) > before);
    assert_eq!(earlier_passwords(&phone, &rail.item_id), [PASSWORD]);

    let id = opened(&desk, &save_at(HERE, "alex", OTHER));
    assert_eq!(desk.save(&id, &Keep::AsNew).expect("kept"), Kept::Saved);
    assert_eq!(phone.count(testdoor::locker_items), 2);
    assert_eq!(phone.password(&rail.item_id), NEW);

    let id = opened(&desk, &save_at("https://ferry.example", "alex", OTHER));
    assert!(matches!(
        desk.save(&id, &Keep::Over(rail.item_id.clone())),
        Err(Refusal::Gone)
    ));
    assert_eq!(phone.password(&rail.item_id), NEW);
    assert!(desk.start(&save_at("nowhere at all", "alex", NEW)).is_err());
    assert!(desk.start(&save_at(HERE, "alex", "")).is_err());
}

fn edit_version(vault: &Path, id: &str) -> i64 {
    let connection = centraid_vault::Vault::read_only(vault).expect("reads");
    centraid_vault::history::edit_version(&connection, id).expect("a version")
}

fn earlier_passwords(phone: &Phone, id: &str) -> Vec<String> {
    let field = field_id_of(id, "password");
    centraid_domain::read::Reader::open(phone.vault())
        .expect("reads")
        .run(
            &centraid_domain::apps::entity::EARLIER_VERSIONS,
            &centraid_domain::read::Args::new().text("id", id),
        )
        .expect("history is read")
        .rows
        .into_iter()
        .filter_map(|earlier| {
            phone
                .handle
                .locker_reveal_earlier_field(id, earlier.seq, &field)
                .ok()
        })
        .map(|plain| plain.to_string())
        .collect()
}

#[test]
fn a_passkey_is_made_kept_and_used_and_another_library_accepts_it() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex@example.com", PASSWORD);
    let desk = phone.desk();
    let origin = "https://accounts.harbour-rail.example";
    let first = made(&desk, passkey_new(SITE, origin, "Alex@example.com"));
    let second = made(&desk, passkey_new(SITE, origin, "someone@else.example"));
    assert_eq!(first.algorithm, -7);
    assert_ne!(first.credential_id, second.credential_id);
    assert_eq!(
        phone.count(testdoor::locker_items),
        2,
        "the first went onto the login that is there and the second is a login of its own"
    );

    let id = opened(&desk, &Ask::PasskeyUse(passkey_use(SITE, origin)));
    let held = desk.passkeys(&id).expect("listed");
    assert_eq!(held.len(), 2);
    assert!(held.iter().all(|passkey| passkey.last_used_at.is_none()));
    let mine = held
        .iter()
        .find(|passkey| passkey.account == "Alex@example.com")
        .expect("the first");
    let signed = desk.sign_in(&id, &mine.passkey_id).expect("signs");
    assert_eq!(signed.user_handle, b"user-1");
    assert_eq!(signed.authenticator_data[32..], [0x0d, 0, 0, 0, 0]);
    assert!(accepts(&first, &signed, SITE));
    assert!(!accepts(&second, &signed, SITE));
    assert!(!accepts(&first, &signed, "ferry.example"));
    let told: serde_json::Value =
        serde_json::from_slice(&signed.client_data_json).expect("client data");
    assert_eq!(told["type"], "webauthn.get");
    assert_eq!(told["origin"], origin);

    let mut ask = passkey_use(SITE, origin);
    ask.allow = vec![second.credential_id.clone()];
    let id = opened(&desk, &Ask::PasskeyUse(ask));
    let only = desk.passkeys(&id).expect("listed");
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].account, "someone@else.example");
    assert!(matches!(
        desk.sign_in(&id, &mine.passkey_id),
        Err(Refusal::Gone)
    ));
    desk.use_password(&id).expect("goes on as a fill");
    assert_eq!(filled(desk.fill(&id, &rail, false)).password, PASSWORD);

    let id = opened(&desk, &Ask::PasskeyUse(passkey_use(SITE, origin)));
    let held = desk.passkeys(&id).expect("listed");
    assert_eq!(held[0].account, "Alex@example.com");
    assert!(held[0].last_used_at.is_some());

    let mut again = passkey_new(SITE, origin, "alex@example.com");
    again.exclude = vec![first.credential_id];
    let id = opened(&desk, &Ask::PasskeyNew(again));
    assert!(matches!(desk.make_passkey(&id), Ok(Made::Already)));
    assert_eq!(phone.count(testdoor::locker_passkeys), 2);
}

#[test]
fn a_passkey_is_never_made_or_used_for_a_site_its_page_does_not_belong_to() {
    let phone = Phone::new();
    let desk = phone.desk();
    for (site, origin) in [
        (SITE, "https://evil.example"),
        (SITE, "https://harbour-rail.example.evil.example"),
        (SITE, "https://notharbour-rail.example"),
        (SITE, "http://harbour-rail.example"),
        (
            "accounts.harbour-rail.example",
            "https://harbour-rail.example",
        ),
        ("com", "https://harbour-rail.com"),
        ("co.uk", "https://harbour-rail.co.uk"),
        ("", "https://harbour-rail.example"),
        (SITE, ""),
        (SITE, "android:apk-key-hash:AAAA"),
    ] {
        assert!(
            desk.start(&Ask::PasskeyNew(passkey_new(site, origin, "alex")))
                .is_err(),
            "{site} at {origin}"
        );
        assert!(
            desk.start(&Ask::PasskeyUse(passkey_use(site, origin)))
                .is_err(),
            "{site} at {origin}"
        );
    }
    for page in [
        "https://evil.example",
        "HTTPS://evil.example",
        "http://harbour-rail.example",
        "evil.example",
    ] {
        let mut checked = passkey_new(SITE, page, "alex");
        checked.client.as_mut().expect("a client").site_checked = true;
        assert!(desk.start(&Ask::PasskeyNew(checked)).is_err(), "{page}");
    }

    let mut app = passkey_new(SITE, "android:apk-key-hash:AAAA", "alex");
    app.client.as_mut().expect("a client").site_checked = true;
    assert!(
        desk.start(&Ask::PasskeyNew(app))
            .is_ok_and(|id| id.is_some())
    );

    for broken in [
        |ask: &mut wire::LockerPasskeyNewAsk| ask.algorithms = vec![-257],
        |ask: &mut wire::LockerPasskeyNewAsk| ask.user_handle.clear(),
        |ask: &mut wire::LockerPasskeyNewAsk| ask.user_handle = vec![1; 65],
        |ask: &mut wire::LockerPasskeyNewAsk| ask.client = None,
        |ask: &mut wire::LockerPasskeyNewAsk| {
            ask.client.as_mut().expect("a client").client_data_hash = vec![1; 32];
        },
        |ask: &mut wire::LockerPasskeyNewAsk| {
            let client = ask.client.as_mut().expect("a client");
            client.challenge.clear();
            client.client_data_hash = vec![1; 31];
        },
    ] {
        let mut ask = passkey_new(SITE, "https://harbour-rail.example", "alex");
        broken(&mut ask);
        assert!(desk.start(&Ask::PasskeyNew(ask)).is_err());
    }
}

#[test]
fn a_damaged_cell_or_another_vaults_key_gives_nothing() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let ferry = phone.login(2, "Ferry", "https://ferry.example", "alex", OTHER);
    let desk = phone.desk();
    made(
        &desk,
        passkey_new(SITE, "https://harbour-rail.example", "alex"),
    );

    let other = centraid_identity::RecoveryPhrase::generate()
        .expect("made")
        .seed();
    let stranger = filler(&phone.vault(), other, None).expect("opens");
    let elsewhere = stranger.locker_fill().expect("a vault");
    let id = opened(&elsewhere, &both(HERE));
    assert!(matches!(
        elsewhere.fill(&id, &rail, false),
        Err(Refusal::Damaged)
    ));
    let use_ask = Ask::PasskeyUse(passkey_use(SITE, "https://harbour-rail.example"));
    let id = opened(&elsewhere, &use_ask);
    let held = elsewhere.passkeys(&id).expect("listed");
    assert!(matches!(
        elsewhere.sign_in(&id, &held[0].passkey_id),
        Err(Refusal::Damaged)
    ));

    testdoor::damage_locker(&phone.vault()).expect("damaged");
    let id = opened(&desk, &both(HERE));
    for item in [&rail, &ferry] {
        assert!(matches!(desk.fill(&id, item, true), Err(Refusal::Damaged)));
    }
    let id = opened(&desk, &use_ask);
    assert!(matches!(
        desk.sign_in(&id, &held[0].passkey_id),
        Err(Refusal::Damaged)
    ));
}

fn left(vault: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(vault.with_file_name("vault.db.handoff"))
        .map(|dir| dir.map(|entry| entry.expect("an entry").path()).collect())
        .unwrap_or_default();
    found.sort();
    found
}

fn app_takes_what_was_left(phone: &Phone) {
    let desk = phone.desk();
    let id = started(&desk, &both(HERE));
    desk.end(&id);
}

fn files_of(vault: &Path) -> Vec<Vec<u8>> {
    ["vault.db", "vault.db-wal", "vault.state.db"]
        .map(|name| std::fs::read(vault.with_file_name(name)).unwrap_or_default())
        .to_vec()
}

#[test]
fn a_process_that_only_fills_writes_nothing_to_the_vault_and_the_app_keeps_what_it_left() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let origin = "https://harbour-rail.example";
    let before = files_of(&phone.vault());
    let filler = phone.filler();
    let desk = filler.locker_fill().expect("a vault");

    let id = opened(&desk, &both(HERE));
    assert_eq!(filled(desk.fill(&id, &rail, false)).password, PASSWORD);
    let id = opened(&desk, &save_at("https://ferry.example", "alexr", OTHER));
    assert_eq!(desk.save(&id, &Keep::Decide).expect("left"), Kept::Saved);
    let id = opened(&desk, &save_at("https://ferry.example", "alexr", OTHER));
    assert_eq!(desk.save(&id, &Keep::Decide).expect("known"), Kept::Already);
    let id = opened(&desk, &save_at(HERE, "alex", NEW));
    assert!(matches!(desk.save(&id, &Keep::Decide), Ok(Kept::Choose(_))));
    assert_eq!(
        desk.save(&id, &Keep::Over(rail.clone())).expect("left"),
        Kept::Saved
    );
    let id = opened(&desk, &both(HERE));
    assert_eq!(filled(desk.fill(&id, &rail, false)).password, NEW);
    let first = made(&desk, passkey_new(SITE, origin, "alex"));
    let use_ask = Ask::PasskeyUse(passkey_use(SITE, origin));
    let id = opened(&desk, &use_ask);
    let held = desk.passkeys(&id).expect("listed");
    assert_eq!(held.len(), 1);
    let signed = desk.sign_in(&id, &held[0].passkey_id).expect("signs");
    assert!(accepts(&first, &signed, SITE));

    assert_eq!(files_of(&phone.vault()), before);
    let waiting = left(&phone.vault());
    assert_eq!(waiting.len(), 7);
    let copies: Vec<(PathBuf, Vec<u8>)> = waiting
        .into_iter()
        .map(|file| {
            let bytes = std::fs::read(&file).expect("reads");
            let text = String::from_utf8_lossy(&bytes);
            for secret in [PASSWORD, OTHER, NEW] {
                assert!(!text.contains(secret));
            }
            (file, bytes)
        })
        .collect();
    drop((desk, filler));

    let state = |phone: &Phone| {
        (
            phone.count(testdoor::locker_items),
            phone.count(testdoor::locker_passkeys),
            phone.password(&rail),
            edit_version(&phone.vault(), &rail),
        )
    };
    app_takes_what_was_left(&phone);
    assert!(left(&phone.vault()).is_empty());
    let kept = state(&phone);
    assert_eq!((kept.0, kept.1, kept.2.as_str()), (2, 1, NEW));
    assert!(earlier_passwords(&phone, &rail).contains(&PASSWORD.to_owned()));

    for (file, bytes) in copies {
        std::fs::write(file, bytes).expect("a kill before the file was removed");
    }
    app_takes_what_was_left(&phone);
    assert!(left(&phone.vault()).is_empty());
    assert_eq!(state(&phone), kept);
    let desk = phone.desk();
    let id = opened(&desk, &use_ask);
    let signed = desk.sign_in(&id, &held[0].passkey_id).expect("signs");
    assert!(accepts(&first, &signed, SITE));
}

#[test]
fn what_was_left_for_an_item_that_changed_or_went_is_kept_as_a_login_of_its_own() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let club = phone.login(2, "Ferry Club", "https://ferry.example", "alexr", PASSWORD);
    let filler = phone.filler();
    let desk = filler.locker_fill().expect("a vault");
    let id = opened(&desk, &save_at(HERE, "alex", NEW));
    desk.save(&id, &Keep::Over(rail.clone())).expect("left");
    made(
        &desk,
        passkey_new("ferry.example", "https://ferry.example", "alexr"),
    );
    let mut changed = phone.sealed(&rail, "password", OTHER);
    changed["changed"] = json!(true);
    common::command(
        &phone.handle,
        "locker.edit_item",
        &json!({
            "item_id": rail,
            "expected_rev": edit_version(&phone.vault(), &rail),
            "fields": [changed],
        }),
        "edited in the app",
    );
    common::command(
        &phone.handle,
        "entity.trash",
        &json!({ "id": club }),
        "trashed in the app",
    );
    app_takes_what_was_left(&phone);
    assert!(left(&phone.vault()).is_empty());
    assert_eq!(phone.password(&rail), OTHER);
    assert_eq!(phone.count(testdoor::locker_items), 4);
    let desk = phone.desk();
    let id = opened(&desk, &both(HERE));
    let here = desk.logins(&id).expect("listed").here;
    assert_eq!(here.len(), 2);
    let added = here
        .iter()
        .find(|login| login.item_id != rail)
        .expect("the new one");
    assert_eq!(phone.password(&added.item_id), NEW);
    let origin = "https://ferry.example";
    let id = opened(
        &desk,
        &Ask::PasskeyUse(passkey_use("ferry.example", origin)),
    );
    assert_eq!(desk.passkeys(&id).expect("listed").len(), 1);
}

#[test]
fn a_change_that_cannot_be_read_waits_and_stops_no_other() {
    let phone = Phone::new();
    let filler = phone.filler();
    let desk = filler.locker_fill().expect("a vault");
    for address in ["https://one.example", "https://two.example"] {
        let id = opened(&desk, &save_at(address, "alex", NEW));
        desk.save(&id, &Keep::Decide).expect("left");
    }
    let waiting = left(&phone.vault());
    std::fs::write(&waiting[0], b"not a change").expect("damaged");
    app_takes_what_was_left(&phone);
    assert_eq!(left(&phone.vault()), waiting[..1]);
    assert_eq!(phone.count(testdoor::locker_items), 1);
}

#[test]
fn a_process_that_only_fills_answers_nothing_else() {
    let phone = Phone::new();
    let filler = phone.filler();
    let room = |key: &str, deep_link: &str| {
        wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                key: key.to_owned(),
                deep_link: deep_link.to_owned(),
                ..Default::default()
            })),
        })
    };
    let refused = |kind: wire::request::Kind| {
        matches!(
            filler.call(&wire::Request { kind: Some(kind) }),
            Err(centraid_core::CoreError::Unavailable { .. })
        )
    };
    assert!(refused(room("locker", "")));
    assert!(refused(room("home", "")));
    assert!(refused(room("fill/x", "centraid://home")));
    assert!(refused(wire::request::Kind::BackupStatus(
        wire::BackupStatusRequest::default()
    )));
    assert!(refused(wire::request::Kind::Found(
        wire::FoundRequest::default()
    )));
    assert!(
        filler
            .command("locker.add_item", &json!({}), "never")
            .is_err()
    );
}

#[test]
fn a_process_that_only_fills_founds_nothing_and_says_when_locker_was_never_opened() {
    let dir = tempfile::tempdir().expect("a directory");
    let missing = dir.path().join("none").join("vault.db");
    assert!(filler(&missing, common::seed(), None).is_err());
    assert!(!missing.exists());

    let handle = common::phone(&dir.path().join("one"));
    let filler = filler(&vault_of(dir.path()), common::seed(), None).expect("opens");
    let desk = filler.locker_fill().expect("a vault");
    let id = opened(&desk, &save_at(HERE, "alex", NEW));
    assert!(matches!(
        desk.save(&id, &Keep::Decide),
        Err(Refusal::NeverOpened)
    ));
    assert!(left(&vault_of(dir.path())).is_empty());
    drop(handle);
}

#[test]
fn what_is_left_beside_a_sealed_vault_is_sealed_too() {
    use centraid_vault::file::protection::Protection;
    const STORAGE: [u8; 32] = [0x33; 32];
    let dir = tempfile::tempdir().expect("a directory");
    let vault = vault_of(dir.path());
    let mount = Protection::mount(dir.path(), STORAGE).expect("mounts");
    let handle = common::phone(vault.parent().expect("a folder"));
    handle.locker_unlock().expect("opens");
    drop((handle, mount));

    assert!(filler(&vault, common::seed(), Some([0x34; 32])).is_err());
    let filling = filler(&vault, common::seed(), Some(STORAGE)).expect("opens");
    let desk = filling.locker_fill().expect("a vault");
    let id = opened(&desk, &save_at(HERE, "alex", NEW));
    assert_eq!(desk.save(&id, &Keep::Decide).expect("left"), Kept::Saved);
    let waiting = left(&vault);
    assert_eq!(waiting.len(), 1);
    let bytes = std::fs::read(&waiting[0]).expect("reads");
    for part in ["harbour", "alex", "Harbour", "lk1:"] {
        assert!(!bytes.windows(part.len()).any(|at| at == part.as_bytes()));
    }
    drop((desk, filling));

    let _mount = Protection::mount(dir.path(), STORAGE).expect("mounts");
    let handle = common::reopen(&vault);
    assert!(left(&vault).is_empty());
    let desk = handle.locker_fill().expect("a vault");
    let id = opened(&desk, &both(HERE));
    let here = desk.logins(&id).expect("listed").here;
    assert_eq!(
        filled(desk.fill(&id, &here[0].item_id, false)).password,
        NEW
    );
}

#[test]
fn no_debug_text_or_refusal_holds_a_secret() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let desk = phone.desk();
    let ask = save_at(HERE, "alex", NEW);
    let id = opened(&desk, &both(HERE));
    let answer = filled(desk.fill(&id, &rail, false));
    let origin = "https://harbour-rail.example";
    let made = made(&desk, passkey_new(SITE, origin, "alex"));
    let id = opened(&desk, &Ask::PasskeyUse(passkey_use(SITE, origin)));
    let held = desk.passkeys(&id).expect("listed");
    let signed = desk.sign_in(&id, &held[0].passkey_id).expect("signs");
    let id = opened(&desk, &ask);
    let said = [
        format!("{ask:?}"),
        format!(
            "{:?}",
            wire::Request {
                kind: Some(wire::request::Kind::LockerFill(wire::LockerFillRequest {
                    kind: Some(ask.clone()),
                })),
            }
        ),
        format!("{answer:?}"),
        format!("{made:?}"),
        format!("{signed:?}"),
        format!("{:?}", desk.view(&id)),
        format!("{:?}", desk.save(&id, &Keep::Decide)),
    ];
    for text in said {
        for secret in [PASSWORD, NEW, "a challenge"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(!text.contains(&format!("{:?}", signed.signature)));
    }
}

#[test]
fn a_passkey_says_it_is_backed_up_only_once_a_gateway_holds_it() {
    let gateway = common::gateway();
    let phone = Phone::new();
    common::pair(&phone.handle, &gateway);
    common::drain(&phone.handle, common::at_home());
    let desk = phone.desk();
    let origin = "https://harbour-rail.example";
    let made = made(&desk, passkey_new(SITE, origin, "alex"));
    let flags = |desk: &Desk| {
        let id = opened(desk, &Ask::PasskeyUse(passkey_use(SITE, origin)));
        let held = desk.passkeys(&id).expect("listed");
        let signed = desk.sign_in(&id, &held[0].passkey_id).expect("signs");
        assert!(accepts(&made, &signed, SITE));
        signed.authenticator_data[32]
    };
    assert_eq!(flags(&desk), 0x0d);
    common::drain(&phone.handle, common::at_home());
    assert_eq!(flags(&desk), 0x1d);
    assert_eq!(
        flags(&desk),
        0x1d,
        "using a passkey does not make it one the backup has not seen"
    );
    let filler = phone.filler();
    assert_eq!(flags(&filler.locker_fill().expect("a vault")), 0x0d);
}

#[test]
fn an_app_is_known_by_its_certificate_and_only_a_browser_speaks_for_a_page() {
    let phone = Phone::new();
    let rail = phone.login(1, "Harbour Rail", HERE, "alex", PASSWORD);
    let desk = phone.desk();
    let place = |address: &str, app: &str, signer: Vec<u8>| {
        Some(wire::LockerFillPlace {
            address: address.to_owned(),
            app: app.to_owned(),
            app_name: "Rail Tickets".to_owned(),
            signers: vec![signer],
        })
    };
    let here = |place: Option<wire::LockerFillPlace>| {
        let id = opened(
            &desk,
            &Ask::Fill(wire::LockerFillAsk {
                place,
                boxes: vec![Box_::Password as i32],
                all: true,
            }),
        );
        let logins = desk.logins(&id).expect("listed").here;
        logins
            .into_iter()
            .map(|login| login.item_id)
            .collect::<Vec<_>>()
    };
    let chrome = "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83";
    let chrome: Vec<u8> = (0..32)
        .map(|at| u8::from_str_radix(&chrome[at * 2..at * 2 + 2], 16).expect("hex"))
        .collect();
    assert_eq!(here(place(HERE, "com.android.chrome", chrome)), [rail]);
    assert!(here(place(HERE, "com.android.chrome", vec![1; 32])).is_empty());
    assert!(here(place(HERE, "com.rail.tickets", vec![1; 32])).is_empty());

    let id = opened(
        &desk,
        &Ask::Save(wire::LockerSaveAsk {
            place: place(HERE, "com.rail.tickets", vec![1; 32]),
            username: "alex".to_owned(),
            password: NEW.to_owned(),
        }),
    );
    assert_eq!(desk.save(&id, &Keep::Decide).expect("kept"), Kept::Saved);
    let tickets = place("", "com.rail.tickets", vec![1; 32]);
    let kept = here(tickets.clone());
    assert_eq!(kept.len(), 1);
    let id = opened(
        &desk,
        &Ask::Fill(wire::LockerFillAsk {
            place: tickets,
            boxes: vec![Box_::Password as i32],
            all: false,
        }),
    );
    let named = &desk.logins(&id).expect("listed").here[0];
    assert_eq!(
        (named.title.as_str(), named.address.as_str()),
        ("Rail Tickets", "com.rail.tickets")
    );
    assert_eq!(filled(desk.fill(&id, &kept[0], false)).password, NEW);
    assert!(here(place("", "com.rail.tickets", vec![2; 32])).is_empty());
}
