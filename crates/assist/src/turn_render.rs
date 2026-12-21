use centraid_domain::chat::KINDS;

use crate::ast::SelectItem;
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
    if total == 1 && cards[0].entity == "note" && !cards[0].subtitle.trim().is_empty() {
        let excerpt = clean_excerpt(&cards[0].subtitle, 160);
        if excerpt.is_empty() {
            return format!("Found 1 note: {}.", cards[0].title);
        }
        return format!("Found 1 note: {} — {excerpt}", cards[0].title);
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

pub(crate) fn clean_excerpt(raw: &str, max_chars: usize) -> String {
    let unlinked = strip_wiki_links(raw);
    let mut parts = Vec::new();
    for line in unlinked.lines() {
        let trimmed = line.trim();
        let trimmed = trimmed.trim_start_matches('#').trim_start();
        let trimmed = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("- [x] "))
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("- "))
            .unwrap_or(trimmed);
        let cleaned = trimmed.replace("**", "").replace("__", "");
        let t = cleaned.trim();
        if !t.is_empty() {
            parts.push(t.to_owned());
        }
    }
    let flat = parts.join(" · ");
    let mut chars = flat.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_none() {
        return flat;
    }
    if let Some(last_space) = prefix.rfind(' ')
        && last_space >= max_chars / 2
    {
        return format!("{}…", prefix[..last_space].trim_end());
    }
    format!("{}…", prefix.trim_end())
}

pub(crate) fn compact_person_said(said: &str) -> String {
    let mut kept = Vec::new();
    for seg in said.split(" · ") {
        let t = seg.trim();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("last contact:")
            || (kept.is_empty()
                && !lower.contains("phone")
                && !lower.contains("email")
                && !lower.contains("birthday")
                && !lower.contains("address"))
        {
            kept.push(t.to_owned());
        }
    }
    kept.join(" · ")
}

pub(crate) fn requested_person_details(
    card: &Card,
    user_text: &str,
    cols: &[SelectItem],
) -> Option<String> {
    let u = user_text.to_ascii_lowercase();
    let has_word = |words: &[&str]| {
        u.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| words.contains(&w))
    };
    let has_col = |name: &str| {
        cols.iter()
            .any(|c| matches!(c, SelectItem::Column(col) if col == name))
    };
    let wants_email = has_col("email") || has_word(&["email", "mail"]);
    let wants_phone = has_col("phone") || has_word(&["phone", "mobile", "cell", "number"]);
    let wants_birthday = has_col("birthday") || has_word(&["birthday", "bday", "birth"]);
    let wants_address = has_col("address") || has_word(&["address"]);
    if !(wants_email || wants_phone || wants_birthday || wants_address) {
        return None;
    }
    let said = strip_wiki_links(&card.said);
    let picked: Vec<&str> = said
        .split(" · ")
        .map(str::trim)
        .filter(|seg| {
            let l = seg.to_ascii_lowercase();
            (wants_email && (l.contains("email") || l.contains('@')))
                || (wants_phone && l.contains("phone"))
                || (wants_birthday && l.contains("birthday"))
                || (wants_address && l.contains("address"))
        })
        .collect();
    if picked.is_empty() {
        return None;
    }
    let title = strip_wiki_links(&card.title);
    Some(format!("{title} ({})", picked.join(" · ")))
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
    if matches!(card.entity.as_str(), "note" | "document") {
        return title;
    }
    if card.entity == "person" {
        let brief = compact_person_said(&strip_wiki_links(&card.said));
        return if brief.is_empty() {
            title
        } else {
            format!("{title} ({brief})")
        };
    }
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
