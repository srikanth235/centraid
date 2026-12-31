//! A CHANGE CHAT ASKS ABOUT: the card that waits for a tap, the small sheet that changes one of its
//! details, and the one Undo that takes all of it back.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_core::assist::reply::{Item, change};
use centraid_domain::apps::chat as reads;
use centraid_domain::read::ReadContext;
use serde_json::{Value as Json, json};

use super::blocks;
use super::chat_reply::{Said, context};
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, chat as words, fill, shared};

const EN: Locale = Locale::En;
pub(super) const DETAIL: &str = "chat/detail/";
const DETAIL_MAX_CHARS: usize = 500;
const DETAIL_HOUR: &str = "09:00";

#[derive(Clone, Debug, PartialEq)]
enum State {
    Waiting,
    Done {
        said: Said,
        undo: Vec<wire::AssistUndo>,
    },
    Undone,
    Ended(String),
}

pub(super) struct Change {
    pub pending: wire::AssistPending,
    state: State,
    left_out: BTreeSet<u32>,
    rows: Option<(String, Vec<change::Row>, ReadContext)>,
}

fn icon(field: &wire::AssistProposalField, owner: &str) -> &'static str {
    let name = field.name.split_once(':').map_or("", |(_, name)| name);
    match name {
        "parent_id" => match owner {
            "task" => "List",
            "event" => "CalendarBlank",
            "note" => "Notebook",
            "document" => "Folder",
            "category" => "Tag",
            _ => "",
        },
        "account_id" => "Coin",
        "category_id" => "Tag",
        "location" | "location_name" | "place_id" => "MapPin",
        _ if field.kind() == wire::AssistFieldKind::Moment => "CalendarBlank",
        _ => "",
    }
}

fn field(
    sel: &mut Sel,
    key: &str,
    turn: u64,
    at: usize,
    field: &wire::AssistProposalField,
    owner: &str,
) -> wire::RoomChatChangeField {
    use wire::AssistFieldKind as K;
    let id = format!("{key}/field/{at}");
    let mut drawn = wire::RoomChatChangeField {
        label: if field.display_value.is_empty() {
            field.label.clone()
        } else {
            field.display_value.clone()
        },
        a11y_label: field.label.clone(),
        icon: icon(field, owner).to_owned(),
        missing: field.missing,
        ..Default::default()
    };
    match field.kind() {
        K::Choice if !field.options.is_empty() => {
            let items = field
                .options
                .iter()
                .enumerate()
                .map(|(n, option)| {
                    let mut item = blocks::menu_item(
                        sel,
                        &format!("{id}/choice/{n}"),
                        &option.label,
                        Handler::Tag(format!("chat:field:{turn}:{at}:{n}")),
                    );
                    item.checked = option.chosen;
                    item
                })
                .collect();
            drawn.menu = Some(blocks::menu(
                &id,
                vec![blocks::menu_section("", items)],
                sel,
            ));
        }
        K::Moment | K::Words => {
            drawn.selector_id = sel.on(id, Handler::Tag(format!("chat:detail:{turn}:{at}")));
        }
        _ => {}
    }
    drawn
}

impl Change {
    pub(super) fn new(pending: wire::AssistPending) -> Self {
        Self {
            pending,
            state: State::Waiting,
            left_out: BTreeSet::new(),
            rows: None,
        }
    }

    pub(super) fn waiting(&self) -> bool {
        self.state == State::Waiting
    }

    pub(super) fn forget_reads(&mut self) {
        self.rows = None;
    }

    /// Another chat stands under it now: what waited no longer does, and nothing can be undone.
    pub(super) fn leave(&mut self) {
        match &mut self.state {
            State::Waiting => self.state = State::Ended(words::nothing_changed(EN)),
            State::Done { undo, .. } => undo.clear(),
            State::Undone | State::Ended(_) => {}
        }
    }

    pub(super) fn ended(&self) -> Option<Said> {
        Some(match &self.state {
            State::Waiting => return None,
            State::Done { said, .. } => said.clone(),
            State::Undone => Said::line(&words::change_undone(EN)),
            State::Ended(line) => Said::line(line),
        })
    }

    pub(super) fn can_undo(&self) -> bool {
        matches!(&self.state, State::Done { undo, .. } if undo.iter().any(|one| !one.action.is_empty()))
    }

    fn rows(&mut self, b: &mut Build<'_>) -> Vec<change::Row> {
        let today = b.door.today();
        if self.rows.as_ref().is_none_or(|(day, ..)| *day != today) {
            let steps = &self.pending.steps;
            let (rows, read) = b.noting(|b| {
                context(b.door).map_or_else(Vec::new, |cx| {
                    steps.iter().map(|step| change::row(b, &cx, step)).collect()
                })
            });
            self.rows = Some((today, rows, read));
        }
        let (_, rows, read) = self.rows.as_ref().expect("read above");
        b.again(read);
        rows.clone()
    }

    /// What the card asks, and the card.
    pub(super) fn draw(
        &mut self,
        b: &mut Build<'_>,
        key: &str,
        turn: u64,
    ) -> (String, wire::RoomChatChange) {
        let rows = self.rows(b);
        let pending = &self.pending;
        let steps: Vec<_> = pending.steps.iter().map(change::Step::of).collect();
        let total = steps.len() + pending.more as usize;
        let can_leave = pending.can_leave && total > 1;
        let kept = total - self.left_out.len().min(total);
        let sel = &mut b.sel;
        let question = pending
            .fields
            .iter()
            .find(|field| field.missing && !field.question.is_empty())
            .map(|field| field.question.clone());
        let asks = question.filter(|_| !pending.ready).unwrap_or_else(|| {
            context(b.door).map_or_else(String::new, |cx| {
                change::asks(&cx, &steps, total, can_leave && pending.ready)
            })
        });
        let drawn = rows
            .into_iter()
            .zip(&pending.steps)
            .enumerate()
            .map(|(at, (row, step))| {
                let out = u32::try_from(at).is_ok_and(|at| self.left_out.contains(&at));
                let mut said = vec![row.title.clone()];
                if !row.before.is_empty() || !row.after.is_empty() {
                    said.push(
                        [&row.before, &row.after]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" → "),
                    );
                }
                said.extend(row.details.iter().cloned());
                wire::RoomChatChangeRow {
                    a11y_label: said.join(", "),
                    mark: Some(mark(&step.kind, &step.id, &row.title)),
                    title: row.title,
                    before: row.before,
                    after: row.after,
                    details: row.details,
                    selector_id: if can_leave && pending.ready {
                        sel.on(
                            format!("{key}/row/{at}"),
                            Handler::Tag(format!("chat:leave:{turn}:{at}")),
                        )
                    } else {
                        String::new()
                    },
                    left_out: out,
                }
            })
            .collect();
        let fields = pending
            .fields
            .iter()
            .enumerate()
            .map(|(at, one)| {
                let owner = one
                    .name
                    .split_once(':')
                    .and_then(|(step, _)| step.parse::<usize>().ok())
                    .and_then(|i| pending.steps.get(i))
                    .map_or("", |step| step.kind.as_str());
                field(sel, key, turn, at, one, owner)
            })
            .collect();
        let card = wire::RoomChatChange {
            rows: drawn,
            remaining: match pending.more {
                0 => String::new(),
                1 => words::one_more_change(EN),
                more => fill(&words::more_changes(EN), &[("count", &more.to_string())]),
            },
            fields,
            confirm: Some(wire::RoomAction {
                selector_id: sel.on(
                    format!("{key}/confirm"),
                    Handler::Tag(format!("chat:confirm:{turn}")),
                ),
                label: change::button(&steps, kept),
                enabled: pending.ready && kept > 0,
                destructive: pending.destructive,
                ..Default::default()
            }),
            dismiss: Some(wire::RoomAction {
                selector_id: sel.on(
                    format!("{key}/dismiss"),
                    Handler::Tag(format!("chat:dismiss:{turn}")),
                ),
                label: words::not_now(EN),
                icon: "X".to_owned(),
                enabled: true,
                ..Default::default()
            }),
        };
        (asks, card)
    }

    pub(super) fn leave_out(&mut self, at: u32) {
        let known = usize::try_from(at).is_ok_and(|at| at < self.pending.steps.len());
        if !self.waiting() || !self.pending.can_leave || !known {
            return;
        }
        if !self.left_out.remove(&at) {
            self.left_out.insert(at);
        }
    }

    /// What `confirm` may be asked for now: the change, and what stays out of it.
    pub(super) fn asked(&self, confirm: bool) -> Option<(String, Vec<u32>)> {
        let all = self.pending.steps.len() + self.pending.more as usize;
        (self.waiting() && (!confirm || (self.pending.ready && self.left_out.len() < all))).then(
            || {
                (
                    self.pending.pending_id.clone(),
                    self.left_out.iter().copied().collect(),
                )
            },
        )
    }

    pub(super) fn settled(
        &mut self,
        door: &dyn Door,
        saved: Option<(&str, i64)>,
        settled: wire::AssistSettled,
    ) {
        use wire::AssistSettleOutcome as S;
        self.state = match settled.outcome() {
            S::Applied => State::Done {
                said: Said::Did {
                    line: settled.line,
                    items: saved.map_or_else(
                        || self.kept_items(),
                        |(thread, ordinal)| saved_items(door, thread, ordinal),
                    ),
                },
                undo: settled.undo,
            },
            S::Stale => State::Ended(settled.line),
            S::Dismissed | S::NothingWaiting => State::Ended(words::nothing_changed(EN)),
            S::Refused | S::LockerLocked | S::Unspecified => State::Ended(refused(&settled.line)),
        };
    }

    pub(super) fn dismiss(&mut self) {
        if self.waiting() {
            self.state = State::Ended(words::nothing_changed(EN));
        }
    }

    fn kept_items(&self) -> Vec<Item> {
        self.pending
            .steps
            .iter()
            .enumerate()
            .filter(|(at, step)| {
                !u32::try_from(*at).is_ok_and(|at| self.left_out.contains(&at))
                    && !goes(&step.verb)
                    && !step.id.is_empty()
            })
            .map(|(_, step)| item(&step.kind, &step.id))
            .collect()
    }

    /// Takes the whole change back.
    pub(super) fn undo(&mut self, door: &dyn Door, saved: Option<(&str, i64)>) -> Outcome {
        let State::Done { undo, .. } = &mut self.state else {
            return Outcome::default();
        };
        let taken = std::mem::take(undo);
        if !take_back(door, &taken) {
            return Outcome::refuse(&crate::strings::room::act_changed_since(EN));
        }
        self.state = State::Undone;
        if let Some((thread, ordinal)) = saved {
            let _ = door.command_result(
                "thread.settle_proposal",
                &json!({
                    "thread_id": thread,
                    "outcome": "applied",
                    "assistant_ordinal": ordinal,
                    "undone": (0..taken.len()).collect::<Vec<_>>(),
                }),
            );
        }
        Outcome::default()
    }
}

/// How a refusal reads: nothing was saved, and why.
pub(super) fn refused(why: &str) -> String {
    if why.is_empty() {
        words::nothing_changed(EN)
    } else {
        fill(&words::nothing_changed_why(EN), &[("why", why)])
    }
}

fn mark(kind: &str, id: &str, title: &str) -> wire::RoomMark {
    if kind == "task" {
        wire::RoomMark {
            kind: Some(wire::room_mark::Kind::Check(wire::RoomCheck {
                state: wire::RoomCheckState::Off as i32,
                hue_key: "app.reminders".to_owned(),
                ..Default::default()
            })),
        }
    } else {
        super::search_view::mark_of(kind, id, title)
    }
}

fn item(kind: &str, id: &str) -> Item {
    Item {
        kind: kind.to_owned(),
        id: id.to_owned(),
        qualifier: String::new(),
    }
}

fn goes(verb: &str) -> bool {
    matches!(verb, "trash" | "delete") || verb.ends_with("_undone")
}

/// The items a saved change left: not what it deleted, nor what was taken back.
pub(super) fn items_of(steps: &[reads::MessageStep]) -> Vec<Item> {
    steps
        .iter()
        .filter(|step| !goes(&step.verb))
        .filter_map(|step| {
            let id = step.entity_id.as_deref()?;
            Some(item(step.entity_kind.as_deref().unwrap_or_default(), id))
        })
        .collect()
}

fn saved_items(door: &dyn Door, thread: &str, ordinal: i64) -> Vec<Item> {
    door.reader()
        .ok()
        .and_then(|reader| {
            reader
                .run(
                    &reads::MESSAGE_STEPS,
                    &centraid_domain::read::Args::new()
                        .text("thread_id", thread)
                        .int("first", ordinal)
                        .int("before", ordinal + 1),
                )
                .ok()
        })
        .map(|found| items_of(&found.rows))
        .unwrap_or_default()
}

fn value_json(value: &wire::Value) -> Json {
    use wire::value::Kind as V;
    match &value.kind {
        Some(V::Text(s)) => Json::String(s.clone()),
        Some(V::Integer(n)) => Json::from(*n),
        Some(V::Real(r)) => serde_json::Number::from_f64(*r).map_or(Json::Null, Json::Number),
        _ => Json::Null,
    }
}

/// The scalar Assist value wire encodes each revision-receipt array as JSON text.
fn receipt_of(inverse: &wire::AssistUndo) -> Option<Vec<(String, Vec<Json>)>> {
    inverse
        .input
        .iter()
        .map(|(key, value)| {
            if !matches!(
                key.as_str(),
                "items"
                    | "trash_items"
                    | "statement_layouts"
                    | "checkpoints"
                    | "measurements"
                    | "budgets"
            ) {
                return None;
            }
            let rows = serde_json::from_str::<Vec<Json>>(value_json(value).as_str()?).ok()?;
            Some((key.clone(), rows))
        })
        .collect()
}

/// The inverses of a change's writes: its receipts as one, so all of it goes back or none does.
/// The newest comes first, as a figure written twice goes back the way it came.
fn take_back(door: &dyn Door, undo: &[wire::AssistUndo]) -> bool {
    let mut receipt = serde_json::Map::new();
    let mut others = Vec::new();
    for inverse in undo.iter().rev().filter(|one| !one.action.is_empty()) {
        if inverse.app == "shell" && inverse.action == "history.restore_many" {
            let Some(parts) = receipt_of(inverse) else {
                return false;
            };
            for (key, rows) in parts {
                if let Some(held) = receipt
                    .entry(key)
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                {
                    held.extend(rows);
                }
            }
        } else {
            others.push(inverse);
        }
    }
    if receipt.is_empty() && others.is_empty() {
        return false;
    }
    (receipt.is_empty() || door.undo_assist_receipt(&Json::Object(receipt)).is_ok())
        && others.into_iter().all(|inverse| act_back(door, inverse))
}

fn act_back(door: &dyn Door, inverse: &wire::AssistUndo) -> bool {
    let mut input: serde_json::Map<String, Json> = inverse
        .input
        .iter()
        .map(|(k, v)| (k.clone(), value_json(v)))
        .collect();
    let takes_ids = centraid_domain::catalogue::ACTIONS
        .iter()
        .find(|a| a.name() == inverse.action)
        .is_some_and(|a| a.input.iter().any(|f| f.name == "ids"));
    if takes_ids && let Some(id) = input.remove("id") {
        input.insert("ids".to_owned(), Json::Array(vec![id]));
    }
    door.act(&Act::new(&inverse.action, Json::Object(input)))
        .is_ok()
}

/// The sheet a detail of the card opens.
pub(super) fn detail_route(field: &wire::AssistProposalField) -> String {
    let asked = json!({
        "label": field.label,
        "value": field.value,
        "moment": field.kind() == wire::AssistFieldKind::Moment,
        "missing": field.missing,
    });
    format!("{DETAIL}{asked}")
}

pub(super) fn detail_sheet(asked: &str) -> Option<Box<dyn RoomScreen>> {
    let read: Json = serde_json::from_str(asked).ok()?;
    let value = read["value"].as_str().unwrap_or_default().to_owned();
    Some(Box::new(DetailSheet {
        route: format!("{DETAIL}{asked}"),
        label: read["label"].as_str().unwrap_or_default().to_owned(),
        moment: read["moment"].as_bool().unwrap_or_default(),
        missing: read["missing"].as_bool().unwrap_or_default(),
        timed: value.len() > 10,
        picked: None,
        was: value,
    }))
}

struct DetailSheet {
    route: String,
    label: String,
    moment: bool,
    missing: bool,
    was: String,
    timed: bool,
    picked: Option<String>,
}

impl DetailSheet {
    fn value(&self, fields: &super::field::Fields) -> String {
        if self.moment {
            self.picked.clone().unwrap_or_else(|| self.was.clone())
        } else {
            fields.value("words").unwrap_or_default().trim().to_owned()
        }
    }
}

impl RoomScreen for DetailSheet {
    fn key(&self) -> String {
        self.route.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let fields = if self.moment {
            let value = self.value(&b.ui.fields);
            let when = if self.timed {
                form::When::DayTime(&value)
            } else {
                form::When::Day(&value)
            };
            let mut day = form::moment(&mut b.sel, b.door, "day", &self.label, when)
                .when_empty(&crate::strings::reminders::date_none(EN))
                .month_open();
            if !self.missing {
                day = day.removable();
            }
            vec![
                form::toggle(&mut b.sel, "timed", &words::detail_time(EN), self.timed).build(),
                day.build(),
            ]
        } else {
            let mut typed = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "words",
                &self.label,
                wire::RoomTextKind::Line,
                &self.was,
                DETAIL_MAX_CHARS,
            )
            .focused();
            if self.missing {
                typed = typed.required();
            }
            vec![typed.build()]
        };
        let value = self.value(&b.ui.fields);
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                cancel_label: &shared::kit_cancel(EN),
                save_enabled: !self.missing || !value.is_empty(),
                dirty: value != self.was,
                drafted: false,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.route)
            .title(&self.label)
            .ready(vec![form::form(fields, Vec::new(), Save::Explicit(save))])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("save", _) => return Outcome::answer(&self.value(&e.ui.fields)),
            ("timed", Input::Flag(on)) => {
                self.timed = *on;
                let value = self.value(&e.ui.fields);
                let day = match value.get(..10) {
                    Some(day) => day.to_owned(),
                    None if *on => e.door.today(),
                    None => return Outcome::default(),
                };
                self.picked = Some(if *on {
                    format!("{day}T{}", DETAIL_HOUR)
                } else {
                    day
                });
            }
            ("day", Input::Moment(picked)) => self.picked = Some(picked.clone()),
            _ => {}
        }
        Outcome::default()
    }
}
