use crate::vault_support::*;

use std::sync::Arc;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::vaults::Vaults as _;
use centraid_core::{Core, CoreConfig};
use centraid_screens::room::{RoomRuntime, shell};
use serde_json::json;

fn returning_phone(dir: &std::path::Path) -> Phone {
    protect(dir);
    let mut phone = Phone::standard(dir);
    phone.keep_seed();
    phone
        .shell
        .device
        .insert("sqlcipher-root-v1".into(), "07".repeat(32));
    phone
}

fn rooms_on(phone: &Phone) {
    phone
        .driver
        .handle
        .attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
}

fn open(phone: &Phone, key: &str, root: bool) -> u32 {
    shown(phone, key, root).depth
}

fn shown(phone: &Phone, key: &str, root: bool) -> wire::RoomShown {
    let answer = phone
        .driver
        .handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    tab: "home".to_owned(),
                    root,
                    ..Default::default()
                })),
            })),
        })
        .expect("the room opens");
    let Some(wire::response::Kind::Room(room)) = answer.kind else {
        panic!("a room request answered {:?}", answer.kind);
    };
    room.shown[0].clone()
}

#[test]
fn a_room_opened_before_the_launch_binds_the_vault_survives_the_binding() {
    let dir = scratch();
    lay_down(&dir, "a", "A");
    let mut phone = returning_phone(&dir);
    rooms_on(&phone);
    open(&phone, "home", true);
    assert_eq!(open(&phone, "settings", false), 2);
    phone.launch();
    phone.driver.pump(Duration::from_millis(800));
    assert_eq!(
        open(&phone, "settings", false),
        3,
        "the launch binding re-rooted Home over a room opened before it"
    );
}

fn state(shown: &wire::RoomShown) -> &wire::room::State {
    shown
        .room
        .as_ref()
        .and_then(|room| room.state.as_ref())
        .expect("a room has a state")
}

#[test]
fn a_room_opened_before_the_vault_is_loading_and_is_read_when_the_vault_arrives() {
    let dir = scratch();
    lay_down(&dir, "a", "A");
    let mut phone = returning_phone(&dir);
    rooms_on(&phone);
    open(&phone, "home", true);
    let early = shown(&phone, "notes", false);
    assert!(
        matches!(state(&early), wire::room::State::Loading(_)),
        "{early:?}"
    );
    phone.launch();
    phone.driver.pump(Duration::from_millis(800));
    let late = phone
        .driver
        .rooms
        .iter()
        .rfind(|room| room.instance == early.instance)
        .expect("the room is drawn again when the vault arrives");
    assert!(
        matches!(state(late), wire::room::State::Ready(_)),
        "{late:?}"
    );
}

#[test]
fn a_real_switch_between_two_vaults_still_resets_every_room() {
    let dir = scratch();
    let a = lay_down(&dir, "a", "A");
    let b = lay_down(&dir, "b", "B");
    let mut phone = returning_phone(&dir);
    phone.record_index(&a, 0);
    phone.record_index(&b, 1);
    rooms_on(&phone);
    phone.launch();
    phone.driver.pump(Duration::from_millis(800));
    open(&phone, "home", true);
    assert_eq!(open(&phone, "settings", false), 2);
    let other = if phone.holdings().foreground == a {
        &b
    } else {
        &a
    };
    assert!(phone.shelf.bring_to_front(other));
    phone.driver.pump(Duration::from_millis(800));
    assert_eq!(
        open(&phone, "settings", false),
        2,
        "a switch to another vault kept the rooms of the first"
    );
}

#[test]
fn a_view_chosen_on_this_phone_counts_in_a_room_opened_before_the_vault() {
    let dir = scratch();
    lay_down(&dir, "a", "A");
    let file = dir
        .join("a")
        .join(centraid_screens::vault::files::VAULT_FILE);
    let vault = Core::open(CoreConfig::new(file)).expect("opens");
    let event = json!({ "title": "Dentist", "starts": "2026-11-26T09:00", "ends": "2026-11-26T10:00",
        "timing": "floating" });
    vault
        .command("event.propose", &event, "dentist")
        .expect("the event is kept");
    vault
        .device()
        .expect("a device store")
        .put("view.calendar", r#"{"v":1,"lens":"month"}"#)
        .expect("the view is kept");
    vault.close();
    vault.close_file().expect("the file closes whole");

    let mut phone = returning_phone(&dir);
    rooms_on(&phone);
    open(&phone, "home", true);
    let early = shown(&phone, "calendar", false);
    phone.launch();
    phone.driver.pump(Duration::from_millis(800));
    let late = phone
        .driver
        .rooms
        .iter()
        .rfind(|room| room.instance == early.instance)
        .expect("the room is drawn again when the vault arrives");
    let wire::room::State::Ready(ready) = state(late) else {
        panic!("{late:?}");
    };
    let view = ready.blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid.view()),
        _ => None,
    });
    assert_eq!(view, Some(wire::RoomCalendarView::Month));
}

fn backup_notice(
    driver: &centraid_screens::testing::Driver,
    target: &centraid_core::Handle,
) -> wire::PendingNotification {
    use centraid_screens::kit::permission::{Channel, ExtraNotice, Offer};
    target.attach_notify(Arc::new(
        centraid_screens::room::notify_words::Catalogue::default(),
    ));
    target
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
                kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                    pending_cap: 64,
                    button_cap: 4,
                    zone: "UTC".to_owned(),
                    locale: "en".to_owned(),
                    ..Default::default()
                })),
            })),
        })
        .expect("notification launch");
    driver.with_ctx(|ctx| {
        let offer = Offer {
            notices: vec![ExtraNotice {
                id: "backup-stale:local".to_owned(),
                channel: Channel::Backup,
                fire_at_ms: ctx.now_ms().expect("clock") + 3_600_000,
                title: "Backup is behind".to_owned(),
                body: "Open Backup".to_owned(),
                opens: centraid_screens::backup::routes::home(),
            }],
            wanted: Vec::new(),
        };
        ctx.alerts().offer(ctx, "backup-route-test", offer);
    });
    for _ in 0..100 {
        let event = driver
            .handle
            .next_event(Duration::from_secs(2))
            .expect("event")
            .expect("backup schedule");
        if let Some(wire::event::Kind::Notify(schedule)) = event.kind
            && let Some(notice) = schedule.all.into_iter().find(|n| n.channel_id == "backup")
        {
            return notice;
        }
    }
    panic!("backup notice missing");
}

#[test]
fn backup_alert_opens_the_native_backup_screen_only_for_the_current_owner() {
    let dir = scratch();
    let mut phone = Phone::standard(&dir);
    phone.keep_seed();
    rooms_on(&phone);
    phone.launch();
    let first = phone.shelf.found(None, "One");
    phone.apply(&first.writes);
    let a = phone.holdings().foreground;
    let second = phone.shelf.found(None, "Two");
    phone.apply(&second.writes);
    let b = phone.holdings().foreground;
    assert_ne!(a, b);
    let target = phone.shelf.foreground_core().expect("active vault");
    let notice = backup_notice(&phone.driver, &target);
    let owner = target.device_vault_id();
    assert_eq!(notice.owner_vault_id, owner);
    let link = centraid_core::device::open_url::backup_home_owned(&owner);
    assert_eq!(notice.open_url, link);
    let launch = |url: &str, envelope: &str| {
        phone.driver.handle.call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    deep_link: url.to_owned(),
                    owner_vault_id: envelope.to_owned(),
                    tab: "home".to_owned(),
                    ..Default::default()
                })),
            })),
        })
    };
    let verify = || {
        let response = launch(&notice.open_url, &notice.owner_vault_id).expect("owner tap");
        let Some(wire::response::Kind::Room(result)) = response.kind else {
            panic!("room response")
        };
        let screen = result
            .effects
            .iter()
            .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::OpenScreen(_))))
            .expect("opens a native screen");
        let Some(wire::shell_effect::Kind::OpenScreen(open)) = &screen.kind else {
            unreachable!()
        };
        assert_eq!(open.route, Some(centraid_screens::backup::routes::home()));
        assert_eq!(
            result.shown.last().unwrap().instance,
            screen.effect_id >> 32
        );
        screen.effect_id
    };
    let cold = verify();
    let settings = shown(&phone, "settings", false);
    let warm = verify();
    assert_ne!(cold, warm);
    assert_eq!(warm >> 32, settings.instance);
    assert!(launch("centraid://open/backup", "").is_err());
    assert!(launch(&link, &a).is_err());
    assert!(phone.shelf.bring_to_front(&a));
    assert!(launch(&link, &notice.owner_vault_id).is_err());
    assert!(launch(&link, "").is_err());
}

#[test]
fn a_single_vault_still_schedules_a_backup_alert_with_its_own_tap_target() {
    let driver = centraid_screens::testing::Driver::keyed(centraid_screens::standard());
    let owner = driver.handle.device_vault_id();
    let notice = backup_notice(&driver, &driver.handle);
    assert_eq!(notice.owner_vault_id, owner);
    assert_eq!(
        notice.open_url,
        centraid_core::device::open_url::backup_home_owned(&owner)
    );
}
