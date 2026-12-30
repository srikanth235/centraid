//! One Locker journey: a closed Locker draws no secret, however it is reached, and one that was
//! open draws none again once the app leaves the foreground. What the lock and its idle limit do
//! is tested in `crates/core/tests/suite/locker_session.rs`.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_screens::room::snapshot;
use centraid_vault::clock::FixedClock;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    NOW, add_login, background, cancelled, change_flag, command, first, foreground, lifecycle,
    open, owner_answer, owner_prompt, passed, phone, phone_at, reader, refused, room_call, tap,
    text, unlock_wall,
};

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const SECRET: &str = "never-render-this-secret";

#[test]
fn the_minute_delay_preserves_the_session_but_never_reuses_a_covered_room() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "locker-return", clock.clone());
    let settings = open(&handle, "settings", true);
    super::room_support::change_option(&handle, settings.instance, "choice/locker-lock", "minute");
    handle.locker_unlock().expect("unlock to seed");
    let field = field_id_of(ITEM, "password");
    add_login(&handle, ITEM, "Ticket", &field, SECRET);
    open(&handle, "locker", true);
    let detail = open(&handle, &format!("locker/item/{ITEM}"), false);
    let mut shown = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(text(&shown).contains(SECRET));
    for elapsed in [2_000, 59_999] {
        let away = background(&handle);
        assert!(away.secure_epoch > shown.secure_epoch);
        assert!(!format!("{away:?}").contains(SECRET));
        clock.advance_ms(elapsed);
        let returned = first(foreground(&handle));
        assert!(handle.locker_unlocked());
        assert!(returned.secure_epoch >= away.secure_epoch);
        assert!(returned.revision > shown.revision);
        assert_eq!(returned.instance, detail.instance);
        assert!(text(&returned).contains("Ticket"));
        assert!(!text(&returned).contains(SECRET));
        shown = returned;
    }
    background(&handle);
    clock.advance_ms(59_000);
    let away = background(&handle);
    clock.advance_ms(1_000);
    let wall = first(foreground(&handle));
    assert!(!handle.locker_unlocked());
    assert!(wall.secure_epoch > away.secure_epoch);
    assert_eq!(wall.room.as_ref().expect("wall").key, "locker");
    assert!(!text(&wall).contains("Ticket"));
    assert!(!text(&wall).contains(SECRET));
}

#[test]
fn editing_a_title_restarts_locker_idle_but_replayed_input_and_clock_ticks_do_not() {
    use super::room_support::change_text;
    use wire::room_lifecycle::Phase;

    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "locker-edit-idle", clock.clone());
    handle.locker_unlock().expect("unlock");
    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    clock.advance_ms(299_000);
    let draft = "Weekend pass";
    let typing = change_text(&handle, form.instance, "field/title", draft);
    assert_eq!(typing.locks_in_ms, 300_000);
    clock.advance_ms(1_000);
    assert_eq!(lifecycle(&handle, Phase::Idle).locks_in_ms, 299_000);
    clock.advance_ms(298_999);
    let replay = change_text(&handle, form.instance, "field/title", draft);
    assert_eq!(replay.locks_in_ms, 1);
    clock.advance_ms(1);
    let wall = first(lifecycle(&handle, Phase::Idle));
    assert!(!handle.locker_unlocked());
    assert_eq!(wall.room.as_ref().expect("wall").key, "locker");
    assert!(!text(&wall).contains(draft));
    let _ = unlock_wall(&handle, &wall, passed());
    assert!(!text(&open(&handle, "locker/new", false)).contains(draft));
}

#[test]
fn a_manual_save_counts_as_use_but_closed_forms_and_expired_sessions_stay_closed() {
    use super::room_support::{change_text, change_text_seq};
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "locker-save-idle", clock.clone());
    handle.locker_unlock().expect("unlock");
    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    change_text(&handle, form.instance, "field/title", "Weekend pass");
    clock.advance_ms(299_000);
    let saved = tap(&handle, form.instance, "form/save");
    assert_eq!(saved.locks_in_ms, 300_000);
    clock.advance_ms(299_999);
    let stale = change_text_seq(&handle, form.instance, "field/title", 2, "Late");
    assert!(stale.shown.is_empty());
    assert_eq!(stale.locks_in_ms, 1);
    let next = open(&handle, "locker/new", false);
    clock.advance_ms(1);
    let late = change_text(&handle, next.instance, "field/title", "Expired draft");
    assert!(!handle.locker_unlocked());
    assert_eq!(late.locks_in_ms, 0);
    assert_eq!(late.shown.len(), 1);
    assert_eq!(late.shown[0].room.as_ref().expect("wall").key, "locker");
    assert!(
        late.shown
            .iter()
            .all(|page| !text(page).contains("Expired draft"))
    );
}

#[test]
fn activity_outside_locker_does_not_extend_its_session() {
    use wire::room_lifecycle::Phase;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "locker-away-idle", clock.clone());
    handle.locker_unlock().expect("unlock");
    let notes = open(&handle, "notes", true);
    clock.advance_ms(299_000);
    let opened = tap(&handle, notes.instance, "header/add");
    assert!(!opened.shown.is_empty());
    assert_eq!(opened.locks_in_ms, 1_000);
    clock.advance_ms(1_000);
    assert_eq!(lifecycle(&handle, Phase::Idle).locks_in_ms, 0);
    assert!(!handle.locker_unlocked());
}

#[test]
fn an_open_page_left_alone_is_locked_when_its_time_is_up() {
    use wire::room_lifecycle::Phase;
    use wire::room_request::Kind;

    let progress = || Kind::Progress(wire::RoomDownloadProgress::default());
    for ask in [
        (|handle: &_| lifecycle(handle, Phase::Idle)) as fn(&_) -> _,
        |handle: &_| {
            room_call(
                handle,
                Kind::Progress(wire::RoomDownloadProgress::default()),
            )
        },
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = Arc::new(FixedClock::at(NOW));
        let handle = phone_at(dir.path(), "locker-left-open", clock.clone());
        handle.locker_unlock().expect("unlock to seed");
        let field = field_id_of(ITEM, "password");
        add_login(&handle, ITEM, "GitHub", &field, SECRET);
        open(&handle, "locker", true);
        let page = open(&handle, &format!("locker/item/{ITEM}"), false);
        let revealed = tap(&handle, page.instance, &format!("field/{field}/reveal"));
        assert!(text(&first(revealed.clone())).contains(SECRET));

        let early = room_call(&handle, progress());
        assert!(early.shown.is_empty(), "nothing changes while time is left");
        clock.advance_ms(i64::try_from(early.locks_in_ms).expect("a wait"));

        let due = ask(&handle);
        assert_eq!(due.locks_in_ms, 0, "a locked Locker has no time left");
        let [wall] = due.shown.as_slice() else {
            panic!("only the wall is drawn: {:?}", due.shown);
        };
        assert_eq!(wall.room.as_ref().expect("room").key, "locker");
        assert!(!text(wall).contains("GitHub"));
    }
}

#[test]
fn a_closed_locker_draws_no_secret_and_an_open_one_draws_none_after_leaving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-journey");
    handle.locker_unlock().expect("unlock to seed");
    let field = field_id_of(ITEM, "password");
    add_login(&handle, ITEM, "GitHub", &field, SECRET);
    handle.locker_lock().expect("lock");

    let wall = open(&handle, "locker", true);
    let room = wall.room.as_ref().expect("room");
    assert!(
        room.secure && room.search.is_none(),
        "the wall is secure and unsearchable"
    );
    snapshot::assert_room("locker_locked", room);
    let deep = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert_eq!(
        deep.room.as_ref().unwrap().key,
        "locker",
        "a deep link lands on the wall"
    );
    assert!(!format!("{deep:?}").contains("GitHub"));

    let wall = open(&handle, "locker", true);
    for answer in [refused(), cancelled()] {
        let still = unlock_wall(&handle, &wall, answer);
        assert!(still.room.as_ref().unwrap().secure);
        assert!(
            !text(&still).contains("GitHub"),
            "a refused or cancelled check shows nothing"
        );
    }

    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());
    let detail = open(&handle, &format!("locker/item/{ITEM}"), false);
    assert!(
        !text(&detail).contains(SECRET),
        "a secret stays masked until revealed"
    );
    let revealed = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(text(&revealed).contains(SECRET));

    let left = background(&handle);
    assert!(
        !format!("{left:?}").contains(SECRET),
        "backgrounding wipes the revealed value from every room"
    );
    let back = foreground(&handle);
    assert!(back.shown.iter().all(|shown| !text(shown).contains(SECRET)));
    let gated = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert_eq!(
        gated.room.as_ref().unwrap().key,
        "locker",
        "reopening waits for a fresh check"
    );
    assert!(!format!("{gated:?}").contains(SECRET));
}

#[test]
fn the_login_editor_lists_its_fields_in_the_boards_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-editor");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "GitHub",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());

    let editor = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    let room = editor.room.as_ref().expect("room");
    assert!(room.secure);
    assert_eq!(
        super::locker_form::labels(&editor),
        [
            "Title",
            "Username",
            "Password",
            "Address",
            "One-time code",
            "Recovery codes",
            "Notes",
            "Website matching",
            "Ask before showing",
            "Tags",
            "Mark as compromised",
        ]
    );
    assert!(!format!("{room:?}").contains(SECRET));

    super::room_support::change_text(&handle, editor.instance, "field/title", "GitLab");
    let asked = first(tap(&handle, editor.instance, "form/cancel"));
    assert!(
        text(&asked).contains("Discard changes?"),
        "{}",
        text(&asked)
    );
}

fn ready_blocks(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    &ready.blocks
}

#[test]
fn the_first_use_pages_count_no_steps_and_say_what_locker_keeps() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-first-use");
    let wall = open(&handle, "locker", true);
    assert!(!text(&wall).contains("Step"), "{}", text(&wall));
    let home = unlock_wall(&handle, &wall, passed());
    assert!(!text(&home).contains("Step"), "{}", text(&home));
    let header = home.room.as_ref().unwrap().header.as_ref().unwrap();
    assert_eq!(header.subtitle, "Unlocked · locks after 5 minutes idle");
    let empty = ready_blocks(&home)
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Empty(empty)) => Some(empty),
            _ => None,
        })
        .expect("the first item card");
    assert_eq!(
        empty.title,
        "Keep a password, a card, a Wi\u{2011}Fi network or a code."
    );
    assert!(empty.body.is_empty());
    assert_eq!(empty.action.as_ref().unwrap().label, "Add item");
}

#[test]
fn removing_the_android_screen_lock_drops_the_locker_session_even_with_a_grace_period() {
    use wire::room_request::Kind;
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-credential-removed");
    let settings = open(&handle, "settings", true);
    super::room_support::change_option(&handle, settings.instance, "choice/locker-lock", "minute");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Ticket",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    let items = first(room_call(
        &handle,
        Kind::Open(wire::RoomOpen {
            key: "locker".into(),
            tab: "home".into(),
            root: true,
            platform: "android".into(),
            biometry: "passcode".into(),
            ..Default::default()
        }),
    ));
    assert!(text(&items).contains("Ticket"));
    open(&handle, &format!("locker/item/{ITEM}"), false);
    background(&handle);
    assert!(handle.locker_unlocked());
    let wall = first(room_call(
        &handle,
        Kind::Lifecycle(wire::RoomLifecycle {
            phase: wire::room_lifecycle::Phase::Foreground as i32,
            biometry: "unsecured".into(),
        }),
    ));
    assert!(!handle.locker_unlocked());
    assert!(!text(&wall).contains("Ticket"));
    assert!(text(&wall).contains("wall/settings"));
}

#[test]
fn android_screen_lock_setup_never_unlocks_and_rechecks_after_settings() {
    use wire::room_request::Kind;
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-settings");
    let mut wall = first(room_call(
        &handle,
        Kind::Open(wire::RoomOpen {
            key: "locker".into(),
            tab: "home".into(),
            root: true,
            platform: "android".into(),
            biometry: "unsecured".into(),
            ..Default::default()
        }),
    ));
    for credential in ["unsecured", "passcode"] {
        assert!(wall.room.as_ref().expect("wall").secure);
        assert!(text(&wall).contains("Open screen lock settings"));
        assert!(!text(&wall).contains("wall/unlock"));
        let settings = tap(&handle, wall.instance, "wall/settings");
        assert!(matches!(&settings.effects[..],
            [wire::ShellEffect {kind: Some(wire::shell_effect::Kind::OpenSettings(request)), ..}]
            if request.system == "screen_lock" && !request.choose));
        background(&handle);
        let response = room_call(
            &handle,
            Kind::Lifecycle(wire::RoomLifecycle {
                phase: wire::room_lifecycle::Phase::Foreground as i32,
                biometry: credential.to_owned(),
            }),
        );
        assert!(owner_prompt(&response).is_none());
        wall = first(response);
        assert!(!handle.locker_unlocked());
    }
    assert!(!text(&wall).contains("wall/settings"));
    assert!(text(&wall).contains("Confirm it’s you"));
    let ask = tap(&handle, wall.instance, "wall/unlock");
    let effect = owner_prompt(&ask).expect("setup still requires confirmation");
    let shown = first(owner_answer(&handle, wall.instance, effect, cancelled()));
    assert!(!handle.locker_unlocked());
    assert!(text(&shown).contains("wall/unlock"));
}

#[test]
fn a_phone_without_a_passcode_says_so_once_on_the_wall() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-no-passcode");
    let wall = open(&handle, "locker", true);
    let ask = tap(&handle, wall.instance, "wall/unlock");
    let effect = owner_prompt(&ask).expect("unlock asks the phone owner");
    let answered = owner_answer(
        &handle,
        wall.instance,
        effect,
        wire::ShellOwner {
            no_passcode: true,
            ..Default::default()
        },
    );
    let shown = first(answered);
    let sentence = "Set a passcode on this phone to open Locker.";
    assert_eq!(
        text(&shown).matches(sentence).count(),
        1,
        "{}",
        text(&shown)
    );
    assert!(
        shown.room.as_ref().unwrap().status_line.is_none(),
        "no second line in the status bar"
    );
}

#[test]
fn the_export_page_warns_in_amber_and_holds_one_card_of_what_leaves_the_format_and_where() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-export");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "GitHub",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());
    let export = open(&handle, "locker/export", false);
    let blocks = ready_blocks(&export);
    let Some(wire::room_block::Kind::Banner(notice)) = blocks[0].kind.as_ref() else {
        panic!("the notice leads: {}", text(&export));
    };
    assert_eq!(notice.tone, wire::RoomTone::Warning as i32);
    assert_eq!(notice.icon, "AlertCircle");
    assert_eq!(
        notice.title,
        "This file is not encrypted. Anything that opens it can read it."
    );
    let Some(wire::room_block::Kind::Facts(card)) = blocks[1].kind.as_ref() else {
        panic!("one card follows: {}", text(&export));
    };
    let lines: Vec<(&str, &str, bool)> = card
        .facts
        .iter()
        .map(|fact| {
            (
                fact.label.as_str(),
                fact.value.as_str(),
                !fact.note.is_empty(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("What leaves", "1 item", true),
            ("Format", "JSON", false),
            ("Where", "Where you choose", true),
        ]
    );
    assert!(
        card.facts[0]
            .note
            .contains("Passkey keys and the files you added stay out."),
        "{}",
        card.facts[0].note
    );
    let room = export.room.as_ref().unwrap();
    assert_eq!(room.foot.as_ref().unwrap().label, "Write the file");
    assert_eq!(
        room.foot_caption,
        "Confirm it\u{2019}s you, then choose where to save."
    );
    assert!(!format!("{export:?}").contains(SECRET));
}

#[test]
fn a_starred_item_wears_its_star_beside_the_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-star");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "GitHub",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    let star = |item: &str| {
        super::room_support::command(
            &handle,
            "flag.set",
            serde_json::json!({ "flag": "starred", "ids": [item] }),
            "star-it",
        )
    };
    let hero = |shown: &wire::RoomShown| {
        ready_blocks(shown)
            .iter()
            .find_map(|block| match &block.kind {
                Some(wire::room_block::Kind::Hero(hero)) => Some(hero.starred.clone()),
                _ => None,
            })
            .expect("the hero")
    };
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());
    assert_eq!(
        hero(&open(&handle, &format!("locker/item/{ITEM}"), false)),
        ""
    );
    star(ITEM);
    assert_eq!(
        hero(&open(&handle, &format!("locker/item/{ITEM}"), false)),
        "Starred"
    );
}

#[test]
fn a_card_expiry_is_worded_as_the_card_shows_it_and_can_be_reminded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-expiry");
    handle.locker_unlock().expect("unlock to seed");
    command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": ITEM,
            "type": "card",
            "title": "Travel card",
            "fields": [{ "field_key": "expiry", "value": "2027-08" }]
        }),
        "seed-card",
    );
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    let home = unlock_wall(&handle, &wall, passed());

    let list = first(tap(&handle, home.instance, "tile/cards"));
    assert!(
        text(&list).contains("Card · Expires 08/27"),
        "{}",
        text(&list)
    );
    let detail = open(&handle, &format!("locker/item/{ITEM}"), false);
    assert!(text(&detail).contains("08/27"), "{}", text(&detail));
    assert!(!text(&detail).contains("2027-08"), "{}", text(&detail));

    let editor = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    assert!(text(&editor).contains("08/27"), "{}", text(&editor));
    change_flag(&handle, editor.instance, "field/remind:expiry", true);
    tap(&handle, editor.instance, "form/save");
    let field = field_id_of(ITEM, "expiry");
    assert_eq!(reminded(&handle), [(field.clone(), 0)]);
    let alerts = open(&handle, "locker/alerts", false);
    assert!(
        text(&alerts).contains("An item shows here once its reminder is due."),
        "{}",
        text(&alerts)
    );

    let editor = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
    change_flag(&handle, editor.instance, "field/remind:expiry", false);
    tap(&handle, editor.instance, "form/save");
    assert!(reminded(&handle).is_empty());
}

fn reminded(handle: &centraid_core::Handle) -> Vec<(String, i64)> {
    reader(handle)
        .run(
            &centraid_domain::apps::locker::EXPIRY_ALERTS,
            &centraid_domain::read::Args::new().text("today", "9999-12-31"),
        )
        .expect("expiry alerts")
        .rows
        .into_iter()
        .map(|row| (row.field_id, row.offset_min))
        .collect()
}

#[test]
fn expiry_alerts_name_what_is_due_soonest_first_and_a_tap_opens_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-expiry");
    let card = |digit: char, title: &str, expiry: &str, leads: &[i64]| {
        let id = format!("{}{digit}", &ITEM[..ITEM.len() - 1]);
        command(
            &handle,
            "locker.add_item",
            json!({ "item_id": id, "type": "card", "title": title,
                    "fields": [{ "field_key": "expiry", "value": expiry }] }),
            title,
        );
        for lead in leads {
            command(
                &handle,
                "reminder.add",
                json!({ "entity_id": id, "field_id": field_id_of(&id, "expiry"), "offset_min": lead }),
                &format!("{title}-{lead}"),
            );
        }
        id
    };
    handle.locker_unlock().expect("unlock to seed");
    let travel = card('2', "Travel card", "2026-11", &[0, 10_080]);
    card('3', "Old card", "2025-10", &[0]);
    card('4', "Far card", "2028-08", &[0, 10_080]);
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());

    let alerts = open(&handle, "locker/alerts", false);
    let rendered = text(&alerts);
    let rows: Vec<&str> = rendered
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("row "))
        .collect();
    assert_eq!(rows.len(), 2, "{rendered}");
    assert!(
        rows[0].contains("Old card") && rows[0].contains("Expired 31 Oct 2025"),
        "{rendered}"
    );
    assert!(
        rows[1].contains("Travel card") && rows[1].contains("Expires Mon 30 Nov\""),
        "{rendered}"
    );
    let row = rows[1]
        .split_whitespace()
        .find_map(|word| word.strip_prefix('#'))
        .expect("a selector");
    let sheet = first(tap(&handle, alerts.instance, &format!("{row}/snooze")));
    assert!(super::room_support::key_of(&sheet).starts_with(&format!("locker/snooze/{travel}/")));
    assert!(sheet.room.as_ref().expect("a room").secure);
    let snoozed = tap(&handle, sheet.instance, "snooze/tomorrow");
    let snoozed = text(snoozed.shown.last().expect("the alerts again"));
    assert!(
        snoozed.contains("Alert snoozed until") && snoozed.contains(" · Snoozed"),
        "{snoozed}"
    );
    let opened = first(tap(&handle, alerts.instance, row));
    assert_eq!(
        super::room_support::key_of(&opened),
        format!("locker/item/{travel}")
    );
}

#[test]
fn a_locker_search_that_finds_nothing_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-search");
    handle.locker_unlock().expect("unlock to seed");
    command(
        &handle,
        "locker.add_item",
        json!({ "item_id": ITEM, "type": "login", "title": "GitHub" }),
        "github",
    );
    let found = super::search_rows::searched(&handle, "locker", "gi");
    assert!(
        found.contains("row #search/hit") && !found.contains("Nothing matches"),
        "{found}"
    );
    let (_, page) = found.split_once("\n  ready").expect("results");
    assert!(
        !page.contains("Locker"),
        "the page's title has said it: {page}"
    );
    let missed = super::search_rows::searched(&handle, "locker", "xyz");
    assert!(
        missed.contains("No matches") && missed.contains("Nothing matches “xyz”."),
        "{missed}"
    );
    assert!(!missed.contains("Ask about"), "{missed}");
}

#[test]
fn a_status_read_that_notices_expiry_before_the_next_edit_also_retires_the_form() {
    use super::room_support::change_text;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "locker-expired-before-edit", clock.clone());
    handle.locker_unlock().expect("unlock");
    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    clock.advance_ms(300_000);
    assert!(!handle.locker_unlocked());
    let late = change_text(&handle, form.instance, "field/title", "Expired draft");
    assert_eq!(late.locks_in_ms, 0);
    assert!(
        late.shown
            .iter()
            .all(|page| !text(page).contains("Expired draft"))
    );
    assert_eq!(late.shown.len(), 1);
    assert_eq!(late.shown[0].room.as_ref().expect("wall").key, "locker");
}

#[test]
fn an_item_with_more_than_fifty_tags_can_still_be_read_and_edited_behind_the_lock() {
    use super::room_support::change_text;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-tags");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Private item",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    let route = format!("locker/item/{ITEM}");
    let edit = format!("{route}/edit");
    open(&handle, "locker", true);
    let form = open(&handle, &edit, false);
    let mut tags: Vec<_> = (0..51).map(|n| n.to_string()).collect();
    change_text(&handle, form.instance, "field/tags", &tags.join(","));
    tap(&handle, form.instance, "form/save");
    tags.sort();
    let detail = open(&handle, &route, false);
    assert!(detail.room.as_ref().expect("detail").secure);
    assert!(
        text(&detail).contains(&tags.join(" · ")),
        "{}",
        text(&detail)
    );
    assert!(!text(&detail).contains(SECRET));
    let editor = open(&handle, &edit, false);
    assert!(editor.room.as_ref().expect("editor").secure);
    assert!(
        text(&editor).contains(&tags.join(", ")),
        "{}",
        text(&editor)
    );
    assert!(!text(&editor).contains(SECRET));
    change_text(&handle, editor.instance, "field/title", "Edited item");
    tap(&handle, editor.instance, "form/save");
    let updated = text(&open(&handle, &route, false));
    assert!(updated.contains("Edited item") && updated.contains(&tags.join(" · ")));
    handle.locker_lock().expect("lock");
    let wall = open(&handle, &route, true);
    assert!(text(&wall).contains("Locker is locked"));
    assert!(!text(&wall).contains(&tags.join(" · ")));
    assert!(!text(&wall).contains(SECRET));
}

#[test]
fn editing_the_first_locker_tag_never_truncates_untouched_labels() {
    use super::room_support::change_text;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-tag-spacing");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Private item",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    open(&handle, "locker", true);
    let route = format!("locker/item/{ITEM}");
    let edit = format!("{route}/edit");
    let form = open(&handle, &edit, false);
    let mut tags: Vec<_> = (0..50).map(|n| format!("{n:03}")).collect();
    let typed = tags.join(",");
    assert_eq!(typed.len(), 199);
    change_text(&handle, form.instance, "field/tags", &typed);
    tap(&handle, form.instance, "form/save");

    let editor = open(&handle, &edit, false);
    assert!(text(&editor).contains(&typed));
    let cut = first(change_text(
        &handle,
        editor.instance,
        "field/tags",
        &format!("XX{typed}"),
    ));
    assert!(text(&cut).contains("Cut to 200 characters"));
    super::room_support::change_text_seq(
        &handle,
        editor.instance,
        "field/tags",
        2,
        &typed.replacen("000", "AAA", 1),
    );
    tap(&handle, editor.instance, "form/save");
    tags[0] = "AAA".to_owned();
    tags.sort();
    let updated = text(&open(&handle, &route, false));
    assert!(updated.contains(&tags.join(" · ")), "{updated}");
}

#[test]
fn editing_the_title_or_a_single_tag_keeps_an_oversized_existing_locker_tag_set() {
    use super::room_support::change_text;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-extra-tags");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Private item",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    let mut tags: Vec<_> = (0..51).map(|n| format!("Legacy {n:02}")).collect();
    assert!(tags.join(",").len() > 200);
    for tag in &tags {
        command(&handle, "tag.add", json!({"ids":[ITEM],"label":tag}), tag);
    }
    open(&handle, "locker", true);
    let route = format!("locker/item/{ITEM}");
    let editor = open(&handle, &format!("{route}/edit"), false);
    change_text(&handle, editor.instance, "field/title", "New title");
    tap(&handle, editor.instance, "form/save");
    let after = text(&open(&handle, &route, false));
    assert!(after.contains("New title"));
    assert!(after.contains(&tags.join(" · ")));
    assert!(!after.contains(SECRET));

    let editor = open(&handle, &format!("{route}/edit"), false);
    tags[0] = "Legacy 0A".to_owned();
    change_text(&handle, editor.instance, "field/tags", &tags.join(","));
    tap(&handle, editor.instance, "form/save");
    tags.sort();
    let edited = text(&open(&handle, &route, false));
    assert!(edited.contains(&tags.join(" · ")), "{edited}");

    let editor = open(&handle, &format!("{route}/edit"), false);
    let longer = format!("X{}", tags.join(","));
    let cut = first(change_text(&handle, editor.instance, "field/tags", &longer));
    assert!(
        text(&cut).contains("Cut to 509 characters"),
        "{}",
        text(&cut)
    );
    tap(&handle, editor.instance, "form/save");
    let after = text(&open(&handle, &route, false));
    assert!(after.contains(&tags.join(" · ")));
}

#[test]
fn equivalent_locker_tag_spellings_keep_the_same_assignments() {
    use super::room_support::change_text;
    use centraid_domain::{apps::locker::ITEM_TAGS, read::Args};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-equivalent");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Private item",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    open(&handle, "locker", true);
    let edit = format!("locker/item/{ITEM}/edit");
    let save = |labels: &str| {
        let editor = open(&handle, &edit, false);
        assert!(editor.room.as_ref().expect("editor").secure);
        change_text(&handle, editor.instance, "field/tags", labels);
        tap(&handle, editor.instance, "form/save");
        reader(&handle)
            .run(&ITEM_TAGS, &Args::new().text("id", ITEM))
            .expect("item tags")
            .rows
    };
    let original = save("A-B, Café");
    assert_eq!(original.len(), 2);
    assert_eq!(save("A_B, Café"), original);
    assert_eq!(save("A-B, CAFE\u{301}"), original);
    assert_eq!(save("a b, A_B, ＣＡＦＥ, Café"), original);
    let changed = save("A_B, a-b, Archive");
    assert_eq!(changed.len(), 2);
    assert!(
        changed
            .iter()
            .any(|tag| tag.title == "A-B" && original.contains(tag))
    );
    assert!(changed.iter().any(|tag| tag.title == "Archive"));
}
