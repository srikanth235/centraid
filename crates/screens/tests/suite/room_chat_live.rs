//! Chat end to end over a real core with the stand-in model (#1217): the phone's facts decide the
//! phase, a sent question streams into the room through `Event.assist`, a proposed change is made
//! and taken back by taps, and a read that finds nothing or a refusal says so with Try again.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_assist::bundle::{AssetPin, BundleSpec, ModelManifest};
use centraid_assist::host::ModelHost;
use centraid_assist::model::{
    BundlePaths, EngineHandle, GenerateOutput, GenerateRequest, Model, ModelError, ModelLoader,
};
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
            .for_fast_test()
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
            ..Default::default()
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
                ..Default::default()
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

    /// Collects pushed rooms until the newest message is an answer that has stopped streaming: the
    /// send's own redraw ends on the member's question, before the answer's first push.
    fn settle(&self, last: &mut wire::RoomShown) {
        for _ in 0..2000 {
            let pending = thread(last.room.as_ref().expect("room"))
                .messages
                .last()
                .is_some_and(|m| m.mine || m.streaming);
            if !pending {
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

impl Phone {
    /// Types the edited question into the field drawn in place, sends it, and waits for the answer.
    fn edit_and_send(&mut self, shown: &wire::RoomShown, text: &str) -> wire::RoomShown {
        let edit = editing(shown).expect("a question is edited in place");
        self.seq += 1;
        let _ = self.event(
            shown.instance,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: edit.text_selector_id.clone(),
                seq: self.seq,
                value: Some(wire::room_change::Value::Text(text.to_owned())),
            }),
        );
        let sent = self.tap(shown.instance, &edit.send.expect("Send").selector_id);
        let mut last = sent.shown.into_iter().last().expect("the send redraws");
        self.settle(&mut last);
        last
    }
}

fn editing(shown: &wire::RoomShown) -> Option<wire::RoomChatEdit> {
    thread(shown.room.as_ref().expect("room"))
        .messages
        .into_iter()
        .find_map(|message| message.edit)
}

fn labels(actions: &[wire::RoomAction]) -> Vec<&str> {
    actions.iter().map(|a| a.label.as_str()).collect()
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
fn a_chat_getting_ready_draws_a_disabled_composer_and_inert_starters_until_it_can_send() {
    let phone = phone(true);
    let shown = phone.open();
    let first = thread(shown.room.as_ref().expect("room"));
    let composer = first.composer.expect("the composer is drawn, disabled");
    assert!(!composer.enabled);
    assert_eq!(composer.placeholder, "Getting Chat ready");
    assert!(composer.send_selector_id.is_empty() && composer.text_selector_id.is_empty());
    let setup = first.setup.expect("the lifecycle shows");
    assert_eq!(setup.phase(), wire::RoomChatPhase::Checking);
    assert_eq!(setup.title, "Checking this phone");
    let greeting = first.greeting.expect("an empty chat greets");
    assert_eq!(
        (greeting.title.as_str(), greeting.line.as_str()),
        ("Chat runs on this phone", "Nothing you ask leaves it.")
    );
    assert!(
        first.starters.iter().all(|s| s.selector_id.is_empty()),
        "starters are inert while Chat gets ready"
    );
    let header = shown.room.as_ref().unwrap().header.as_ref().unwrap();
    assert!(header.title.is_empty() && header.title_menu.is_none() && header.back.is_none());
    assert_eq!(shown.room.as_ref().unwrap().kind(), wire::RoomKind::Chat);
    assert_eq!(
        header
            .keys
            .iter()
            .map(|k| (k.selector_id.as_str(), k.role()))
            .collect::<Vec<_>>(),
        [
            ("key/threads", wire::RoomKeyRole::Leading),
            ("key/new", wire::RoomKeyRole::Tool)
        ]
    );
}

#[test]
fn a_new_chat_greets_and_offers_four_starters_and_a_tap_sends_one() {
    let phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let drawn = thread(ready.room.as_ref().expect("room"));
    assert!(drawn.setup.is_none());
    let composer = drawn.composer.expect("the composer is drawn once ready");
    assert!(composer.enabled);
    assert_eq!(composer.placeholder, "Ask anything");
    assert!(composer.error.is_empty());
    assert!(!composer.text_selector_id.is_empty());
    assert!(!composer.send_selector_id.is_empty());
    let greeting = drawn.greeting.expect("an empty chat greets");
    assert_eq!(
        (greeting.title.as_str(), greeting.line.as_str()),
        ("What would you like to know?", "Runs on this phone")
    );
    assert_eq!(drawn.starters.len(), 4, "four, however empty the vault");
    assert!(
        drawn
            .starters
            .iter()
            .all(|s| !s.selector_id.is_empty() && !s.app_key.is_empty() && !s.meta.is_empty()),
        "{:?}",
        drawn.starters
    );

    let starter = drawn.starters[0].clone();
    let sent = phone.tap(ready.instance, &starter.selector_id);
    let mut last = sent.shown.into_iter().last().expect("redrawn");
    phone.settle(&mut last);
    let after = thread(last.room.as_ref().expect("room"));
    assert!(after.greeting.is_none() && after.starters.is_empty());
    assert_eq!(after.messages[0].text, starter.title);
    assert!(after.messages[0].mine);
}

#[test]
fn without_a_model_the_chat_offers_the_download_on_wifi_or_mobile_data() {
    let phone = phone(false);
    let _ = phone.open();
    let shown = phone
        .facts(wire::AssistNetwork::Cellular)
        .expect("the facts redraw the chat");
    let drawn = thread(shown.room.as_ref().expect("room"));
    let setup = drawn.setup.expect("the offer shows");
    assert_eq!(setup.phase(), wire::RoomChatPhase::Offer);
    assert_eq!(setup.title, "One-time download");
    assert_eq!(
        setup.body,
        "It stays on this phone, and nothing you ask leaves it."
    );
    assert!(setup.size_label.ends_with("MB"), "{}", setup.size_label);
    let composer = drawn.composer.expect("a disabled composer under the card");
    assert!(!composer.enabled);
    assert_eq!(composer.placeholder, "Ready after the download");
    let mobile = action(&setup.actions, "Use cellular instead")
        .selector_id
        .clone();
    action(&setup.actions, "Download on Wi‑Fi");

    let asked = phone.tap(shown.instance, &mobile);
    let asked = asked.shown.last().expect("redrawn");
    let setup = thread(asked.room.as_ref().expect("room"))
        .setup
        .expect("still setting up");
    assert_eq!(setup.phase(), wire::RoomChatPhase::AskMobileData);
    assert_eq!(setup.title, "Use cellular?");
    assert!(!setup.size_label.is_empty());
    assert_eq!(
        setup.body,
        format!(
            "The model is {}. Downloading it now uses that much of your cellular plan.",
            setup.size_label
        )
    );

    let now = action(&setup.actions, "Download now").selector_id.clone();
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
    assert!(setup.progress.is_some(), "a plain bar");
    action(&setup.actions, "Pause");
}

#[test]
fn an_interrupted_model_download_offers_retry_without_claiming_a_question_failed() {
    use crate::room_support::{first, status_of};
    let phone = phone(false);
    let _ = phone.open();
    let shown = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("download offer");
    let download = |shown: &wire::RoomShown| {
        let drawn = thread(shown.room.as_ref().expect("chat"));
        assert!(drawn.messages.is_empty());
        let setup = drawn.setup.expect("setup card");
        assert_eq!(setup.phase(), wire::RoomChatPhase::Offer);
        let started = phone.tap(
            shown.instance,
            &action(&setup.actions, "Download on Wi‑Fi").selector_id,
        );
        started
            .effects
            .into_iter()
            .find(|effect| {
                matches!(
                    &effect.kind,
                    Some(wire::shell_effect::Kind::ModelDownload(_))
                )
            })
            .expect("model transfer")
    };
    let finish = |effect: wire::ShellEffect, cancelled: bool| {
        first(phone.event(
            shown.instance,
            wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                effect_id: effect.effect_id,
                outcome: Some(wire::shell_effect_result::Outcome::Failed(
                    wire::ShellFailed {
                        reason: if cancelled { "cancelled" } else { "failed" }.to_owned(),
                        cancelled,
                        ..Default::default()
                    },
                )),
            }),
        ))
    };
    let interrupted = finish(download(&shown), false);
    let notice = status_of(&interrupted).expect("reason for the interruption");
    assert!(notice.refused);
    assert_eq!(notice.sentence, "Couldn’t download the model. Try again.");
    let paused = finish(download(&interrupted), true);
    assert!(status_of(&paused).is_none());
    let drawn = thread(paused.room.as_ref().expect("chat"));
    assert!(drawn.messages.is_empty());
    assert_eq!(
        drawn.setup.expect("paused card").phase(),
        wire::RoomChatPhase::Paused
    );
}

#[test]
fn a_question_streams_in_and_settles_with_the_row_under_the_latest_answer_and_a_long_press_menu() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let composer = thread(shown.room.as_ref().unwrap()).composer.unwrap();
    phone.seq += 1;
    let _ = phone.event(
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: composer.text_selector_id,
            seq: phone.seq,
            value: Some(wire::room_change::Value::Text("hello there".to_owned())),
        }),
    );
    let sent = phone.tap(shown.instance, &composer.send_selector_id);
    let mut last = sent.shown.into_iter().last().expect("the send redraws");
    let streaming = thread(last.room.as_ref().unwrap());
    let reply = streaming.messages.last().unwrap();
    assert!(reply.streaming && !reply.mine);
    let work = reply.work.as_ref().expect("what it is doing");
    assert!(work.running);
    assert_eq!(work.label, "Thinking…");
    assert!(reply.actions.is_empty() && reply.menu.is_empty());
    let composer = streaming.composer.expect("composer");
    assert!(composer.streaming && !composer.stop_selector_id.is_empty());
    phone.settle(&mut last);
    let done = last;

    assert_eq!(
        done.room.as_ref().unwrap().header.as_ref().unwrap().title,
        "hello there"
    );
    let drawn = thread(done.room.as_ref().expect("room"));
    let reply = &drawn.messages[1];
    assert!(!reply.mine);
    assert_eq!(reply.text, centraid_core::assist::mock::REPLY);
    assert!(reply.work.is_none() && reply.ended.is_none());
    assert_eq!(labels(&reply.actions), ["Copy", "Try again"]);
    assert_eq!(labels(&reply.menu), ["Copy", "Try again"]);
    assert_eq!(reply.select_text_label, "Select text");
    assert_eq!(reply.share_label, "Share");
    let question = &drawn.messages[0];
    assert!(question.actions.is_empty());
    assert_eq!(labels(&question.menu), ["Copy", "Edit"]);
    assert!(question.versions.is_none() && reply.versions.is_none());
    let header = done.room.as_ref().unwrap().header.as_ref().unwrap();
    let menu = header
        .title_menu
        .as_ref()
        .expect("a saved chat's title menu");
    let items: Vec<_> = menu.sections.iter().flat_map(|s| &s.items).collect();
    assert_eq!(
        items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
        ["Rename", "Pin", "Move to trash"]
    );
    assert!(items[2].destructive);
}

#[test]
fn a_question_is_edited_in_place_and_the_messages_after_it_are_dimmed() {
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let original = phone.ask(&ready, "Original wording");
    let question = &thread(original.room.as_ref().unwrap()).messages[0];
    let editing_now = crate::room_support::first(phone.tap(
        original.instance,
        &action(&question.menu, "Edit").selector_id,
    ));
    let drawn = thread(editing_now.room.as_ref().unwrap());
    assert!(drawn.composer.is_none(), "no composer while editing");
    let edit = drawn.messages[0].edit.as_ref().expect("the field in place");
    assert_eq!(edit.draft.as_ref().unwrap().value, "Original wording");
    assert!(edit.cancel.is_some() && edit.send.is_some());
    assert!(!drawn.messages[0].dimmed && drawn.messages[1].dimmed);
    assert!(drawn.messages[0].menu.is_empty() && drawn.messages[1].actions.is_empty());

    let cancelled = crate::room_support::first(phone.tap(
        editing_now.instance,
        &edit.cancel.as_ref().unwrap().selector_id,
    ));
    let drawn = thread(cancelled.room.as_ref().unwrap());
    assert!(drawn.composer.is_some());
    assert!(drawn.messages.iter().all(|m| m.edit.is_none() && !m.dimmed));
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
            include_bytes!("../../../../assets/assist/bundle-health/red.png").as_slice(),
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
            readable,
            "{:?}",
            answer(&shown)
        );
        if readable {
            let reply = answer(&shown);
            let retry = action(&reply.actions, "Try again");
            let sent = phone.tap(shown.instance, &retry.selector_id);
            shown = sent.shown.into_iter().last().expect("retry");
            phone.settle(&mut shown);
            let retried = thread(shown.room.as_ref().unwrap()).messages;
            let question = retried.iter().rev().find(|m| m.mine).unwrap();
            assert_eq!(question.text, "What does my receipt show?");
            assert_eq!(question.items[0].title, "receipt.png");
            assert_eq!(retried.len(), messages.len());
            assert_eq!(answer(&shown).text, centraid_core::assist::mock::REPLY);
        }
    }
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
    assert_eq!(change.heading, "New reminder");
    let reply = answer(&done);
    assert!(
        reply.work.is_none(),
        "no app was read, so there is no work line: {:?}",
        reply.work
    );
    assert!(
        change.steps.iter().all(|step| step.changes.is_empty()),
        "a plain add draws title and meta only: {:?}",
        change.steps
    );
    assert_eq!(change.actions.last().unwrap().label, "Not now");
    assert_eq!(change.actions[0].label, "Add");
    let add = change.actions[0].selector_id.clone();

    let applied = phone.tap(done.instance, &add);
    let applied = applied.shown.last().expect("redrawn").clone();
    let change = answer(&applied).change.expect("a change card");
    assert_eq!(change.state(), wire::RoomChatChangeState::Done);
    assert!(change.note.is_empty());
    assert_eq!(change.steps.len(), 1);
    assert_eq!(change.steps[0].receipt, "Reminder added");
    let undo = change.steps[0].undo.clone().expect("Undo");
    let settled = thread(applied.room.as_ref().unwrap());
    assert!(
        settled.messages[0].menu.iter().all(|a| a.label != "Edit")
            && settled.messages[1]
                .menu
                .iter()
                .all(|a| a.label != "Try again")
            && settled.messages[1]
                .actions
                .iter()
                .all(|a| a.label != "Try again"),
        "a change that was made is not asked again"
    );

    let undone = phone.tap(applied.instance, &undo.selector_id);
    let change = answer(undone.shown.last().expect("redrawn"))
        .change
        .expect("a change card");
    assert_eq!(change.state(), wire::RoomChatChangeState::Undone);
    assert_eq!(change.steps[0].receipt, "Undone");
    assert!(change.steps[0].undo.is_none());
}

#[test]
fn finding_nothing_not_understanding_and_failing_each_say_so() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let nothing = phone.ask(&shown, "When did I last see the plumber?");
    assert_eq!(
        answer(&nothing).text,
        "Plumber\n\nNothing in your vault answers that."
    );

    let unclear = phone.ask(&nothing, "What is the weather?");
    let said = answer(&unclear);
    assert_eq!(
        said.text,
        "I didn’t understand that. Try asking another way."
    );
    assert!(said.ended.is_none(), "nothing failed");
    assert_eq!(labels(&said.actions), ["Copy", "Try again"]);

    let refused = phone.ask(&unclear, "Please break the model");
    let refused = answer(&refused);
    let ended = refused.ended.expect("the failure says it did not finish");
    assert_eq!(ended.label, "Didn’t finish.");
    assert!(ended.failed);
    assert_eq!(ended.retry.expect("Try again").label, "Try again");
    assert!(
        refused.actions.iter().all(|a| a.label != "Try again"),
        "the retry is on the ended line, not repeated under it"
    );
}

#[test]
fn show_more_extends_the_same_answer_without_repeating_rows_or_sending_another_question() {
    let mut phone = phone(true);
    let _ = phone.open();
    let mut shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    for i in 1..=8 {
        shown = phone.ask(&shown, &format!("Remind me to inspect document {i}"));
        let change = answer(&shown).change.expect("preview");
        let add = action(&change.actions, "Add");
        shown = phone
            .tap(shown.instance, &add.selector_id)
            .shown
            .pop()
            .expect("applied");
    }
    shown = phone.ask(&shown, "What is due?");
    let reply = answer(&shown);
    let count = thread(shown.room.as_ref().expect("room")).messages.len();
    let work = reply.work.as_ref().expect("the read shows on the answer");
    assert_eq!(
        (work.label.as_str(), work.running),
        ("Looked in Reminders", false)
    );
    assert!(!work.steps.is_empty(), "a live answer can show its steps");
    let id = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap()[0]
        .thread_id
        .clone();
    let reopened = crate::room_support::open(&phone.handle, &format!("chat/{id}"), true);
    let saved = thread(reopened.room.as_ref().unwrap())
        .messages
        .into_iter()
        .rev()
        .find(|m| !m.mine && m.work.is_some())
        .expect("the work line was saved with the answer");
    let work = saved.work.unwrap();
    assert_eq!(work.label, "Looked in Reminders");
    assert!(work.steps.is_empty(), "steps are not saved: no chevron");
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
    let mobile = action(&setup.actions, "Use cellular instead")
        .selector_id
        .clone();
    let asked = phone.tap(shown.instance, &mobile);
    let asked = asked.shown.last().expect("redrawn");
    let ask = thread(asked.room.as_ref().expect("room"))
        .setup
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

struct Held;

impl Model for Held {
    fn generate(
        &self,
        _: &GenerateRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        Err(ModelError::Engine(
            "this stand-in answers nothing".to_owned(),
        ))
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        false
    }
}

struct HeldLoader;

impl ModelLoader for HeldLoader {
    fn load(&self, _: &BundlePaths) -> Result<EngineHandle, ModelError> {
        Ok(Arc::new(Held))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    centraid_core::assist::files::sha256_bytes(bytes)
}

fn pin(content: &[u8], bytes: u64) -> AssetPin {
    let sha = sha256_hex(content);
    AssetPin {
        url: format!(
            "https://huggingface.co/centraid/debug-states/resolve/{}/{sha}.gguf",
            "a".repeat(40)
        ),
        file_name: format!("{sha}.gguf"),
        sha256: sha,
        bytes,
        special_tokens: Vec::new(),
        special_tokens_source: None,
    }
}

fn bundle(base: AssetPin, mmproj: AssetPin) -> BundleSpec {
    BundleSpec {
        protocol_hash: "debug-states".to_owned(),
        base,
        mmproj,
        adapter: None,
    }
}

#[test]
fn a_phone_holding_a_model_the_release_cannot_use_says_chat_needs_a_newer_one() {
    let phone = phone(false);
    let models = phone._dir.path().join("models");
    std::fs::create_dir_all(&models).expect("the models directory");
    let retired = sha256_hex(b"a-retired-model");
    std::fs::write(models.join(format!("{retired}.gguf")), b"a-retired-model")
        .expect("the retired model");
    let _ = phone.open();
    let shown = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("the facts redraw the chat");
    let drawn = thread(shown.room.as_ref().expect("room"));
    assert!(drawn.banner.is_none());
    let composer = drawn.composer.expect("a disabled composer under the card");
    assert!(!composer.enabled);
    assert_eq!(composer.placeholder, "Ready after the update");
    let setup = drawn.setup.expect("the update page shows");
    assert_eq!(setup.phase(), wire::RoomChatPhase::UpdateNeeded);
    assert_eq!(setup.title, "Chat needs a newer model");
    assert!(
        setup.body.starts_with("This version needs a new model, "),
        "{}",
        setup.body
    );
    assert!(setup.size_label.is_empty());
    assert!(
        setup
            .body
            .ends_with(" MB. The old one goes once it arrives."),
        "{}",
        setup.body
    );
    action(&setup.actions, "Download on Wi\u{2011}Fi");
    action(&setup.actions, "Use cellular instead");
}

/// Puts a working model on the phone, with a newer one on offer when `newer`; returns the file
/// names of the model it holds.
fn hold_a_model(phone: &Phone, newer: bool) -> Vec<String> {
    let models = phone._dir.path().join("models");
    std::fs::create_dir_all(&models).expect("the models directory");
    let (base, mmproj) = (
        pin(b"debug-states-base-v1", 20),
        pin(b"debug-states-mmproj-v1", 21),
    );
    std::fs::write(models.join(&base.file_name), b"debug-states-base-v1").expect("base");
    std::fs::write(models.join(&mmproj.file_name), b"debug-states-mmproj-v1").expect("mmproj");
    let held_base_name = base.file_name.clone();
    let names = vec![base.file_name.clone(), mmproj.file_name.clone()];
    let held = bundle(base, mmproj.clone());
    centraid_core::assist::files::write_active_pointer_atomic(
        &models,
        &centraid_core::assist::files::ActiveBundlePointer {
            protocol_hash: held.protocol_hash.clone(),
            base_sha256: held.base.sha256.clone(),
            mmproj_sha256: mmproj.sha256.clone(),
            adapter_sha256: None,
            prior: None,
            cold_reopened: true,
        },
    )
    .expect("the active pointer");
    let current = if newer {
        bundle(pin(b"debug-states-base-v2", 604_000_000), mmproj)
    } else {
        held.clone()
    };
    phone.handle.assist().use_manifest(ModelManifest {
        current,
        compatible: vec![held],
    });
    let host = Arc::new(ModelHost::new(Box::new(HeldLoader)));
    host.load(BundlePaths {
        base_path: models.join(&held_base_name),
        mmproj_path: None,
        adapter_path: None,
        kv_cache_dir: None,
    })
    .expect("the held model loads");
    phone.handle.assist().use_host(host);
    names
}

#[test]
fn a_newer_manifest_than_the_working_model_draws_the_update_banner_over_a_chat_that_answers() {
    let phone = phone(false);
    hold_a_model(&phone, true);
    let _ = phone.open();
    let mut shown = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("the facts redraw the chat");
    let loading = thread(shown.room.as_ref().expect("room"));
    assert!(loading.setup.is_none(), "loading is not setup");
    assert_eq!(
        loading.composer.expect("a composer").placeholder,
        "Getting Chat ready"
    );
    assert_eq!(
        loading.greeting.expect("an empty chat greets").title,
        "What would you like to know?"
    );
    assert!(loading.starters.iter().all(|s| s.selector_id.is_empty()));
    for _ in 0..50 {
        if thread(shown.room.as_ref().expect("room"))
            .composer
            .is_some_and(|c| c.enabled)
        {
            break;
        }
        match phone.handle.next_event(Duration::from_secs(10)) {
            Ok(Some(wire::Event {
                kind: Some(wire::event::Kind::Room(pushed)),
            })) if pushed.instance == shown.instance => shown = *pushed,
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    let drawn = thread(shown.room.as_ref().expect("room"));
    assert!(
        drawn.setup.is_none(),
        "the held model answers: {:?}",
        drawn.setup
    );
    assert!(drawn.composer.is_some_and(|c| c.enabled));
    let banner = drawn.banner.expect("the update banner shows");
    assert_eq!(banner.title, "A newer model is ready");
    assert_eq!(banner.meta, "604 MB");
    assert_eq!(banner.action.expect("an Update action").label, "Update");
}

#[test]
fn a_reopened_answer_draws_bullets_a_table_and_code_with_a_copy_key() {
    use crate::room_support::{command, open};
    let phone = phone(false);
    let text = "The biggest items were:\n- Cafe Lume, 86.40 USD\n- Noma Bar, 74.00 USD\n\n| Week | Spent | Visits |\n| --- | --- | --- |\n| 3 - 9 Nov | 98.20 USD | 4 |\n| 10 - 16 Nov | 211.40 USD | 7 |\n\n```\ngit pull\ncargo build --release\n```";
    let saved = command(
        &phone.handle,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"Show it"},"answer":{"outcome":"answered","text":text}}}),
        "rich",
    );
    let id = saved["thread_id"].as_str().unwrap();
    let reopened = open(&phone.handle, &format!("chat/{id}"), true);
    let parts = thread(reopened.room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap()
        .parts;
    let table = parts
        .iter()
        .find(|part| !part.rows.is_empty())
        .expect("a table");
    assert_eq!(table.rows.len(), 3, "the header and two rows");
    assert_eq!(table.rows[1].cells, ["3 - 9 Nov", "98.20 USD", "4"]);
    let code = parts
        .iter()
        .find(|part| !part.code.is_empty())
        .expect("code");
    assert_eq!(code.code, "git pull\ncargo build --release");
    assert_eq!(code.copy_code.as_ref().unwrap().label, "Copy");
    let bullets = parts
        .iter()
        .flat_map(|part| &part.prose)
        .filter(|line| line.kind() == wire::RoomRichLineKind::Bullet)
        .count();
    assert_eq!(bullets, 2);
}

#[test]
fn the_title_chip_shows_as_soon_as_the_first_question_is_sent() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let room = shown.room.as_ref().expect("a room");
    let composer = thread(room).composer.expect("the composer is drawn");
    phone.seq += 1;
    let _ = phone.event(
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: composer.text_selector_id.clone(),
            seq: phone.seq,
            value: Some(wire::room_change::Value::Text(
                "  What did   I spend on eating out?  ".to_owned(),
            )),
        }),
    );
    let sent = phone.tap(shown.instance, &composer.send_selector_id);
    let sending = sent.shown.into_iter().last().expect("the send redraws");
    let header = sending.room.as_ref().unwrap().header.as_ref().unwrap();
    assert_eq!(header.title, "What did I spend on eating out?");
}

#[test]
fn a_proposed_title_wears_its_capital() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let done = phone.ask(&shown, "remind me to bring her a card");
    let change = answer(&done).change.expect("a change card");
    assert_eq!(change.steps[0].title, "Bring her a card");
}

#[test]
fn a_repeating_events_card_names_the_day_the_answer_means() {
    let mut phone = phone(true);
    crate::room_support::command(
        &phone.handle,
        "event.propose",
        serde_json::json!({"title": "Plumber", "starts": "2026-11-03T09:00", "ends": "2026-11-03T10:00", "timing": "floating", "rule": "FREQ=WEEKLY"}),
        "plumber",
    );
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let shown = phone.ask(&shown, "When is the plumber?");
    let metas: Vec<String> = answer(&shown).items.into_iter().map(|i| i.meta).collect();
    assert_eq!(metas, ["Tue 1 Dec · 09:00–10:00"]);
}

#[test]
fn a_reopened_source_card_says_when_as_its_own_app_does() {
    use crate::room_support::{command, open};
    use serde_json::json;
    let phone = phone(false);
    let add = |verb: &str, key: &str, input: serde_json::Value| json!({ "entity_id": command(&phone.handle, verb, input, key)["id"] });
    let cards = [
        add(
            "task.add",
            "day",
            json!({"title": "Pay rent", "due": "2030-03-05"}),
        ),
        add(
            "task.add",
            "timed",
            json!({"title": "Send the invoice", "due": "2030-03-05T17:00"}),
        ),
        add("task.add", "bare", json!({"title": "Call Ana"})),
        add(
            "event.propose",
            "lunch",
            json!({"title": "Lunch", "starts": "2030-03-05T11:15", "ends": "2030-03-05T12:30", "timing": "floating", "location": "Café Lume"}),
        ),
        add(
            "event.propose",
            "holiday",
            json!({"title": "Holiday", "starts": "2030-03-05", "timing": "all-day"}),
        ),
        add(
            "event.propose",
            "yoga",
            json!({"title": "Yoga", "starts": "2030-03-05T07:00", "ends": "2030-03-05T08:00", "timing": "floating", "rule": "FREQ=WEEKLY"}),
        ),
    ];
    let saved = command(
        &phone.handle,
        "thread.save_turn",
        json!({"turn":{"question":{"text":"What is due"},"answer":{"outcome":"answered","text":"Six.","cards": cards}}}),
        "turn",
    );
    let id = saved["thread_id"].as_str().unwrap();
    let reopened = open(&phone.handle, &format!("chat/{id}"), true);
    let metas: Vec<String> = thread(reopened.room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.meta)
        .collect();
    assert_eq!(
        metas,
        [
            "5 Mar 2030",
            "5 Mar 2030 · 17:00",
            "",
            "5 Mar 2030 · 11:15–12:30 · Café Lume",
            "5 Mar 2030",
            "Weekly · 07:00–08:00",
        ]
    );
}

#[test]
fn hiding_a_calendar_withholds_its_chat_cards_and_showing_it_restores_them() {
    use crate::room_support::{command, open, phone, restarted, tap};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "event");
    let event = command(
        &h,
        "event.propose",
        json!({
            "title":"Office hours", "location":"Café Lume", "timing":"floating",
            "starts":"2026-11-26T12:00","ends":"2026-11-26T13:00"
        }),
        "event",
    );
    let saved = command(
        &h,
        "thread.save_turn",
        json!({"turn":{
            "question":{"text":"What is next?"},
            "answer":{"outcome":"answered","text":"Saved result","cards":[{"entity_id":event["id"]}]}
        }}),
        "chat",
    );
    let key = format!("chat/{}", saved["thread_id"].as_str().unwrap());
    let card = |h: &Handle| {
        let shown = open(h, &key, true);
        let item = thread(shown.room.as_ref().unwrap())
            .messages
            .pop()
            .unwrap()
            .items
            .remove(0);
        (shown.instance, item)
    };
    let (instance, visible) = card(&h);
    assert_eq!(visible.title, "Office hours");
    assert!(visible.meta.contains("Café Lume"));
    let list = open(&h, "calendar/calendars", true);
    tap(&h, list.instance, "section/calendars/all");
    let stale = tap(&h, instance, &visible.selector_id);
    assert!(
        stale
            .shown
            .iter()
            .all(|page| page.room.as_ref().is_none_or(|room| room.key == key))
    );
    drop(h);

    let h = restarted(dir.path(), "event-restart");
    let (_, hidden) = card(&h);
    assert!(hidden.gone && hidden.selector_id.is_empty() && hidden.meta.is_empty());
    assert_eq!(hidden.title, "Event unavailable");
    let page = open(&h, "calendar", true);
    tap(&h, page.instance, "calendars/show-all");
    let (instance, shown) = card(&h);
    assert_eq!(shown, visible);
    let opened = tap(&h, instance, &shown.selector_id);
    assert!(opened.shown.iter().any(|page| {
        page.room
            .as_ref()
            .is_some_and(|room| room.key.starts_with("calendar/"))
    }));
}

#[test]
fn history_opens_at_the_newest_pair_and_pages_back_across_the_old_limit() {
    use crate::room_support::{command, first, open, tap};
    let phone = phone(false);
    let mut id = String::new();
    for index in 0..101 {
        let mut input = serde_json::json!({"turn":{"question":{"text":format!("Question {index}")},"answer":{"outcome":"answered","text":"## Answer"}}});
        if !id.is_empty() {
            input["thread_id"] = serde_json::json!(id);
        }
        let saved = command(
            &phone.handle,
            "thread.save_turn",
            input,
            &format!("save-{index}"),
        );
        id = saved["thread_id"].as_str().unwrap().to_owned();
    }
    let page = open(&phone.handle, &format!("chat/{id}"), true);
    assert!(page.room.as_ref().unwrap().search.is_none());
    let mut shown = open(&phone.handle, &format!("chat/{id}"), true);
    for n in [50, 100, 150, 200, 202] {
        let history = thread(shown.room.as_ref().unwrap());
        assert_eq!(history.messages.len(), n);
        assert_eq!(history.messages[0].key, format!("msg/{}", 202 - n));
        assert_eq!(history.messages[n - 2].text, "Question 100");
        assert_eq!(history.messages[n - 1].parts[0].prose[0].level, 2);
        for (index, message) in history.messages.iter().enumerate() {
            assert_eq!(message.key, format!("msg/{}", 202 - n + index));
        }
        if n == 202 {
            assert!(history.earlier.is_none());
        } else {
            shown = first(tap(
                &phone.handle,
                shown.instance,
                &history.earlier.unwrap().selector_id,
            ));
        }
    }
}

#[test]
fn an_edit_is_a_version_of_the_question_and_the_switcher_steps_between_them() {
    use crate::room_support::first;
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let original = phone.ask(&ready, "Original wording");
    assert!(
        thread(original.room.as_ref().unwrap()).messages[0]
            .versions
            .is_none(),
        "one version has no switcher"
    );
    let question = &thread(original.room.as_ref().unwrap()).messages[0];
    let edit = first(phone.tap(
        original.instance,
        &action(&question.menu, "Edit").selector_id,
    ));
    let edited = phone.edit_and_send(&edit, "Revised wording");
    assert!(editing(&edited).is_none());

    let drawn = thread(edited.room.as_ref().unwrap());
    assert_eq!(drawn.messages.len(), 2);
    assert_eq!(drawn.messages[0].text, "Revised wording");
    let versions = drawn.messages[0].versions.clone().expect("a live switcher");
    assert_eq!(versions.label, "2 / 2");
    assert!(versions.earlier.is_some() && versions.later.is_none());

    let back = first(phone.tap(edited.instance, &versions.earlier.unwrap().selector_id));
    let drawn = thread(back.room.as_ref().unwrap());
    assert_eq!(drawn.messages[0].text, "Original wording");
    let versions = drawn.messages[0].versions.clone().unwrap();
    assert_eq!(versions.label, "1 / 2");
    assert!(versions.earlier.is_none() && versions.later.is_some());
    assert!(
        drawn.messages[0].menu.iter().all(|a| a.label != "Edit")
            && drawn.messages[1]
                .actions
                .iter()
                .all(|a| a.label != "Try again"),
        "an earlier version is read, not asked again"
    );
    let forward = first(phone.tap(back.instance, &versions.later.unwrap().selector_id));
    assert_eq!(
        thread(forward.room.as_ref().unwrap()).messages[0].text,
        "Revised wording"
    );

    let chats = phone.handle.with_vault(|v| Ok(v.chat_threads(3)?)).unwrap();
    assert_eq!(chats.len(), 1, "an edit is no new chat");
    let id = chats[0].thread_id.clone();
    let reopened = crate::room_support::open(&phone.handle, &format!("chat/{id}"), true);
    let drawn = thread(reopened.room.as_ref().unwrap());
    assert_eq!(drawn.messages.len(), 2, "one exchange for the group");
    assert_eq!(drawn.messages[0].text, "Revised wording");
    let versions = drawn.messages[0]
        .versions
        .clone()
        .expect("a reopened switcher");
    assert_eq!(versions.label, "2 / 2");
    let older = first(crate::room_support::tap(
        &phone.handle,
        reopened.instance,
        &versions.earlier.unwrap().selector_id,
    ));
    let drawn = thread(older.room.as_ref().unwrap());
    assert_eq!(drawn.messages.len(), 2);
    assert_eq!(drawn.messages[0].text, "Original wording");
    assert_eq!(drawn.messages[0].versions.as_ref().unwrap().label, "1 / 2");
    assert_eq!(drawn.messages[1].text, centraid_core::assist::mock::REPLY);
}

#[test]
fn editing_twice_makes_three_versions_and_try_again_makes_one_more() {
    use crate::room_support::first;
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let mut shown = phone.ask(&ready, "One");
    for wording in ["Two", "Three"] {
        let question = &thread(shown.room.as_ref().unwrap()).messages[0];
        let edit = first(phone.tap(shown.instance, &action(&question.menu, "Edit").selector_id));
        shown = phone.edit_and_send(&edit, wording);
    }
    let label = |shown: &wire::RoomShown| {
        thread(shown.room.as_ref().unwrap()).messages[0]
            .versions
            .as_ref()
            .map(|v| v.label.clone())
    };
    assert_eq!(label(&shown).as_deref(), Some("3 / 3"));
    let retry = action(&answer(&shown).actions, "Try again")
        .selector_id
        .clone();
    let mut retried = first(phone.tap(shown.instance, &retry));
    phone.settle(&mut retried);
    assert_eq!(label(&retried).as_deref(), Some("4 / 4"));
    assert_eq!(
        thread(retried.room.as_ref().unwrap()).messages[0].text,
        "Three",
        "Try again asks the same words"
    );
    let id = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap()[0]
        .thread_id
        .clone();
    let history = phone
        .handle
        .with_vault(|v| Ok(v.recent_chat_exchanges(&id, false)?))
        .unwrap();
    assert_eq!(
        history.len(),
        1,
        "the model sees one exchange: the newest version"
    );
}

#[test]
fn paging_back_never_splits_a_group_or_draws_an_earlier_version_as_a_turn() {
    use crate::room_support::{command, first, open, tap};
    let phone = phone(false);
    let mut id = String::new();
    for index in 0..30 {
        let mut input = serde_json::json!({"turn":{"question":{"text":format!("Question {index}")},"answer":{"outcome":"answered","text":"Answer"}}});
        if !id.is_empty() {
            input["thread_id"] = serde_json::json!(id);
        }
        let saved = command(
            &phone.handle,
            "thread.save_turn",
            input,
            &format!("save-{index}"),
        );
        id = saved["thread_id"].as_str().unwrap().to_owned();
    }
    for (index, wording) in ["Question 29, again", "Question 29, once more"]
        .iter()
        .enumerate()
    {
        command(
            &phone.handle,
            "thread.save_turn",
            serde_json::json!({"thread_id":id,"revise_last":true,"turn":{"question":{"text":wording},"answer":{"outcome":"answered","text":"Answer"}}}),
            &format!("revise-{index}"),
        );
    }
    let mut shown = open(&phone.handle, &format!("chat/{id}"), true);
    loop {
        let Some(earlier) = thread(shown.room.as_ref().unwrap()).earlier else {
            break;
        };
        shown = first(tap(&phone.handle, shown.instance, &earlier.selector_id));
    }
    let drawn = thread(shown.room.as_ref().unwrap());
    let texts: Vec<_> = drawn
        .messages
        .iter()
        .rev()
        .filter(|m| m.mine)
        .map(|m| m.text.clone())
        .collect();
    let label = drawn
        .messages
        .iter()
        .find_map(|m| m.versions.as_ref().map(|v| v.label.clone()));
    assert_eq!(texts.len(), 30, "one turn per question: {texts:?}");
    assert_eq!(texts[0], "Question 29, once more");
    assert!(
        texts
            .iter()
            .all(|t| t != "Question 29" && t != "Question 29, again")
    );
    assert_eq!(label.as_deref(), Some("3 / 3"));
}

#[test]
fn a_refused_edit_keeps_the_original_turn_and_the_next_send_in_its_chat() {
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let original = phone.ask(&ready, "First question");
    let question = &thread(original.room.as_ref().unwrap()).messages[0];
    let editing_now = crate::room_support::first(phone.tap(
        original.instance,
        &action(&question.menu, "Edit").selector_id,
    ));
    let refused = phone.edit_and_send(&editing_now, "Please break the model");
    let ended = answer(&refused).ended.expect("the failure is said");
    assert!(ended.failed);
    assert_eq!(
        thread(refused.room.as_ref().unwrap()).messages[0].text,
        "First question"
    );
    let _ = phone.ask(&refused, "Follow up");
    let chats = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap();
    assert_eq!(chats.len(), 1);
    let history = phone
        .handle
        .with_vault(|v| Ok(v.recent_chat_exchanges(&chats[0].thread_id, false)?))
        .unwrap();
    assert_eq!(history[0].0, "First question");
    assert_eq!(history[1].0, "Follow up");
}

#[test]
fn a_reopened_document_can_be_edited_and_retried_with_the_same_reference() {
    use crate::room_support::{command, first, open};
    use serde_json::json;
    let phone = phone(true);
    let _ = phone.open();
    let _ = phone.facts(wire::AssistNetwork::Wifi);
    phone
        .handle
        .open_own_bytes(phone._dir.path().join("vault.bytes"))
        .unwrap();
    let doc = "01900000-0000-7000-8000-000000000402";
    command(
        &phone.handle,
        "document.create_text",
        json!({"id":doc,"title":"Trip plan","body_text":"Kochi","media_type":"text/plain"}),
        "trip",
    );
    let saved = command(
        &phone.handle,
        "thread.save_turn",
        json!({"turn":{
            "question":{"text":"Travel plans","attachments":[{"form":"document","entity_id":doc}]},
            "answer":{"outcome":"answered","text":"First answer"}
        }}),
        "save-doc",
    );
    let id = saved["thread_id"].as_str().unwrap();
    let page = open(&phone.handle, &format!("chat/{id}"), true);
    let history = thread(page.room.as_ref().unwrap());
    let edit = action(&history.messages[0].menu, "Edit");
    let retry = action(&history.messages[1].actions, "Try again");
    let editing = first(phone.tap(page.instance, &edit.selector_id));
    let drawn = thread(editing.room.as_ref().unwrap());
    assert!(drawn.composer.is_none());
    let cancel = drawn.messages[0]
        .edit
        .as_ref()
        .unwrap()
        .cancel
        .clone()
        .unwrap();
    let _ = phone.tap(page.instance, &cancel.selector_id);
    let mut retried = first(phone.tap(page.instance, &retry.selector_id));
    phone.settle(&mut retried);
    let chats = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap();
    assert_eq!(chats.len(), 1, "a retry is a version, not a chat");
    let stored = phone
        .handle
        .with_vault(|v| Ok(v.chat_thread(id)?.unwrap()))
        .unwrap();
    let questions: Vec<_> = stored
        .messages
        .iter()
        .filter(|m| m.role == "user")
        .collect();
    assert_eq!(questions.len(), 2);
    for question in questions {
        assert_eq!(question.attachments[0].entity_id.as_deref(), Some(doc));
    }
}

#[test]
fn retry_keeps_the_first_answer_as_an_earlier_version_of_the_same_chat() {
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let first = phone.ask(&ready, "First question");
    let second = phone.ask(&first, "Second question");
    let retry = phone.tap(
        second.instance,
        &action(&answer(&second).actions, "Try again").selector_id,
    );
    let mut result = retry.shown.last().unwrap().clone();
    phone.settle(&mut result);
    let chats = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap();
    assert_eq!(chats.len(), 1);
    let id = &chats[0].thread_id;
    let history = phone
        .handle
        .with_vault(|v| Ok(v.recent_chat_exchanges(id, false)?))
        .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].0, "First question");
    assert_eq!(history[1].0, "Second question");
    let prefix = phone
        .handle
        .with_vault(|v| Ok(v.recent_chat_exchanges(id, true)?))
        .unwrap();
    assert_eq!(prefix, history[..1]);
    let drawn = thread(result.room.as_ref().unwrap());
    assert_eq!(drawn.messages.len(), 4);
    assert_eq!(drawn.messages[2].versions.as_ref().unwrap().label, "2 / 2");
}

#[test]
fn the_drawer_lists_chats_by_date_marks_the_current_one_and_opens_by_replacing() {
    use crate::room_support::{command, open, tap, text};
    let phone = phone(false);
    let h = &phone.handle;
    let saved = command(
        h,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"Leave dates"},"answer":{"text":"Sunday","outcome":"answered"}}}),
        "thread",
    );
    let id = saved["thread_id"].as_str().unwrap();
    let drawer = open(h, &format!("chat/threads/from/{id}"), false);
    let room = drawer.room.as_ref().unwrap();
    assert_eq!(room.kind(), wire::RoomKind::Drawer);
    assert!(room.search.is_some(), "the search field is always there");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready");
    };
    let headings: Vec<_> = ready
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Section(s)) => Some(s.heading.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(headings, ["Today"], "empty sections are absent");
    assert!(text(&drawer).contains("Leave dates"));
    let rows: Vec<_> = ready
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Section(s)) => Some(s),
            _ => None,
        })
        .flat_map(|s| &s.blocks)
        .filter_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Row(row)) => Some(row),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].current && rows[0].meta.is_empty());
    let menu = rows[0].menu.as_ref().expect("a long-press menu");
    assert_eq!(
        menu.sections[0]
            .items
            .iter()
            .map(|i| i.label.as_str())
            .collect::<Vec<_>>(),
        ["Rename", "Pin"]
    );

    let chat = open(h, "chat", true);
    let drawer = open(h, "chat/threads", false);
    let opened = crate::room_support::first(tap(h, drawer.instance, &format!("thread/{id}")));
    assert_eq!(opened.room.as_ref().unwrap().key, format!("chat/{id}"));
    assert_eq!(
        opened.depth, 1,
        "opening a chat replaces the Chat tab's root"
    );
    let _ = chat;
}

#[test]
fn pinning_moves_a_chat_to_the_pinned_section_and_archived_chats_reappear() {
    use crate::room_support::{command, open, tap, text};
    let phone = phone(false);
    let h = &phone.handle;
    let saved = command(
        h,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"Leave dates"},"answer":{"text":"Sunday","outcome":"answered"}}}),
        "thread",
    );
    let id = saved["thread_id"].as_str().unwrap();
    let detail = open(h, &format!("chat/{id}"), false);
    let menu = detail
        .room
        .as_ref()
        .unwrap()
        .header
        .as_ref()
        .unwrap()
        .title_menu
        .as_ref()
        .unwrap();
    assert!(menu.sections[0].items.iter().any(|i| i.label == "Pin"));
    tap(h, detail.instance, "thread/menu/pin");
    let list = text(&open(h, "chat/threads", true));
    assert!(
        list.contains("Pinned") && list.contains("Leave dates"),
        "{list}"
    );
    command(
        h,
        "flag.set",
        serde_json::json!({"ids":[id],"flag":"archived"}),
        "archive",
    );
    assert!(text(&open(h, "chat/threads", true)).contains("Leave dates"));
}

#[test]
fn deleting_the_open_chat_leaves_for_a_new_one_and_offers_undo() {
    use crate::room_support::{command, first, open, status_of, tap};
    let phone = phone(false);
    let h = &phone.handle;
    let saved = command(
        h,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"Leave dates"},"answer":{"text":"Sunday","outcome":"answered"}}}),
        "thread",
    );
    let id = saved["thread_id"].as_str().unwrap();
    let detail = open(h, &format!("chat/{id}"), true);
    let gone = first(tap(h, detail.instance, "thread/menu/trash"));
    assert_eq!(gone.room.as_ref().unwrap().key, "chat");
    assert!(status_of(&gone).is_some_and(|line| !line.action_selector_id.is_empty()));
    assert_eq!(
        status_of(&gone).map(|line| line.sentence.clone()),
        Some("“Leave dates” moved to trash".to_owned())
    );
    assert!(h.with_vault(|v| Ok(v.chat_threads(1)?)).unwrap().is_empty());
}

#[test]
fn the_drawer_keeps_chat_settings_at_the_foot_when_empty_and_when_full() {
    use crate::room_support::{command, open};
    let phone = phone(false);
    let h = &phone.handle;
    let foot = |room: &wire::RoomShown| {
        let Some(wire::room::State::Ready(ready)) = &room.room.as_ref().unwrap().state else {
            return Vec::new();
        };
        match ready.blocks.last().and_then(|block| block.kind.as_ref()) {
            Some(wire::room_block::Kind::Actions(actions)) => actions
                .actions
                .iter()
                .map(|action| (action.label.clone(), action.quiet))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        }
    };
    let expected = vec![("Chat settings".to_owned(), true)];
    assert_eq!(foot(&open(h, "chat/threads", false)), expected);
    command(
        h,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"gym membership question"},"answer":{"text":"ok","outcome":"answered"}}}),
        "thread",
    );
    assert_eq!(foot(&open(h, "chat/threads", false)), expected);
}

#[test]
fn the_empty_drawer_says_so_and_empty_chat_settings_keep_the_trash_row() {
    use crate::room_support::{open, text};
    let phone = phone(false);
    let drawer = open(&phone.handle, "chat/threads", true);
    let drawn = text(&drawer);
    assert!(drawn.contains("Your chats appear here."), "{drawn}");
    assert!(
        drawn.contains("New chat") && drawn.contains("Chat settings"),
        "{drawn}"
    );
    let settings = open(&phone.handle, "chat/settings", false);
    let drawn = text(&settings);
    assert!(
        drawn.contains("Trash") && !drawn.contains("Delete all chats"),
        "{drawn}"
    );
    assert_eq!(
        settings.room.as_ref().unwrap().kind(),
        wire::RoomKind::PushedPage
    );
}

#[test]
fn an_unsent_question_waits_in_its_chat() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let composer = thread(shown.room.as_ref().unwrap()).composer.unwrap();
    phone.seq += 1;
    phone.event(
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: composer.text_selector_id,
            seq: phone.seq,
            value: Some(wire::room_change::Value::Text("Unsent question".to_owned())),
        }),
    );
    let next = phone.facts(wire::AssistNetwork::Offline).unwrap();
    let next_thread = thread(next.room.as_ref().unwrap());
    let composer = next_thread.composer.unwrap();
    assert_eq!(composer.draft.unwrap().value, "Unsent question");
    assert!(
        thread(next.room.as_ref().unwrap()).starters.is_empty(),
        "starters go while a draft is typed"
    );
    let after = crate::room_support::open(&phone.handle, "chat", true);
    let draft = thread(after.room.as_ref().unwrap())
        .composer
        .unwrap()
        .draft
        .unwrap();
    assert_eq!(draft.value, "Unsent question");
}

#[test]
fn chat_opens_on_the_chat_with_unsent_words() {
    use crate::room_support::{command, open};
    let phone = phone(true);
    let id = command(
        &phone.handle,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"Hello"},"answer":{"outcome":"answered","text":"Hi"}}}),
        "saved",
    )["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let _ = phone.facts(wire::AssistNetwork::Wifi);
    let key = format!("chat/{id}");
    let type_in = |shown: &wire::RoomShown, seq: u64, text: &str| {
        let composer = thread(shown.room.as_ref().unwrap()).composer.unwrap();
        phone.event(
            shown.instance,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: composer.text_selector_id,
                seq,
                value: Some(wire::room_change::Value::Text(text.to_owned())),
            }),
        );
    };
    let shown = open(&phone.handle, &key, true);
    type_in(&shown, 1, "And then");

    let shown = open(&phone.handle, "chat", true);
    assert_eq!(shown.room.as_ref().unwrap().key, key);
    let composer = thread(shown.room.as_ref().unwrap()).composer.unwrap();
    assert_eq!(composer.draft.unwrap().value, "And then");

    type_in(&shown, 2, "");
    let shown = open(&phone.handle, "chat", true);
    assert_eq!(shown.room.as_ref().unwrap().key, "chat", "nothing waits");
}

#[test]
fn chat_carries_the_shell_band_in_every_state_and_the_drawer_none() {
    use crate::room_support::{first, open, tap};
    let phone = phone(true);
    let setting_up = phone.open();
    let band = |shown: &wire::RoomShown| {
        shown
            .room
            .as_ref()
            .unwrap()
            .band
            .clone()
            .expect("Chat draws the shell band")
    };
    let drawn = band(&setting_up);
    let tabs: Vec<_> = drawn
        .tabs
        .iter()
        .map(|t| (t.label.as_str(), t.selected))
        .collect();
    assert_eq!(tabs, [("Home", false), ("Chat", true), ("Backup", false)]);
    assert!(drawn.search_selector_id.is_empty(), "no search key on Chat");
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    assert_eq!(band(&ready).tabs.len(), 3);
    let failed = open(
        &phone.handle,
        "chat/00000000-0000-7000-8000-000000000000",
        true,
    );
    assert!(
        matches!(
            failed.room.as_ref().unwrap().state,
            Some(wire::room::State::Failed(_))
        ),
        "a chat that is gone fails"
    );
    assert_eq!(band(&failed).tabs.len(), 3);
    assert!(
        open(&phone.handle, "chat/threads", false)
            .room
            .unwrap()
            .band
            .is_none()
    );

    let stay = tap(&phone.handle, ready.instance, "tab/chat");
    assert!(stay.shown.is_empty() || stay.effects.is_empty());
    let backup = tap(&phone.handle, ready.instance, "tab/backup");
    assert!(
        backup
            .effects
            .iter()
            .any(|e| matches!(e.kind, Some(wire::shell_effect::Kind::OpenScreen(_)))),
        "Backup goes where Home's band goes"
    );
    let home = first(tap(&phone.handle, ready.instance, "tab/home"));
    assert!(matches!(
        home.room.unwrap().key.as_str(),
        "home" | "welcome"
    ));
}

#[test]
fn a_reopened_chat_shows_what_a_confirmed_change_did_as_the_live_one_did() {
    use crate::room_support::{command, first, open};
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let done = phone.ask(&shown, "Remind me to bring Ana a card");
    let add = answer(&done).change.unwrap().actions[0].selector_id.clone();
    let applied = phone.tap(done.instance, &add).shown.pop().unwrap();
    let live = answer(&applied).change.unwrap();
    let id = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap()[0]
        .thread_id
        .clone();

    let reopened = open(&phone.handle, &format!("chat/{id}"), true);
    let reply = thread(reopened.room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap();
    assert!(reply.text.is_empty(), "no \"Done.\" where the receipt is");
    let card = reply.change.expect("the receipt is drawn again");
    assert_eq!(card.state(), wire::RoomChatChangeState::Done);
    assert_eq!(card.steps.len(), 1);
    assert_eq!(card.steps[0].receipt, live.steps[0].receipt);
    assert_eq!(card.steps[0].title, live.steps[0].title);
    assert!(
        card.steps[0].undo.is_none(),
        "a reopened receipt has no Undo"
    );

    let task: String = phone
        .handle
        .with_vault(|v| {
            Ok(v.read(|c| {
                let page = centraid_domain::read::door::run_on(
                    c,
                    &centraid_domain::apps::reminders::INBOX,
                    &centraid_domain::read::Args::new(),
                )
                .expect("the inbox reads");
                Ok(page.rows[0].id.clone())
            })?)
        })
        .unwrap();
    command(
        &phone.handle,
        "entity.retitle",
        serde_json::json!({"id": task, "title": "Bring Ana a gift"}),
        "retitle",
    );
    let renamed = thread(first_room(&phone, &id).room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap()
        .change
        .unwrap();
    assert_eq!(renamed.steps[0].title, "Bring Ana a gift");
    command(
        &phone.handle,
        "entity.trash",
        serde_json::json!({"ids": [task]}),
        "trash",
    );
    let gone = thread(first_room(&phone, &id).room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap()
        .change
        .unwrap();
    assert_eq!(gone.steps[0].title, "An item you deleted");
    let _ = first;
}

fn first_room(phone: &Phone, id: &str) -> wire::RoomShown {
    crate::room_support::open(&phone.handle, &format!("chat/{id}"), true)
}

fn section_labels(room: &wire::Room) -> Vec<String> {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready");
    };
    ready
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Section(s)) => Some(s.heading.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn chat_settings_shows_the_model_only_with_one_and_the_chats_only_with_chats() {
    use crate::room_support::{command, open, text};
    let phone = phone(false);
    let _ = phone.facts(wire::AssistNetwork::Wifi);
    let nothing = open(&phone.handle, "chat/settings", false);
    assert_eq!(section_labels(nothing.room.as_ref().unwrap()), ["Chats"]);
    assert!(!text(&nothing).contains("Delete all chats"));

    command(
        &phone.handle,
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"Leave dates"},"answer":{"text":"Sunday","outcome":"answered"}}}),
        "chat",
    );
    let chats = open(&phone.handle, "chat/settings", false);
    assert_eq!(section_labels(chats.room.as_ref().unwrap()), ["Chats"]);
    let drawn = text(&chats);
    assert!(
        drawn.contains("Delete all chats")
            && drawn.contains("Deleted chats stay in Trash for 30 days."),
        "{drawn}"
    );
    assert!(!drawn.contains("Remove model"));

    hold_a_model(&phone, false);
    let both = open(&phone.handle, "chat/settings", false);
    assert_eq!(
        section_labels(both.room.as_ref().unwrap()),
        ["Model", "Chats"]
    );
    let drawn = text(&both);
    assert!(
        drawn.contains("On this phone") && drawn.contains("Remove model"),
        "{drawn}"
    );
    assert!(drawn.contains("Your chats stay. Chat needs the model again before it can answer."));
}

#[test]
fn removing_the_model_asks_first_unloads_deletes_its_files_and_leaves_chat_offering_the_download() {
    use crate::room_support::{first, open, tap};
    let phone = phone(false);
    let _ = phone.facts(wire::AssistNetwork::Wifi);
    let names = hold_a_model(&phone, false);
    let models = phone._dir.path().join("models");
    let settings = open(&phone.handle, "chat/settings", false);
    let asked = first(tap(
        &phone.handle,
        settings.instance,
        "settings/model/remove",
    ));
    let room = asked.room.as_ref().unwrap();
    assert_eq!(room.kind(), wire::RoomKind::Sheet);
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready");
    };
    let Some(wire::room_block::Kind::Confirm(confirm)) = ready.blocks[0].kind.clone() else {
        panic!("a confirm");
    };
    assert_eq!(confirm.title, "Remove the model?");
    assert!(confirm.body.starts_with("It frees "), "{}", confirm.body);
    assert!(
        confirm
            .body
            .ends_with("Chat needs it again before it can answer.")
    );
    assert_eq!(confirm.confirm_label, "Remove");
    assert!(models.join(&names[0]).exists(), "asking removes nothing");

    let mut asked_for = Vec::new();
    let mut step = phone.tap(asked.instance, &confirm.confirm_selector_id);
    let mut last = None;
    for _ in 0..4 {
        let Some(effect) = step.effects.first().cloned() else {
            last = step.shown.last().cloned();
            break;
        };
        let Some(wire::shell_effect::Kind::DeleteModelFile(file)) = effect.kind else {
            panic!("a delete, got {effect:?}");
        };
        std::fs::remove_file(models.join(&file.file_name)).expect("the shell deletes it");
        asked_for.push(file.file_name);
        step = phone.event(
            asked.instance,
            wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                effect_id: effect.effect_id,
                outcome: Some(wire::shell_effect_result::Outcome::Done(
                    wire::ShellDone::default(),
                )),
            }),
        );
    }
    asked_for.sort();
    let mut held = names.clone();
    held.sort();
    assert_eq!(asked_for, held, "the files the model is made of, no others");
    let chat = last.expect("Chat opens once the files are gone");
    assert_eq!(chat.room.as_ref().unwrap().key, "chat");
    let offered = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("the facts redraw");
    let setup = thread(offered.room.as_ref().unwrap())
        .setup
        .expect("a card");
    assert_eq!(setup.phase(), wire::RoomChatPhase::Offer);
}

#[test]
fn the_model_cannot_be_removed_while_a_download_runs() {
    use crate::room_support::{first, open, tap};
    let phone = phone(false);
    let _ = phone.facts(wire::AssistNetwork::Wifi);
    hold_a_model(&phone, true);
    let settings = open(&phone.handle, "chat/settings", false);
    let asked = first(tap(
        &phone.handle,
        settings.instance,
        "settings/model/remove",
    ));
    let Some(wire::room::State::Ready(ready)) = &asked.room.as_ref().unwrap().state else {
        panic!("not ready");
    };
    let Some(wire::room_block::Kind::Confirm(confirm)) = ready.blocks[0].kind.clone() else {
        panic!("a confirm");
    };
    let newer = pin(b"debug-states-base-v2", 604_000_000).file_name;
    let _ = phone.call(wire::room_request::Kind::Progress(
        wire::RoomDownloadProgress {
            file_name: newer,
            done_bytes: 10,
            total_bytes: 604_000_000,
            waiting_for_wifi: false,
        },
    ));
    let refused = phone.tap(asked.instance, &confirm.confirm_selector_id);
    assert!(refused.effects.is_empty(), "nothing is deleted");
    let line =
        crate::room_support::status_of(refused.shown.last().unwrap()).expect("a refusal is said");
    assert!(line.refused);
    assert_eq!(line.sentence, "Chat is busy. Try again in a moment.");
}

#[test]
fn a_reopened_chat_says_undone_for_the_step_that_was_taken_back_and_added_for_the_other() {
    use crate::room_support::{command, open};
    use serde_json::json;
    let phone = phone(false);
    let a = command(&phone.handle, "task.add", json!({"title": "Call Ana"}), "a");
    let b = command(&phone.handle, "task.add", json!({"title": "Pay rent"}), "b");
    let saved = command(
        &phone.handle,
        "thread.save_turn",
        json!({"turn":{"question":{"text":"Add two reminders"},"answer":{"outcome":"proposed","text":"Add them?"}}}),
        "turn",
    );
    let id = saved["thread_id"].as_str().unwrap();
    command(
        &phone.handle,
        "thread.settle_proposal",
        json!({"thread_id": id, "outcome": "applied", "text": "Done.", "steps": [
            {"verb": "add", "entity_id": a["id"]}, {"verb": "add", "entity_id": b["id"]}]}),
        "settle",
    );
    command(
        &phone.handle,
        "thread.settle_proposal",
        json!({"thread_id": id, "outcome": "applied", "undone": [1]}),
        "undone",
    );
    let again = command(
        &phone.handle,
        "thread.settle_proposal",
        json!({"thread_id": id, "outcome": "applied", "undone": [1]}),
        "undone-twice",
    );
    assert_eq!(again["settled"], false);
    let reopened = open(&phone.handle, &format!("chat/{id}"), true);
    let card = thread(reopened.room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap()
        .change
        .expect("receipts");
    let receipts: Vec<_> = card.steps.iter().map(|s| s.receipt.as_str()).collect();
    assert_eq!(receipts, ["Reminder added", "Undone"]);
    assert_eq!(card.state(), wire::RoomChatChangeState::Done);
}

#[test]
fn a_change_undone_in_the_live_chat_reopens_as_undone() {
    use crate::room_support::open;
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let done = phone.ask(&shown, "Remind me to bring Ana a card");
    let add = answer(&done).change.unwrap().actions[0].selector_id.clone();
    let applied = phone.tap(done.instance, &add).shown.pop().unwrap();
    let undo = answer(&applied).change.unwrap().steps[0]
        .undo
        .clone()
        .unwrap();
    let _ = phone.tap(applied.instance, &undo.selector_id);
    let id = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap()[0]
        .thread_id
        .clone();
    let reopened = open(&phone.handle, &format!("chat/{id}"), true);
    let card = thread(reopened.room.as_ref().unwrap())
        .messages
        .pop()
        .unwrap()
        .change
        .expect("receipts");
    assert_eq!(card.steps[0].receipt, "Undone");
    assert_eq!(card.state(), wire::RoomChatChangeState::Undone);
}

fn chat_with_more_results() -> (Phone, wire::RoomShown) {
    let mut phone = phone(true);
    let _ = phone.open();
    let mut shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    for i in 1..=8 {
        shown = phone.ask(&shown, &format!("Remind me to inspect document {i}"));
        let change = answer(&shown).change.expect("preview");
        let add = action(&change.actions, "Add");
        shown = phone
            .tap(shown.instance, &add.selector_id)
            .shown
            .pop()
            .expect("applied");
    }
    let shown = phone.ask(&shown, "What is due?");
    (phone, shown)
}

#[test]
fn reopened_chat_does_not_offer_old_results_on_a_new_answer() {
    let (mut phone, shown) = chat_with_more_results();
    let _ = phone.ask(&shown, "Tell me a joke");
    let id = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap()[0]
        .thread_id
        .clone();
    let reopened = crate::room_support::open(&phone.handle, &format!("chat/{id}"), true);
    assert!(
        answer(&reopened)
            .reply_chips
            .iter()
            .all(|a| !a.label.contains("more"))
    );
}

#[test]
fn reopened_chat_shows_more_results_chip_and_loads_next_page() {
    use crate::room_support::open;
    let (phone, _) = chat_with_more_results();
    let id = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap()[0]
        .thread_id
        .clone();

    let reopened = open(&phone.handle, &format!("chat/{id}"), true);
    let msg_before = answer(&reopened);
    assert_eq!(msg_before.items.len(), 6);
    let more = action(&msg_before.reply_chips, "Show 2 more results");
    let after = phone
        .tap(reopened.instance, &more.selector_id)
        .shown
        .pop()
        .expect("reloaded after stored more");
    let msg_after = answer(&after);
    assert_eq!(msg_after.items.len(), 8);
    assert!(
        msg_after
            .reply_chips
            .iter()
            .all(|a| !a.label.contains("more")),
        "Show more chip disappears once all 8 cards are shown: {:?}",
        msg_after.reply_chips
    );
}

/// Passes the bundle health check, and holds a load while the gate is taken.
#[derive(Clone, Default)]
struct GatedLoader {
    loads: Arc<AtomicUsize>,
    gate: Arc<Mutex<()>>,
}

impl ModelLoader for GatedLoader {
    fn load(&self, _: &BundlePaths) -> Result<EngineHandle, ModelError> {
        let _open = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        self.loads.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(Healthy))
    }

    fn runs_vision(&self) -> bool {
        false
    }
}

struct Healthy;

impl Model for Healthy {
    fn generate(
        &self,
        _: &GenerateRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        Ok(GenerateOutput {
            text: "find(task)".to_owned(),
            decision_prob: Some(1.0),
            tokens_generated: 1,
        })
    }

    fn has_vision(&self) -> bool {
        false
    }

    fn has_adapter(&self) -> bool {
        false
    }
}

fn unloaded_model(phone: &Phone) -> (GatedLoader, Arc<ModelHost>) {
    hold_a_model(phone, false);
    let loader = GatedLoader::default();
    let host = Arc::new(ModelHost::new(Box::new(loader.clone())));
    phone.handle.assist().use_host(Arc::clone(&host));
    (loader, host)
}

impl Phone {
    fn lifecycle(&self, phase: wire::room_lifecycle::Phase) -> wire::RoomResponse {
        self.call(wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: phase as i32,
            ..Default::default()
        }))
    }

    fn until_loaded(&self) {
        loop {
            match self.handle.next_event(Duration::from_secs(10)) {
                Ok(Some(wire::Event {
                    kind: Some(wire::event::Kind::Assist(event)),
                })) if matches!(event.kind, Some(wire::assist_event::Kind::Loaded(_))) => return,
                Ok(Some(_)) => {}
                other => panic!("no model finished loading: {other:?}"),
            }
        }
    }

    fn until_ready(&self, shown: &mut wire::RoomShown) {
        while !composer(shown).enabled {
            match self.handle.next_event(Duration::from_secs(10)) {
                Ok(Some(wire::Event {
                    kind: Some(wire::event::Kind::Room(pushed)),
                })) if pushed.instance == shown.instance => *shown = *pushed,
                Ok(Some(_)) => {}
                other => panic!("Chat never got ready: {other:?}"),
            }
        }
    }
}

fn composer(shown: &wire::RoomShown) -> wire::RoomChatComposer {
    thread(shown.room.as_ref().expect("room"))
        .composer
        .expect("a composer")
}

#[test]
fn the_model_is_prepared_before_any_chat_room_and_unloaded_in_the_background() {
    use wire::room_lifecycle::Phase;
    let phone = phone(false);
    let (loader, host) = unloaded_model(&phone);
    let loads = || loader.loads.load(Ordering::SeqCst);

    let _ = phone.facts(wire::AssistNetwork::Wifi);
    phone.until_loaded();
    assert_eq!(loads(), 1);
    assert!(host.engine().is_some());

    let _ = phone.lifecycle(Phase::Background);
    assert!(host.engine().is_none());
    let _ = phone.facts(wire::AssistNetwork::Cellular);

    let _ = phone.lifecycle(Phase::Foreground);
    phone.until_loaded();
    assert_eq!(loads(), 2);

    host.unload();
    let _ = phone.facts(wire::AssistNetwork::Wifi);
    assert_eq!(loads(), 2);
    assert!(host.engine().is_none());
}

#[test]
fn a_chat_left_open_says_it_is_getting_ready_when_the_member_comes_back() {
    use wire::room_lifecycle::Phase;
    let phone = phone(false);
    let (loader, host) = unloaded_model(&phone);
    let _ = phone.open();
    let mut shown = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("the facts redraw the chat");
    phone.until_ready(&mut shown);
    assert_eq!(loader.loads.load(Ordering::SeqCst), 1);

    assert!(phone.lifecycle(Phase::Background).shown.is_empty());
    assert!(host.engine().is_none());
    assert!(
        phone.facts(wire::AssistNetwork::Cellular).is_none(),
        "a chat told while away would load again"
    );

    let held = loader.gate.lock().unwrap_or_else(PoisonError::into_inner);
    let back = phone.lifecycle(Phase::Foreground).shown;
    assert_eq!(back.len(), 1, "one drawing of the chat: {back:?}");
    let mut shown = back.into_iter().next().expect("the chat");
    assert!(!composer(&shown).enabled);
    assert_eq!(composer(&shown).placeholder, "Getting Chat ready");
    drop(held);
    phone.until_ready(&mut shown);
    assert_eq!(loader.loads.load(Ordering::SeqCst), 2);
}
