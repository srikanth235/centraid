use std::collections::BTreeMap;

use centraid_domain::fold_like_index;

use crate::ast::{BoolExpr, RefTarget, SelectItem, TableSelect};
use crate::exec::{ActCall, Handle, ReadPlan, SlotValue};
use crate::ground::{AmbiguousGroup, CeixHit};
use crate::result::CARD_CAP;
use crate::state::{EntityHandle, SessionState};
use crate::turn::{TurnEngine, TurnEvent, TurnOutcome, VaultDoor, plain_answer};
use crate::turn_intent::{
    Ordinal, account_score, balance_of_everything, done_score, done_search_words, pointed_ordinal,
    said_phrase,
};

const DONE_CANDIDATES: u32 = 8;

fn titled(title: &str, name: &str) -> bool {
    let title = fold_like_index(title);
    let name = fold_like_index(name);
    !name.is_empty()
        && name
            .split_whitespace()
            .all(|w| title.split_whitespace().any(|t| t == w || t.starts_with(w)))
}

fn named_list(sel: &TableSelect) -> Option<&str> {
    if sel.table != "lists" || sel.group_by.is_some() {
        return None;
    }
    match &sel.filter {
        Some(BoolExpr::Ref(RefTarget::Name(name)) | BoolExpr::About(name)) => {
            let name = name.trim();
            Some(name.strip_suffix(" list").unwrap_or(name))
        }
        _ => None,
    }
}

fn listed(name: &str, door: &dyn VaultDoor, state: &SessionState, tz: &str) -> Option<CeixHit> {
    let plan = ReadPlan {
        kind: "list".to_owned(),
        filters: BTreeMap::from([("query".to_owned(), SlotValue::Text(name.to_owned()))]),
        page: Some(CARD_CAP as u32),
        ..Default::default()
    };
    door.execute_scoped_query(&plan, state, tz)
        .ok()?
        .cards
        .into_iter()
        .find(|c| titled(&c.title, name))
        .map(|c| CeixHit {
            kind: "list".to_owned(),
            entity_id: c.id,
            title: c.title,
            exact: false,
            line: None,
        })
}

fn open_under(id: &str) -> ReadPlan {
    ReadPlan {
        kind: "task".to_owned(),
        filters: BTreeMap::from([
            ("status".to_owned(), SlotValue::Enum("open".to_owned())),
            ("parent".to_owned(), SlotValue::Text(id.to_owned())),
        ]),
        page: Some(CARD_CAP as u32),
        ..Default::default()
    }
}

impl TurnEngine {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_list_read(
        &self,
        sel: &TableSelect,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Option<TurnOutcome> {
        let name = named_list(sel)?;
        let counting = sel.columns.contains(&SelectItem::CountStar);
        let find = |kind: &str| -> Option<CeixHit> {
            door.resolve_mention(name, &[kind], state)
                .into_iter()
                .find(|h| {
                    h.kind == kind
                        && (kind == "note" || (h.line.is_none() && titled(&h.title, name)))
                })
        };
        let container = find("list")
            .or_else(|| listed(name, door, state, tz))
            .map(|hit| (hit, false))
            .or_else(|| find("task").map(|hit| (hit, true)));
        let total = |id: &str, state: &SessionState| {
            door.execute_scoped_query(&open_under(id), state, tz)
                .map(|res| res.working_set.total_count)
        };
        let mut found = None;
        if let Some((hit, is_task)) = container {
            match total(&hit.entity_id, state) {
                Ok(n) => found = Some((hit, is_task, n)),
                Err(detail) => {
                    return Some(TurnOutcome::Refused {
                        reason: "query_failed".to_owned(),
                        detail,
                    });
                }
            }
        }
        if found
            .as_ref()
            .is_none_or(|(_, is_task, n)| *is_task && *n == 0)
            && let Some(note) = find("note")
        {
            *executed_query = Some(sel.to_string());
            return Some(self.run_note_list(&note, counting, door, state, tz, on_event));
        }
        let (hit, _, n) = found?;
        *executed_query = Some(sel.to_string());
        let reminders = if n == 1 { "reminder" } else { "reminders" };
        if n == 0 {
            return Some(plain_answer(&format!(
                "No open reminders in {}.",
                hit.title
            )));
        }
        if counting {
            return Some(plain_answer(&format!(
                "{n} open {reminders} in {}",
                hit.title
            )));
        }
        Some(self.run_query(
            &open_under(&hit.entity_id),
            door,
            state,
            tz,
            Some(&hit.title),
            on_event,
        ))
    }

    fn run_note_list(
        &self,
        note: &CeixHit,
        counting: bool,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        if counting && let Some(body) = door.note_body(&note.entity_id) {
            let unchecked = body
                .lines()
                .filter(|l| l.trim_start().starts_with("- [ ] "))
                .count();
            let items = if unchecked == 1 { "item" } else { "items" };
            return plain_answer(&format!("{unchecked} unchecked {items} in {}", note.title));
        }
        let plan = ReadPlan {
            kind: "note".to_owned(),
            filters: BTreeMap::from([("id".to_owned(), SlotValue::Text(note.entity_id.clone()))]),
            page: Some(CARD_CAP as u32),
            ..Default::default()
        };
        self.run_query(&plan, door, state, tz, Some(&note.title), on_event)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_pointed_item(
        &self,
        sel: &TableSelect,
        user_text: &str,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Option<TurnOutcome> {
        let plain = sel.group_by.is_none()
            && sel
                .columns
                .iter()
                .all(|c| matches!(c, SelectItem::Wildcard | SelectItem::Column(_)));
        if !plain {
            return None;
        }
        let at = match pointed_ordinal(user_text)? {
            Ordinal::Nth(n) => n.checked_sub(1)?,
            Ordinal::Last => state.visible_ids.len().checked_sub(1)?,
        };
        let id = state.visible_ids.get(at)?;
        let item = state
            .salience_ring
            .iter()
            .find(|e| e.entity_id == *id && !e.deleted)?
            .clone();
        let plan = ReadPlan {
            kind: item.kind,
            filters: BTreeMap::from([("id".to_owned(), SlotValue::Text(item.entity_id))]),
            page: Some(CARD_CAP as u32),
            ..Default::default()
        };
        *executed_query = Some(sel.to_string());
        let shown = state.visible_ids.clone();
        let outcome = self.run_query(&plan, door, state, tz, None, on_event);
        state.visible_ids = shown;
        Some(outcome)
    }

    pub(crate) fn run_balance_read(
        &self,
        user_text: &str,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Option<TurnOutcome> {
        let mut plan = ReadPlan {
            kind: "account".to_owned(),
            page: Some(CARD_CAP as u32),
            ..Default::default()
        };
        let accounts = door.execute_scoped_query(&plan, state, tz).ok()?.cards;
        let scored: Vec<(usize, &str)> = accounts
            .iter()
            .map(|c| {
                let kind = c.subtitle.rsplit(',').next().unwrap_or_default();
                (account_score(&c.title, kind, user_text), c.id.as_str())
            })
            .collect();
        let best = scored.iter().map(|(score, _)| *score).max().unwrap_or(0);
        if best > 0 {
            let named = scored
                .iter()
                .filter(|(score, _)| *score == best)
                .map(|(_, id)| Handle::Entity((*id).to_owned()))
                .collect();
            plan.filters
                .insert("id".to_owned(), SlotValue::HandleList(named));
        } else if !balance_of_everything(user_text) {
            return None;
        }
        *executed_query = Some("accounts".to_owned());
        Some(self.run_query(&plan, door, state, tz, None, on_event))
    }

    pub(crate) fn run_done_report(
        &self,
        user_text: &str,
        least: usize,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Option<TurnOutcome> {
        let words = done_search_words(user_text);
        if words.is_empty() {
            return None;
        }
        let surface = words.join(" ");
        let hits: Vec<CeixHit> = door
            .resolve_mention(&surface, &["task"], state)
            .into_iter()
            .filter(|h| h.kind == "task" && h.line.is_none())
            .collect();
        if hits.is_empty() {
            return None;
        }
        let ids = hits
            .iter()
            .map(|h| Handle::Entity(h.entity_id.clone()))
            .collect();
        let plan = ReadPlan {
            kind: "task".to_owned(),
            filters: BTreeMap::from([
                ("status".to_owned(), SlotValue::Enum("open".to_owned())),
                ("id".to_owned(), SlotValue::HandleList(ids)),
            ]),
            page: Some(DONE_CANDIDATES),
            ..Default::default()
        };
        let open = door.execute_scoped_query(&plan, state, tz).ok()?.cards;
        let scored: Vec<(usize, &CeixHit)> = hits
            .iter()
            .filter(|h| open.iter().any(|c| c.id == h.entity_id))
            .map(|h| (done_score(&h.title, user_text), h))
            .filter(|(score, _)| *score >= least)
            .collect();
        let best = scored.iter().map(|(score, _)| *score).max()?;
        let best: Vec<&CeixHit> = scored
            .iter()
            .filter(|(score, _)| *score == best)
            .map(|(_, h)| *h)
            .collect();
        let complete = |target: Handle| ActCall {
            op: "task.complete".to_owned(),
            slots: BTreeMap::from([("id".to_owned(), SlotValue::Handle(target))]),
        };
        if let [only] = best.as_slice() {
            let call = complete(Handle::Entity(only.entity_id.clone()));
            return Some(self.preview_write(vec![call], door, state, tz, on_event));
        }
        let handle = "@a1".to_owned();
        let named: Vec<&str> = words
            .iter()
            .map(String::as_str)
            .filter(|w| said_phrase(user_text, w))
            .collect();
        let group = AmbiguousGroup {
            handle: handle.clone(),
            surface: named.join(" "),
            candidates: best
                .iter()
                .map(|h| EntityHandle {
                    handle: String::new(),
                    kind: h.kind.clone(),
                    entity_id: h.entity_id.clone(),
                    title: h.title.clone(),
                    exact: false,
                    last_committed: false,
                    deleted: false,
                })
                .collect(),
        };
        let outcome = self.offer_choice(
            vec![complete(Handle::Ambiguous(handle))],
            &[group],
            vec!["0:id".to_owned()],
            state,
            on_event,
        );
        Some(outcome)
    }
}
