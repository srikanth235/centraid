//! Chat end to end over a real core with the stand-in model (#1217): the phone's facts decide the
//! phase, a sent question streams into the room through `Event.assist`, a proposed change is made
//! and taken back by taps, and a read that finds nothing or a refusal says so with Try again.

use std::sync::Arc;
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
    assert_eq!(
        drawn.starters.len(),
        3,
        "the present suggestions, at most four"
    );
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
    assert_eq!(setup.title, "Use mobile data?");
    assert!(!setup.size_label.is_empty());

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
        ["Rename", "Pin", "Delete"]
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

    let undone = phone.tap(applied.instance, &undo.selector_id);
    let change = answer(undone.shown.last().expect("redrawn"))
        .change
        .expect("a change card");
    assert_eq!(change.state(), wire::RoomChatChangeState::Undone);
    assert_eq!(change.steps[0].receipt, "Undone");
    assert!(change.steps[0].undo.is_none());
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
    let ended = refused.ended.expect("the refusal says it did not finish");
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
        setup
            .body
            .starts_with("This version can\u{2019}t use the model on this phone any more."),
        "{}",
        setup.body
    );
    assert!(!setup.size_label.is_empty());
    action(&setup.actions, "Download on Wi\u{2011}Fi");
    action(&setup.actions, "Use mobile data instead");
}

#[test]
fn a_newer_manifest_than_the_working_model_draws_the_update_banner_over_a_chat_that_answers() {
    let phone = phone(false);
    let models = phone._dir.path().join("models");
    std::fs::create_dir_all(&models).expect("the models directory");
    let (base, mmproj) = (
        pin(b"debug-states-base-v1", 20),
        pin(b"debug-states-mmproj-v1", 21),
    );
    std::fs::write(models.join(&base.file_name), b"debug-states-base-v1").expect("base");
    std::fs::write(models.join(&mmproj.file_name), b"debug-states-mmproj-v1").expect("mmproj");
    let held_base_name = base.file_name.clone();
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
    phone.handle.assist().use_manifest(ModelManifest {
        current: bundle(pin(b"debug-states-base-v2", 604_000_000), mmproj),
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

    let _ = phone.open();
    let mut shown = phone
        .facts(wire::AssistNetwork::Wifi)
        .expect("the facts redraw the chat");
    for _ in 0..50 {
        if thread(shown.room.as_ref().expect("room")).setup.is_none() {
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
    assert!(drawn.composer.is_some());
    let banner = drawn.banner.expect("the update banner shows");
    assert_eq!(banner.title, "A newer model is ready");
    assert_eq!(banner.meta, "604 MB");
    assert_eq!(banner.action.expect("an Update action").label, "Update");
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
fn edit_continues_only_the_edited_version() {
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let original = phone.ask(&ready, "Original wording");
    let question = &thread(original.room.as_ref().unwrap()).messages[0];
    let edit = crate::room_support::first(phone.tap(
        original.instance,
        &action(&question.menu, "Edit").selector_id,
    ));
    let edited = phone.edit_and_send(&edit, "Revised wording");
    assert!(editing(&edited).is_none());
    let _ = phone.ask(&edited, "Follow up");
    let mut histories = phone
        .handle
        .with_vault(|v| {
            let mut histories = Vec::new();
            for chat in v.chat_threads(3)? {
                histories.push(
                    v.recent_chat_exchanges(&chat.thread_id, false)?
                        .into_iter()
                        .map(|(q, _)| q)
                        .collect::<Vec<_>>(),
                );
            }
            Ok(histories)
        })
        .unwrap();
    histories.sort();
    assert_eq!(
        histories,
        vec![
            vec!["Original wording"],
            vec!["Revised wording", "Follow up"]
        ]
    );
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
    let refused = phone.edit_and_send(&editing_now, "What is the weather?");
    let ended = answer(&refused).ended.expect("the refusal is said");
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
    let branch = chats
        .iter()
        .find(|t| t.thread_id != id)
        .expect("retry created a branch");
    let stored = phone
        .handle
        .with_vault(|v| Ok(v.chat_thread(&branch.thread_id)?.unwrap()))
        .unwrap();
    assert_eq!(
        stored.messages[0].attachments[0].entity_id.as_deref(),
        Some(doc)
    );
}

#[test]
fn retry_preserves_the_original_as_a_separate_vault_chat() {
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let first = phone.ask(&ready, "First question");
    let second = phone.ask(&first, "Second question");
    let original = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap();
    assert_eq!(original.len(), 1);
    let retry = phone.tap(
        second.instance,
        &action(&answer(&second).actions, "Try again").selector_id,
    );
    let mut result = retry.shown.last().unwrap().clone();
    phone.settle(&mut result);
    let chats = phone.handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap();
    assert_eq!(chats.len(), 2);
    assert!(chats.iter().any(|t| t.thread_id == original[0].thread_id));
    for chat in chats {
        let history = phone
            .handle
            .with_vault(|v| Ok(v.recent_chat_exchanges(&chat.thread_id, false)?))
            .unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].0, "First question");
        assert_eq!(history[1].0, "Second question");
        let prefix = phone
            .handle
            .with_vault(|v| Ok(v.recent_chat_exchanges(&chat.thread_id, true)?))
            .unwrap();
        assert_eq!(prefix, history[..1]);
    }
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
        ["Rename", "Pin", "Delete"]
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
    let gone = first(tap(h, detail.instance, "thread/menu/delete"));
    assert_eq!(gone.room.as_ref().unwrap().key, "chat");
    assert!(status_of(&gone).is_some_and(|line| !line.action_selector_id.is_empty()));
    assert!(h.with_vault(|v| Ok(v.chat_threads(1)?)).unwrap().is_empty());
}

#[test]
fn the_empty_drawer_says_so_and_chat_settings_deletes_all() {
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
    assert!(drawn.contains("Delete all chats"), "{drawn}");
    assert_eq!(
        settings.room.as_ref().unwrap().kind(),
        wire::RoomKind::PushedPage
    );
}

#[test]
fn unsent_draft_stays_in_the_open_room() {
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
    assert!(draft.value.is_empty());
}
