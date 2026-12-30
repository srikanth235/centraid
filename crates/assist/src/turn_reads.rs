use std::collections::BTreeMap;

use centraid_domain::fold_like_index;

use crate::ast::{BoolExpr, RefTarget, SelectItem, TableSelect};
use crate::exec::{ReadPlan, SlotValue};
use crate::ground::CeixHit;
use crate::result::CARD_CAP;
use crate::state::SessionState;
use crate::turn::{TurnEngine, TurnEvent, TurnOutcome, VaultDoor, plain_answer};
use crate::turn_input::{Ordinal, pointed_ordinal};

fn titled(title: &str, name: &str) -> bool {
    let title = fold_like_index(title);
    let name = fold_like_index(name);
    !name.is_empty()
        && name
            .split_whitespace()
            .all(|w| title.split_whitespace().any(|t| t == w || t.starts_with(w)))
}

enum ContainerTarget<'a> {
    Name(&'a str),
    Match(&'a crate::ground::VaultMatch),
}

fn container_target<'a>(
    sel: &'a TableSelect,
    ground_matches: &'a [crate::ground::VaultMatch],
) -> Option<ContainerTarget<'a>> {
    if !matches!(
        sel.table.as_str(),
        "lists" | "albums" | "folders" | "notebooks"
    ) || sel.group_by.is_some()
    {
        return None;
    }
    let suffix = match sel.table.as_str() {
        "lists" => " list",
        "albums" => " album",
        "folders" => " folder",
        "notebooks" => " notebook",
        _ => "",
    };
    match sel.filter.as_ref()? {
        BoolExpr::Ref(RefTarget::Name(name)) | BoolExpr::About(name) => {
            let trimmed = name.trim();
            let stripped = trimmed.strip_suffix(suffix).unwrap_or(trimmed).trim();
            (!stripped.is_empty()).then_some(ContainerTarget::Name(stripped))
        }
        BoolExpr::Ref(RefTarget::Match(n)) | BoolExpr::AboutMatch(n) => {
            let idx = usize::from(*n).checked_sub(1)?;
            ground_matches.get(idx).map(ContainerTarget::Match)
        }
        BoolExpr::Ref(RefTarget::Result(_)) | BoolExpr::AboutResult(_) => None,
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
    pub(crate) fn run_container_read(
        &self,
        sel: &TableSelect,
        ground_matches: &[crate::ground::VaultMatch],
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Option<TurnOutcome> {
        let target = container_target(sel, ground_matches)?;
        let counting = sel.columns.contains(&SelectItem::CountStar);
        if sel.table != "lists" {
            let (child_kind, container_kind, filter_key) = match sel.table.as_str() {
                "albums" => ("photo", "album", "in_album"),
                "folders" => ("document", "folder", "in_folder"),
                "notebooks" => ("note", "notebook", "in_notebook"),
                _ => return None,
            };
            let (key, val, header) = match target {
                ContainerTarget::Match(m)
                    if m.kind == container_kind && !m.entity_id.is_empty() =>
                {
                    (filter_key, m.entity_id.clone(), m.title.clone())
                }
                ContainerTarget::Match(m)
                    if sel.table == "albums" && m.kind == "place" && !m.entity_id.is_empty() =>
                {
                    ("at_place", m.entity_id.clone(), m.title.clone())
                }
                ContainerTarget::Match(m) => {
                    let hit = door
                        .resolve_mention(&m.title, &[container_kind], state)
                        .into_iter()
                        .find(|h| h.kind == container_kind && titled(&h.title, &m.title));
                    match hit {
                        Some(h) => (filter_key, h.entity_id, h.title),
                        None => (filter_key, m.title.clone(), m.title.clone()),
                    }
                }
                ContainerTarget::Name(name) => {
                    let hit = door
                        .resolve_mention(name, &[container_kind], state)
                        .into_iter()
                        .find(|h| h.kind == container_kind && titled(&h.title, name));
                    match hit {
                        Some(h) => (filter_key, h.entity_id, h.title),
                        None => (filter_key, name.to_owned(), name.to_owned()),
                    }
                }
            };
            let mut plan = ReadPlan {
                kind: child_kind.to_owned(),
                filters: BTreeMap::from([(key.to_owned(), SlotValue::Text(val))]),
                page: Some(CARD_CAP as u32),
                ..Default::default()
            };
            if counting {
                plan.aggregate = Some("count".to_owned());
            }
            *executed_query = Some(sel.to_string());
            return Some(self.run_query(&plan, door, state, tz, Some(&header), on_event));
        }

        let name = match target {
            ContainerTarget::Name(n) => n,
            ContainerTarget::Match(m) => m.title.as_str(),
        };
        let find = |kind: &str| -> Option<CeixHit> {
            door.resolve_mention(name, &[kind], state)
                .into_iter()
                .find(|h| {
                    h.kind == kind
                        && (kind == "note" || (h.line.is_none() && titled(&h.title, name)))
                })
        };
        let container = match target {
            ContainerTarget::Match(m)
                if matches!(m.kind.as_str(), "list" | "task_list") && !m.entity_id.is_empty() =>
            {
                Some((
                    CeixHit {
                        kind: m.kind.clone(),
                        entity_id: m.entity_id.clone(),
                        title: m.title.clone(),
                        exact: true,
                        line: None,
                    },
                    false,
                ))
            }
            ContainerTarget::Match(m) if m.kind == "task" && !m.entity_id.is_empty() => Some((
                CeixHit {
                    kind: m.kind.clone(),
                    entity_id: m.entity_id.clone(),
                    title: m.title.clone(),
                    exact: true,
                    line: None,
                },
                true,
            )),
            ContainerTarget::Match(m) if m.kind == "note" && !m.entity_id.is_empty() => {
                let note = CeixHit {
                    kind: "note".to_owned(),
                    entity_id: m.entity_id.clone(),
                    title: m.title.clone(),
                    exact: true,
                    line: None,
                };
                *executed_query = Some(sel.to_string());
                return Some(self.run_note_list(&note, counting, door, state, tz, on_event));
            }
            _ => find("list")
                .or_else(|| listed(name, door, state, tz))
                .map(|hit| (hit, false))
                .or_else(|| find("task").map(|hit| (hit, true))),
        };
        let total = |id: &str, state: &SessionState| {
            door.execute_scoped_query(&open_under(id), state, tz)
                .map(|res| res.working_set.total_count)
        };
        let mut found = None;
        if let Some((hit, is_task)) = container {
            match total(&hit.entity_id, state) {
                Ok(n) => found = Some((hit, is_task, n)),
                Err(_detail) => {
                    return Some(TurnOutcome::Refused {
                        reason: "query_failed".to_owned(),
                        detail: "I couldn't run that lookup cleanly. Could you try rephrasing it?"
                            .to_owned(),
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
}
