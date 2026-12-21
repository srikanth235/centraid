use centraid_domain::chat::KINDS;

use crate::exec::ReadPlan;
use crate::result::{Card, Chip, ChipKind};
use crate::state::{SessionState, TurnTrace, WorkingSet};
use crate::turn::{NOTHING_FOUND, TurnOutcome};
use crate::turn_guards::strip_wiki_links;

pub(crate) fn format_query_summary(
    query: &ReadPlan,
    kind: &str,
    total: u64,
    cards: &[Card],
) -> String {
    if let Some(agg) = &query.aggregate {
        let label = kind_label(kind, total);
        if let Some(field) = &query.agg_field {
            return format!("Computed {agg} of {field} across {total} {label}.");
        }
        return format!("Computed {agg} across {total} {label}.");
    }
    if total == 0 {
        return NOTHING_FOUND.to_owned();
    }
    let label = kind_label(kind, total);
    if query.kind == "page" && !cards.is_empty() {
        let page_label = kind_label(kind, cards.len() as u64);
        return format!("Showing {} more {page_label} ({total} total).", cards.len());
    }
    if cards.is_empty() {
        return format!("Found {total} {label}.");
    }
    if total == 1 && cards[0].entity == "note" && cards[0].subtitle.contains('\n') {
        let body = strip_wiki_links(&cards[0].subtitle);
        return format!("Found 1 note: {}\n\n{body}", cards[0].title);
    }
    let preview: Vec<String> = cards.iter().take(3).map(summarize_card).collect();
    let limit = query.limit.map(|n| n as usize);
    if limit == Some(1) && cards.len() == 1 {
        return format!("{}.", preview[0]);
    }
    if limit.is_some() && cards.len() > 1 && (cards.len() as u64) < total {
        return format!(
            "Showing {} {label} ({total} total): {}.",
            cards.len(),
            preview.join(", ")
        );
    }
    if total == 1 {
        format!("Found 1 {label}: {}.", preview[0])
    } else if total as usize <= preview.len() {
        format!("Found {total} {label}: {}.", preview.join(", "))
    } else {
        format!("Found {total} {label}, including {}.", preview.join(", "))
    }
}

pub(crate) fn format_checklist_summary(title: &str, body: &str) -> Option<String> {
    let mut unchecked = Vec::new();
    let mut has_checklist = false;
    for raw in body.lines() {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
            has_checklist = true;
            let item = rest.trim();
            if !item.is_empty() {
                unchecked.push(item.to_owned());
            }
        } else if trimmed.starts_with("- [x] ") || trimmed.starts_with("- [X] ") {
            has_checklist = true;
        }
    }
    if !has_checklist {
        return None;
    }
    if unchecked.is_empty() {
        Some(format!("Everything in {title} is checked off."))
    } else {
        Some(format!(
            "Still unchecked in {title}: {}.",
            unchecked.join(", ")
        ))
    }
}

pub(crate) fn summarize_card(card: &Card) -> String {
    let title = strip_wiki_links(&card.title);
    if card.said.is_empty() {
        title
    } else {
        let said = strip_wiki_links(&card.said);
        format!("{title} ({said})")
    }
}

pub(crate) fn kind_label(kind: &str, count: u64) -> &str {
    KINDS
        .iter()
        .find(|k| k.id == kind || k.entity == kind)
        .map_or(if count == 1 { "item" } else { "items" }, |k| {
            if count == 1 { k.name } else { k.plural }
        })
}

#[must_use]
pub fn active_page_set(state: &SessionState) -> Option<&WorkingSet> {
    let active = state.active_page.as_ref()?;
    let set = state.working_sets.last()?;
    set.cursor.as_ref()?;
    (page_chip_id(set) == *active).then_some(set)
}

#[must_use]
pub fn page_chip_id(set: &WorkingSet) -> String {
    let cursor_hash = blake3::hash(set.cursor.as_deref().unwrap_or_default().as_bytes()).to_hex();
    format!("show_more_{}_{}", set.handle, &cursor_hash[..16])
}

pub(crate) fn offered_page(chips: &[Chip]) -> Option<String> {
    chips
        .iter()
        .find(|c| c.kind == ChipKind::ShowMore)
        .map(|c| c.id.clone())
}

pub(crate) fn prob_to_bps(p: f32) -> u16 {
    (p.clamp(0.0, 1.0) * 10_000.0).round() as u16
}

pub(crate) fn record_trace(state: &mut SessionState, trace: TurnTrace) {
    if std::env::var_os("CENTRAID_ASSIST_TRACE").is_some_and(|v| !v.is_empty() && v != "0")
        && let Ok(json) = serde_json::to_string(&trace)
    {
        eprintln!("ASSIST_TRACE {json}");
    }
    state.last_trace = Some(trace);
}

pub(crate) fn finalize_trace(
    trace: &mut TurnTrace,
    outcome: &TurnOutcome,
    executed_query: Option<String>,
) {
    if trace.executed_query.is_none() {
        trace.executed_query = executed_query;
    }
    match outcome {
        TurnOutcome::Answered { .. } => {
            trace.outcome_kind = "answered".to_owned();
        }
        TurnOutcome::Refused { reason, detail } => {
            trace.outcome_kind = "refused".to_owned();
            trace.failure_reason = Some(reason.clone());
            trace.failure_detail = Some(detail.clone());
        }
    }
}
