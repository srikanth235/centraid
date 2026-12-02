//! Chat end to end over a real core with the stand-in model (#1217): the phone's facts decide the
//! phase, a sent question streams into the room through `Event.assist`, a proposed change is made
//! and taken back by taps, and a read that finds nothing or a refusal says so with Try again.

use std::sync::Arc;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::shell;
use centraid_vault::clock::{FixedClock, SeededIds};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const TAB: &str = "chat";

struct Phone {
    _dir: tempfile::TempDir,
    handle: Handle,
    seq: u64,
}

fn phone(mock: bool) -> Phone {
    let dir = tempfile::tempdir().expect("tempdir");
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.path().join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("screen-chat-live")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is found");
    if mock {
        handle.assist().use_mock_model();
    }
    handle.attach_rooms(Arc::new(centraid_screens::room::RoomRuntime::new(
        shell::registry(),
    )));
    Phone {
        _dir: dir,
        handle,
        seq: 0,
    }
}

fn thread(room: &wire::Room) -> wire::RoomChatThread {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("the chat room is not ready: {room:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::ChatThread(thread)) => Some((**thread).clone()),
            _ => None,
        })
        .expect("the room draws a conversation")
}

impl Phone {
    fn call(&self, kind: wire::room_request::Kind) -> wire::RoomResponse {
        let answer = self
            .handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                    kind: Some(kind),
                })),
            })
            .expect("the room call succeeds");
        match answer.kind {
            Some(wire::response::Kind::Room(response)) => response,
            other => panic!("expected a room response, got {other:?}"),
        }
    }

    fn open(&self) -> wire::RoomShown {
        self.call(wire::room_request::Kind::Open(wire::RoomOpen {
            key: "chat".to_owned(),
            tab: TAB.to_owned(),
            root: true,
            ..Default::default()
        }))
        .shown
        .into_iter()
        .last()
        .expect("the chat is shown")
    }

    fn facts(&self, network: wire::AssistNetwork) -> Option<wire::RoomShown> {
        let models = self._dir.path().join("models");
        self.call(wire::room_request::Kind::Facts(wire::RoomDeviceFacts {
            facts: Some(wire::AssistFacts {
                network: network as i32,
                free_bytes: 64 << 30,
                memory_bytes: 8 << 30,
            }),
            models_dir: models.to_string_lossy().into_owned(),
            cache_dir: models.join("kv-cache").to_string_lossy().into_owned(),
        }))
        .shown
        .into_iter()
        .last()
    }

    fn event(&self, instance: u64, kind: wire::room_event::Kind) -> wire::RoomResponse {
        self.call(wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }))
    }

    fn tap(&self, instance: u64, selector_id: &str) -> wire::RoomResponse {
        assert!(!selector_id.is_empty(), "a tap names a selector");
        self.event(
            instance,
            wire::room_event::Kind::Tap(wire::RoomTap {
                selector_id: selector_id.to_owned(),
            }),
        )
    }

    /// Types `text` into the composer and taps Send; returns the room the stream ends on.
    fn ask(&mut self, shown: &wire::RoomShown, text: &str) -> wire::RoomShown {
        let room = shown.room.as_ref().expect("a room");
        let composer = thread(room).composer.expect("the composer is drawn");
        self.seq += 1;
        let _ = self.event(
            shown.instance,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: composer.text_selector_id.clone(),
                seq: self.seq,
                value: Some(wire::room_change::Value::Text(text.to_owned())),
            }),
        );
        let sent = self.tap(shown.instance, &composer.send_selector_id);
        let mut last = sent.shown.into_iter().last().expect("the send redraws");
        assert!(
            thread(last.room.as_ref().expect("room"))
                .messages
                .iter()
                .any(|m| m.mine && m.text == text),
            "the question shows at once"
        );
        self.settle(&mut last);
        last
    }

    /// Collects pushed rooms until the newest answer stops streaming.
    fn settle(&self, last: &mut wire::RoomShown) {
        for _ in 0..2000 {
            let streaming = thread(last.room.as_ref().expect("room"))
                .messages
                .last()
                .is_some_and(|m| m.streaming);
            if !streaming {
                return;
            }
            match self.handle.next_event(Duration::from_secs(10)) {
                Ok(Some(wire::Event {
                    kind: Some(wire::event::Kind::Room(shown)),
                })) if shown.instance == last.instance => *last = *shown,
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        panic!("the answer never finished streaming");
    }
}

fn answer(shown: &wire::RoomShown) -> wire::RoomChatMessage {
    thread(shown.room.as_ref().expect("room"))
        .messages
        .last()
        .cloned()
        .expect("an answer")
}

fn action<'a>(actions: &'a [wire::RoomAction], label: &str) -> &'a wire::RoomAction {
    actions
        .iter()
        .find(|a| a.label == label)
        .unwrap_or_else(|| panic!("no {label} among {actions:?}"))
}

#[test]
fn the_chat_checks_the_phone_first_and_draws_no_composer_until_it_can_send() {
    let phone = phone(true);
    let shown = phone.open();
    let first = thread(shown.room.as_ref().expect("room"));
    assert!(
        first.composer.is_none(),
        "no composer before the phone is known"
    );
    let setup = first.setup.expect("the lifecycle shows");
    assert_eq!(setup.phase(), wire::RoomChatPhase::Checking);
    assert_eq!(setup.title, "Checking this phone");

    let ready = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("the facts redraw the chat");
    let ready = thread(ready.room.as_ref().expect("room"));
    assert!(ready.setup.is_none());
    let composer = ready.composer.expect("the composer is drawn once ready");
    assert!(!composer.text_selector_id.is_empty());
    assert!(!composer.send_selector_id.is_empty());
    assert_eq!(ready.intro, "Ask about anything in your vault.");
}

#[test]
fn without_a_model_the_chat_offers_the_download_on_wifi_or_mobile_data() {
    let phone = phone(false);
    let _ = phone.open();
    let shown = phone
        .facts(wire::AssistNetwork::Cellular)
        .expect("the facts redraw the chat");
    let drawn = thread(shown.room.as_ref().expect("room"));
    assert!(drawn.composer.is_none());
    let setup = drawn.setup.expect("the offer shows");
    assert_eq!(setup.phase(), wire::RoomChatPhase::Offer);
    assert_eq!(setup.title, "Chat runs on this phone");
    let mobile = action(&setup.actions, "Use mobile data instead")
        .selector_id
        .clone();
    action(&setup.actions, "Download on Wi‑Fi");

    let asked = phone.tap(shown.instance, &mobile);
    let asked = asked.shown.last().expect("redrawn");
    let setup = thread(asked.room.as_ref().expect("room"))
        .setup
        .expect("still setting up");
    assert_eq!(setup.phase(), wire::RoomChatPhase::AskMobileData);
    let ask = setup.ask.expect("the mobile-data question");
    assert_eq!(ask.title, "Use mobile data?");

    let now = action(&ask.actions, "Download now").selector_id.clone();
    let started = phone.tap(asked.instance, &now);
    assert!(
        started.effects.iter().any(|e| matches!(
            &e.kind,
            Some(wire::shell_effect::Kind::ModelDownload(d))
                if d.transfer.as_ref().is_some_and(|t| t.allow_cellular)
        )),
        "the transfer starts on mobile data: {:?}",
        started.effects
    );
    let setup = thread(
        started
            .shown
            .last()
            .and_then(|s| s.room.as_ref())
            .expect("room"),
    )
    .setup
    .expect("downloading");
    assert_eq!(setup.phase(), wire::RoomChatPhase::Downloading);
    action(&setup.actions, "Pause");
}

#[test]
fn a_question_streams_in_and_offers_copy_edit_and_try_again() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let done = phone.ask(&shown, "hello there");
    let reply = answer(&done);
    assert!(!reply.mine);
    assert_eq!(reply.text, centraid_core::assist::mock::REPLY);
    action(&reply.actions, "Copy");
    action(&reply.actions, "Try again");
    let question = &thread(done.room.as_ref().expect("room")).messages[0];
    action(&question.actions, "Edit");
}

#[test]
fn a_picked_image_crosses_the_room_boundary_and_the_core_decodes_it() {
    let mut phone = phone(true);
    let _ = phone.open();
    let mut shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    // A corrupt transfer must take the Core's unreadable-image path. If the room drops
    // attachments, both requests incorrectly receive the ordinary successful answer.
    for (bytes, readable) in [
        (b"not a photograph".as_slice(), false),
        (
            include_bytes!("../../../assets/assist/bundle-health/red.png").as_slice(),
            true,
        ),
    ] {
        let composer = thread(shown.room.as_ref().expect("room"))
            .composer
            .expect("composer");
        let pressed = phone.tap(shown.instance, &composer.attach_selector_id);
        let effect = pressed.effects.first().expect("photo picker");
        assert!(
            matches!(&effect.kind, Some(wire::shell_effect::Kind::PickPhoto(pick)) if pick.for_chat)
        );
        let picked = phone.event(
            shown.instance,
            wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                effect_id: effect.effect_id,
                outcome: Some(wire::shell_effect_result::Outcome::Picked(
                    wire::ShellPicked {
                        items: vec![wire::ShellPickedItem {
                            name: "receipt.png".into(),
                            media_type: "image/png".into(),
                            chat_image: bytes.to_vec(),
                            ocr_lines: vec!["TOTAL 25.00".into()],
                            ..Default::default()
                        }],
                    },
                )),
            }),
        );
        shown = picked.shown.into_iter().last().expect("attachment redraw");
        let draft = thread(shown.room.as_ref().expect("room"))
            .composer
            .expect("composer");
        assert_eq!(draft.attachments.len(), 1);
        shown = phone.ask(&shown, "What does my receipt show?");
        let messages = thread(shown.room.as_ref().expect("room")).messages;
        assert_eq!(
            messages
                .iter()
                .rev()
                .find(|message| message.mine)
                .expect("question")
                .items[0]
                .title,
            "receipt.png"
        );
        assert_eq!(
            answer(&shown).text == centraid_core::assist::mock::REPLY,
            readable
        );
    }
}

#[test]
fn health_requires_a_tap_and_starts_off_again_for_a_new_chat() {
    let phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let composer = thread(shown.room.as_ref().expect("room"))
        .composer
        .expect("composer");
    assert!(!composer.health_allowed);
    let switch = composer.health_access.expect("visible Health permission");
    let result = phone.tap(shown.instance, &switch.selector_id);
    let allowed = result.shown.last().expect("redrawn");
    assert!(
        thread(allowed.room.as_ref().expect("room"))
            .composer
            .expect("composer")
            .health_allowed
    );
    let revoked = phone.tap(shown.instance, &switch.selector_id);
    assert!(
        !thread(
            revoked
                .shown
                .last()
                .expect("redrawn")
                .room
                .as_ref()
                .expect("room")
        )
        .composer
        .expect("composer")
        .health_allowed
    );
    let _ = phone.tap(shown.instance, &switch.selector_id);
    let fresh = phone.open();
    assert!(
        !thread(fresh.room.as_ref().expect("room"))
            .composer
            .expect("composer")
            .health_allowed
    );
}

#[test]
fn a_proposed_reminder_is_added_by_a_tap_and_taken_back_by_undo() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let done = phone.ask(&shown, "Remind me to bring Ana a card");
    assert_eq!(
        answer(&done).text,
        "",
        "the card stands alone, with no raw summary"
    );
    let change = answer(&done).change.expect("a change card");
    assert_eq!(change.state(), wire::RoomChatChangeState::Proposed);
    assert_eq!(change.heading, "Proposed change");
    assert!(
        change.steps.iter().all(|step| step.changes.is_empty()),
        "a plain add draws title and meta only: {:?}",
        change.steps
    );
    action(&change.actions, "Not now");
    let add = action(&change.actions, "Add reminder").selector_id.clone();

    let applied = phone.tap(done.instance, &add);
    let applied = applied.shown.last().expect("redrawn").clone();
    let change = answer(&applied).change.expect("a change card");
    assert_eq!(change.state(), wire::RoomChatChangeState::Done);
    assert_eq!(change.note, "Made by Chat");
    let undo = change.steps[0].undo.clone().expect("Undo");

    let undone = phone.tap(applied.instance, &undo.selector_id);
    let change = answer(undone.shown.last().expect("redrawn"))
        .change
        .expect("a change card");
    assert_eq!(change.state(), wire::RoomChatChangeState::Undone);
}

#[test]
fn a_read_that_finds_nothing_and_a_refusal_each_say_so() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let nothing = phone.ask(&shown, "When did I last see the plumber?");
    assert_eq!(answer(&nothing).text, "Nothing in your vault answers that.");

    let refused = phone.ask(&nothing, "What is the weather?");
    let refused = answer(&refused);
    assert_eq!(refused.notice, "Chat could not answer. Try again.");
    action(&refused.actions, "Try again");
}

#[test]
fn show_more_extends_the_same_answer_without_repeating_rows_or_sending_another_question() {
    let mut phone = phone(true);
    let _ = phone.open();
    let mut shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    for i in 1..=8 {
        shown = phone.ask(&shown, &format!("Remind me to inspect document {i}"));
        let change = answer(&shown).change.expect("preview");
        let add = action(&change.actions, "Add reminder");
        shown = phone
            .tap(shown.instance, &add.selector_id)
            .shown
            .pop()
            .expect("applied");
    }
    shown = phone.ask(&shown, "What is due?");
    let reply = answer(&shown);
    let count = thread(shown.room.as_ref().expect("room")).messages.len();
    assert_eq!(reply.items.len(), 6);
    let more = action(&reply.reply_chips, "Show 2 more results");
    let expanded = phone
        .tap(shown.instance, &more.selector_id)
        .shown
        .pop()
        .expect("next page");
    let result = answer(&expanded);
    assert_eq!(
        thread(expanded.room.as_ref().expect("room")).messages.len(),
        count
    );
    assert!(result.reply_chips.is_empty());
    assert_eq!(result.items.len(), 8);
    assert_eq!(
        result
            .items
            .iter()
            .map(|item| &item.title)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        8
    );
}

#[test]
fn waiting_for_wifi_never_lets_the_transfer_use_mobile_data() {
    let phone = phone(false);
    let _ = phone.open();
    let shown = phone
        .facts(wire::AssistNetwork::Cellular)
        .expect("the facts redraw the chat");
    let setup = thread(shown.room.as_ref().expect("room"))
        .setup
        .expect("the offer shows");
    let mobile = action(&setup.actions, "Use mobile data instead")
        .selector_id
        .clone();
    let asked = phone.tap(shown.instance, &mobile);
    let asked = asked.shown.last().expect("redrawn");
    let ask = thread(asked.room.as_ref().expect("room"))
        .setup
        .and_then(|s| s.ask)
        .expect("the mobile-data question");
    let wait = action(&ask.actions, "Wait for Wi‑Fi").selector_id.clone();
    let started = phone.tap(asked.instance, &wait);
    let downloads: Vec<_> = started
        .effects
        .iter()
        .filter_map(|e| match &e.kind {
            Some(wire::shell_effect::Kind::ModelDownload(d)) => d.transfer.clone(),
            _ => None,
        })
        .collect();
    assert!(!downloads.is_empty(), "the transfer is handed to the shell");
    assert!(
        downloads.iter().all(|t| !t.allow_cellular),
        "waiting for Wi-Fi forbids mobile data: {downloads:?}"
    );
}
