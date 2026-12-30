//! SAVED MESSAGES AS THE CONVERSATION DRAWS THEM: a reopened chat's exchanges, an earlier version
//! of a question asked again, and the version a live turn is stepped back to. A group of versions
//! is one exchange at the position of its first question; the switcher on its question steps
//! between them, and which one shows is the room's view state, never stored.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{chat as reads, locker as locker_reads};
use centraid_domain::read::Args;
use zeroize::Zeroizing;

use super::blocks;
use super::chat::{app_of_kind, app_words, chat_item};
use super::chat_live::step_words_of;
use super::door::Refused;
use super::screen::Build;
use super::selector::{Handler, Sel};
use crate::strings::{Locale, chat as words, fill};

const EN: Locale = Locale::En;

/// A page of a read that pages by `(ordinal, position)`, oldest first.
pub(super) fn message_children<R: 'static>(
    b: &mut Build<'_>,
    read: &centraid_domain::read::Read<R>,
    args: &Args,
) -> Result<Vec<R>, Refused> {
    let mut rows = Vec::new();
    let mut next = args.clone();
    loop {
        let page = b.run(read, &next)?;
        rows.extend(page.rows);
        let Some(cursor) = page.next else { break };
        next = args.clone().after(cursor);
    }
    rows.reverse();
    Ok(rows)
}

/// What hangs off saved messages: the items an answer named, what a question attached, and the
/// apps an answer read.
#[derive(Default)]
pub(super) struct Parts {
    pub cards: BTreeMap<i64, Vec<reads::MessageCardRow>>,
    pub attachments: BTreeMap<i64, Vec<reads::MessageAttachmentRow>>,
    pub apps: BTreeMap<i64, Vec<String>>,
    pub steps: BTreeMap<i64, Vec<reads::MessageStep>>,
}

impl Parts {
    /// The parts of messages `first` up to `before`, all or none (so Retry is safe).
    pub(super) fn load(
        &mut self,
        b: &mut Build<'_>,
        id: &str,
        first: i64,
        before: i64,
    ) -> Result<(), Refused> {
        let range = Args::new()
            .text("thread_id", id)
            .int("first", first)
            .int("before", before);
        b.read(&reads::MESSAGE_CARDS.decl);
        b.read(&reads::MESSAGE_ATTACHMENTS.decl);
        b.read(&reads::MESSAGE_APPS.decl);
        b.read(&reads::MESSAGE_STEPS.decl);
        let cards = message_children(b, &reads::MESSAGE_CARDS, &range)?;
        let attachments = message_children(b, &reads::MESSAGE_ATTACHMENTS, &range)?;
        let apps = b.run(&reads::MESSAGE_APPS, &range)?.rows;
        let steps = b.run(&reads::MESSAGE_STEPS, &range)?.rows;
        for row in cards {
            self.cards.entry(row.ordinal).or_default().push(row);
        }
        for row in attachments {
            self.attachments.entry(row.ordinal).or_default().push(row);
        }
        for row in apps {
            self.apps.entry(row.ordinal).or_default().push(row.app);
        }
        for row in steps {
            self.steps.entry(row.ordinal).or_default().push(row);
        }
        Ok(())
    }
}

/// One saved exchange: its question and its answer, with their parts.
#[derive(Default)]
pub(super) struct Exchange {
    pub rows: Vec<reads::MessageRow>,
    pub parts: Parts,
}

/// The exchange whose question is `question`.
pub(super) fn load_exchange(
    b: &mut Build<'_>,
    thread: &str,
    question: i64,
) -> Result<Exchange, Refused> {
    b.read(&reads::EXCHANGE.decl);
    let rows = b
        .run(
            &reads::EXCHANGE,
            &Args::new()
                .text("thread_id", thread)
                .int("first", question)
                .int("before", question + 2),
        )?
        .rows;
    let mut parts = Parts::default();
    parts.load(b, thread, question, question + 2)?;
    Ok(Exchange { rows, parts })
}

/// The ordinal of version `index` (1 is the first) of the group headed by `head`.
pub(super) fn version_ordinal(
    b: &mut Build<'_>,
    thread: &str,
    head: i64,
    index: usize,
) -> Result<Option<i64>, Refused> {
    b.read(&reads::VERSIONS.decl);
    let ordinals = b
        .run(
            &reads::VERSIONS,
            &Args::new().text("thread_id", thread).int("head", head),
        )?
        .rows;
    Ok(index.checked_sub(1).and_then(|i| ordinals.get(i).copied()))
}

/// "2 / 3" and the two steps; an end of the group has no step that way.
pub(super) fn control(
    sel: &mut Sel,
    head: i64,
    index: usize,
    count: usize,
) -> wire::RoomChatVersions {
    let step =
        |sel: &mut Sel, which: &str, icon: &str, label: String, target: usize| wire::RoomAction {
            selector_id: sel.on(
                format!("version/{head}/{which}"),
                Handler::Tag(format!("chat:step:{head}:{target}:{count}")),
            ),
            label,
            icon: icon.to_owned(),
            enabled: true,
            ..wire::RoomAction::default()
        };
    wire::RoomChatVersions {
        label: fill(
            &words::versions_position(EN),
            &[("n", &index.to_string()), ("count", &count.to_string())],
        ),
        earlier: (index > 1).then(|| {
            step(
                sel,
                "earlier",
                "ChevronLeft",
                words::version_earlier(EN),
                index - 1,
            )
        }),
        later: (index < count).then(|| {
            step(
                sel,
                "later",
                "ChevronRight",
                words::version_later(EN),
                index + 1,
            )
        }),
    }
}

/// The work line of an answer that read these apps: no steps are saved, so no chevron.
pub(super) fn finished_work(apps: &[String], steps: &[String]) -> Option<wire::RoomChatWork> {
    let names: Vec<String> = apps.iter().map(|app| app_words(app)).collect();
    let label = match names.as_slice() {
        [] => return None,
        [one] => fill(&words::looked_in_one(EN), &[("app", one)]),
        [first, second] => fill(
            &words::looked_in_two(EN),
            &[("first", first), ("second", second)],
        ),
        many => fill(
            &words::looked_in_many(EN),
            &[("count", &many.len().to_string())],
        ),
    };
    Some(wire::RoomChatWork {
        label,
        running: false,
        steps: steps.to_vec(),
    })
}

/// What a confirmed change did, as the receipts it left: the same lines the live card showed,
/// without Undo, each item under the name it has now.
fn settled_card(steps: &[reads::MessageStep]) -> wire::RoomChatChange {
    let mut card = wire::RoomChatChange {
        state: wire::RoomChatChangeState::Done as i32,
        ..wire::RoomChatChange::default()
    };
    for step in steps {
        let (verb, undone) = match step.verb.strip_suffix("_undone") {
            Some(verb) => (verb, true),
            None => (step.verb.as_str(), false),
        };
        let kind = step.entity_kind.as_deref().unwrap_or_default();
        let (app_key, app_label) = app_of_kind(kind);
        let gone = step.entity_kind.is_none() || (step.entity_deleted_at.is_some() && !undone);
        let words_of = step_words_of(verb, kind, "");
        card.steps.push(wire::RoomChatChangeStep {
            title: if gone {
                words::deleted_card(EN)
            } else {
                step.entity_title
                    .as_deref()
                    .filter(|title| !title.is_empty())
                    .map_or_else(|| app_label.clone(), super::chat_live::capitalised)
            },
            meta: app_label.clone(),
            app_key: app_key.to_owned(),
            app_label,
            receipt: if undone {
                words::change_undone(EN)
            } else {
                words_of
                    .as_ref()
                    .map_or_else(|| words::change_done(EN), |one| one.result.clone())
            },
            ..wire::RoomChatChangeStep::default()
        });
    }
    let all_undone = !steps.is_empty() && steps.iter().all(|s| s.verb.ends_with("_undone"));
    if all_undone {
        card.state = wire::RoomChatChangeState::Undone as i32;
    }
    card.heading = if all_undone {
        words::change_undone(EN)
    } else if let [only] = card.steps.as_slice() {
        only.receipt.clone()
    } else {
        fill(
            &words::change_done_many(EN),
            &[("count", &card.steps.len().to_string())],
        )
    };
    card
}

/// A saved secret a card can reveal behind the owner check, held by the room that draws it.
pub(super) struct Reveal<'a> {
    pub shown: &'a BTreeMap<String, Zeroizing<String>>,
    pub targets: &'a mut BTreeMap<String, (String, String, bool)>,
}

pub(super) fn card_key(ordinal: i64, position: f64, field_id: &str) -> String {
    format!("{ordinal}:{}:{field_id}", position.to_bits())
}

/// One saved message as the conversation draws it. Its text is kept in `texts` for Copy.
pub(super) fn message(
    b: &mut Build<'_>,
    mut reveal: Option<&mut Reveal<'_>>,
    texts: &mut BTreeMap<i64, String>,
    msg: &reads::MessageRow,
    parts: &Parts,
) -> wire::RoomChatMessage {
    let mut chips = Vec::new();
    let ended = match msg.outcome.as_str() {
        "stopped" => Some(wire::RoomChatEnded {
            label: words::outcome_stopped(EN),
            failed: false,
            retry: None,
        }),
        "refused" => Some(wire::RoomChatEnded {
            label: words::did_not_finish(EN),
            failed: true,
            retry: None,
        }),
        _ => None,
    };
    match msg.outcome.as_str() {
        "proposed" => {
            let label = msg.text.trim();
            let chip_text = if label.is_empty() {
                words::outcome_proposed(EN)
            } else {
                format!("{}: {label}", words::outcome_proposed(EN))
            };
            chips.push(blocks::chip(&chip_text, wire::RoomTone::Seam));
        }
        "applied" if !parts.steps.contains_key(&msg.ordinal) => chips.push(blocks::chip(
            &words::outcome_applied(EN),
            wire::RoomTone::Neutral,
        )),
        "stale" | "failed" => chips.push(blocks::chip(
            &words::change_not_done(EN),
            wire::RoomTone::Warning,
        )),
        "dismissed" => chips.push(blocks::chip(
            &words::outcome_dismissed(EN),
            wire::RoomTone::Neutral,
        )),
        _ => {}
    }
    if msg.notice.as_deref() == Some(centraid_vault::lookups::MessageNotice::DocTruncated.as_str())
    {
        chips.push(blocks::chip(
            &words::notice_truncated(EN),
            wire::RoomTone::Seam,
        ));
    }
    let mut items = Vec::new();

    for (idx, att) in parts
        .attachments
        .get(&msg.ordinal)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let att_id = format!("msg/{}/att/{idx}", msg.ordinal);
        if att.form == "image" {
            items.push(wire::RoomChatItem {
                title: att.label.clone().unwrap_or_default(),
                meta: att.form.clone(),
                ..wire::RoomChatItem::default()
            });
        } else if att.entity_id.is_some() && att.entity_deleted_at.is_none() {
            let kind = att.entity_kind.as_deref().unwrap_or(&att.form);
            let eid = att.entity_id.as_deref().unwrap_or_default();
            let title = att
                .entity_title
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&att.form);
            items.push(chat_item(b, &att_id, title, "", kind, eid));
        } else {
            let tombstone = if att.form == "photo" {
                words::deleted_photo(EN)
            } else {
                words::deleted_item(EN)
            };
            items.push(wire::RoomChatItem {
                title: tombstone,
                gone: true,
                ..wire::RoomChatItem::default()
            });
        }
    }

    for (idx, card) in parts
        .cards
        .get(&msg.ordinal)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let card_id = format!("msg/{}/card/{idx}", msg.ordinal);
        if card.entity_id.is_none() || card.entity_deleted_at.is_some() {
            items.push(wire::RoomChatItem {
                title: words::deleted_card(EN),
                gone: true,
                ..wire::RoomChatItem::default()
            });
            continue;
        }
        let title = card
            .entity_title
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled");
        let kind = card.entity_kind.as_deref().unwrap_or_default();
        let eid = card.entity_id.as_deref().unwrap_or_default();
        let qualifier = match card.qualifier.as_deref() {
            Some(q) if kind == "locker_item" && q.starts_with("reveal_") => String::new(),
            Some(q) if q != kind => q.to_owned(),
            _ => String::new(),
        };
        let mut item = chat_item(b, &card_id, title, &qualifier, kind, eid);
        if kind == "locker_item"
            && let Some(reveal) = reveal.as_deref_mut()
            && let Some(column) = card
                .qualifier
                .as_deref()
                .and_then(|qualifier| qualifier.strip_prefix("reveal_"))
        {
            let fields = b
                .run(
                    &locker_reads::FIELDS_OF_ITEM,
                    &Args::new().text("item_id", eid),
                )
                .map(|answer| answer.rows)
                .unwrap_or_default();
            if let Some(field) = fields.iter().find(|field| {
                field.field_key.as_deref() == Some(column)
                    && matches!(field.kind.as_str(), "sealed" | "otp")
            }) {
                let key = card_key(msg.ordinal, card.position, &field.id);
                let reveal_tag = format!("chat:reveal:{key}");
                let mut fact = if let Some(value) = reveal.shown.get(&key) {
                    let mut fact =
                        blocks::fact(&field.label, value.as_str(), wire::RoomFactKind::Secret);
                    fact.sealed = false;
                    fact
                } else {
                    blocks::sealed_fact(
                        &mut b.sel,
                        &field.label,
                        &format!("chat/card/{key}"),
                        Handler::Tag(reveal_tag.clone()),
                    )
                };
                if reveal.shown.contains_key(&key) {
                    fact.copy_selector_id = b.sel.on(
                        format!("chat/card/{key}/copy"),
                        Handler::Tag(format!("chat:secret-copy:{key}")),
                    );
                    fact.reveal_selector_id = b.sel.on(
                        format!("chat/card/{key}/hide"),
                        Handler::Tag(format!("chat:hide:{key}")),
                    );
                }
                reveal.targets.insert(
                    key.clone(),
                    (eid.to_owned(), field.id.clone(), field.kind == "otp"),
                );
                item.secret = Some(fact);
                set_secret_labels(&mut item);
            }
        }
        items.push(item);
    }

    let change = (msg.outcome == "applied")
        .then(|| parts.steps.get(&msg.ordinal))
        .flatten()
        .map(|steps| settled_card(steps));
    let text = if msg.outcome == "proposed" || change.is_some() {
        String::new()
    } else {
        msg.text.clone()
    };
    texts.insert(msg.ordinal, msg.text.clone());
    wire::RoomChatMessage {
        key: format!("msg/{}", msg.ordinal),
        mine: msg.role == "user",
        text,
        chips,
        items,
        ended,
        change,
        work: if msg.role == "user" {
            None
        } else {
            finished_work(parts.apps.get(&msg.ordinal).map_or(&[], Vec::as_slice), &[])
        },
        ..wire::RoomChatMessage::default()
    }
}

fn set_secret_labels(item: &mut wire::RoomChatItem) {
    item.reveal_label = words::reveal_secret(EN);
    item.hide_label = words::conceal_secret(EN);
    item.copy_label = words::copy_code(EN);
}
