//! Following a phone store over a real core, played as a shell plays it (app-plane §16): a room's
//! tap enrols, triggers carry no data, the shell answers each `store_read` with what the OS said.
//! Every assertion counts reads and permission asks; none measures time.

use std::sync::Arc;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::people as people_reads;
use centraid_domain::read::Args;
use centraid_screens::room::snapshot;

use super::promise_support::read;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

fn phone(dir: &std::path::Path) -> Handle {
    let handle = opened(dir);
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    handle
}

fn opened(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .for_fast_test()
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("follow")),
            ),
    )
    .expect("the core opens");
    centraid_screens::attach(&handle);
    handle
}

struct Shell<'a> {
    handle: &'a Handle,
    reads: u32,
    permission_asks: u32,
    watches: Vec<(String, bool)>,
    watch_refs: Vec<Vec<String>>,
    settings: Vec<String>,
    forgotten: Vec<String>,
    room: Option<wire::RoomShown>,
}

impl<'a> Shell<'a> {
    fn new(handle: &'a Handle) -> Self {
        Self {
            handle,
            reads: 0,
            permission_asks: 0,
            watches: Vec::new(),
            watch_refs: Vec::new(),
            settings: Vec::new(),
            forgotten: Vec::new(),
            room: None,
        }
    }

    fn call(&self, request: wire::FollowRequest) -> wire::FollowResponse {
        match self
            .handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Follow(request)),
            })
            .expect("the follow request answers")
            .kind
        {
            Some(wire::response::Kind::Follow(answer)) => answer,
            other => panic!("not a follow answer: {other:?}"),
        }
    }

    fn verb(&self, verb: wire::FollowVerb, system: &str) -> wire::FollowResponse {
        self.call(wire::FollowRequest {
            verb: verb as i32,
            system: system.to_owned(),
            ..Default::default()
        })
    }

    /// Everything the core pushed since the last look: the reads asked for, in order.
    fn pump(&mut self) -> Vec<wire::ShellEffect> {
        use wire::shell_effect::Kind as K;
        let mut reads = Vec::new();
        loop {
            let event = match self.handle.next_event(Duration::ZERO) {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(error) => panic!("drain the synchronous event queue: {error}"),
            };
            match event.kind {
                Some(wire::event::Kind::Effect(effect)) => match effect.kind.clone() {
                    Some(K::StoreRead(read)) => {
                        self.reads += 1;
                        self.permission_asks += u32::from(read.ask_permission);
                        reads.push(effect);
                    }
                    Some(K::PhoneWatch(watch)) => {
                        self.watches.push((watch.system, watch.on));
                        self.watch_refs.push(watch.folder_refs);
                    }
                    Some(K::OpenSettings(open)) => self.settings.push(open.system),
                    Some(K::ReleaseGrant(release)) => self.forgotten.push(release.r#ref),
                    other => panic!("an effect the follower never asks: {other:?}"),
                },
                Some(wire::event::Kind::Room(shown)) => self.room = Some(*shown),
                _ => {}
            }
        }
        reads
    }

    fn answer(
        &self,
        ask: &wire::ShellEffect,
        grant: wire::FollowGrant,
        input: serde_json::Value,
    ) -> wire::FollowResponse {
        self.call(wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: read_of(ask).system.clone(),
            ask_id: ask.effect_id,
            grant: grant as i32,
            input_json: if input.is_null() {
                String::new()
            } else {
                input.to_string()
            },
            ..Default::default()
        })
    }

    fn tap(&mut self, label: &str) {
        let shown = self.room.clone().expect("a room is open");
        let id = more_rows(shown.room.as_ref().unwrap())
            .into_iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("no More row `{label}` in {:?}", self.labels()))
            .1;
        let again = room_call(
            self.handle,
            wire::room_request::Kind::Send(wire::RoomSend {
                instance: shown.instance,
                event: Some(wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: id,
                        ..Default::default()
                    })),
                }),
            }),
        );
        if let Some(last) = again.into_iter().last() {
            self.room = Some(last);
        }
    }

    fn tap_id(&mut self, id: &str) {
        let shown = self.room.clone().expect("a room is open");
        let again = room_call(
            self.handle,
            wire::room_request::Kind::Send(wire::RoomSend {
                instance: shown.instance,
                event: Some(wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: id.to_owned(),
                        ..Default::default()
                    })),
                }),
            }),
        );
        if let Some(last) = again.into_iter().last() {
            self.room = Some(last);
        }
    }

    fn labels(&self) -> Vec<String> {
        self.room
            .as_ref()
            .and_then(|shown| shown.room.as_ref())
            .map(|room| {
                more_rows(room)
                    .into_iter()
                    .map(|(label, _)| label)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn open(&mut self, key: &str) {
        self.room = Some(
            room_call(
                self.handle,
                wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    tab: key.to_owned(),
                    root: true,
                    ..Default::default()
                }),
            )
            .remove(0),
        );
    }

    fn rendered(&self) -> String {
        snapshot::render(self.room.as_ref().unwrap().room.as_ref().unwrap())
    }
}

fn read_of(effect: &wire::ShellEffect) -> &wire::ShellStoreRead {
    match &effect.kind {
        Some(wire::shell_effect::Kind::StoreRead(read)) => read,
        other => panic!("not a read: {other:?}"),
    }
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    room_answer(handle, kind).shown
}

fn room_answer(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the room call answers")
        .kind
    {
        Some(wire::response::Kind::Room(answer)) => answer,
        other => panic!("not a room answer: {other:?}"),
    }
}

/// The rows of the band's More, or, in Photos, which has no More, of Collections' Utilities.
fn more_rows(room: &wire::Room) -> Vec<(String, String)> {
    if let Some(menu) = room.band.as_ref().and_then(|band| band.more.as_ref()) {
        return menu
            .sections
            .iter()
            .flat_map(|section| section.items.iter())
            .map(|item| (item.label.clone(), item.selector_id.clone()))
            .collect();
    }
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        return Vec::new();
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) if section.heading == "Utilities" => {
                Some(section)
            }
            _ => None,
        })
        .flat_map(|section| section.blocks.iter())
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) => {
                Some((row.title.clone(), row.selector_id.clone()))
            }
            _ => None,
        })
        .collect()
}

fn contacts(names: &[(&str, &str)]) -> serde_json::Value {
    json!({
        "origin": { "ref": "phone", "label": "Phone" },
        "complete": true,
        "records": names.iter().map(|(id, name)| json!({
            "external_id": id, "fields": { "title": name } })).collect::<Vec<_>>(),
    })
}

fn people_enrolled(shell: &mut Shell<'_>) {
    shell.open("people");
    shell.tap("Connect iPhone Contacts");
    let asks = shell.pump();
    assert_eq!(asks.len(), 1);
    shell.answer(
        &asks[0],
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper"), ("c2", "Alan Turing")]),
    );
    shell.pump();
}

#[test]
fn a_tap_asks_the_phone_once_and_a_granted_read_is_followed_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("people");
    assert!(
        shell
            .labels()
            .contains(&"Connect iPhone Contacts".to_owned())
    );

    shell.tap("Connect iPhone Contacts");
    let asks = shell.pump();
    assert_eq!(asks.len(), 1, "one tap, one ask");
    assert!(
        read_of(&asks[0]).ask_permission,
        "the member's tap is the one place the OS is asked"
    );
    assert_eq!((shell.reads, shell.permission_asks), (1, 1));

    let done = shell.answer(
        &asks[0],
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper"), ("c2", "Alan Turing")]),
    );
    assert!(!done.declined && !done.stale, "{done:?}");
    shell.pump();
    assert_eq!(shell.watches, [("contacts".to_owned(), true)]);

    assert!(
        shell.labels().contains(&"iPhone Contacts".to_owned()),
        "a connected store is one row named for it: {:?}",
        shell.labels()
    );
    assert!(
        !shell
            .labels()
            .contains(&"Disconnect iPhone Contacts".to_owned())
    );
    shell.tap("iPhone Contacts");
    let page = shell.rendered();
    assert!(
        page.contains("fact \"Contacts\" \"2\"")
            && page.contains("fact \"Last read\" \"Today · ")
            && page.contains("title=\"iPhone Contacts\" subtitle=\"Connected\"")
            && page.contains("Nothing is sent back")
            && page.contains("Disconnect iPhone Contacts"),
        "the row opens the store's page: what the vault holds, when it was read, the disconnect:\n{page}"
    );
    let status = shell
        .verb(wire::FollowVerb::Status, "contacts")
        .status
        .unwrap();
    assert!(
        status.enrolled && status.read && status.count == 2,
        "{status:?}"
    );

    let people = open_text(&handle, "people");
    assert!(
        people.contains("Grace Hopper") && people.contains("Alan Turing"),
        "{people}"
    );
}

fn open_text(handle: &Handle, key: &str) -> String {
    let shown = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: key.to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0);
    snapshot::render(shown.room.as_ref().unwrap())
}

#[test]
fn background_triggers_read_without_asking_and_a_store_not_enrolled_is_never_read() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);

    assert_eq!(
        shell.verb(wire::FollowVerb::Trigger, "").asked,
        0,
        "nothing enrolled, nothing read"
    );
    assert!(shell.pump().is_empty());
    assert_eq!(shell.reads, 0);

    people_enrolled(&mut shell);
    let (reads, asked_before) = (shell.reads, shell.permission_asks);
    for _ in 0..3 {
        assert_eq!(
            shell.verb(wire::FollowVerb::Trigger, "").asked,
            1,
            "only the enrolled store"
        );
        let asks = shell.pump();
        assert_eq!(asks.len(), 1);
        assert!(
            !read_of(&asks[0]).ask_permission,
            "a background pass never asks the OS"
        );
        shell.answer(
            &asks[0],
            wire::FollowGrant::Granted,
            contacts(&[("c1", "Grace Hopper")]),
        );
    }
    assert_eq!(shell.reads, reads + 3);
    assert_eq!(
        shell.permission_asks, asked_before,
        "background passes asked 0 times"
    );
}

fn observe(shell: &Shell<'_>, system: &str, grant: wire::FollowGrant) -> wire::FollowResponse {
    shell.call(wire::FollowRequest {
        verb: wire::FollowVerb::ObserveAccess as i32,
        access: [(system.to_owned(), grant as i32)].into_iter().collect(),
        ..Default::default()
    })
}

#[test]
fn current_phone_access_restores_settings_without_enrolling_or_prompting() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    for (system, app) in [
        ("contacts", "people"),
        ("calendar", "calendar"),
        ("reminders", "reminders"),
        ("camera_roll", "photos"),
    ] {
        assert_eq!(observe(&shell, system, wire::FollowGrant::Refused).asked, 0);
        let page = open_text(&handle, app);
        assert!(page.contains("#access/settings"), "{page}");
        assert!(!page.contains(&format!("#first/{app}/action")), "{page}");
        assert_eq!(observe(&shell, system, wire::FollowGrant::Granted).asked, 0);
        let page = open_text(&handle, app);
        assert!(!page.contains("#access/settings"), "{page}");
        assert!(
            !shell
                .verb(wire::FollowVerb::Status, system)
                .status
                .unwrap()
                .enrolled
        );
    }
    assert!(shell.pump().is_empty());
}

#[test]
fn a_refused_card_on_home_opens_its_app_and_only_its_own_key_opens_settings() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    handle
        .command("note.add", &json!({ "title": "Books" }), "begun")
        .expect("added");
    for (system, app) in [
        ("contacts", "people"),
        ("calendar", "calendar"),
        ("reminders", "reminders"),
        ("camera_roll", "photos"),
    ] {
        observe(&shell, system, wire::FollowGrant::Refused);
        shell.open("home");
        let page = snapshot::render(shell.room.as_ref().unwrap().room.as_ref().unwrap());
        assert!(
            page.contains(&format!("settings \"Open Settings\" #tile/{app}/settings")),
            "{page}"
        );
        let instance = shell.room.as_ref().unwrap().instance;
        let tap = |id: String| {
            room_answer(
                &handle,
                wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: id,
                            ..Default::default()
                        })),
                    }),
                }),
            )
        };
        let left = tap(format!("tile/{app}/settings"));
        assert!(
            matches!(
                left.effects[..],
                [wire::ShellEffect { kind: Some(wire::shell_effect::Kind::OpenSettings(ref open)), .. }]
                    if open.system == system
            ),
            "{left:?}"
        );
        let opened = tap(format!("tile/{app}"));
        assert!(opened.effects.is_empty(), "{opened:?}");
        assert_eq!(opened.shown.last().unwrap().room.as_ref().unwrap().key, app);
    }
}

#[test]
fn access_allowed_in_settings_connects_when_the_member_returns() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.verb(wire::FollowVerb::Settle, "contacts");
    let early = shell.pump();
    assert_eq!(early.len(), 1);
    shell.answer(
        &early[0],
        wire::FollowGrant::Refused,
        serde_json::Value::Null,
    );
    assert!(open_text(&handle, "people").contains("#access/settings"));

    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Granted).asked,
        1
    );
    let read = shell.pump();
    assert_eq!(read.len(), 1);
    assert!(!read_of(&read[0]).ask_permission);
    shell.answer(
        &read[0],
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper")]),
    );
    assert!(open_text(&handle, "people").contains("Grace Hopper"));
    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Granted).asked,
        0
    );
}

#[test]
fn a_refusal_outlives_the_app_and_access_allowed_later_connects_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    drop(phone(dir.path()));
    let refused = |system: &str| {
        let handle = opened(dir.path());
        let mut shell = Shell::new(&handle);
        shell.verb(wire::FollowVerb::Enrol, system);
        let ask = shell.pump();
        shell.answer(&ask[0], wire::FollowGrant::Refused, serde_json::Value::Null);
    };
    for system in ["contacts", "health"] {
        refused(system);
        let handle = opened(dir.path());
        let mut shell = Shell::new(&handle);
        let status = shell.verb(wire::FollowVerb::Status, system).status.unwrap();
        assert_eq!(status.blocked(), wire::FollowGrant::Refused, "{system}");
        assert!(!status.enrolled, "{system}");
        assert_eq!(shell.verb(wire::FollowVerb::Trigger, "").asked, 0);
        assert_eq!(
            observe(&shell, system, wire::FollowGrant::Granted).asked,
            1,
            "{system}"
        );
        let read = shell.pump();
        assert!(!read_of(&read[0]).ask_permission, "{system}");
        assert_eq!(
            observe(&shell, system, wire::FollowGrant::Granted).asked,
            0,
            "{system}: one read is enough"
        );
        shell.verb(wire::FollowVerb::Stop, system);
    }
}

#[test]
fn a_permission_the_phone_forgot_can_be_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.verb(wire::FollowVerb::Enrol, "contacts");
    let ask = shell.pump();
    shell.answer(&ask[0], wire::FollowGrant::Refused, serde_json::Value::Null);
    assert!(open_text(&handle, "people").contains("#access/settings"));
    observe(&shell, "contacts", wire::FollowGrant::Unspecified);
    let page = open_text(&handle, "people");
    assert!(!page.contains("#access/settings"), "{page}");
    assert!(page.contains("#first/people/action"), "{page}");
}

#[test]
fn an_empty_photo_library_waits_for_the_first_inventory_before_showing_connection_details() {
    use wire::FollowGrant::{Granted, Limited};
    for grant in [Granted, Limited] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        shell.open("photos");
        shell.tap_id("first/photos/action");
        let on_tap = shell.rendered();
        assert!(on_tap.contains("loading"), "{on_tap}");
        assert!(!on_tap.contains("#first/photos/action"), "{on_tap}");
        let mut ask = shell.pump().remove(0);
        let waiting = open_text(&handle, "photos");
        assert!(waiting.contains("loading"), "{waiting}");
        assert!(!waiting.contains("#first/photos/connection"), "{waiting}");

        observe(&shell, "camera_roll", grant);
        if let Some(replacement) = shell.pump().pop() {
            ask = replacement;
        }
        let granted = open_text(&handle, "photos");
        assert!(!granted.contains("#first/photos/action"), "{granted}");
        assert!(!granted.contains("#first/photos/connection"), "{granted}");
        assert!(!granted.contains("No photos yet"), "{granted}");
        assert_eq!(granted.contains("#access/choose"), grant == Limited);
        let answer = shell.answer(
            &ask,
            grant,
            json!({
                "origin":{"ref":"camera-roll","label":"Photos","cursor":""},
                "records":[],"metadata_only":true,"complete":grant == Granted,"has_more":false
            }),
        );
        assert!(!answer.declined && !answer.stale, "{answer:?}");
        let empty = open_text(&handle, "photos");
        assert!(empty.contains("No photos yet"), "{empty}");
        assert!(empty.contains("#first/photos/connection"), "{empty}");
        assert_eq!(empty.contains("#access/choose"), grant == Limited);
        assert!(!empty.contains("loading"), "{empty}");
    }
}

#[test]
fn a_photo_grant_that_did_not_land_never_leaves_the_library_loading() {
    use wire::FollowGrant::{Cancelled, Refused, Restricted, Unavailable};
    for grant in [Cancelled, Refused, Restricted, Unavailable] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        shell.verb(wire::FollowVerb::Enrol, "camera_roll");
        let ask = shell.pump().remove(0);
        shell.answer(&ask, grant, serde_json::Value::Null);
        let page = open_text(&handle, "photos");
        assert!(!page.contains("loading"), "{grant:?}: {page}");
        assert!(!page.contains("#first/photos/connection"), "{page}");
        assert!(page.contains("#first/photos/also"), "{page}");
        assert_eq!(page.contains("#access/settings"), grant == Refused);
        assert_eq!(
            page.contains("#first/photos/action"),
            matches!(grant, Cancelled | Unavailable)
        );
    }
}

#[test]
fn the_first_import_never_calls_a_library_with_pending_photos_empty() {
    for grant in [wire::FollowGrant::Limited, wire::FollowGrant::Granted] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        shell.verb(wire::FollowVerb::Enrol, "camera_roll");
        let ask = shell.pump();
        shell.answer(
            &ask[0],
            grant,
            json!({
                "origin":{"ref":"camera-roll","label":"Camera roll","cursor":"first"},
                "records":[{"external_id":"photo-1","version_token":"v1","fields":{
                    "media_type":"image/jpeg","form":"image","paired_roles":[
                        {"role":"original","os_ref":"photo-1","media_type":"image/jpeg"}
                    ]}}],"metadata_only":true,"complete":true
            }),
        );
        let page = open_text(&handle, "photos");
        assert!(page.contains("0 of 1"), "{page}");
        assert!(!page.contains("No photos yet"), "{page}");
        assert!(!page.contains("#first/photos/connection"), "{page}");
        if grant == wire::FollowGrant::Limited {
            assert!(page.contains("#access/choose"), "{page}");
        } else {
            assert!(page.contains("loading"), "{page}");
        }
    }
}

#[test]
fn a_library_that_shows_only_the_chosen_photos_offers_to_choose_more() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.verb(wire::FollowVerb::Enrol, "camera_roll");
    let ask = shell.pump();
    shell.answer(
        &ask[0],
        wire::FollowGrant::Limited,
        json!({ "complete": true, "present": [], "changed": [] }),
    );
    let page = open_text(&handle, "photos");
    assert!(
        page.contains("Centraid sees only the photos you chose."),
        "{page}"
    );
    assert!(page.contains("\"Choose photos\" #access/choose"), "{page}");
    assert!(!page.contains("#access/settings"), "{page}");
    assert!(page.contains("No photos yet"), "{page}");

    observe(&shell, "camera_roll", wire::FollowGrant::Granted);
    let page = open_text(&handle, "photos");
    assert!(!page.contains("#access/choose"), "{page}");
    observe(&shell, "camera_roll", wire::FollowGrant::Limited);
    assert!(open_text(&handle, "photos").contains("#access/choose"));
}

#[test]
fn allowing_notifications_takes_the_line_off_a_page_that_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    let said = |permission: wire::NotificationPermission| {
        handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
                    kind: Some(wire::notify_request::Kind::Scheduled(
                        wire::NotificationsScheduled {
                            permission: permission as i32,
                            ..Default::default()
                        },
                    )),
                })),
            })
            .expect("the phone says where alerts stand");
    };
    shell.open("settings");
    assert!(!shell.rendered().contains("Notifications are off"));
    said(wire::NotificationPermission::Denied);
    shell.pump();
    assert!(shell.rendered().contains("Notifications are off"));
    said(wire::NotificationPermission::Granted);
    shell.pump();
    let page = shell.rendered();
    assert!(!page.contains("Notifications are off"), "{page}");
}

#[test]
fn a_permission_refusal_keeps_manual_entry_and_one_settings_action() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    for system in ["contacts", "health"] {
        shell.verb(wire::FollowVerb::Enrol, system);
        let ask = shell.pump();
        shell.answer(&ask[0], wire::FollowGrant::Refused, serde_json::Value::Null);
    }
    for page in [
        "people",
        "people/touch",
        "health",
        "health/trends",
        "health/workouts",
    ] {
        let people = page.starts_with("people");
        let page = open_text(&handle, page);
        if people {
            assert!(page.contains("Access to phone contacts is off."), "{page}");
            let add = page.find("#first/people/also").expect("manual entry");
            assert!(
                add < page.find("#access/settings").expect("settings"),
                "{page}"
            );
        } else {
            assert!(
                page.contains("Centraid can’t see your health data."),
                "{page}"
            );
        }
        assert_eq!(page.matches("#access/settings").count(), 1, "{page}");
        assert!(!page.contains("/action"), "{page}");
    }
}

#[test]
fn the_line_stays_above_what_the_app_already_holds() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    handle
        .command("person.add", &json!({ "title": "Ada Lindell" }), "ada")
        .expect("added");
    observe(&shell, "contacts", wire::FollowGrant::Refused);
    let page = open_text(&handle, "people");
    let (line, ada) = (
        page.find("Access to phone contacts is off. People you add here stay visible.")
            .expect("the line"),
        page.find("Ada Lindell").expect("the person"),
    );
    assert!(line < ada, "{page}");
    let store = open_text(&handle, "follow/store/contacts");
    assert!(store.contains("subtitle=\"Not connected\""), "{store}");
    assert!(
        store.contains("fact \"Contacts\"") && !store.contains("come in"),
        "what is here stays listed, and nothing is said to come in: {store}"
    );
    observe(&shell, "contacts", wire::FollowGrant::Restricted);
    let page = open_text(&handle, "people");
    assert!(
        page.contains("This phone does not allow contacts access."),
        "{page}"
    );
    assert!(!page.contains("Open Settings"), "{page}");
}

#[test]
fn revoking_during_a_read_rejects_the_old_answer_and_regrant_resumes_once() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let pending = shell.pump();
    observe(&shell, "contacts", wire::FollowGrant::Restricted);
    assert!(
        shell
            .answer(&pending[0], wire::FollowGrant::Granted, contacts(&[]))
            .stale
    );
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 0);
    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Limited).asked,
        1
    );
    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Limited).asked,
        0
    );
    let asks = shell.pump();
    assert_eq!(asks.len(), 1);
    assert!(!read_of(&asks[0]).ask_permission);
}

#[test]
fn an_empty_followed_reminders_list_offers_writing_and_recovers_revoked_access() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("reminders");
    shell.tap_id("first/reminders/action");
    let asks = shell.pump();
    assert_eq!(asks.len(), 1);
    assert_eq!(read_of(&asks[0]).system, "reminders");
    shell.answer(
        &asks[0],
        wire::FollowGrant::Granted,
        json!({"snapshots":[]}),
    );
    shell.pump();
    shell.open("reminders");
    let page = shell.rendered();
    assert!(!page.contains("Connect your reminders"), "{page}");
    assert!(page.contains("Add the first thing"), "{page}");
    shell.tap_id("first/reminders/action");
    assert_eq!(
        super::room_support::key_of(shell.room.as_ref().unwrap()),
        "reminders/inbox/new"
    );
    observe(&shell, "reminders", wire::FollowGrant::Refused);
    let page = open_text(&handle, "reminders");
    assert!(page.contains("#access/settings"), "{page}");
}

#[test]
fn a_refused_permission_says_so_makes_no_reads_after_and_offers_settings() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let handle = &handle;
    let mut shell = Shell::new(handle);
    shell.open("people");
    shell.tap("Connect iPhone Contacts");
    let asks = shell.pump();
    shell.answer(
        &asks[0],
        wire::FollowGrant::Refused,
        serde_json::Value::Null,
    );
    shell.pump();

    let labels = shell.labels();
    assert!(
        labels.contains(&"iPhone Contacts is off".to_owned()),
        "{labels:?}"
    );
    assert!(
        labels.contains(&"Open Settings".to_owned()),
        "a refusal is undone in Settings: {labels:?}"
    );
    assert!(
        !labels.contains(&"Connect iPhone Contacts".to_owned()),
        "the phone will not ask again, so nothing offers to: {labels:?}"
    );
    let reads = shell.reads;
    for _ in 0..3 {
        assert_eq!(shell.verb(wire::FollowVerb::Trigger, "").asked, 0);
    }
    assert!(shell.pump().is_empty());
    assert_eq!(shell.reads, reads, "a refusal makes 0 reads after");

    let shown = shell.room.clone().unwrap();
    let id = more_rows(shown.room.as_ref().unwrap())
        .into_iter()
        .find(|(label, _)| label == "Open Settings")
        .unwrap()
        .1;
    let send = |kind: wire::room_event::Kind| match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent { kind: Some(kind) }),
                })),
            })),
        })
        .unwrap()
        .kind
    {
        Some(wire::response::Kind::Room(answer)) => answer,
        other => panic!("{other:?}"),
    };
    let answer = send(wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: id,
        ..Default::default()
    }));
    assert_eq!(
        answer.effects.len(),
        1,
        "the tap asks the shell for one thing"
    );
    let effect = &answer.effects[0];
    assert!(matches!(
        &effect.kind,
        Some(wire::shell_effect::Kind::OpenSettings(open)) if open.system == "contacts"
    ));
    let back = send(wire::room_event::Kind::EffectResult(
        wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Done(wire::ShellDone {})),
        },
    ));
    assert!(
        back.effects.is_empty(),
        "the answer returns to the room that asked"
    );

    let again = shell.pump();
    assert_eq!(
        again.len(),
        1,
        "back from Settings, the phone is asked once more"
    );
    assert!(!read_of(&again[0]).ask_permission);
    assert_eq!(
        shell.permission_asks, 1,
        "only the tap on Connect raises the system dialog"
    );
    shell.answer(
        &again[0],
        wire::FollowGrant::Granted,
        contacts(&[("1", "Ada")]),
    );
    assert!(
        shell
            .verb(wire::FollowVerb::Status, "contacts")
            .status
            .is_some_and(|status| status.enrolled),
        "a grant made in Settings connects"
    );
}

#[test]
fn a_grant_the_member_takes_back_later_ends_reading_until_the_next_tap() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);

    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let asks = shell.pump();
    shell.answer(
        &asks[0],
        wire::FollowGrant::Refused,
        serde_json::Value::Null,
    );
    let reads = shell.reads;
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "").asked, 0);
    shell.pump();
    assert_eq!(shell.reads, reads);
    let status = shell
        .verb(wire::FollowVerb::Status, "contacts")
        .status
        .unwrap();
    assert_eq!(status.blocked, wire::FollowGrant::Refused as i32);
}

#[test]
fn triggers_during_a_pass_queue_exactly_one_more_and_a_stale_answer_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);

    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 1);
    let first = shell.pump().remove(0);
    assert_eq!(
        shell.verb(wire::FollowVerb::Trigger, "contacts").asked,
        0,
        "joined the one in flight"
    );
    assert!(shell.pump().is_empty());

    let done = shell.answer(
        &first,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper")]),
    );
    assert_eq!(
        done.asked, 1,
        "the queued trigger runs once after the answer"
    );
    let second = shell.pump().remove(0);
    let late = shell.answer(&first, wire::FollowGrant::Granted, contacts(&[]));
    assert!(
        late.stale,
        "an answer to an ask that is no longer current is ignored"
    );
    let done = shell.answer(
        &second,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper")]),
    );
    assert_eq!(done.asked, 0, "no more than one was queued");
    assert!(shell.pump().is_empty());
}

fn blocked(shell: &Shell<'_>) -> i32 {
    shell
        .verb(wire::FollowVerb::Status, "contacts")
        .status
        .unwrap()
        .blocked
}

#[test]
fn a_failed_read_is_said_and_the_next_trigger_reads_again() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);

    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let failing = shell.pump().remove(0);
    let done = shell.answer(
        &failing,
        wire::FollowGrant::Unavailable,
        serde_json::Value::Null,
    );
    assert_eq!(done.asked, 0, "nothing retries on its own");
    assert!(shell.pump().is_empty());
    assert_eq!(blocked(&shell), wire::FollowGrant::Unavailable as i32);

    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 1);
    let again = shell.pump().remove(0);
    shell.answer(
        &again,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper"), ("c2", "Alan Turing")]),
    );
    assert_eq!(blocked(&shell), wire::FollowGrant::Unspecified as i32);
}

#[test]
fn a_change_that_arrives_during_a_failing_read_is_read_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);

    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let failing = shell.pump().remove(0);
    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let done = shell.answer(
        &failing,
        wire::FollowGrant::Unavailable,
        serde_json::Value::Null,
    );
    assert_eq!(done.asked, 1);
    assert_eq!(shell.pump().len(), 1);
}

#[test]
fn one_pass_draws_the_open_room_once() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);

    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let ask = shell.pump().remove(0);
    shell.answer(
        &ask,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Hopper"), ("c3", "Ada Lovelace")]),
    );
    let mut drawn = 0;
    while let Some(event) = handle.next_event(Duration::ZERO).unwrap() {
        drawn += u32::from(matches!(event.kind, Some(wire::event::Kind::Room(_))));
    }
    assert_eq!(drawn, 1);
}

fn lifecycle(handle: &Handle, phase: wire::room_lifecycle::Phase) {
    super::promise_support::call(
        handle,
        wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: phase as i32,
            ..Default::default()
        }),
    );
}

#[test]
fn a_real_app_return_refreshes_connected_stores_once_without_a_permission_prompt() {
    use wire::room_lifecycle::Phase::{Background, Foreground, Idle};
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    let asks = shell.permission_asks;
    lifecycle(&handle, Foreground);
    lifecycle(&handle, Idle);
    assert!(shell.pump().is_empty());

    lifecycle(&handle, Background);
    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Granted).asked,
        0
    );
    lifecycle(&handle, Foreground);
    lifecycle(&handle, Foreground);
    let reads = shell.pump();
    assert_eq!(reads.len(), 1);
    let done = shell.answer(
        &reads[0],
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Changed while away"), ("c2", "Alan Turing")]),
    );
    assert!(!done.declined && !done.stale);
    assert_eq!(done.asked, 0);
    assert!(shell.pump().is_empty());
    assert!(shell.rendered().contains("Changed while away"));

    lifecycle(&handle, Background);
    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Refused).asked,
        0
    );
    lifecycle(&handle, Foreground);
    assert!(shell.pump().is_empty());

    lifecycle(&handle, Background);
    assert_eq!(
        observe(&shell, "contacts", wire::FollowGrant::Granted).asked,
        1
    );
    lifecycle(&handle, Foreground);
    let resumed = shell.pump();
    assert_eq!(resumed.len(), 1);
    let restored = shell.answer(
        &resumed[0],
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Restored"), ("c2", "Alan Turing")]),
    );
    assert_eq!(restored.asked, 0);
    assert!(shell.pump().is_empty());
    assert_eq!(shell.permission_asks, asks);
}

#[test]
fn a_watch_while_away_cannot_hide_a_later_silent_change() {
    use wire::room_lifecycle::Phase::{Background, Foreground};
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    lifecycle(&handle, Background);
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 1);
    let watcher = shell.pump().remove(0);
    shell.answer(
        &watcher,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Earlier"), ("c2", "Alan Turing")]),
    );
    assert!(shell.pump().is_empty());

    lifecycle(&handle, Foreground);
    let reads = shell.pump();
    assert_eq!(reads.len(), 1);
    assert!(!read_of(&reads[0]).ask_permission);
    let update = shell.answer(
        &reads[0],
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Later"), ("c2", "Alan Turing")]),
    );
    assert_eq!(update.asked, 0);
    assert!(shell.pump().is_empty());
    assert!(shell.rendered().contains("Later"));
}

#[test]
fn a_read_from_before_background_needs_a_followup_but_the_previous_vault_does_not() {
    use wire::room_lifecycle::Phase::{Background, Foreground};
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 1);
    let first = shell.pump().remove(0);
    lifecycle(&handle, Background);
    lifecycle(&handle, Foreground);
    assert!(shell.pump().is_empty());
    let answer = shell.answer(
        &first,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Before"), ("c2", "Alan Turing")]),
    );
    assert_eq!(answer.asked, 1);
    let second = shell.pump().remove(0);
    lifecycle(&handle, Background);
    let _ = handle.suspend_follow();
    lifecycle(&handle, Foreground);
    assert!(shell.pump().is_empty());
    assert!(
        shell
            .answer(
                &second,
                wire::FollowGrant::Granted,
                contacts(&[("c1", "Late")])
            )
            .stale
    );
}

#[test]
fn a_burst_waits_for_one_read_and_a_lost_reply_can_still_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let clock = super::promise_support::clock();
    let handle = super::promise_support::phone_at(dir.path(), "unanswered", clock.clone());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    let asks = shell.permission_asks;

    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 1);
    let first = shell.pump().remove(0);
    for _ in 0..6 {
        assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 0);
    }
    clock.advance_ms(59_999);
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 0);
    assert!(shell.pump().is_empty());

    clock.advance_ms(1);
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "contacts").asked, 1);
    let mut sent = shell.pump();
    assert_eq!(sent.len(), 1);
    let retry = sent.remove(0);
    assert_eq!(shell.permission_asks, asks);
    assert!(
        shell
            .answer(
                &first,
                wire::FollowGrant::Granted,
                contacts(&[("c1", "Late")])
            )
            .stale
    );
    let accepted = shell.answer(
        &retry,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Current")]),
    );
    assert!(!accepted.stale && !accepted.declined);
    assert_eq!(accepted.asked, 0);
    assert!(shell.pump().is_empty());
}

#[test]
fn stopping_keeps_what_was_read_forgets_the_enrolment_and_ends_passes() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);

    shell.tap("iPhone Contacts");
    shell.tap_id("store/stop");
    let sheet = shell.rendered();
    assert!(
        sheet.contains("Disconnect iPhone Contacts?") && sheet.contains("What’s here stays"),
        "a stop asks first, in words that say nothing is deleted:\n{sheet}"
    );
    assert!(
        shell
            .verb(wire::FollowVerb::Status, "contacts")
            .status
            .unwrap()
            .enrolled
    );
    shell.tap_id("confirm/no");
    assert!(
        shell
            .verb(wire::FollowVerb::Status, "contacts")
            .status
            .unwrap()
            .enrolled,
        "cancel stops nothing"
    );
    shell.tap_id("store/stop");
    shell.tap_id("confirm/yes");
    shell.pump();
    assert_eq!(shell.watches.last(), Some(&("contacts".to_owned(), false)));
    assert!(
        shell.rendered().contains("Bring in your phone’s contacts."),
        "{}",
        shell.rendered()
    );
    shell.open("people");
    assert!(
        shell
            .labels()
            .contains(&"Connect iPhone Contacts".to_owned()),
        "{:?}",
        shell.labels()
    );
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "").asked, 0);
    assert!(
        shell.pump().is_empty(),
        "a stopped store is never read again"
    );

    let people = open_text(&handle, "people");
    assert!(
        people.contains("Grace Hopper") && people.contains("Alan Turing"),
        "stopping deletes nothing: {people}"
    );
}

#[test]
fn health_resumes_from_the_cursor_the_origin_holds_and_never_asks_in_a_pass() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("health");
    shell.tap("Connect to Apple Health");
    shell.tap_id("connect/primary");
    let first = shell.pump().remove(0);
    assert!(
        read_of(&first).ask_permission && read_of(&first).cursor.is_empty(),
        "a first read is complete"
    );
    assert_eq!(read_of(&first).days_back, 365);
    assert_eq!(read_of(&first).workouts_since_ms, NOW - 90 * 86_400_000);

    let snapshot = |cursor: &str| {
        json!({ "workouts": {
            "origin": { "ref": "store:apple-health", "label": "Apple Health", "cursor": cursor },
            "records": [{ "external_id": "w:1", "fields": {
                "kind": "run", "starts": "2026-03-04T07:00:00Z", "ends": "2026-03-04T07:45:00Z",
                "recorded_by": "Watch", "moving_s": 2700, "distance_m": 5234.5 } }],
            "complete": false } })
    };
    let done = shell.answer(&first, wire::FollowGrant::Granted, snapshot("anchors-1"));
    assert!(!done.declined, "{done:?}");
    shell.pump();

    shell.verb(wire::FollowVerb::Trigger, "health");
    let second = shell.pump().remove(0);
    assert!(!read_of(&second).ask_permission);
    assert_eq!(
        read_of(&second).cursor,
        "anchors-1",
        "the next read resumes where the vault says it stopped"
    );
    shell.answer(&second, wire::FollowGrant::Granted, snapshot("anchors-2"));
    shell.pump();
    shell.verb(wire::FollowVerb::Trigger, "health");
    assert_eq!(read_of(&shell.pump().remove(0)).cursor, "anchors-2");
    assert_eq!(shell.permission_asks, 1);
}

#[test]
fn health_pass_merges_workouts_readings_and_daily_totals_together() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("health");
    shell.tap("Connect to Apple Health");
    shell.tap_id("connect/primary");
    let ask = shell.pump().remove(0);
    let done = shell.answer(
        &ask,
        wire::FollowGrant::Limited,
        json!({
            "workouts": {
                "origin": { "ref": "health:primary", "label": "Health", "cursor": "hk-1" },
                "records": [{ "external_id": "workout-1", "fields": {
                    "kind": "run", "starts": "2026-03-04T07:00:00Z", "ends": "2026-03-04T07:45:00Z"
                }}],
                "complete": false
            },
            "readings": {
                "origin": { "ref": "health:primary", "label": "Health", "cursor": "hk-1" },
                "records": [{ "external_id": "weight-1", "fields": {
                    "metric": "weight_kg", "at": "2026-03-04T08:00:00Z", "value": 72.4
                }}],
                "complete": false
            },
            "totals": {
                "origin": { "system": "health", "ref": "health:totals" },
                "days": [{ "day": "2026-03-04", "metric": "steps", "value": 1042 }]
            }
        }),
    );
    assert!(!done.declined, "{done:?}");
    let output: serde_json::Value = serde_json::from_str(&done.output_json).unwrap();
    assert_eq!(
        output.as_array().unwrap().len(),
        3,
        "all three command results"
    );
    let status = shell
        .verb(wire::FollowVerb::Status, "health")
        .status
        .unwrap();
    assert!(
        status.read && status.incomplete && status.count == 3,
        "{status:?}"
    );
    let summary = open_text(&handle, "health");
    assert!(summary.contains("data may be missing"), "{summary}");
    assert!(!summary.contains("Nothing yet today"), "{summary}");
    assert!(summary.contains("#health/access"), "{summary}");
    let page = open_text(&handle, "follow/store/health");
    assert!(
        page.contains("fact \"Workouts\" \"1\"")
            && page.contains("fact \"Weight\" \"1\"")
            && page.contains("Last read")
            && page.contains("Only part of"),
        "Health counts its workouts and each metric it read:\n{page}"
    );
}

#[test]
fn reminders_that_the_phone_does_not_have_say_so_and_are_never_read() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("reminders");
    shell.tap("Connect iPhone Reminders");
    let asks = shell.pump();
    shell.answer(
        &asks[0],
        wire::FollowGrant::Unavailable,
        serde_json::Value::Null,
    );
    shell.pump();
    assert!(
        shell
            .labels()
            .contains(&"iPhone Reminders isn’t on this phone".to_owned()),
        "{:?}",
        shell.labels()
    );
    assert_eq!(shell.verb(wire::FollowVerb::Trigger, "").asked, 0);
}

#[test]
fn unavailable_sources_are_status_rows_except_the_folder_picker() {
    use wire::room_block::Kind;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    for (root, system) in [
        ("people", "contacts"),
        ("calendar", "calendar"),
        ("reminders", "reminders"),
        ("health", "health"),
        ("docs", "files"),
        ("photos/collections", "camera_roll"),
    ] {
        assert_eq!(shell.verb(wire::FollowVerb::Enrol, system).asked, 1);
        let ask = shell.pump().remove(0);
        shell.answer(
            &ask,
            wire::FollowGrant::Unavailable,
            serde_json::Value::Null,
        );
        shell.pump();
        shell.open(root);
        let room = shell.room.as_ref().unwrap().room.as_ref().unwrap();
        let id = format!("more/follow-{}", system.replace('_', "-"));
        if let Some(menu) = room.band.as_ref().and_then(|band| band.more.as_ref()) {
            let item = menu
                .sections
                .iter()
                .flat_map(|s| &s.items)
                .find(|item| item.selector_id == id)
                .unwrap();
            if system == "files" {
                assert!(item.enabled && item.chevron, "{root} {item:?}");
                assert_eq!(item.label, "Connect a folder");
                assert_eq!(item.secondary, "Can’t read folders right now");
            } else {
                assert!(!item.enabled && !item.chevron, "{root} {item:?}");
                assert!(
                    item.label.ends_with("isn’t on this phone"),
                    "{root} {item:?}"
                );
            }
        } else {
            assert_eq!(root, "photos/collections");
            let Some(wire::room::State::Ready(ready)) = &room.state else {
                panic!("expected the Collections page")
            };
            assert!(ready.blocks.iter().any(|block| matches!(&block.kind,
                Some(Kind::Section(section)) if section.blocks.iter().any(|entry| matches!(
                    &entry.kind, Some(Kind::Row(row)) if row.selector_id == id && row.informational && !row.chevron
                ))
            )), "{}", shell.rendered());
        }
    }
}

#[test]
fn refused_and_restricted_folders_name_the_permission_and_keep_the_settings_action_distinct() {
    use wire::FollowGrant::{Refused, Restricted};
    for grant in [Refused, Restricted] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        shell.open("docs");
        shell.tap("Connect a folder");
        let ask = shell.pump().remove(0);
        shell.answer(&ask, grant, serde_json::Value::Null);
        assert!(shell.pump().is_empty());
        shell.open("docs");
        let labels = shell.labels();
        assert!(
            labels.iter().any(|label| label == "Folder access is off"),
            "{labels:?}"
        );
        assert_eq!(
            labels.iter().any(|label| label == "Open Settings"),
            grant == Refused
        );
        shell.tap_id("header/add");
        assert!(shell.rendered().contains("Choose file"));
        assert!(!shell.rendered().contains("Connect a folder"));
        assert!(shell.pump().is_empty());
    }
}

#[test]
fn docs_add_asks_before_connecting_and_keeps_more_for_managing_folders() {
    use wire::FollowGrant::{Cancelled, Granted};
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    for tab in ["docs", "docs/folders", "docs/starred"] {
        shell.open(tab);
        shell.tap_id("header/add");
        assert!(shell.rendered().contains("Connect a folder"));
        assert!(shell.pump().is_empty());
        shell.tap_id("add/connect-folder");
        let sent = shell.pump();
        assert_eq!(sent.len(), 1);
        let request = read_of(&sent[0]);
        assert!(request.ask_permission);
        assert!(request.folder_refs.is_empty());
        shell.answer(&sent[0], Cancelled, serde_json::Value::Null);
        assert!(shell.pump().is_empty());
        assert!(
            shell
                .labels()
                .iter()
                .any(|label| label == "Connect a folder")
        );
    }
    shell.open("docs");
    shell.tap_id("header/add");
    shell.tap_id("add/connect-folder");
    let ask = shell.pump().remove(0);
    let done = shell.answer(
        &ask,
        Granted,
        json!({"origin":{"ref":"/Documents/Taxes", "label":"Taxes"}, "records":[], "complete":true}),
    );
    assert!(!done.declined && !done.stale);
    assert!(shell.pump().is_empty());
    shell.tap("Connected folders");
    assert!(shell.rendered().contains("Taxes"));
    shell.open("docs");
    shell.tap_id("header/add");
    shell.tap_id("add/connect-folder");
    let again = shell.pump();
    assert_eq!(again.len(), 1);
    assert_eq!(read_of(&again[0]).folder_refs, ["/Documents/Taxes"]);
}

#[test]
fn the_more_of_each_owning_app_or_photos_collections_offers_its_store() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    for (key, row) in [
        ("people", "Connect iPhone Contacts"),
        ("calendar", "Connect iPhone Calendar"),
        ("reminders", "Connect iPhone Reminders"),
        ("docs", "Connect a folder"),
        ("health", "Connect to Apple Health"),
        ("photos/collections", "Connect iPhone Photos"),
    ] {
        shell.open(key);
        assert!(
            shell.labels().contains(&row.to_owned()),
            "{key}: {:?}\n{}",
            shell.labels(),
            shell.rendered()
        );
    }
}

#[test]
fn docs_keeps_one_folder_list_and_a_separate_picker_after_connecting() {
    use wire::FollowGrant::{Cancelled, Granted};
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("docs");
    shell.tap("Connect a folder");
    let first = shell.pump().remove(0);
    let done = shell.answer(
        &first,
        Granted,
        json!({ "origin": { "ref": "/Documents/Taxes", "label": "Taxes" }, "records": [], "complete": true }),
    );
    assert!(!done.declined && !done.stale, "{done:?}");
    assert!(shell.pump().is_empty());
    for tab in ["docs", "docs/folders", "docs/starred"] {
        shell.open(tab);
        let labels = shell.labels();
        for expected in ["Connected folders", "Connect a folder"] {
            assert_eq!(
                labels.iter().filter(|label| *label == expected).count(),
                1,
                "{tab} {labels:?}"
            );
        }
        assert!(shell.rendered().contains(
            "Tap Browse to choose a folder. Docs reads new and changed files without editing them."
        ));
        shell.tap("Connected folders");
        assert!(shell.rendered().contains("Taxes"), "{}", shell.rendered());
        assert!(shell.pump().is_empty());
        let back = super::promise_support::last(super::promise_support::send(
            &handle,
            shell.room.as_ref().unwrap(),
            wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
        ));
        assert_eq!(back.room.as_ref().unwrap().key, tab);
    }
    shell.open("docs");
    shell.tap("Connect a folder");
    let sent = shell.pump();
    assert_eq!(sent.len(), 1);
    assert!(read_of(&sent[0]).ask_permission);
    assert_eq!(read_of(&sent[0]).folder_refs, ["/Documents/Taxes"]);
    shell.answer(&sent[0], Cancelled, serde_json::Value::Null);
    assert!(shell.pump().is_empty());
    shell.tap("Connected folders");
    assert!(shell.rendered().contains("Taxes"), "{}", shell.rendered());
    assert!(shell.forgotten.is_empty());
}

#[test]
fn choosing_another_folder_keeps_the_first_without_hiding_its_incomplete_read() {
    use wire::FollowGrant::Granted;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    let folder = |name: &str| json!({"ref":format!("/Documents/{name}"),"label":name});
    shell.open("docs");
    shell.tap("Connect a folder");
    let first = shell.pump().remove(0);
    let partial = shell.answer(
        &first,
        Granted,
        json!({"origin":folder("Taxes"),"records":[],"complete":false}),
    );
    assert!(!partial.declined && !partial.stale, "{partial:?}");
    assert!(shell.pump().is_empty());
    assert!(
        shell
            .rendered()
            .contains("Only part of the folder was readable")
    );

    shell.tap("Connect a folder");
    let picker = shell.pump().remove(0);
    assert!(read_of(&picker).folder_cursors.is_empty());
    let added = shell.answer(
        &picker,
        Granted,
        json!({"snapshots":[{"origin":folder("Books"), "records":[], "complete":true}]}),
    );
    assert!(!added.declined && !added.stale, "{added:?}");
    assert!(shell.pump().is_empty());
    assert!(
        shell
            .rendered()
            .contains("Only part of the folder was readable")
    );
    shell.tap("Connected folders");
    let drawn = shell.rendered();
    assert!(
        drawn.contains("Taxes") && drawn.contains("Books"),
        "{drawn}"
    );
    assert_eq!(shell.permission_asks, 2);
}

#[test]
fn a_new_folder_finishes_its_second_page_without_leaving_docs() {
    check_picked_folder(None);
}

#[test]
fn a_second_folder_finishes_its_second_page_without_reading_the_first() {
    check_picked_folder(Some("archive"));
}

#[test]
fn a_reconnected_folder_finishes_its_second_page_and_reuses_existing_documents() {
    check_picked_folder(Some("previous"));
}

fn check_picked_folder(previous: Option<&str>) {
    use super::promise_support::{phone, stage_bytes};
    use centraid_domain::apps::entity;
    use wire::FollowGrant::Granted;
    use wire::ShellFolderReadPhase::{Import, ProveGone};
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "paged-folder");
    let mut shell = Shell::new(&handle);
    let file = |n: u32| {
        let payload = stage_bytes(&handle, "text/plain", format!("File {n:04}\n").as_bytes());
        json!({
            "external_id":format!("file/{n:04}.txt"), "size":payload.byte_size,
            "fields":{"title":format!("File {n:04}"), "blob":payload.content_hash,
                      "media_type":"text/plain", "stat":format!("{}:1",payload.byte_size)}
        })
    };
    let home = |reference: &str, cursor: &str| {
        json!({
            "ref":reference, "label":if reference == "archive" {"Archive"} else {"Reports"},
            "cursor":cursor
        })
    };
    let first = if let Some(reference) = previous {
        let existing = if reference == "archive" { 90 } else { 1 };
        shell.open("docs");
        shell.tap("Connect a folder");
        let ask = shell.pump().remove(0);
        let done = shell.answer(
            &ask,
            Granted,
            json!({"snapshots":[{
                "origin":home(reference,"seed"), "records":[file(existing)], "complete":true
            }]}),
        );
        assert!(!done.declined && !done.stale, "{done:?}");
        assert!(shell.pump().is_empty());
        let saved = source_id(&handle, "files", &format!("file/{existing:04}.txt"));
        if reference == "previous" {
            shell.verb(wire::FollowVerb::Stop, "files");
            assert!(shell.pump().is_empty());
        }
        Some(saved)
    } else {
        None
    };

    // The picker supplies only 64 files. No watch, lifecycle event or manual
    // refresh can rescue a missing continuation in this test.
    shell.open("docs");
    shell.tap("Connect a folder");
    let mut imported_last = false;
    for round in 0..8 {
        let sent = shell.pump();
        if sent.is_empty() {
            break;
        }
        assert_eq!(sent.len(), 1);
        let request = read_of(&sent[0]);
        assert_eq!(request.ask_permission, round == 0);
        let mut snapshots = Vec::new();
        for cursor in &request.folder_cursors {
            assert_eq!(cursor.r#ref, "reports");
            let importing = cursor.phase() == Import;
            let mut records = Vec::new();
            let mut next = cursor.cursor.as_str();
            if cursor.r#ref == "reports" && importing {
                assert!(!imported_last);
                assert_eq!(next, "after64");
                next = "after65";
                records.push(file(65));
                imported_last = true;
            }
            assert!(matches!(cursor.phase(), ProveGone | Import));
            snapshots.push(json!({
                "origin":home(&cursor.r#ref,next), "records":records, "complete":importing,
                "walk_id":cursor.walk_id, "walk_complete":true, "has_more":false,
                "walk_fingerprint":format!("{}-tree",cursor.r#ref), "gone":[]
            }));
        }
        if request.ask_permission {
            let mut picked = home("reports", "after64");
            if previous == Some("previous") {
                picked["previous_ref"] = json!("previous");
            }
            snapshots.push(json!({
                "origin":picked, "records":(1..=64).map(file).collect::<Vec<_>>(),
                "complete":false, "has_more":true
            }));
        }
        let done = shell.answer(&sent[0], Granted, json!({"snapshots":snapshots}));
        assert!(!done.stale && !done.declined, "{done:?}");
    }
    assert!(imported_last, "stopped after file 64 with {previous:?}");
    assert!(shell.pump().is_empty());
    let status = shell
        .verb(wire::FollowVerb::Status, "files")
        .status
        .unwrap();
    assert!(
        !status.asking && !status.more && !status.incomplete,
        "{status:?}"
    );
    let origins = read(&handle, &entity::FILES_FOLLOWED, &Args::new());
    let archive = previous == Some("archive");
    assert_eq!(origins.len(), if archive { 2 } else { 1 });
    let document = |name: &str, n: u32| {
        let origin = origins.iter().find(|o| o.r#ref == name).unwrap();
        let args = Args::new()
            .text("origin", &origin.id)
            .text("external_id", format!("file/{n:04}.txt"));
        let matched = read(&handle, &entity::SOURCE_ENTITY, &args);
        assert_eq!(matched.len(), 1, "{name} #{n}");
        matched[0].entity_id.clone()
    };
    let ids = (1..=65)
        .map(|n| document("reports", n))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 65);
    if let Some(saved) = first {
        assert_eq!(
            saved,
            if archive {
                document("archive", 90)
            } else {
                document("reports", 1)
            }
        );
    }
    let args = Args::new().text("system", "files").text("kind", "document");
    assert_eq!(
        read(&handle, &entity::STORE_HELD, &args)[0].count,
        if archive { 66 } else { 65 }
    );
}

#[test]
fn connected_folder_text_from_images_and_pdf_pages_is_searchable_in_docs_and_home() {
    use super::golden_apps::stage_png;
    use super::promise_support::{phone, stage_bytes};
    use super::search_rows::searched;

    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "folder-text");
    let mut shell = Shell::new(&handle);
    shell.open("docs");
    shell.tap("Connect a folder");
    let [ask] = shell.pump().try_into().unwrap();
    let files = [
        ("Badge.png", stage_png(&handle), "Lighthouse"),
        (
            "Letter.pdf",
            stage_bytes(&handle, "application/pdf", b"%PDF-letter"),
            "Oceanside",
        ),
        (
            "Paper.pdf",
            stage_bytes(&handle, "application/pdf", b"%PDF-scan"),
            "Pinecone",
        ),
    ];
    let records = files.iter().map(|(title, file, _)| {
        json!({
            "external_id":format!("archive/{title}"), "size":file.byte_size,
            "fields":{"title":title, "blob":file.content_hash,
                "media_type": if title.ends_with(".pdf") { "application/pdf" } else { "image/png" },
                "stat":format!("{}:1",file.byte_size)}
        })
    }).collect::<Vec<_>>();
    let answer = shell.answer(
        &ask,
        wire::FollowGrant::Granted,
        json!({"snapshots":[{
            "origin":{"ref":"archive","label":"Archive"}, "records":records, "complete":true
        }]}),
    );
    assert!(!answer.declined && !answer.stale, "{answer:?}");
    assert!(shell.pump().is_empty());
    assert!(!searched(&handle, "docs", "Lighthouse").contains("#search/hit/"));
    let extract = |owner: &str, result| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::DocumentText(
                    wire::DocumentTextRequest {
                        owner_vault_id: owner.to_owned(),
                        result,
                        ..Default::default()
                    },
                )),
            })
            .unwrap();
        let Some(wire::response::Kind::DocumentText(page)) = answer.kind else {
            panic!("the text reader answers");
        };
        page
    };
    let pending = extract("", None);
    assert_eq!(pending.files.len(), files.len());
    for (title, file, keyword) in &files {
        let source = pending
            .files
            .iter()
            .find(|entry| entry.content_id == file.content_hash)
            .unwrap();
        assert_eq!(source.pdf, title.ends_with(".pdf"));
        assert!(std::path::Path::new(&source.path).is_file());
        let saved = extract(
            &pending.owner_vault_id,
            Some(wire::DocumentTextResult {
                content_id: source.content_id.clone(),
                text: if source.pdf {
                    format!("First page\u{c}Second page {keyword}")
                } else {
                    keyword.to_string()
                },
            }),
        );
        assert_eq!(saved.owner_vault_id, pending.owner_vault_id);
    }
    assert!(extract("", None).files.is_empty());
    for room in ["docs", "home"] {
        for (title, _, keyword) in &files {
            let result = searched(&handle, room, keyword);
            let id = source_id(&handle, "files", &format!("archive/{title}"));
            assert!(result.contains(&id), "{room} {keyword}: {result}");
            assert!(
                result.contains(&format!("⟦{keyword}⟧")),
                "{room} {keyword}: {result}"
            );
        }
    }
}

#[test]
fn settings_and_browse_manage_the_same_active_folder_and_keep_nested_documents() {
    use super::promise_support::{command, phone, stage_bytes};
    use centraid_domain::apps::{docs, entity};
    use wire::FollowGrant::{Cancelled, Granted};

    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "connected-folders");
    let mut shell = Shell::new(&handle);
    shell.open("settings/apps");
    assert!(shell.rendered().contains("0 folders"));
    shell.tap_id("apps/folders");
    assert!(shell.rendered().contains("Connect a folder"));
    assert!(shell.pump().is_empty());
    shell.tap_id("more/follow-files");
    let [ask] = shell.pump().try_into().unwrap();
    assert!(read_of(&ask).ask_permission);
    let file = stage_bytes(&handle, "text/plain", b"invoice");
    let done = shell.answer(&ask, Granted, json!({
        "origin":{"ref":"folder/receipts","label":"Receipts"},
        "records":[{"external_id":"one","size":file.byte_size,
            "fields":{"title":"Invoice","blob":file.content_hash,"media_type":"text/plain","stat":"7:1"}}],
        "complete":true
    }));
    assert!(!done.declined && !done.stale, "{done:?}");
    assert!(shell.pump().is_empty());
    let origin = read(&handle, &entity::FILES_FOLLOWED, &Args::new()).remove(0);
    let id = origin.fills.expect("a connected folder");
    let nested = command(
        &handle,
        "container.add",
        json!({"kind":"folder","title":"Older","parent_id":id}),
        "child",
    )["id"]
        .clone();
    let nested_doc = command(&handle, "document.add",
        json!({"parent_id":nested,"title":"Old invoice","body_text":"Earlier", "media_type":"text/plain"}), "older")["id"].clone();
    shell.open("settings/apps");
    assert!(shell.rendered().contains("1 folder"));
    shell.tap_id("apps/folders");
    assert!(shell.rendered().contains("back \"Dismiss\""));
    assert!(shell.rendered().contains("Disconnect Receipts"));
    assert!(shell.rendered().contains("All documents stay in Docs"));
    assert!(shell.rendered().contains("Connect a folder"));
    shell.tap_id("more/follow-files");
    let [pick] = shell.pump().try_into().unwrap();
    assert!(read_of(&pick).ask_permission);
    assert_eq!(read_of(&pick).folder_refs, ["folder/receipts"]);
    shell.answer(&pick, Cancelled, serde_json::Value::Null);
    assert!(shell.pump().is_empty());
    shell.open("docs/folders");
    assert!(
        shell.rendered().contains("Connected · 1 document here"),
        "{}",
        shell.rendered()
    );
    shell.tap_id(&format!("folder/{id}/menu/connected"));
    assert!(shell.rendered().contains("Disconnect Receipts"));
    shell.open(&format!("docs/folder/{id}"));
    assert!(shell.rendered().contains("Connected · 1 document here"));
    assert!(!shell.rendered().contains(&format!(
        "folder/{}/menu/connected",
        nested.as_str().unwrap()
    )));
    shell.tap_id("header/menu/connected");
    shell.tap_id(&format!("followed/{}", origin.id));
    shell.tap_id("confirm/yes");
    assert!(shell.pump().is_empty());
    shell.open("settings/apps");
    assert!(shell.rendered().contains("0 folders"));
    shell.open("docs/folders");
    assert!(
        !shell
            .rendered()
            .contains(&format!("folder/{id}/menu/connected"))
    );
    assert_eq!(
        read(
            &handle,
            &docs::BY_ID,
            &Args::new().text("id", nested_doc.as_str().unwrap())
        )
        .len(),
        1
    );
}

#[test]
fn a_followed_folder_is_stopped_from_its_page_and_its_grant_is_released() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("docs");
    shell.tap("Connect a folder");
    let ask = shell.pump().remove(0);
    assert!(
        read_of(&ask).ask_permission,
        "the picker is the ask, and only the tap opens it"
    );
    assert!(
        read_of(&ask).folder_refs.is_empty(),
        "first enrol has no refs yet"
    );
    let done = shell.answer(
        &ask,
        wire::FollowGrant::Granted,
        json!({ "origin": { "ref": "/Documents/Taxes", "label": "Taxes" }, "records": [], "complete": true }),
    );
    assert!(!done.declined, "{done:?}");
    shell.pump();
    assert_eq!(shell.watch_refs.last().unwrap(), &["/Documents/Taxes"]);
    assert_eq!(
        shell.verb(wire::FollowVerb::Trigger, "").asked,
        1,
        "the folder is read on a trigger"
    );
    let pass = shell.pump().remove(0);
    assert!(!read_of(&pass).ask_permission);
    assert_eq!(read_of(&pass).folder_refs, ["/Documents/Taxes"]);
    shell.answer(&pass, wire::FollowGrant::Granted, json!({ "origin": { "ref": "/Documents/Taxes", "label": "Taxes" }, "records": [], "complete": true }));

    shell.open("docs/followed");
    assert!(shell.rendered().contains("Taxes"), "{}", shell.rendered());
    let folders = read(
        &handle,
        &centraid_domain::apps::entity::FILES_FOLLOWED,
        &Args::new(),
    );
    shell.tap_id(&format!("followed/{}", folders[0].id));
    assert!(
        shell.rendered().contains("Disconnect Taxes?"),
        "{}",
        shell.rendered()
    );
    shell.tap_id("confirm/yes");
    let status = super::room_support::status_of(shell.room.as_ref().unwrap()).unwrap();
    assert_eq!(status.sentence, "Taxes disconnected. What’s here stays.");
    shell.pump();
    assert_eq!(
        shell.forgotten,
        ["/Documents/Taxes"],
        "the shell releases the folder's grant"
    );
    assert_eq!(
        shell.verb(wire::FollowVerb::Trigger, "").asked,
        0,
        "no folder left, no pass"
    );
}

#[test]
fn a_first_open_import_enrols_through_the_one_door_and_asks_once() {
    for (app, system) in [
        ("people", "contacts"),
        ("photos", "camera_roll"),
        ("calendar", "calendar"),
        ("reminders", "reminders"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        shell.open(app);
        shell.tap_id(&format!("first/{app}/action"));
        let asks = shell.pump();
        assert_eq!(asks.len(), 1, "{app}: one tap, one read");
        assert!(read_of(&asks[0]).ask_permission);
        assert_eq!(read_of(&asks[0]).system, system);
        shell.answer(
            &asks[0],
            wire::FollowGrant::Refused,
            serde_json::Value::Null,
        );
        shell.pump();
        shell.open(app);
        assert!(
            shell.rendered().contains("Open Settings"),
            "{}",
            shell.rendered()
        );
    }
}

#[test]
fn android_first_open_adds_a_reminder_to_the_inbox_without_an_import() {
    use super::promise_support::{last, rendered, send, tap, text_change};
    use centraid_domain::apps::reminders::INBOX;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let open = |platform: &str| {
        room_call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: "reminders".to_owned(),
                tab: "reminders".to_owned(),
                root: true,
                platform: platform.to_owned(),
                ..Default::default()
            }),
        )
        .remove(0)
    };
    let ios = rendered(&open("ios"));
    assert!(ios.contains("Connect your reminders"), "{ios}");

    let root = open("android");
    let android = rendered(&root);
    assert!(!android.contains("Connect your reminders"), "{android}");
    assert!(android.contains("#first/reminders/action"), "{android}");
    let capture = last(send(&handle, &root, tap("first/reminders/action")));
    assert_eq!(super::room_support::key_of(&capture), "reminders/inbox/new");
    let typed = last(send(
        &handle,
        &capture,
        text_change("field/quick", 1, "Get milk"),
    ));
    send(&handle, &typed, tap("capture/return"));
    let inbox = read(&handle, &INBOX, &Args::new());
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].title, "Get milk");
}

#[test]
fn a_followed_store_with_nothing_yet_opens_its_app_from_home() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    handle
        .command(
            "task.add",
            &json!({ "title": "Past day one" }),
            "past-day-one",
        )
        .expect("a reminder ends day one");
    let mut shell = Shell::new(&handle);
    shell.open("home");
    assert!(
        shell.rendered().contains("Connect to Apple Health"),
        "{}",
        shell.rendered()
    );
    shell.tap_id("tile/health");
    shell.tap_id("first/health/action");
    shell.tap_id("connect/primary");
    let ask = shell.pump().remove(0);
    assert!(read_of(&ask).ask_permission);
    let empty = json!({ "workouts": {
        "origin": { "ref": "store:apple-health", "label": "Apple Health", "cursor": "a-1" },
        "records": [], "complete": true } });
    shell.answer(&ask, wire::FollowGrant::Granted, empty);
    shell.pump();

    shell.open("home");
    let home = shell.rendered();
    assert!(
        !home.contains("Connect to Apple Health"),
        "a connected Health does not ask to connect: {home}"
    );
    shell.tap_id("tile/health");
    assert!(shell.pump().is_empty(), "no second ask");
    assert_eq!(
        shell.room.as_ref().unwrap().room.as_ref().unwrap().key,
        "health",
        "the tile opens Health"
    );
}

#[test]
fn reminders_overview_ends_with_a_completed_row_and_says_logbook_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let task = crate::room_support::command(
        &handle,
        "task.add",
        serde_json::json!({ "title": "Pay rent" }),
        "add",
    );
    crate::room_support::command(
        &handle,
        "task.complete",
        serde_json::json!({ "id": task["id"] }),
        "done",
    );
    let mut shell = Shell::new(&handle);
    shell.open("reminders");
    let text = shell.rendered();
    assert!(!text.contains("Logbook"), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    let completed = lines
        .iter()
        .position(|line| line.contains("#smart/completed"))
        .unwrap_or_else(|| panic!("no Completed row:\n{text}"));
    assert!(lines[completed].trim_start().starts_with("row "), "{text}");
    assert!(!lines[completed].contains("trailing="), "{text}");
    let after = lines[completed + 1..]
        .iter()
        .take_while(|line| line.starts_with("    "))
        .count();
    assert_eq!(after, 0, "Completed is the last block:\n{text}");
    assert!(!text.contains("tile \"Completed\""), "{text}");
}

#[test]
fn settings_gives_the_app_icon_its_own_section_and_locker_an_apple_style_row() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("settings");
    let text = shell.rendered();
    assert!(
        text.contains("section #section/locker \"Locker\""),
        "{text}"
    );
    assert!(text.contains("choice menu \"Lock Locker\""), "{text}");
    assert!(
        text.contains("Locks when you leave the app, or after 5 minutes without use."),
        "{text}"
    );
    assert!(
        text.contains("prose \"System follows your phone.\""),
        "{text}"
    );
    assert!(!text.contains("Text follows"), "{text}");
}

fn contacts_with_points(points: &[(&str, &str)]) -> serde_json::Value {
    json!({
        "origin": { "ref": "phone", "label": "Phone" },
        "complete": true,
        "records": [json!({
            "external_id": "c1",
            "fields": {
                "title": "Grace Hopper",
                "points": points.iter().map(|(kind, value)| json!({ "kind": kind, "value": value })).collect::<Vec<_>>(),
            },
        })],
    })
}

fn person_page(handle: &Handle, title: &str) -> (String, wire::RoomShown) {
    let id = read(handle, &people_reads::PICKS, &Args::new())
        .into_iter()
        .find(|person| person.title == title)
        .expect("the person is held")
        .id;
    let shown = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("person/{id}"),
            ..Default::default()
        }),
    )
    .remove(0);
    (id, shown)
}

fn add_back_selector(shown: &wire::RoomShown) -> Option<String> {
    let Some(wire::room::State::Ready(ready)) = shown.room.as_ref()?.state.as_ref() else {
        return None;
    };
    ready.blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::Says(says)) if says.take_label == "Add back" => says
            .fields
            .first()
            .map(|field| field.take_selector_id.clone()),
        _ => None,
    })
}

#[test]
fn a_followed_contact_offers_add_back_for_a_number_the_phone_still_has_and_only_by_normalised_value()
 {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("people");
    shell.tap("Connect iPhone Contacts");
    let asks = shell.pump();
    shell.answer(
        &asks[0],
        wire::FollowGrant::Granted,
        contacts_with_points(&[("phone", "+1 555 010 0100"), ("phone", "+44 7700 900123")]),
    );
    shell.pump();
    let (id, shown) = person_page(&handle, "Grace Hopper");
    assert_eq!(
        add_back_selector(&shown),
        None,
        "the phone's numbers were added by the read: nothing to add back"
    );

    let point = read(
        &handle,
        &people_reads::CONTACT_POINTS,
        &Args::new().text("person", &id),
    )
    .into_iter()
    .find(|point| point.value == "+44 7700 900123")
    .expect("the number is held")
    .id;
    handle
        .command(
            "person.remove_contact_point",
            &json!({ "point_id": point }),
            "remove",
        )
        .expect("removed");
    let (_, shown) = person_page(&handle, "Grace Hopper");
    let page = snapshot::render(shown.room.as_ref().unwrap());
    assert!(
        page.contains("Phone still has")
            && page.contains("+44 7700 900123")
            && page.contains("Add back"),
        "{page}"
    );
    assert!(
        !page.contains("Phone still has\" \"+1 555"),
        "the number the person holds is not offered: {page}"
    );

    let selector = add_back_selector(&shown).expect("one add back");
    let again = room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector,
                    ..Default::default()
                })),
            }),
        }),
    );
    let page = snapshot::render(again.last().unwrap().room.as_ref().unwrap());
    assert!(
        !page.contains("Add back") && page.contains("+44 7700 900123"),
        "{page}"
    );

    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let asks = shell.pump();
    shell.answer(
        &asks[0],
        wire::FollowGrant::Granted,
        contacts_with_points(&[
            ("phone", "+1 (555) 010-0100"),
            ("phone", "+44 7700 900 123"),
        ]),
    );
    shell.pump();
    let (id_again, shown) = person_page(&handle, "Grace Hopper");
    assert_eq!(id, id_again);
    let page = snapshot::render(shown.room.as_ref().unwrap());
    assert!(
        !page.contains("Add back") && page.matches("fact \"Phone\"").count() == 2,
        "a differently spaced number is neither offered nor added twice: {page}"
    );
}

#[test]
fn a_followed_contact_says_it_could_not_check_only_while_the_store_is_blocked_and_never_for_an_unfollowed_person()
 {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    handle
        .command("person.add", &json!({ "title": "Leo Park" }), "leo")
        .expect("added");
    people_enrolled(&mut shell);
    let unchecked = "Couldn’t check your phone’s contacts for changes.";

    let (_, followed) = person_page(&handle, "Grace Hopper");
    assert!(!snapshot::render(followed.room.as_ref().unwrap()).contains(unchecked));

    observe(&shell, "contacts", wire::FollowGrant::Refused);
    let (_, followed) = person_page(&handle, "Grace Hopper");
    assert!(
        snapshot::render(followed.room.as_ref().unwrap()).contains(unchecked),
        "access lost on a followed contact"
    );
    let (_, own) = person_page(&handle, "Leo Park");
    let page = snapshot::render(own.room.as_ref().unwrap());
    assert!(
        !page.contains(unchecked)
            && !page.contains("Add back")
            && !page.contains("Phone still has"),
        "a person nothing follows shows no phone notice: {page}"
    );
}

#[test]
fn limited_contacts_keep_earlier_people_without_claiming_that_the_read_failed() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    let mut selected = contacts(&[("c1", "Grace Murray Hopper")]);
    selected["complete"] = json!(false);
    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let ask = shell.pump().remove(0);
    shell.answer(&ask, wire::FollowGrant::Limited, selected);
    shell.pump();

    let limited =
        "Only selected contacts can update from your phone. Other contacts stay saved here.";
    let blocked = "Couldn’t check your phone’s contacts for changes.";
    let store = open_text(&handle, "follow/store/contacts");
    assert!(
        store.contains("fact \"Contacts\" \"2\"") && store.contains(limited),
        "{store}"
    );
    assert!(!store.contains("this shows what was read"), "{store}");
    for name in ["Grace Murray Hopper", "Alan Turing"] {
        let (_, shown) = person_page(&handle, name);
        let page = snapshot::render(shown.room.as_ref().unwrap());
        assert!(page.contains(limited) && !page.contains(blocked), "{page}");
    }
    observe(&shell, "contacts", wire::FollowGrant::Refused);
    let (_, shown) = person_page(&handle, "Grace Murray Hopper");
    let page = snapshot::render(shown.room.as_ref().unwrap());
    assert!(page.contains(blocked) && !page.contains(limited), "{page}");
    assert!(!open_text(&handle, "follow/store/contacts").contains(limited));

    observe(&shell, "contacts", wire::FollowGrant::Granted);
    let ask = shell.pump().remove(0);
    shell.answer(
        &ask,
        wire::FollowGrant::Granted,
        contacts(&[("c1", "Grace Murray Hopper"), ("c2", "Alan Turing")]),
    );
    shell.pump();
    let (_, shown) = person_page(&handle, "Grace Murray Hopper");
    let page = snapshot::render(shown.room.as_ref().unwrap());
    assert!(!page.contains(blocked) && !page.contains(limited), "{page}");
    assert!(!open_text(&handle, "follow/store/contacts").contains(limited));
}

#[test]
fn an_incomplete_contacts_read_does_not_suggest_that_the_member_limited_access() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    people_enrolled(&mut shell);
    shell.verb(wire::FollowVerb::Trigger, "contacts");
    let ask = shell.pump().remove(0);
    let mut answer = contacts(&[("c1", "Grace Hopper")]);
    answer["complete"] = json!(false);
    shell.answer(&ask, wire::FollowGrant::Granted, answer);
    shell.pump();
    let (_, retained) = person_page(&handle, "Alan Turing");
    let page = snapshot::render(retained.room.as_ref().unwrap());
    let store = open_text(&handle, "follow/store/contacts");
    for text in [page, store] {
        assert!(
            text.contains("Some contacts couldn’t be checked."),
            "{text}"
        );
        assert!(!text.contains("Only selected contacts"), "{text}");
    }
}

#[test]
fn empty_contact_read_replaces_connect_with_connection_details() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("people");
    shell.tap_id("first/people/action");
    let ask = shell.pump().remove(0);
    shell.answer(
        &ask,
        wire::FollowGrant::Granted,
        json!({
            "origin": {"ref":"phone", "label":"Phone"}, "records":[], "complete":true
        }),
    );
    shell.pump();
    shell.open("people");
    let shown = shell.rendered();
    assert!(
        shown.contains("Your phone has no contacts to show yet."),
        "{shown}"
    );
    assert!(!shown.contains("Connect your contacts"));
    shell.tap_id("first/people/connection");
    assert!(shell.pump().is_empty());
}

#[test]
fn the_calendar_is_usable_without_granting_phone_access() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("calendar");
    shell.tap_id("first/calendar/action");
    let ask = shell.pump().remove(0);
    shell.answer(&ask, wire::FollowGrant::Refused, serde_json::Value::Null);
    shell.pump();
    shell.open("calendar");
    let page = shell.rendered();
    assert!(page.contains("calendar_grid day"), "{page}");
    assert!(page.contains("#first/calendar/also"), "{page}");
    assert!(page.contains("#access/settings"), "{page}");
    assert!(!page.contains("#first/calendar/action"), "{page}");
    shell.tap_id("first/calendar/also");
    assert!(shell.rendered().contains("key=\"calendar/quick\""));
    assert!(shell.pump().is_empty());
}

#[test]
fn calendar_navigation_reads_other_years_without_requesting_permission_again() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("calendar");
    assert!(shell.pump().is_empty());
    shell.tap_id("first/calendar/action");
    let ask = shell.pump().remove(0);
    shell.answer(&ask, wire::FollowGrant::Granted, json!({"snapshots":[]}));
    assert!(shell.pump().is_empty());
    shell.tap_id("key/view/menu/year");
    for year in [2026, 2027, 2028] {
        let ask = shell.pump().remove(0);
        let view = read_of(&ask).calendar_window.as_ref().unwrap();
        assert!(view.first_day <= format!("{year}-01-01"));
        assert!(view.last_day >= format!("{year}-12-31"));
        shell.answer(&ask, wire::FollowGrant::Granted, json!({"snapshots":[]}));
        assert!(shell.pump().is_empty());
        shell.tap_id("cal/next");
    }
    assert_eq!(shell.permission_asks, 1);
}

#[test]
fn three_days_ask_the_phone_for_the_days_they_show() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("calendar");
    shell.tap_id("first/calendar/action");
    let ask = shell.pump().remove(0);
    shell.answer(&ask, wire::FollowGrant::Granted, json!({"snapshots":[]}));
    shell.tap_id("key/view/menu/year");
    let ask = shell.pump().remove(0);
    let read = read_of(&ask).calendar_window.clone().unwrap();
    shell.answer(&ask, wire::FollowGrant::Granted, json!({"snapshots":[]}));
    shell.tap_id("key/view/menu/three");
    assert!(
        shell.pump().is_empty(),
        "the year just read holds these days"
    );
    let asked = (0..30).find_map(|_| {
        shell.tap_id("cal/next");
        shell.pump().into_iter().next()
    });
    let view = read_of(&asked.unwrap()).calendar_window.clone().unwrap();
    assert!(view.last_day > read.last_day, "{view:?}");
    assert_eq!(
        centraid_screens::kit::civil::plus_days(&view.first_day, 14 + 2 + 14).as_deref(),
        Some(view.last_day.as_str())
    );
}

#[test]
fn connected_empty_phone_calendar_offers_details_and_month_navigation() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("calendar");
    shell.tap_id("first/calendar/action");
    let ask = shell.pump().remove(0);
    assert_eq!(read_of(&ask).system, "calendar");
    shell.answer(&ask, wire::FollowGrant::Granted, json!({"snapshots":[]}));
    shell.pump();
    let status = shell
        .verb(wire::FollowVerb::Status, "calendar")
        .status
        .unwrap();
    assert!(status.enrolled && status.read, "{status:?}");
    shell.open("calendar");
    let shown = shell.rendered();
    assert!(
        shown.contains("Your phone has no events to show yet."),
        "{shown}"
    );
    assert!(!shown.contains("Connect your calendar"));
    shell.tap_id("header/period");
    assert!(shell.rendered().contains("cal/next"));
}

#[test]
fn a_store_not_connected_says_what_comes_in_and_offers_one_key() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("follow/store/calendar");
    let drawn = shell.rendered();
    assert!(
        drawn.contains("Bring in your phone’s calendars.")
            && drawn
                .contains("Once connected, new and changed events come in. Nothing is sent back."),
        "{drawn}"
    );
    assert_eq!(drawn.matches("\"Connect\"").count(), 1, "{drawn}");
    assert!(drawn.contains("subtitle=\"Not connected\""), "{drawn}");
    shell.tap_id("store/enrol");
    assert_eq!(shell.pump().len(), 1, "the one key asks the phone");
}

#[test]
fn nothing_claims_to_come_in_before_a_store_is_connected() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    for key in [
        "people",
        "calendar",
        "reminders",
        "docs",
        "health",
        "photos/collections",
        "follow/store/contacts",
        "follow/store/calendar",
        "follow/store/reminders",
        "follow/store/files",
        "follow/store/health",
        "follow/store/camera_roll",
    ] {
        shell.open(key);
        let drawn = shell.rendered();
        assert!(
            !drawn.contains("Changes on your phone come in") && !drawn.contains("keep coming in"),
            "{key}: {drawn}"
        );
    }
}

#[test]
fn the_folders_page_asks_for_a_folder_and_goes_back_to_docs() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("follow/store/files");
    let drawn = shell.rendered();
    assert!(drawn.contains("\"Connected folders\""), "{drawn}");
    assert!(drawn.contains("\"Connect a folder\""), "{drawn}");
    assert!(
        drawn.contains("back") && drawn.contains("\"Docs\"") && !drawn.contains("Collections"),
        "{drawn}"
    );
    shell.tap_id("store/enrol");
    assert_eq!(shell.pump().len(), 1, "the one key asks for the folder");
}

#[test]
fn a_refused_store_reads_access_off_on_the_connect_pages_too() {
    for (root, row, page, title) in [
        (
            "photos/collections",
            "Connect iPhone Photos",
            "photos",
            "Photo library access is off. Photos and videos you add here stay visible.",
        ),
        (
            "people",
            "Connect iPhone Contacts",
            "follow/store/contacts",
            "Access to phone contacts is off. People you add here stay visible.",
        ),
        (
            "calendar",
            "Connect iPhone Calendar",
            "follow/store/calendar",
            "Access to your phone calendar is off. Events you add here stay visible.",
        ),
        (
            "health",
            "Connect to Apple Health",
            "health/connect",
            "Centraid can’t see your health data.",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        shell.open(root);
        shell.tap(row);
        if root == "health" {
            shell.tap_id("connect/primary");
        }
        let asks = shell.pump();
        shell.answer(
            &asks[0],
            wire::FollowGrant::Refused,
            serde_json::Value::Null,
        );
        shell.pump();
        shell.open(page);
        let drawn = shell.rendered();
        assert!(
            drawn.contains(title) && drawn.contains("Open Settings"),
            "{page}: {drawn}"
        );
        assert!(
            !drawn.contains("Connect to Apple Health"),
            "{page}: {drawn}"
        );
    }
}

#[test]
fn an_empty_limited_health_pass_keeps_and_qualifies_stored_totals() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("health");
    shell.tap("Connect to Apple Health");
    shell.tap_id("connect/primary");
    let pass = |cursor: &str, days: serde_json::Value| {
        json!({
            "workouts":{"origin":{"ref":"healthkit","label":"Health","cursor":cursor},"records":[],"complete":false,"gone":[]},
            "readings":{"origin":{"ref":"healthkit-readings","label":"Health"},"records":[],"complete":false},
            "totals":{"origin":{"system":"health","ref":"healthkit","cursor":cursor},"days":days}
        })
    };
    for (turn, value) in [Some(300), Some(200), None].into_iter().enumerate() {
        if turn > 0 {
            shell.verb(wire::FollowVerb::Trigger, "health");
        }
        let ask = shell.pump().remove(0);
        let days = value.map_or_else(
            || json!([]),
            |n| {
                json!([
                    {"day":"2026-11-25","metric":"steps","value":n},
                    {"day":"2026-11-26","metric":"steps","value":n}
                ])
            },
        );
        let reply = shell.answer(
            &ask,
            wire::FollowGrant::Limited,
            pass(&format!("cursor-{turn}"), days),
        );
        assert!(!reply.declined);
        shell.pump();
        let total = if turn == 0 { 600 } else { 400 };
        let shown = open_text(&handle, "health/metric/steps");
        assert!(shown.contains(&format!("{total} steps")), "{shown}");
    }
    assert_eq!(shell.permission_asks, 1);
    handle.close();
    handle.close_file().unwrap();
    drop(handle);
    let handle = opened(dir.path());
    let page = open_text(&handle, "health/metric/steps");
    assert!(page.contains("400 steps"), "{page}");
    assert!(
        page.contains("Some saved totals may be out of date."),
        "{page}"
    );
    assert!(page.contains("#health/access"));
    let mut shell = Shell::new(&handle);
    shell.open("health/metric/steps");
    shell.tap_id("health/access");
    assert!(shell.rendered().contains("follow/store/health"));
    assert!(shell.pump().is_empty());
    assert_eq!(shell.permission_asks, 0);
}

#[test]
fn a_metric_follows_access_changes_without_asking_for_another_read() {
    use wire::FollowGrant as Grant;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    shell.open("health");
    shell.tap("Connect to Apple Health");
    shell.tap_id("connect/primary");
    let ask = shell.pump().remove(0);
    let snapshot = json!({
        "totals": {
            "origin": {"system": "health", "ref": "health:primary", "cursor":"first"},
            "days": [{"day":"2026-11-26","metric":"steps","value":125}]
        }
    });
    assert!(!shell.answer(&ask, Grant::Granted, snapshot).declined);
    shell.pump();
    shell.open("health/metric/steps");
    let check = |shell: &Shell<'_>, notice: bool, review: bool| {
        let text = shell.rendered();
        assert!(text.contains("125 steps"), "{text}");
        assert_eq!(
            text.contains("Some saved totals may be out of date."),
            notice,
            "{text}"
        );
        assert_eq!(text.contains("#health/access"), review, "{text}");
    };
    check(&shell, false, false);
    for (grant, notice, review) in [
        (Grant::Limited, true, true),
        (Grant::Granted, false, false),
        (Grant::Refused, true, true),
        (Grant::Restricted, true, false),
    ] {
        observe(&shell, "health", grant);
        assert!(shell.pump().is_empty());
        check(&shell, notice, review);
    }
    observe(&shell, "health", Grant::Granted);
    let retry = shell.pump().remove(0);
    assert!(!read_of(&retry).ask_permission);
    shell.answer(&retry, Grant::Unavailable, serde_json::Value::Null);
    shell.pump();
    check(&shell, true, false);
    shell.verb(wire::FollowVerb::Stop, "health");
    shell.pump();
    shell.open("health/metric/steps");
    check(&shell, true, false);
    assert_eq!(shell.permission_asks, 1);
}

fn read_one_source(
    shell: &mut Shell<'_>,
    system: &str,
    grant: wire::FollowGrant,
    records: serde_json::Value,
    gone: &[&str],
) {
    use wire::FollowVerb::{Enrol, Status, Trigger};
    let enrolled = shell.verb(Status, system).status.unwrap().enrolled;
    assert_eq!(
        shell
            .verb(if enrolled { Trigger } else { Enrol }, system)
            .asked,
        1
    );
    let requests = shell.pump();
    assert_eq!(requests.len(), 1);
    assert_eq!(read_of(&requests[0]).ask_permission, !enrolled);
    let mut input = json!({
        "origin":{"ref":system,"label":"Phone"},
        "records":records, "complete":system!="calendar",
    });
    if !gone.is_empty() {
        input["gone"] = json!(gone);
    }
    let result = shell.answer(&requests[0], grant, input);
    assert!(!result.stale && !result.declined, "{system} {result:?}");
    assert!(shell.pump().is_empty());
}

fn source_id(handle: &Handle, system: &str, external: &str) -> String {
    use centraid_domain::apps::entity;
    let key = if system == "reminders" {
        "phone_reminders"
    } else {
        system
    };
    let origins = read(
        handle,
        &entity::FOLLOWED_STORES,
        &Args::new().text("system", key),
    );
    assert_eq!(origins.len(), 1);
    let rows = read(
        handle,
        &entity::SOURCE_ENTITY,
        &Args::new()
            .text("origin", &origins[0].id)
            .text("external_id", external),
    );
    assert_eq!(rows.len(), 1);
    rows[0].entity_id.clone()
}

#[test]
fn a_local_clear_and_a_local_change_stand_while_other_phone_fields_keep_updating() {
    use super::promise_support::command;
    use centraid_domain::apps::{calendar, entity};
    use wire::FollowGrant::{Granted, Limited};
    for (system, route, command_name, field) in [
        ("contacts", "person", "person.edit", "org"),
        ("calendar", "calendar/event", "event.edit", "location"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        let records = |n: i32| {
            let title = format!("Record {n}");
            let fields = if system == "contacts" {
                json!({"title":title,"org":format!("Team {n}"),"role":format!("Role {n}")})
            } else {
                json!({
                    "title": title, "location": format!("Hall {n}"),
                    "starts": format!("2026-12-0{n}T10:00:00"),
                    "ends": format!("2026-12-0{n}T11:00:00"),
                    "zone": "Europe/Paris"
                })
            };
            json!([{"external_id":"one","fields":fields}])
        };
        read_one_source(&mut shell, system, Granted, records(1), &[]);
        let id = source_id(&handle, system, "one");
        let args = Args::new().text("id", &id);
        let changes = if system == "contacts" {
            json!({"id":id,"org":null})
        } else {
            json!({"id":id,"location":"My hall"})
        };
        command(&handle, command_name, changes, "local");
        for (n, grant) in [(2, Limited), (3, Granted), (3, Granted)] {
            read_one_source(&mut shell, system, grant, records(n), &[]);
            assert_eq!(source_id(&handle, system, "one"), id);
            assert_eq!(
                read(&handle, &entity::META_BY_ID, &args)[0].title,
                format!("Record {n}")
            );
            if system == "contacts" {
                let person =
                    read(&handle, &people_reads::BY_ID, &args.clone().int("now", NOW)).remove(0);
                assert_eq!(person.org, None);
                assert_eq!(person.role, Some(format!("Role {n}")));
            } else {
                let event = read(&handle, &calendar::BY_ID, &args).remove(0);
                assert_eq!(event.location.as_deref(), Some("My hall"));
                assert_eq!(event.starts, format!("2026-12-0{n}T09:00:00.000Z"));
            }
            let current = read(&handle, &entity::PHONE_DIFFERENCES, &args).remove(0);
            let selector = format!("phone-says/{}/{field}", current.id);
            shell.open(&format!("{route}/{id}"));
            assert!(shell.rendered().contains(&selector), "{}", shell.rendered());
            shell.open(if system == "contacts" {
                "people"
            } else {
                "calendar"
            });
        }
        let source = read(&handle, &entity::PHONE_DIFFERENCES, &args).remove(0);
        shell.open(&format!("{route}/{id}"));
        shell.tap_id(&format!("phone-says/{}/{field}", source.id));
        let latest = if system == "contacts" {
            read(&handle, &people_reads::BY_ID, &args.clone().int("now", NOW))
                .remove(0)
                .org
        } else {
            read(&handle, &calendar::BY_ID, &args).remove(0).location
        };
        assert_eq!(
            latest.as_deref(),
            Some(if system == "contacts" {
                "Team 3"
            } else {
                "Hall 3"
            })
        );
        assert_eq!(
            read(&handle, &entity::PHONE_DIFFERENCES, &args)[0].stated,
            source.stated
        );
        assert_eq!(shell.permission_asks, 1);
    }
}

#[test]
fn a_local_completion_and_a_local_due_date_each_survive_the_other_field_changing() {
    use super::promise_support::command;
    use centraid_domain::apps::reminders;
    use wire::FollowGrant::Granted;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    let items = |due: &str, done: bool| {
        json!([
            {"external_id":"date", "fields":{
                "title":"Date", "due":due,
                "status": if done { "done" } else { "open" },
                "done_at": done.then_some("2026-11-26T09:30:00Z")
            }},
            {"external_id":"completion","fields":{"title":"Completion","due":due,"status":"open","done_at":null}}
        ])
    };
    read_one_source(
        &mut shell,
        "reminders",
        Granted,
        items("2026-11-27", false),
        &[],
    );
    let date = source_id(&handle, "reminders", "date");
    let completion = source_id(&handle, "reminders", "completion");
    command(
        &handle,
        "task.edit",
        json!({"id":date,"due":"2026-11-30"}),
        "date",
    );
    command(&handle, "task.complete", json!({"id":completion}), "done");
    for due in ["2026-11-28", "2026-11-29", "2026-11-29"] {
        read_one_source(&mut shell, "reminders", Granted, items(due, true), &[]);
        for (external, id, want) in [
            ("date", &date, "2026-11-30"),
            ("completion", &completion, due),
        ] {
            assert_eq!(source_id(&handle, "reminders", external), *id);
            let task = read(&handle, &reminders::BY_ID, &Args::new().text("id", id)).remove(0);
            assert_eq!(task.status, "done");
            assert_eq!(task.due.as_deref(), Some(want));
        }
    }
}

#[test]
fn confirmed_gone_retains_edits_and_restores_only_the_untouched_copy_on_return() {
    use super::promise_support::command;
    use centraid_domain::apps::entity;
    use wire::FollowGrant::{Granted, Limited};
    for system in ["contacts", "calendar", "reminders"] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        let item = |external: &str, title: &str| {
            let mut fields = json!({"title": title});
            if system == "calendar" {
                fields["starts"] = json!("2026-12-04T10:00:00");
                fields["ends"] = json!("2026-12-04T11:00:00");
                fields["zone"] = json!("Europe/Paris");
            }
            json!({"external_id":external,"fields":fields})
        };
        let clean = item("b", "Clean");
        read_one_source(
            &mut shell,
            system,
            Granted,
            json!([item("a", "First"), clean]),
            &[],
        );
        let edited = source_id(&handle, system, "a");
        let original = source_id(&handle, system, "b");
        let edited_args = Args::new().text("id", &edited);
        let clean_args = Args::new().text("id", &original);
        command(
            &handle,
            "entity.retitle",
            json!({"id":edited,"title":"Local name"}),
            "mine",
        );
        let gone = if system == "calendar" {
            &["a", "b"][..]
        } else {
            &[]
        };
        read_one_source(&mut shell, system, Limited, json!([]), gone);
        assert_eq!(source_id(&handle, system, "a"), edited);
        assert_eq!(source_id(&handle, system, "b"), original);
        assert_eq!(
            read(&handle, &entity::META_BY_ID, &clean_args)[0].title,
            "Clean"
        );
        read_one_source(&mut shell, system, Granted, json!([]), gone);
        assert!(read(&handle, &entity::PHONE_DIFFERENCES, &edited_args).is_empty());
        assert_eq!(
            read(&handle, &entity::META_BY_ID, &edited_args)[0].title,
            "Local name"
        );
        assert!(read(&handle, &entity::META_BY_ID, &clean_args).is_empty());
        read_one_source(&mut shell, system, Granted, json!([clean]), &[]);
        assert_eq!(source_id(&handle, system, "b"), original);
        assert_eq!(
            read(&handle, &entity::META_BY_ID, &clean_args)[0].title,
            "Clean"
        );
        assert_eq!(
            read(&handle, &entity::META_BY_ID, &edited_args)[0].title,
            "Local name"
        );
    }
}

fn phone_steps(cursor: &str, value: i32) -> serde_json::Value {
    json!({
        "workouts": {
            "origin": {"ref":"health:workouts", "label":"Health", "cursor":cursor},
            "records": [], "complete": false, "gone": []
        },
        "readings": {
            "origin": {"ref":"health:readings", "label":"Health"},
            "records": [], "complete": false
        },
        "totals": {
            "origin": {"system":"health", "ref":"health:totals"},
            "days": [{"day":"2026-11-26", "metric":"steps", "value":value}]
        }
    })
}

#[test]
fn grants_alone_do_not_reconnect_and_a_late_reply_cannot_undo_disconnection() {
    use wire::FollowGrant::{Granted, Refused};
    use wire::FollowVerb::{Enrol, Status, Stop, Trigger};
    use wire::room_lifecycle::Phase::{Background, Foreground};
    for system in [
        "contacts",
        "calendar",
        "reminders",
        "camera_roll",
        "files",
        "health",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path());
        let mut shell = Shell::new(&handle);
        let mut snapshot = match system {
            "camera_roll" => json!({
                "origin":{"ref":"camera","label":"Library","cursor":"next"},
                "records":[], "complete":true, "has_more":false
            }),
            "health" => phone_steps("first", 125),
            "files" => {
                json!({"origin":{"ref":"/Documents/Local","label":"Local"},"records":[],"complete":true})
            }
            _ => json!({"origin":{"ref":system,"label":"Phone"},"records":[],"complete":false}),
        };
        for round in 0..2 {
            if system == "files" && round == 1 {
                snapshot["origin"]["previous_ref"] = json!("/Documents/Local");
                snapshot["origin"]["ref"] = json!("new-grant");
            }
            if system != "files" {
                assert_eq!(observe(&shell, system, Granted).asked, 0);
            }
            assert_eq!(shell.verb(Trigger, system).asked, 0);
            assert_eq!(shell.verb(Enrol, system).asked, 1);
            let asked = shell.pump().remove(0);
            assert!(read_of(&asked).ask_permission);
            shell.answer(&asked, Refused, serde_json::Value::Null);
            assert!(shell.answer(&asked, Granted, snapshot.clone()).stale);
            lifecycle(&handle, Background);
            lifecycle(&handle, Foreground);
            assert!(shell.pump().is_empty(), "{system}");
            assert!(!shell.verb(Status, system).status.unwrap().enrolled);
            assert_eq!(shell.verb(Enrol, system).asked, 1);
            let asked = shell.pump().remove(0);
            let accepted = shell.answer(&asked, Granted, snapshot.clone());
            assert!(
                !accepted.declined && !accepted.stale,
                "{system} {accepted:?}"
            );
            let sent = shell.pump();
            assert!(sent.is_empty(), "{system} {sent:?}");
            lifecycle(&handle, Background);
            lifecycle(&handle, Foreground);
            let mut sent = shell.pump();
            assert_eq!(sent.len(), 1, "{system}");
            let pending = sent.remove(0);
            assert_eq!(read_of(&pending).system, system);
            assert!(!read_of(&pending).ask_permission);
            if system == "files" {
                let reference = if round == 0 {
                    "/Documents/Local"
                } else {
                    "new-grant"
                };
                assert_eq!(read_of(&pending).folder_refs, [reference]);
            }
            let stopped = shell.verb(Stop, system);
            assert!(!stopped.declined, "{system} {stopped:?}");
            assert!(shell.answer(&pending, Granted, snapshot.clone()).stale);
            assert!(!shell.verb(Status, system).status.unwrap().enrolled);
            let sent = shell.pump();
            assert!(sent.is_empty(), "{system} {sent:?}");
        }
    }
}

#[test]
fn a_health_correction_stands_until_the_phone_agrees_then_follows_again() {
    use super::promise_support::command;
    use centraid_domain::apps::{entity, health};
    use wire::FollowGrant::Granted;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut shell = Shell::new(&handle);
    let owner = read(&handle, &entity::VAULT_INFO, &Args::new())
        .remove(0)
        .self_id;
    let day = "2026-11-26";
    let latest = || {
        read(
            &handle,
            &health::DAY_TOTALS,
            &Args::new().text("person", &owner).day("day", day),
        )
        .remove(0)
    };
    for (index, value) in [1000, 1100, 1250, 1200, 1300, 1400, 1450]
        .into_iter()
        .enumerate()
    {
        if index == 0 {
            shell.verb(wire::FollowVerb::Enrol, "health");
        } else {
            lifecycle(&handle, wire::room_lifecycle::Phase::Background);
            lifecycle(&handle, wire::room_lifecycle::Phase::Foreground);
        }
        let request = shell.pump().remove(0);
        let result = shell.answer(&request, Granted, phone_steps(&format!("p{index}"), value));
        assert!(!result.stale && !result.declined);
        assert!(shell.pump().is_empty());
        let total = latest();
        assert_eq!(total.stated_value, Some(f64::from(value)));
        if index == 0 {
            command(
                &handle,
                "measurement.add",
                json!({"day":day,"metric":"steps","value":1200}),
                "mine",
            );
        } else if index <= 2 {
            assert_eq!(total.value, 1200.0);
            assert!(!total.follows_source());
        } else {
            assert!(total.follows_source());
            assert_eq!(total.value, f64::from(value));
            if value == 1400 {
                command(
                    &handle,
                    "measurement.add",
                    json!({"day":day,"metric":"steps","value":1350}),
                    "correct-again",
                );
                assert!(!latest().follows_source());
                command(
                    &handle,
                    "measurement.clear",
                    json!({"day":day,"metric":"steps"}),
                    "take",
                );
                assert_eq!(latest().value, 1400.);
                assert!(latest().follows_source());
            }
        }
    }
}
