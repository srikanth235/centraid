//! THE GATEWAY CONDITIONS A PERSON CAN SERVE (`cargo xtask backup-fake`, #1273): each one run
//! against a real phone core through the real pairing screen, and the Backup page read back. What
//! the harness serves is the real gateway's rules and QUIC server (`server::fake`); the phone's
//! answer to it is the screens crate's own, so a state that stops being reachable on a device
//! fails here. `.claude/skills/backup/harness.md` is the member-facing list.

use crate::backup_survives_restart::{Look, drain_when_free, launched, pair, status, until};
use crate::vault_support::*;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::vaults::Vaults;
use centraid_gateway::server::fake::{Condition, Fake, Options, Stage};
use centraid_screens::backup::line;
use centraid_screens::backup::reading::Reading;
use centraid_screens::backup::routes as backup_routes;
use centraid_screens::backup::stale;
use centraid_screens::strings::Locale;
use centraid_screens::testing::FakeShell;

struct Rig {
    phone: Phone,
    core: Handle,
    fake: Fake,
    runtime: tokio::runtime::Runtime,
    _dir: Scratch,
    _data: tempfile::TempDir,
}

fn rig(condition: Condition, tune: impl FnOnce(&mut Options)) -> Rig {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime");
    let data = tempfile::tempdir().expect("a directory");
    let mut options = Options::new(condition);
    options.name = "Office Mac".to_owned();
    tune(&mut options);
    let fake = runtime
        .block_on(Fake::start(data.path(), options, None))
        .expect("the fake gateway starts");
    let dir = scratch();
    let id = lay_down(&dir, "a", "Home");
    let mut phone = launched(&dir, &id, FakeShell::default());
    let core = phone.shelf.core_of(&id).expect("the vault is open");
    let payload = fake.mint_pairing().0.to_json();
    pair(&mut phone, &payload);
    Rig {
        phone,
        core,
        fake,
        runtime,
        _dir: dir,
        _data: data,
    }
}

impl Rig {
    fn step(&self) -> Stage {
        self.runtime.block_on(self.fake.step()).expect("a step")
    }

    fn first_backup(&mut self) {
        drain_when_free(&mut self.phone, &self.core);
        assert!(
            status(&self.core).last_snapshot_ms.is_some(),
            "the first backup was acknowledged"
        );
    }

    fn arm(&self) {
        assert_eq!(self.step(), Stage::Armed, "the condition is in force");
    }

    fn write(&self, title: &str) {
        self.core
            .command(
                "note.create",
                &serde_json::json!({"title": title, "body": "Written after the condition started."}),
                title,
            )
            .expect("a note is written");
    }

    fn pass(&mut self) {
        drain_when_free(&mut self.phone, &self.core);
    }

    fn page(&mut self) -> wire::BackupHomeData {
        let page = self.phone.driver.push("home", backup_routes::home());
        let data = until(&mut self.phone, |phone| {
            match &phone.driver.view(page).kind {
                Some(wire::view_state::Kind::BackupHome(wire::BackupHomeState {
                    body: Some(wire::backup_home_state::Body::Data(data)),
                    ..
                })) => Look::Ready((**data).clone()),
                Some(wire::view_state::Kind::BackupHome(_)) => Look::Busy,
                other => Look::Idle(format!("not the Backup screen: {other:?}")),
            }
        });
        self.phone.driver.pop("home", page);
        data
    }

    fn pairings(&self) -> usize {
        self.fake
            .gateway()
            .shared()
            .rules(|gateway| gateway.pairings())
            .expect("the gateway lists its pairings")
            .len()
    }
}

fn sentence(data: &wire::BackupHomeData) -> &str {
    &data.line.as_ref().expect("a line").sentence
}

#[test]
fn a_healthy_gateway_is_backed_up_and_names_nothing() {
    let mut rig = rig(Condition::Healthy, |_| {});
    assert_eq!(rig.pairings(), 1);
    rig.first_backup();
    rig.arm();
    let data = rig.page();
    assert!(sentence(&data).starts_with("Backed up"), "{data:?}");
    assert_eq!(data.condition, wire::BackupCondition::UpToDate as i32);
    assert_eq!(data.destinations[0].label, "Office Mac");
}

#[test]
fn a_gateway_that_was_never_updated_reads_as_needing_an_update() {
    let mut rig = rig(Condition::TooOld, |_| {});
    rig.first_backup();
    rig.arm();
    rig.pass();
    let data = rig.page();
    assert_eq!(sentence(&data), "Office Mac needs an update", "{data:?}");
    assert_eq!(
        data.reason,
        "Office Mac runs an older version than this phone. Update it, then back up again."
    );
    assert_eq!(data.destinations[0].standing, "Needs an update");
}

#[test]
fn a_gateway_that_refuses_an_upload_as_too_large_says_so() {
    let mut rig = rig(Condition::TooLarge, |_| {});
    rig.first_backup();
    rig.arm();
    rig.write("Tides");
    rig.pass();
    let data = rig.page();
    assert_eq!(data.destinations[0].standing, "Refused a file as too large");
    assert_eq!(
        data.reason,
        "Office Mac refused a file as over its 4.1 MB limit. Update Centraid on this phone and on Office Mac, then back up again."
    );
    assert_eq!(data.condition, wire::BackupCondition::Attention as i32);
}

#[test]
fn a_gateway_with_no_room_for_an_upload_reads_as_full() {
    let mut rig = rig(Condition::Full, |_| {});
    rig.first_backup();
    rig.arm();
    rig.write("Tides");
    rig.pass();
    let data = rig.page();
    assert_eq!(data.destinations[0].standing, "Full");
    assert_eq!(
        data.reason,
        "Office Mac has no room left. Free some space on it, then back up again."
    );
    assert_eq!(data.condition, wire::BackupCondition::Attention as i32);
}

#[test]
fn a_gateway_that_went_dark_hasnt_answered() {
    let mut rig = rig(Condition::Failed, |_| {});
    rig.first_backup();
    rig.arm();
    rig.pass();
    let data = rig.page();
    assert!(
        data.reason.starts_with("Office Mac hasn't answered"),
        "{data:?}"
    );
    let reading = Reading::from_wire(&status(&rig.core));
    let days_on =
        line::behind_reason(Locale::En, "UTC", &reading, now_ms() + 5 * DAY_MS).expect("a reason");
    assert!(
        days_on.starts_with("Office Mac hasn't answered since "),
        "{days_on}"
    );
}

#[test]
fn another_phone_taking_the_vault_leaves_this_one_read_only() {
    let bytes: Vec<u8> = (0..SEED.len() / 2)
        .map(|at| u8::from_str_radix(&SEED[at * 2..at * 2 + 2], 16).expect("hex"))
        .collect();
    let seed = centraid_identity::Seed::from_bytes(bytes.try_into().expect("64 bytes"));
    let key = centraid_identity::derive::restore_vault_keys(&seed, 0)
        .expect("derives")
        .identity
        .signing()
        .clone();
    let mut rig = rig(Condition::MovedOn, |options| options.vault_key = Some(key));
    rig.first_backup();
    rig.arm();
    let moved = rig.core.call(&wire::Request {
        kind: Some(wire::request::Kind::Drain(wire::DrainRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            charging: true,
            wants_snapshot: true,
            ..Default::default()
        })),
    });
    assert!(
        moved.is_err_and(|error| error.to_string().contains("moved to another phone")),
        "the pass is told the vault moved"
    );
    let data = rig.page();
    assert!(sentence(&data) == "Moved to another phone", "{data:?}");
    assert_eq!(
        data.line.as_ref().map(|line| line.detail.as_str()),
        Some("Read-only here.")
    );
    assert_eq!(
        data.reason,
        "Not you? Ask whoever runs your backup device to pause it."
    );
    assert_eq!(data.destinations[0].standing, "Another phone took over");
}

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_millis(),
    )
    .expect("fits")
}

#[test]
fn a_backup_four_days_old_has_the_phone_schedule_the_stale_notice() {
    let mut rig = rig(Condition::Healthy, |_| {});
    rig.first_backup();
    let reading = Reading::from_wire(&status(&rig.core));
    let now = now_ms();
    assert!(
        stale::stale_backup_notices(Locale::En, "UTC", &reading, now)
            .iter()
            .all(|notice| notice.fire_at_ms > now),
        "a backup made just now has no notice due"
    );
    let later = now_ms() + 4 * DAY_MS;
    let notices = stale::stale_backup_notices(Locale::En, "UTC", &reading, later);
    assert!(!notices.is_empty(), "{reading:?}");
    assert!(
        notices[0].fire_at_ms <= later,
        "the first notice is already due"
    );
    assert!(
        notices[0].title.starts_with("Backup is "),
        "{}",
        notices[0].title
    );
    assert!(
        notices[0]
            .body
            .starts_with("Nothing has reached Office Mac since ")
    );
}
