//! A Locker card in a chat thread: revealing it asks the phone's owner each time, and every
//! way of leaving the thread puts the value back behind the mask.

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::chat as chat_reads;
use centraid_domain::read::Args;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    add_login, background, cancels_owner_prompt, command, first, foreground, open, owner_answer,
    owner_prompt, passed, phone, reader, refused, status_of, tap, text,
};

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const SECRET: &str = "chat-card-secret-sentinel";

fn secret_fact(shown: &wire::RoomShown) -> Option<&wire::RoomFact> {
    fn in_blocks(blocks: &[wire::RoomBlock]) -> Option<&wire::RoomFact> {
        blocks.iter().find_map(|block| match block.kind.as_ref()? {
            wire::room_block::Kind::Facts(facts) => facts
                .facts
                .iter()
                .find(|fact| fact.kind == wire::RoomFactKind::Secret as i32),
            wire::room_block::Kind::Section(section) => in_blocks(&section.blocks),
            wire::room_block::Kind::ChatThread(thread) => thread
                .messages
                .iter()
                .flat_map(|message| message.items.iter())
                .find_map(|item| item.secret.as_ref()),
            _ => None,
        })
    }
    match shown.room.as_ref()?.state.as_ref()? {
        wire::room::State::Ready(ready) => in_blocks(&ready.blocks),
        _ => None,
    }
}

fn open_in_chat(handle: &centraid_core::Handle, key: &str, root: bool) -> wire::RoomShown {
    super::room_support::room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "chat".to_owned(),
            root,
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

fn masked(shown: &wire::RoomShown) -> bool {
    secret_fact(shown).is_some_and(|fact| fact.sealed && fact.value.is_empty())
        && !text(shown).contains(SECRET)
}

#[test]
fn a_chat_card_reveals_only_behind_an_owner_check_and_is_masked_again_on_every_exit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-locker-reveal");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Bank login",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    handle.locker_lock().expect("lock");
    let thread = command(
        &handle,
        "thread.save_turn",
        json!({
            "turn": {
                "question": { "text": "Show my saved password." },
                "answer": {
                    "outcome": "answered",
                    "text": "This stays in the member's Locker view.",
                    "cards": [{ "entity_id": ITEM, "qualifier": "reveal_password" }]
                }
            }
        }),
        "seed-thread",
    )["thread_id"]
        .as_str()
        .expect("thread id")
        .to_owned();
    let key = format!("chat/{thread}");

    let opened = open_in_chat(&handle, &key, true);
    assert!(masked(&opened), "the card opens masked: {}", text(&opened));
    let reveal = secret_fact(&opened)
        .expect("fact")
        .reveal_selector_id
        .clone();

    let ask = tap(&handle, opened.instance, &reveal);
    let pending = owner_prompt(&ask).expect("a reveal asks the owner");
    let covered = super::room_support::room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "chat/threads".to_owned(),
            tab: "chat".to_owned(),
            root: false,
            ..Default::default()
        }),
    );
    assert!(
        cancels_owner_prompt(&covered, pending),
        "covering cancels the prompt"
    );
    assert!(
        owner_answer(&handle, opened.instance, pending, passed())
            .shown
            .is_empty(),
        "a late success on a covered thread is ignored"
    );
    assert!(
        !handle.locker_unlocked(),
        "the late success unlocked nothing"
    );
    let back = tap(&handle, covered.shown[0].instance, "back");
    let returned = super::room_support::shown_at(&back, &key);
    assert!(masked(&returned), "{}", text(&returned));

    let reveal = secret_fact(&returned)
        .expect("fact")
        .reveal_selector_id
        .clone();
    let ask = tap(&handle, returned.instance, &reveal);
    let effect = owner_prompt(&ask).expect("second prompt");
    let refusal = first(owner_answer(&handle, returned.instance, effect, refused()));
    assert!(status_of(&refusal).is_some_and(|line| line.refused));
    assert!(masked(&refusal), "a refused check reveals nothing");

    let reveal = secret_fact(&refusal)
        .expect("fact")
        .reveal_selector_id
        .clone();
    let ask = tap(&handle, refusal.instance, &reveal);
    let effect = owner_prompt(&ask).expect("third prompt");
    let revealed = first(owner_answer(&handle, refusal.instance, effect, passed()));
    assert!(revealed.room.as_ref().unwrap().secure);
    let fact = secret_fact(&revealed).expect("revealed fact");
    assert!(!fact.sealed);
    assert_eq!(fact.value, SECRET);
    assert!(
        reader(&handle)
            .run(
                &chat_reads::MESSAGES,
                &Args::new().text("thread_id", &thread)
            )
            .expect("transcript")
            .rows
            .iter()
            .all(|message| !message.text.contains(SECRET)),
        "the saved transcript never holds the value"
    );

    open(&handle, "home", true);
    let from_tab = open_in_chat(&handle, &key, false);
    assert!(masked(&from_tab), "another tab masks the card");

    let reveal = secret_fact(&from_tab)
        .expect("fact")
        .reveal_selector_id
        .clone();
    let ask = tap(&handle, from_tab.instance, &reveal);
    let effect = owner_prompt(&ask).expect("prompt again");
    let shown = first(owner_answer(&handle, from_tab.instance, effect, passed()));
    assert_eq!(
        secret_fact(&shown).map(|fact| fact.value.as_str()),
        Some(SECRET)
    );
    background(&handle);
    let back = foreground(&handle);
    assert!(
        back.shown.iter().all(|shown| !text(shown).contains(SECRET)),
        "backgrounding masks every room"
    );
    let reopened = open_in_chat(&handle, &key, true);
    assert!(masked(&reopened), "the stored thread reopens masked");
}
