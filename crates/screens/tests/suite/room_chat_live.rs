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
    assert!(ready.intro.is_empty());
    assert_eq!(composer.suggestions.len(), 1);
    assert_eq!(composer.suggestions[0].label, "What can I ask?");
}

#[test]
fn examples_are_optional_and_fill_an_editable_draft_without_sending() {
    let phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let opened = phone.tap(ready.instance, "composer/examples");
    let shown = thread(opened.shown.last().unwrap().room.as_ref().unwrap());
    let choices = shown.composer.unwrap().suggestions;
    assert_eq!(choices.last().unwrap().label, "Hide examples");
    assert!(choices.len() > 1);
    let response = phone.tap(ready.instance, &choices[0].selector_id);
    let picked = thread(response.shown.last().unwrap().room.as_ref().unwrap());
    assert!(picked.messages.is_empty());
    let composer = picked.composer.unwrap();
    assert!(composer.suggestions.is_empty());
    assert_eq!(composer.draft.unwrap().value, choices[0].label);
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
    assert!(
        setup
            .progress
            .as_ref()
            .is_some_and(|progress| progress.courtyard),
        "a model download is a long wait, drawn as the courtyard loader"
    );
    action(&setup.actions, "Pause");
}

#[test]
fn a_question_streams_in_and_offers_copy_edit_and_try_again() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).expect("ready");
    let done = phone.ask(&shown, "hello there");
    assert_eq!(
        done.room.as_ref().unwrap().header.as_ref().unwrap().title,
        "hello there"
    );
    let reply = answer(&done);
    assert!(!reply.mine);
    assert_eq!(reply.text, centraid_core::assist::mock::REPLY);
    action(&reply.actions, "Copy");
    action(&reply.actions, "Try again");
    let question = &thread(done.room.as_ref().expect("room")).messages[0];
    action(&question.actions, "Edit");
    let fork = action(&question.actions, "Edit in new chat");
    let opened = phone.tap(done.instance, &fork.selector_id);
    let fork = thread(opened.shown.last().unwrap().room.as_ref().unwrap());
    assert!(fork.messages.is_empty());
    assert_eq!(fork.composer.unwrap().draft.unwrap().value, "hello there");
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
    assert_eq!(change.heading, "Add reminder?");
    let reply = answer(&done);
    assert!(reply.activity.is_empty());
    assert_eq!(reply.activity_label, "Activity");
    assert!(
        reply
            .activity_steps
            .iter()
            .any(|step| step.contains("Change preview")),
        "{:?}",
        reply.activity_steps
    );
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
    assert_eq!(change.heading, "Reminder added");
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
    assert!(drawn.composer.is_none() && drawn.banner.is_none());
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
    let search = first(tap(&phone.handle, page.instance, "search"));
    let field = &search
        .room
        .as_ref()
        .unwrap()
        .search
        .as_ref()
        .unwrap()
        .selector_id;
    let partial = first(crate::room_support::change_text(
        &phone.handle,
        search.instance,
        field,
        "question 0",
    ));
    let partial = thread(partial.room.as_ref().unwrap());
    assert!(partial.messages.is_empty());
    assert_eq!(partial.intro, "No matches so far.");
    let more = partial.earlier.unwrap();
    assert_eq!(more.label, "Search earlier messages");
    let continued = first(tap(&phone.handle, search.instance, &more.selector_id));
    let oldest = thread(continued.room.as_ref().unwrap());
    assert_eq!(oldest.messages[0].text, "Question 0");
    assert!(oldest.earlier.is_none());
    let result = first(crate::room_support::change_text_seq(
        &phone.handle,
        search.instance,
        field,
        2,
        "question 17",
    ));
    let hit = thread(result.room.as_ref().unwrap());
    assert_eq!(hit.messages.len(), 2);
    assert_eq!(hit.messages[0].text, "Question 17");
    assert_eq!(hit.messages[0].highlight, "question 17");
    assert_eq!(hit.messages[1].key, "msg/35");
    let branched = first(tap(&phone.handle, result.instance, "msg/35/branch"));
    let branch = thread(branched.room.as_ref().unwrap());
    assert_eq!(branch.messages.len(), 36);
    assert_eq!(branch.messages[34].text, "Question 17");
    assert_ne!(branched.room.unwrap().key, format!("chat/{id}"));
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
            let opened = first(tap(&phone.handle, shown.instance, "search"));
            let field = &opened
                .room
                .as_ref()
                .unwrap()
                .search
                .as_ref()
                .unwrap()
                .selector_id;
            let filtered = first(crate::room_support::change_text(
                &phone.handle,
                opened.instance,
                field,
                "question 99",
            ));
            let pair = thread(filtered.room.as_ref().unwrap()).messages;
            assert_eq!(pair.len(), 2);
            assert_eq!(pair[0].text, "Question 99");
            assert_eq!(pair[1].text, "## Answer");
            let many = first(crate::room_support::change_text_seq(
                &phone.handle,
                opened.instance,
                field,
                2,
                "answer",
            ));
            assert_eq!(
                thread(many.room.as_ref().unwrap()).messages[0].text,
                "Question 100"
            );
            let previous = first(tap(&phone.handle, opened.instance, "chat/previous-match"));
            assert_eq!(
                thread(previous.room.as_ref().unwrap()).messages[0].text,
                "Question 99"
            );
            let next = first(tap(&phone.handle, opened.instance, "chat/next-match"));
            assert_eq!(
                thread(next.room.as_ref().unwrap()).messages[0].text,
                "Question 100"
            );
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
fn search_in_a_live_chat_highlights_the_matching_exchange() {
    use crate::room_support::first;
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let first_turn = phone.ask(&ready, "Trip to Kochi");
    let second = phone.ask(&first_turn, "A second question");
    let search = first(phone.tap(second.instance, "search"));
    let selector = &search
        .room
        .as_ref()
        .unwrap()
        .search
        .as_ref()
        .unwrap()
        .selector_id;
    let found = first(crate::room_support::change_text(
        &phone.handle,
        search.instance,
        selector,
        "KOCHI",
    ));
    let result = thread(found.room.as_ref().unwrap());
    assert!(result.searching);
    assert_eq!(result.messages.len(), 2);
    assert_eq!(result.messages[0].highlight, "kochi");
    assert_eq!(result.messages[0].text, "Trip to Kochi");
}

#[test]
fn edit_starts_a_new_chat_and_continues_only_the_edited_version() {
    let mut phone = phone(true);
    let _ = phone.open();
    let ready = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let original = phone.ask(&ready, "Original wording");
    let question = &thread(original.room.as_ref().unwrap()).messages[0];
    let edit = crate::room_support::first(phone.tap(
        original.instance,
        &action(&question.actions, "Edit").selector_id,
    ));
    let edited = phone.ask(&edit, "Revised wording");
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
    let editing = crate::room_support::first(phone.tap(
        original.instance,
        &action(&question.actions, "Edit").selector_id,
    ));
    let refused = phone.ask(&editing, "What is the weather?");
    assert!(!answer(&refused).notice.is_empty());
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
    let edit = action(&history.messages[0].actions, "Edit");
    let retry = action(&history.messages[1].actions, "Try again");
    let editing = first(phone.tap(page.instance, &edit.selector_id));
    let composer = thread(editing.room.as_ref().unwrap()).composer.unwrap();
    assert_eq!(composer.attachments[0].label, "Trip plan");
    let _ = phone.tap(page.instance, &composer.editing.unwrap().cancel_selector_id);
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
fn quote_inserts_the_answer_without_sending_it() {
    let mut phone = phone(true);
    let _ = phone.open();
    let shown = phone.facts(wire::AssistNetwork::Wifi).unwrap();
    let done = phone.ask(&shown, "How are you?");
    let reply = answer(&done);
    let button = action(&reply.actions, "Quote in reply");
    let next = phone.tap(done.instance, &button.selector_id);
    let chat = thread(next.shown.last().unwrap().room.as_ref().unwrap());
    assert_eq!(chat.messages.len(), 2);
    assert!(
        chat.composer
            .unwrap()
            .draft
            .unwrap()
            .value
            .starts_with("> ")
    );
}

#[test]
fn pinned_and_archived_chats_move_between_lists() {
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
    tap(h, detail.instance, "menu/pin");
    let list = text(&open(h, "chat/threads", true));
    assert!(
        list.contains("Pinned") && list.contains("Leave dates"),
        "{list}"
    );
    let detail = open(h, &format!("chat/{id}"), false);
    tap(h, detail.instance, "menu/archive");
    assert!(!text(&open(h, "chat/threads", true)).contains("Leave dates"));
    assert!(text(&open(h, "chat/threads/archived", false)).contains("Leave dates"));
    let detail = open(h, &format!("chat/{id}"), false);
    tap(h, detail.instance, "menu/archive");
    assert!(text(&open(h, "chat/threads", true)).contains("Leave dates"));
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
    assert!(composer.suggestions.is_empty());
    assert_eq!(composer.draft.unwrap().value, "Unsent question");
    let after = crate::room_support::open(&phone.handle, "chat", true);
    let draft = thread(after.room.as_ref().unwrap())
        .composer
        .unwrap()
        .draft
        .unwrap();
    assert!(draft.value.is_empty());
}

#[test]
fn archive_selection_moves_only_the_picked_chats() {
    use crate::room_support::{command, open, tap, text};
    let phone = phone(false);
    let h = &phone.handle;
    let titles = ["Morning walk", "Book club", "Museum"];
    let ids = titles.map(|title| {
        command(h, "thread.save_turn", serde_json::json!({"turn":{"question":{"text":title},"answer":{"text":"Sunday","outcome":"answered"}}}), title)["thread_id"].as_str().unwrap().to_owned()
    });
    let list = open(h, "chat/threads", true);
    tap(h, list.instance, "threads/select");
    for id in &ids[..2] {
        tap(h, list.instance, &format!("thread/{id}"));
    }
    tap(h, list.instance, "selection/archive");
    let recent = text(&open(h, "chat/threads", true));
    let archive = text(&open(h, "chat/threads/archived", false));
    for (index, title) in titles.iter().enumerate() {
        assert_eq!(recent.contains(title), index == 2, "{recent}");
        assert_eq!(archive.contains(title), index != 2, "{archive}");
    }
}
