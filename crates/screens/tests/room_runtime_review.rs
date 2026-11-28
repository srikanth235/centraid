use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::entity;
use centraid_domain::read::{Args, Reader};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const BACKUP_PRODUCER_TEST_SCREEN: &str = "runtime-review-backup-producer";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("runtime-review")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is founded");
    centraid_screens::attach(&handle);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request answers");
    match answer.kind.expect("response kind") {
        wire::response::Kind::Room(response) => response.shown,
        other => panic!("expected room response, got {other:?}"),
    }
}

fn room_response(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request answers");
    match answer.kind.expect("response kind") {
        wire::response::Kind::Room(response) => response,
        other => panic!("expected room response, got {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, tab: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn tap(handle: &Handle, instance: u64, selector_id: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector_id.to_owned(),
                })),
            }),
        }),
    )
    .into_iter()
    .next()
    .expect("tap rebuilds a room")
}

fn change_text(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    seq: u64,
    value: &str,
) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: selector_id.to_owned(),
                    seq,
                    value: Some(wire::room_change::Value::Text(value.to_owned())),
                })),
            }),
        }),
    )
    .into_iter()
    .next()
    .expect("text change rebuilds room")
}

fn active_notes(handle: &Handle) -> usize {
    let reader = Reader::open(handle.path()).expect("the reader opens");
    let mut after = None;
    let mut count = 0;
    loop {
        let mut args = Args::new().text("kind", "note");
        if let Some(cursor) = after {
            args = args.after(cursor);
        }
        let page = reader
            .run(&entity::TITLES_BY_KIND_PAGE, &args)
            .expect("notes read");
        count += page.rows.len();
        let Some(next) = page.next else { break };
        after = Some(next);
    }
    count
}

fn ready(room: &wire::Room) -> &wire::RoomReady {
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("ready room expected, got {:?}", room.state);
    };
    ready
}

#[test]
fn select_all_caps_at_the_bulk_action_limit_and_one_undo_restores_all_selected_rows() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    for index in 0..600 {
        let result = handle
            .command(
                "note.create",
                &json!({ "title": format!("Bulk item {index:03}"), "body": "" }),
                &format!("bulk-note-{index}"),
            )
            .expect("note creation succeeds");
        assert_eq!(result.status, centraid_vault::CommandStatus::Executed);
    }

    let mut shown = open(&handle, "notes", "notes");
    loop {
        let room = shown.room.as_ref().expect("notes room");
        let has_more = ready(room).blocks.iter().any(|block| {
            matches!(
                block.kind.as_ref(),
                Some(wire::room_block::Kind::Section(section))
                    if !section.next_page_selector_id.is_empty()
            )
        });
        if !has_more {
            break;
        }
        shown = tap(&handle, shown.instance, "section/notes/more");
    }
    assert_eq!(active_notes(&handle), 600);

    let row = ready(shown.room.as_ref().expect("notes room"))
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => Some(section),
            _ => None,
        })
        .flat_map(|section| section.blocks.iter())
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) => Some(row),
            _ => None,
        })
        .expect("first note row");
    let select = row
        .menu
        .as_ref()
        .into_iter()
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
        .find(|item| item.selector_id.ends_with("/menu/select"))
        .expect("row has Select command")
        .selector_id
        .clone();
    shown = tap(&handle, shown.instance, &select);
    shown = tap(&handle, shown.instance, "selection/all");
    let room = shown.room.as_ref().expect("selection room");
    assert_eq!(room.selection.as_ref().expect("selection bar").count, 500);
    assert_eq!(
        room.status_line.as_ref().map(|line| line.sentence.as_str()),
        Some("Select no more than 500 items at once.")
    );

    shown = tap(&handle, shown.instance, "selection/trash");
    assert_eq!(active_notes(&handle), 100);
    let undo = shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("bulk action has status");
    assert_eq!(undo.action_label, "Undo");
    let _restored = tap(&handle, shown.instance, &undo.action_selector_id);
    assert_eq!(active_notes(&handle), 600);
}

#[test]
fn organizer_show_more_keeps_the_first_page_visible() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    let note = handle
        .command(
            "note.create",
            &json!({ "title": "Organize pages", "body": "" }),
            "organize-note",
        )
        .expect("note created")
        .output["id"]
        .as_str()
        .expect("note id")
        .to_owned();
    let mut notebooks = Vec::new();
    for index in 0..51 {
        let output = handle
            .command(
                "container.create",
                &json!({ "kind": "notebook", "title": format!("Destination {index:03}") }),
                &format!("destination-{index}"),
            )
            .expect("notebook created")
            .output;
        notebooks.push(output["id"].as_str().expect("notebook id").to_owned());
    }
    let first = notebooks.iter().min().expect("notebook exists");
    let last = notebooks.iter().max().expect("notebook exists");
    let organizer = open(&handle, &format!("organize/{note}"), "notes");
    let first_page = format!("{:?}", organizer.room);
    assert!(first_page.contains(&format!("organize/move/{first}")));
    assert!(!first_page.contains(&format!("organize/move/{last}")));
    let second = tap(&handle, organizer.instance, "organize/more/move:notebook");
    let both_pages = format!("{:?}", second.room);
    assert!(both_pages.contains(&format!("organize/move/{first}")));
    assert!(both_pages.contains(&format!("organize/move/{last}")));
}

#[test]
fn link_picker_show_more_keeps_the_first_page_visible() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    let source = handle
        .command(
            "note.create",
            &json!({ "title": "Source note", "body": "" }),
            "source-note",
        )
        .expect("source created")
        .output["id"]
        .as_str()
        .expect("source id")
        .to_owned();
    let mut targets = Vec::new();
    for index in 0..35 {
        let output = handle
            .command(
                "note.create",
                &json!({ "title": format!("Target {index:02}"), "body": "" }),
                &format!("link-target-{index}"),
            )
            .expect("target created")
            .output;
        targets.push(output["id"].as_str().expect("target id").to_owned());
    }
    let picker = open(&handle, &format!("notes/note/{source}/link"), "notes");
    let query_selector = ready(picker.room.as_ref().expect("picker room"))
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => form.fields.first(),
            _ => None,
        })
        .expect("search field")
        .selector_id
        .clone();
    let first_page = change_text(&handle, picker.instance, &query_selector, 1, "Target");
    let first_page_text = format!("{:?}", first_page.room);
    let final_target = targets.iter().max().expect("target exists");
    assert!(!first_page_text.contains(&format!("target/{final_target}")));
    let first_target_selector = ready(first_page.room.as_ref().expect("first results"))
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => Some(section),
            _ => None,
        })
        .flat_map(|section| &section.blocks)
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) if row.selector_id.starts_with("target/") => {
                Some(row.selector_id.clone())
            }
            _ => None,
        })
        .expect("first target row")
        .replace("target/", "");
    let second_page = tap(&handle, first_page.instance, "results/next");
    let both_pages_text = format!("{:?}", second_page.room);
    assert!(both_pages_text.contains(&format!("target/{final_target}")));
    assert!(both_pages_text.contains(&format!("target/{first_target_selector}")));
}

#[test]
fn settings_recovery_confirm_opens_the_rust_words_screen_once() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    let opened = open(&handle, "settings/recovery-key", "home");
    let confirmed = room_response(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: opened.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: "confirm/yes".to_owned(),
                })),
            }),
        }),
    );
    assert_eq!(confirmed.effects.len(), 1);
    let effect = &confirmed.effects[0];
    let Some(wire::shell_effect::Kind::OpenScreen(open)) = effect.kind.as_ref() else {
        panic!("confirmation must hand the exact Rust-owned screen route to the shell");
    };
    assert_eq!(
        open.route.as_ref(),
        Some(&centraid_screens::custody::routes::show())
    );
    assert!(
        !confirmed
            .effects
            .iter()
            .any(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::OwnerCheck(_))))
    );
}

struct BackupProducerRuntime;

impl centraid_screens::Screen for BackupProducerRuntime {
    fn update(
        &mut self,
        event: wire::ScreenEvent,
        ctx: &centraid_screens::Ctx<'_>,
    ) -> Vec<wire::Effect> {
        use wire::screen_event::Kind as E;
        match event.kind {
            Some(E::Appeared(_)) => {
                let reading = centraid_screens::backup::reading::Reading {
                    destinations: vec![centraid_screens::backup::reading::Destination {
                        gateway_id: "backup-device".to_owned(),
                        label: "Home laptop".to_owned(),
                        last_ack_ms: Some(NOW - 4 * 86_400_000),
                        paired_at_ms: Some(NOW - 10 * 86_400_000),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                let offer = centraid_screens::backup::alerts::offer_of(
                    centraid_screens::strings::Locale::En,
                    "UTC",
                    &centraid_screens::backup::reading::Standing {
                        reading,
                        now_ms: NOW,
                    },
                );
                ctx.alerts().offer(ctx, "backup", offer);
            }
            Some(E::BackupHome(event))
                if matches!(
                    event.kind,
                    Some(wire::backup_home_event::Kind::NotifyAllow(_))
                ) =>
            {
                ctx.alerts().ask(ctx);
            }
            _ => {}
        }
        Vec::new()
    }

    fn view(&self, _ctx: &centraid_screens::Ctx<'_>) -> wire::ViewState {
        wire::ViewState::default()
    }
}

#[test]
fn backup_alert_producer_uses_runtime_screen_context_bridge() {
    #[derive(Default)]
    struct NotifyContext {
        offers: std::sync::Mutex<Vec<(String, centraid_core::notify::Offer)>>,
        asks: std::sync::Mutex<usize>,
    }

    impl centraid_core::screens::ScreenCtx for NotifyContext {
        fn load(&self, _: &wire::LoadRequest) -> centraid_core::Result<wire::LoadResponse> {
            Err(centraid_core::CoreError::Unsupported {
                type_url: "test.load".to_owned(),
            })
        }

        fn act(&self, _: &wire::ActRequest) -> centraid_core::Result<wire::ActResponse> {
            Err(centraid_core::CoreError::Unsupported {
                type_url: "test.act".to_owned(),
            })
        }

        fn push(&self, _: wire::ScreenUpdate) {}

        fn wake_after(&self, _: std::time::Duration) {}

        fn notify_offer(
            &self,
            producer: &str,
            offer: centraid_core::notify::Offer,
        ) -> centraid_core::Result<()> {
            self.offers
                .lock()
                .expect("offer lock is healthy")
                .push((producer.to_owned(), offer));
            Ok(())
        }

        fn notify_ask_permission(&self) -> centraid_core::Result<()> {
            *self.asks.lock().expect("ask lock is healthy") += 1;
            Ok(())
        }
    }

    let route = wire::Route {
        screen: BACKUP_PRODUCER_TEST_SCREEN.to_owned(),
        ..Default::default()
    };
    let runtime = centraid_screens::Runtime::new(
        centraid_screens::Registry::default().with(BACKUP_PRODUCER_TEST_SCREEN, |_| {
            Some(Box::new(BackupProducerRuntime))
        }),
        vec![("home".to_owned(), route)],
    );
    let context = NotifyContext::default();
    let response = centraid_core::screens::ScreenHost::call(
        &runtime,
        &context,
        &wire::ScreenRequest {
            kind: Some(wire::screen_request::Kind::Snapshot(
                wire::SnapshotRequest {},
            )),
        },
    )
    .expect("opening the screen runtime answers");
    let instance = response
        .update
        .expect("runtime returns its initial update")
        .views
        .first()
        .expect("the producer screen opens")
        .instance;

    let (producer, offer) = context
        .offers
        .lock()
        .expect("offer lock is healthy")
        .first()
        .cloned()
        .expect("the Backup producer offers through ScreenCtx");
    assert_eq!(producer, "backup");
    assert_eq!(offer.notices.len(), 2);
    assert!(offer.notices.iter().all(|notice| notice.backup));
    assert!(
        offer
            .notices
            .iter()
            .all(|notice| notice.id.starts_with("backup-stale:"))
    );
    assert_eq!(offer.wanted.len(), offer.notices.len());

    let _ = centraid_core::screens::ScreenHost::call(
        &runtime,
        &context,
        &wire::ScreenRequest {
            kind: Some(wire::screen_request::Kind::Send(wire::InstanceEvent {
                instance,
                event: Some(wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::BackupHome(
                        wire::BackupHomeEvent {
                            kind: Some(wire::backup_home_event::Kind::NotifyAllow(
                                wire::backup_home_event::NotifyAllow {},
                            )),
                        },
                    )),
                }),
            })),
        },
    )
    .expect("the member's Allow action reaches the screen runtime");
    assert_eq!(*context.asks.lock().expect("ask lock is healthy"), 1);
}
