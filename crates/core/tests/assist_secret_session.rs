//! A typed Locker secret is absent from later prompts, saved turns, and Core trace logs.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use centraid_assist::testing::ScriptedModel;
use centraid_core::api_proto as wire;
use centraid_core::rooms::RoomCtx;
use centraid_domain::read::{Args, Reader};
use wire::assist_request::Kind as Ask;

#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl tracing_subscriber::fmt::MakeWriter<'_> for Kept {
    type Writer = Self;

    fn make_writer(&self) -> Self::Writer {
        self.clone()
    }
}

const SECRET: &str = "PLANTED-SESSION-SECRET-q7v2x9";
const ATTEMPT: &str = "ATTEMPTED-OWNER-SECRET-b4m8w1";
const ITEM: &str = "019a1111-1111-7111-8111-dddddddddddd";
// The built-in field's id: `field_id_of(item, key)`, which a write checks it against.
const FIELD: &str = "f28712d3-b58b-8559-8bd6-0208562f996d";

#[test]
fn typed_locker_secret_is_redacted_from_later_prompt_transcript_and_logs() {
    let kept = Kept::default();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_writer(kept.clone())
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .finish(),
    )
    .expect("this integration binary installs one subscriber");
    tracing::callsite::rebuild_interest_cache();

    let sample = common::chat::sample_with_seed(common::seed());
    sample
        .handle
        .locker_unlock()
        .expect("the real vault-bound Locker session opens");
    let (sealed, key_id) = sample
        .handle
        .locker_seal_field(FIELD, SECRET)
        .expect("Core seals the planted secret using the vault's key");
    common::command(
        &sample.handle,
        "locker.add_item",
        &serde_json::json!({
            "item_id": ITEM,
            "type": "login",
            "title": "Test mailbox login",
            "fields": [
                {"field_key": "username", "label": "Username", "kind": "text", "value": "ada"},
                {"field_id": FIELD, "field_key": "password", "label": "Password", "kind": "sealed", "value": sealed, "key_id": key_id}
            ]
        }),
        "seed-session-secret-item",
    );
    let stored_fields = Reader::open(sample.vault_path())
        .expect("the reader opens")
        .run(
            &centraid_domain::apps::locker::FIELDS_OF_ITEM,
            &Args::new().text("item_id", ITEM),
        )
        .expect("field metadata reads")
        .rows;
    let password = stored_fields
        .iter()
        .find(|field| field.field_key.as_deref() == Some("password"))
        .expect("the sealed field persisted");
    assert_eq!(password.kind, "sealed");
    assert_eq!(password.value_text, None);
    let revealed = sample
        .handle
        .locker_reveal_field(ITEM, &password.id)
        .expect("protected Locker readback decrypts the stored value");
    assert_eq!(revealed.as_str(), SECRET);
    sample
        .handle
        .locker_lock()
        .expect("lock before assistant turn");

    let script = [
        common::chat::step(
            "plan: inspect the mailbox login",
            "find",
            &[("kind", "locker item"), ("text", "Test mailbox login")],
        ),
        common::chat::step(
            "plan: answer about the mailbox login without revealing sealed data",
            "answer",
            &[("rows", "@1")],
        ),
        common::chat::step(
            "plan: find the mailbox login before an owner-gated change",
            "find",
            &[("kind", "locker item"), ("text", "Test mailbox login")],
        ),
        common::chat::step(
            "plan: request an owner-gated password change",
            "edit",
            &[("rows", "@1"), ("args", &format!("password: {ATTEMPT}"))],
        ),
        common::chat::step(
            "plan: find an unrelated task for the next turn",
            "find",
            &[("kind", "task"), ("text", "Pay the rates")],
        ),
        common::chat::step("plan: answer about the task", "answer", &[("rows", "@1")]),
        common::chat::step(
            "plan: locate the mailbox login for a member reveal",
            "find",
            &[("kind", "locker item"), ("text", "Test mailbox login")],
        ),
        common::chat::step(
            "plan: offer the password to the member without reading it",
            "do",
            &[
                ("verb", "reveal"),
                ("rows", "@6"),
                ("args", "field: password"),
            ],
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("locker");
    let observed = sample.send(session_id, 1, "What is saved for Test mailbox login?");
    assert!(
        matches!(
            observed.outcome,
            Some(wire::assist_sent::Outcome::Answered(_))
        ),
        "the real Session inspects the sealed item: {observed:?}"
    );
    let sent = sample.send(
        session_id,
        2,
        &format!("Change the password for Test mailbox login to {ATTEMPT}."),
    );
    let Some(wire::assist_sent::Outcome::Answered(answer)) = sent.outcome else {
        panic!("the owner-gated Locker change answered {sent:?}");
    };
    let pending_id = answer
        .pending
        .as_ref()
        .unwrap_or_else(|| {
            panic!(
                "the owner-gated change is parked for confirmation: {answer:#?}; prompts={:#?}; events={:#?}",
                model.prompts(),
                sample.drain_assist_events()
            )
        })
        .pending_id
        .clone();
    let confirmed = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id: pending_id.clone(),
        }))
        .expect("Core confirms the actual Locker write");
    let Some(wire::assist_response::Kind::Settled(settled)) = confirmed.kind else {
        panic!("Core settles the Locker check: {confirmed:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::LockerLocked as i32,
        "a locked Locker refuses before mutation and leaves the card available"
    );
    let fields = Reader::open(sample.vault_path())
        .expect("the reader opens")
        .run(
            &centraid_domain::apps::locker::FIELDS_OF_ITEM,
            &Args::new().text("item_id", "019a1111-1111-7111-8111-dddddddddddd"),
        )
        .expect("Locker field metadata reads")
        .rows;
    assert_eq!(
        fields.len(),
        2,
        "the locked refusal leaves the stored fields intact"
    );

    // This Core-level test initializes the genuine vault-bound Locker session through the
    // production unlock path. The phone OwnerCheck UI lifecycle is covered separately by Screens.
    sample
        .handle
        .locker_unlock()
        .expect("the seeded vault's real Locker session opens");
    let confirmed = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id: pending_id.clone(),
        }))
        .expect("the unlocked Core confirms the parked edit");
    let Some(wire::assist_response::Kind::Settled(settled)) = confirmed.kind else {
        panic!("Core settles the unlocked Locker write: {confirmed:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Refused as i32,
        "a Locker session alone does not replace the required owner check: {settled:#?}"
    );
    assert!(settled.line.contains("confirm it's you"), "{settled:#?}");

    let fields = Reader::open(sample.vault_path())
        .expect("the reader opens")
        .run(
            &centraid_domain::apps::locker::FIELDS_OF_ITEM,
            &Args::new().text("item_id", "019a1111-1111-7111-8111-dddddddddddd"),
        )
        .expect("Locker field metadata reads")
        .rows;
    assert_eq!(
        fields.len(),
        2,
        "OwnerCheck refusal leaves stored fields intact"
    );
    let password = fields
        .iter()
        .find(|field| field.field_key.as_deref() == Some("password"))
        .expect("the original sealed field remains");
    assert_eq!(password.kind, "sealed");
    assert_eq!(password.value_text, None);
    let revealed = sample
        .handle
        .locker_reveal_field(ITEM, &password.id)
        .expect("the protected read still decrypts the original value");
    assert_eq!(revealed.as_str(), SECRET);

    let later = sample.send(session_id, 3, "What is the rates task?");
    assert!(
        matches!(later.outcome, Some(wire::assist_sent::Outcome::Answered(_))),
        "later Session turn completes: {later:?}"
    );

    let offered = sample.send(
        session_id,
        4,
        "Show the saved password for Test mailbox login.",
    );
    let Some(wire::assist_sent::Outcome::Answered(answer)) = offered.outcome else {
        panic!("Session returns a member action without reading the secret: {offered:?}");
    };
    let action = format!("{answer:?}");
    assert!(
        action.contains("reveal") && action.contains("password"),
        "{action}; prompts={:#?}",
        model.prompts()
    );
    assert!(
        !action.contains(SECRET),
        "the action contains plaintext: {action}"
    );
    let cards = Reader::open(sample.vault_path())
        .expect("reader opens after the offer")
        .run(
            &centraid_domain::apps::chat::MESSAGE_CARDS,
            &Args::new().text("thread_id", &offered.thread_id),
        )
        .expect("stored member action card reads")
        .rows;
    assert!(
        cards.iter().any(|card| {
            card.entity_id.as_deref() == Some(ITEM)
                && card.qualifier.as_deref() == Some("reveal_password")
        }),
        "the transcript stores only the closed reveal code: {cards:#?}"
    );
    assert!(
        !format!("{cards:?}").contains(SECRET),
        "stored member action cards cannot contain plaintext"
    );
    let events = sample.drain_assist_events();
    assert!(
        !format!("{events:?}").contains(SECRET),
        "Core events cannot carry the sealed value"
    );

    let prompts = model.prompts();
    assert!(prompts.len() >= 12, "later turn was generated: {prompts:?}");
    assert!(
        prompts.iter().all(|prompt| !prompt.contains(SECRET)),
        "the stored sealed value never reaches a Session prompt: {prompts:#?}"
    );
    assert!(
        prompts[8..]
            .iter()
            .all(|prompt| !prompt.contains(SECRET) && !prompt.contains(ATTEMPT)),
        "later model requests must not receive either secret: {prompts:#?}"
    );

    let messages = Reader::open(sample.vault_path())
        .expect("the reader opens")
        .run(
            &centraid_domain::apps::chat::MESSAGES,
            &Args::new().text("thread_id", &sent.thread_id),
        )
        .expect("saved transcript reads")
        .rows;
    assert!(!messages.is_empty(), "the turn was persisted");
    assert!(
        messages
            .iter()
            .all(|message| !message.text.contains(SECRET) && !message.text.contains(ATTEMPT)),
        "saved chat messages must not contain either secret: {messages:#?}"
    );

    let logs = String::from_utf8_lossy(&kept.0.lock().unwrap()).into_owned();
    assert!(
        logs.lines().count() > 0,
        "the trace capture observed Core logs"
    );
    assert!(
        !logs.contains(SECRET) && !logs.contains(ATTEMPT),
        "the trace log contains a secret: {logs}"
    );
}
