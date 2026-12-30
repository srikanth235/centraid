//! Turn persistence and cold thread resume with `turn_context` checkpointing.
//!
//! Each completed turn is committed atomically through `thread.save_turn`, carrying a compact
//! [`TurnContextCheckpoint`] serialized as base64 JSON in `thread.turn_context`. Reopening a
//! thread reconstructs [`SessionState`] from `turn_context` (with pending proposals and drafts
//! always cleared).

use std::io::Cursor;

use base64::Engine as _;
use centraid_api_proto::core_v1 as wire;
use centraid_assist::result::{CARD_CAP, Card, Chip, ChipKind};
use centraid_assist::state::{RecentTurn, SessionState, TurnContextCheckpoint};
use centraid_vault::commands::CommandStatus;

use super::attach::{ImageData, ResolvedAttachments};
use crate::handle::HandleState as Handle;

/// Long edge of a stored camera-roll thumbnail in pixels.
pub const THUMBNAIL_EDGE: u32 = 256;

/// Saved attachment reference persisted with a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRef {
    pub form: &'static str,
    pub label: String,
    pub entity_id: Option<String>,
    pub thumbnail: Option<String>,
}

/// Assistant side of a turn as persisted in `thread.save_turn`.
#[derive(Debug, Clone, Default)]
pub struct Said {
    /// `"answered"`, `"proposed"`, `"stopped"`, or `"refused"`.
    pub outcome: &'static str,
    pub text: String,
    pub refusal: Option<&'static str>,
    pub notice: Option<&'static str>,
    pub cards: Vec<Card>,
    /// The apps the answer read, in the order it read them.
    pub apps: Vec<String>,
}

/// Thread identity returned after a turn is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub thread_id: String,
    pub assistant_ordinal: i64,
    pub created_at: i64,
    pub title: String,
}

/// Parameters for [`save`].
pub struct Turned<'a> {
    pub key: &'a str,
    pub thread: Option<&'a str>,
    /// The turn asks the last question again: it is saved as a new version of it.
    pub revise_last: bool,
    pub append_to: Option<i64>,
    pub scope: Option<&'a str>,
    pub question: &'a str,
    pub attachments: &'a [AttachmentRef],
    pub said: &'a Said,
    pub checkpoint: Option<&'a TurnContextCheckpoint>,
}

/// Reopened thread state.
pub struct Reopened {
    pub state: SessionState,
    pub scope: Option<String>,
    pub title: String,
    pub last_assistant_ordinal: Option<i64>,
    pub last_card_count: usize,
}

pub(crate) fn wire_reason(
    reason: centraid_vault::lookups::MessageRefusal,
) -> wire::AssistRefusalReason {
    use centraid_vault::lookups::MessageRefusal as Stored;
    use wire::AssistRefusalReason as R;
    match reason {
        Stored::NoToolFits => R::NoToolFits,
        Stored::QueryFailed => R::QueryFailed,
        Stored::Unparsable => R::Unparsable,
        Stored::ModelAbsent => R::ModelAbsent,
        Stored::ModelFailed => R::ModelFailed,
        Stored::VisionAbsent => R::VisionAbsent,
        Stored::AttachmentUnsupported => R::AttachmentUnsupported,
        Stored::AttachmentUnreadable => R::AttachmentUnreadable,
        Stored::AttachmentTooLarge => R::AttachmentTooLarge,
    }
}

#[must_use]
pub fn refusal_word(reason: wire::AssistRefusalReason) -> Option<&'static str> {
    use centraid_vault::lookups::MessageRefusal;
    MessageRefusal::ALL
        .into_iter()
        .find(|&stored| wire_reason(stored) == reason)
        .map(MessageRefusal::as_str)
}

/// Encodes a [`TurnContextCheckpoint`] as base64 JSON for `thread.save_turn`.
#[must_use]
pub fn encode_checkpoint(checkpoint: &TurnContextCheckpoint) -> Option<String> {
    let bytes = serde_json::to_vec(checkpoint).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Decodes a [`TurnContextCheckpoint`] from `thread.turn_context` blob bytes.
#[must_use]
pub fn decode_checkpoint(bytes: &[u8]) -> Option<TurnContextCheckpoint> {
    serde_json::from_slice(bytes).ok()
}

/// Builds a `[Show more]` chip for a reopened session state whose active working set has more rows.
#[must_use]
pub fn reopened_show_more_chip(state: &SessionState, shown_cards: usize) -> Option<Chip> {
    if shown_cards == 0 {
        return None;
    }
    let set = centraid_assist::turn::active_page_set(state)?;
    let remaining = usize::try_from(set.total_count)
        .unwrap_or(usize::MAX)
        .saturating_sub(shown_cards);
    if remaining == 0 {
        return None;
    }
    let next = remaining.min(CARD_CAP);
    let label = if next == 1 {
        "Show 1 more result".to_owned()
    } else {
        format!("Show {next} more results")
    };
    Some(Chip {
        id: centraid_assist::turn::page_chip_id(set),
        label,
        kind: ChipKind::ShowMore,
        payload: set.handle.clone(),
    })
}

/// Builds `(chip_id, label)` from stored `thread.turn_context` bytes for the UI before live session start.
#[must_use]
pub fn stored_show_more_chip(
    turn_context: Option<&[u8]>,
    shown_cards: usize,
) -> Option<(String, String)> {
    let bytes = turn_context?;
    let checkpoint = decode_checkpoint(bytes)?;
    let state = SessionState::from_checkpoint(checkpoint);
    let chip = reopened_show_more_chip(&state, shown_cards)?;
    Some((chip.id, chip.label))
}

/// Encodes a small JPEG thumbnail `data:` URI from decoded RGB pixels.
#[must_use]
pub fn thumbnail_uri(image: &ImageData) -> Option<String> {
    let buffer = image::RgbImage::from_raw(image.width, image.height, image.rgb.clone())?;
    let picture = image::DynamicImage::ImageRgb8(buffer);
    let scaled = if picture.width().max(picture.height()) > THUMBNAIL_EDGE {
        picture.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE)
    } else {
        picture
    };
    let mut jpeg = Vec::new();
    scaled
        .to_rgb8()
        .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    ))
}

/// Converts wire attachments into storable [`AttachmentRef`]s.
#[must_use]
pub fn refs_of(
    attachments: &[wire::AssistAttachment],
    resolved: Option<&ResolvedAttachments>,
) -> Vec<AttachmentRef> {
    attachments
        .iter()
        .filter_map(|attachment| {
            let label = attachment.label.clone();
            match attachment.kind.as_ref()? {
                wire::assist_attachment::Kind::VaultPhoto(photo) => Some(AttachmentRef {
                    form: "photo",
                    label,
                    entity_id: Some(photo.asset_id.clone()),
                    thumbnail: None,
                }),
                wire::assist_attachment::Kind::VaultDoc(doc) => Some(AttachmentRef {
                    form: "document",
                    label,
                    entity_id: Some(doc.doc_id.clone()),
                    thumbnail: None,
                }),
                wire::assist_attachment::Kind::ImageBytes(_) => Some(AttachmentRef {
                    form: "image",
                    label,
                    entity_id: None,
                    thumbnail: resolved
                        .and_then(|held| held.image.as_ref())
                        .and_then(thumbnail_uri),
                }),
            }
        })
        .collect()
}

fn attachment_json(attachment: &AttachmentRef) -> serde_json::Value {
    let mut out = serde_json::json!({ "form": attachment.form });
    if attachment.form == "image" {
        out["label"] = serde_json::json!(attachment.label);
    }
    if let Some(id) = &attachment.entity_id {
        out["entity_id"] = serde_json::json!(id);
    }
    if let Some(uri) = &attachment.thumbnail {
        out["thumbnail_data_uri"] = serde_json::json!(uri);
    }
    out
}

fn stored_code(qualifier: &str) -> Option<String> {
    let closed = !qualifier.is_empty()
        && qualifier.len() <= 24
        && qualifier.starts_with(|c: char| c.is_ascii_lowercase())
        && qualifier
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '_');
    closed.then(|| qualifier.to_owned())
}

fn card_json(card: &Card) -> serde_json::Value {
    let mut out = serde_json::json!({ "entity_id": card.id });
    if let Some(code) = stored_code(&card.qualifier) {
        out["qualifier"] = serde_json::json!(code);
    }
    out
}

fn is_entity_backed_card(card: &Card) -> bool {
    !matches!(card.entity.as_str(), "daily_figure" | "budget" | "rule")
}

fn command_input(turned: &Turned<'_>, thread: Option<&str>) -> serde_json::Value {
    let mut answer = serde_json::json!({
        "outcome": turned.said.outcome,
        "text": turned.said.text,
        "cards": turned.said.cards.iter().filter(|c| is_entity_backed_card(c)).map(card_json).collect::<Vec<_>>(),
        "apps": turned.said.apps,
    });
    if let Some(word) = turned.said.refusal {
        answer["refusal"] = serde_json::json!(word);
    }
    if let Some(word) = turned.said.notice {
        answer["notice"] = serde_json::json!(word);
    }
    let mut question = serde_json::json!({ "text": turned.question });
    if !turned.attachments.is_empty() {
        question["attachments"] = turned.attachments.iter().map(attachment_json).collect();
    }
    let mut input = serde_json::json!({ "turn": { "question": question, "answer": answer } });
    if let Some(thread) = thread {
        input["thread_id"] = serde_json::json!(thread);
        if let Some(ordinal) = turned.append_to {
            input["append_to"] = ordinal.into();
        }
        if turned.revise_last {
            input["revise_last"] = true.into();
        }
    } else if let Some(scope) = turned.scope
        && scope != "locker"
    {
        input["scope_app"] = serde_json::json!(scope);
    }
    if let Some(checkpoint) = turned.checkpoint
        && let Some(encoded) = encode_checkpoint(checkpoint)
    {
        input["turn_context"] = serde_json::json!(encoded);
    }
    input
}

fn run_save(
    handle: &Handle,
    turned: &Turned<'_>,
    thread: Option<&str>,
    key: &str,
) -> Option<Saved> {
    let input = serde_json::to_vec(&command_input(turned, thread)).ok()?;
    let command = crate::api::Invocation {
        name: "thread.save_turn".to_owned(),
        input,
        invoke_key: key.to_owned(),
        quiet: false,
        actor: None,
    };
    handle.refuse_if_read_only().ok()?;
    let changes = crate::events::ChangeFeed::new(handle.events());
    let outcome = handle
        .with_vault(|vault| {
            crate::api::invoke(
                vault,
                handle.registry(),
                &handle.owner(),
                &command,
                &changes,
            )
        })
        .map_err(|error| tracing::warn!("a chat turn could not be saved: {error}"))
        .ok()?;
    if outcome.status != CommandStatus::Executed {
        tracing::warn!(
            "a chat turn was not saved: {}",
            outcome.detail.or(outcome.reason).unwrap_or_default()
        );
        return None;
    }
    let output = outcome.output;
    Some(Saved {
        thread_id: output.get("thread_id")?.as_str()?.to_owned(),
        assistant_ordinal: output.get("assistant_ordinal")?.as_i64()?,
        created_at: output
            .get("created_at")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or_default(),
        title: output
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

/// Saves one completed turn and its `turn_context` checkpoint into the vault.
#[must_use]
pub fn save(handle: &Handle, turned: &Turned<'_>) -> Option<Saved> {
    if let Some(saved) = run_save(handle, turned, turned.thread, turned.key) {
        return Some(saved);
    }
    if turned.append_to.is_some() {
        return None;
    }
    turned.thread.and_then(|thread| {
        if handle
            .with_vault(|vault| Ok(vault.resume_thread(thread)?.is_some()))
            .unwrap_or(true)
        {
            return None;
        }
        run_save(handle, turned, None, &format!("{}:fresh", turned.key))
    })
}

/// How a parked proposal ended: its outcome, the line told, and for an applied one the verb of each
/// write with the item it touched.
pub struct Settling<'a> {
    pub outcome: &'a str,
    pub text: &'a str,
    pub steps: &'a [(String, Option<String>)],
}

/// Records how a parked proposal ended in the stored thread.
pub fn settle(
    handle: &Handle,
    thread: &str,
    key: &str,
    settling: &Settling<'_>,
    checkpoint: &TurnContextCheckpoint,
    ordinal: i64,
) -> bool {
    if !handle
        .with_vault(|vault| Ok(vault.chat_proposal_waiting(thread)?))
        .unwrap_or(false)
    {
        return false;
    }
    let steps: Vec<_> = settling
        .steps
        .iter()
        .map(|(verb, entity)| {
            let mut step = serde_json::json!({ "verb": verb });
            if let Some(entity) = entity {
                step["entity_id"] = entity.clone().into();
            }
            step
        })
        .collect();
    let mut input = serde_json::json!({ "thread_id": thread, "outcome": settling.outcome, "text": settling.text, "turn_context":encode_checkpoint(checkpoint), "assistant_ordinal":ordinal });
    if !steps.is_empty() {
        input["steps"] = steps.into();
    }
    let Ok(input) = serde_json::to_vec(&input) else {
        return false;
    };
    let command = crate::api::Invocation {
        name: "thread.settle_proposal".to_owned(),
        input,
        invoke_key: key.to_owned(),
        quiet: false,
        actor: None,
    };
    if handle.refuse_if_read_only().is_err() {
        return false;
    }
    let changes = crate::events::ChangeFeed::new(handle.events());
    handle
        .with_vault(|vault| {
            crate::api::invoke(
                vault,
                handle.registry(),
                &handle.owner(),
                &command,
                &changes,
            )
        })
        .ok()
        .is_some_and(|ran| ran.status == CommandStatus::Executed)
}

/// Rebuilds [`SessionState`] from a stored thread's `turn_context` checkpoint (or recent history).
///
/// # Errors
/// Returns [`crate::error::CoreError`] when the vault cannot be read.
pub fn reopen(handle: &Handle, thread_id: &str) -> crate::error::Result<Option<Reopened>> {
    handle.with_vault(|vault| {
        let Some(stored) = vault.resume_thread(thread_id)? else {
            return Ok(None);
        };
        let last_assistant_ordinal = stored.last_answered_ordinal;
        let last_card_count = stored.last_answered_cards;
        let scope = stored
            .thread
            .scope_app
            .filter(|app| !app.is_empty() && app != "locker");
        let mut state = if let Some(raw) = stored.turn_context.as_deref()
            && let Some(checkpoint) = decode_checkpoint(raw)
        {
            SessionState::from_checkpoint(checkpoint)
        } else {
            let history = vault.recent_chat_exchanges(thread_id, false)?;
            let recent_turns = history
                .into_iter()
                .map(|(user, assistant)| RecentTurn { user, assistant })
                .collect();
            SessionState {
                scope_app: scope.clone(),
                recent_turns,
                ..SessionState::default()
            }
        };
        if state.last_reply.is_none() {
            state.last_reply = stored.last_reply;
        }
        Ok(Some(Reopened {
            state,
            scope,
            title: stored.thread.title,
            last_assistant_ordinal,
            last_card_count,
        }))
    })
}

#[cfg(test)]
mod tests {
    use centraid_assist::state::{EntityHandle, WorkingSet};

    use super::*;

    #[test]
    fn turn_context_checkpoint_saves_and_rehydrates_on_cold_thread_resume() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        let mut live = SessionState {
            scope_app: Some("reminders".to_owned()),
            date_focus: Some("2026-10-08".to_owned()),
            salience_ring: vec![EntityHandle {
                handle: "@e1".to_owned(),
                kind: "task".to_owned(),
                entity_id: "01900000-0000-7000-8000-000000000001".to_owned(),
                title: "Pay rent".to_owned(),
                exact: true,
                last_committed: true,
                deleted: false,
            }],
            working_sets: vec![WorkingSet {
                handle: "@s1".to_owned(),
                kind: "task".to_owned(),
                predicate: "status = 'open'".to_owned(),
                sort: "due_at ASC".to_owned(),
                total_count: 1,
                cursor: None,
                entity_ids: vec![[1u8; 16]],
            }],
            last_reply: Some("Pay rent is due today.".to_owned()),
            recent_turns: vec![RecentTurn {
                user: "What is due?".to_owned(),
                assistant: "Pay rent is due today.".to_owned(),
            }],
            ..SessionState::default()
        };
        let checkpoint = live.to_checkpoint();
        let said = Said {
            outcome: "answered",
            text: "Pay rent is due today.".to_owned(),
            ..Said::default()
        };
        let saved = save(
            &handle,
            &Turned {
                key: "test-checkpoint-save-1",
                thread: None,
                revise_last: false,
                append_to: None,
                scope: Some("reminders"),
                question: "What is due?",
                attachments: &[],
                said: &said,
                checkpoint: Some(&checkpoint),
            },
        )
        .expect("turn saves");

        // Cold reopen into a fresh session state.
        live.pending_proposal = Some(centraid_assist::state::Proposal {
            id: "p1".to_owned(),
            op: String::new(),
            calls: Vec::new(),
            ready: true,
            destructive: false,
            fields: Vec::new(),
            missing_slots: Vec::new(),
            editor_route: None,
            summary_lines: Vec::new(),
            pre_images: std::collections::BTreeMap::new(),
        });
        let reopened = reopen(&handle, &saved.thread_id)
            .expect("reopen succeeds")
            .expect("thread exists");
        assert_eq!(reopened.scope.as_deref(), Some("reminders"));
        assert_eq!(reopened.state.date_focus.as_deref(), Some("2026-10-08"));
        assert_eq!(reopened.state.salience_ring.len(), 1);
        assert_eq!(reopened.state.salience_ring[0].title, "Pay rent");
        assert_eq!(reopened.state.working_sets.len(), 1);
        assert_eq!(reopened.state.working_sets[0].handle, "@s1");
        assert!(
            reopened.state.pending_proposal.is_none(),
            "pending proposals are memory-only and never restored on reopen"
        );
    }

    #[test]
    fn non_entity_cards_do_not_persist_as_deleted_tombstones_on_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");

        let said = Said {
            outcome: "answered",
            text: "Found 1 daily figure: Sleep (7 hr 15 min, today).".to_owned(),
            cards: vec![Card::new(
                "health",
                "daily_figure",
                "2026-12-20:sleep_min",
                "Sleep",
            )],
            apps: vec!["health".to_owned()],
            ..Said::default()
        };
        let saved = save(
            &handle,
            &Turned {
                key: "test-non-entity-cards-1",
                thread: None,
                revise_last: false,
                append_to: None,
                scope: Some("health"),
                question: "How much did I sleep?",
                attachments: &[],
                said: &said,
                checkpoint: None,
            },
        )
        .expect("turn saves");

        let stored = handle
            .with_vault(|vault| Ok(vault.chat_thread(&saved.thread_id)?))
            .unwrap()
            .expect("thread exists");
        assert!(
            stored.messages[1].cards.is_empty(),
            "{:?}",
            stored.messages[1].cards
        );
    }
}
