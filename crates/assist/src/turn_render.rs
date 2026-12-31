use centraid_domain::chat::KINDS;

use crate::ast::SelectItem;
use crate::exec::ReadPlan;
use crate::result::Card;
use crate::state::{SessionState, TurnTrace};
use crate::temporal::{EvaluatedTemporal, PeriodUnit, TemporalSpec, parse_month_name};
use crate::turn::{NOTHING_FOUND, TurnOutcome};
use crate::turn_guards::strip_wiki_links;
use jiff::civil::Date;

pub(crate) fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn short_date(date: Date, with_year: bool, with_weekday: bool) -> String {
    let weekday = if with_weekday {
        format!("{} ", date.strftime("%a"))
    } else {
        String::new()
    };
    let year = if with_year {
        format!(" {}", date.year())
    } else {
        String::new()
    };
    format!("{weekday}{} {}{year}", date.day(), date.strftime("%b"))
}

fn spoken_phrase(raw: &str) -> String {
    let words: Vec<String> = raw
        .split_whitespace()
        .map(|w| {
            let lower = w.to_ascii_lowercase();
            let weekday = lower.ends_with("day") && lower.len() > 5 && lower != "yesterday";
            if weekday || (parse_month_name(&lower).is_some() && lower != "may") {
                capitalised(&lower)
            } else {
                lower
            }
        })
        .collect();
    capitalised(&words.join(" "))
}

pub(crate) fn plain_date_label(raw: &str, evaluated: &EvaluatedTemporal, today: Date) -> String {
    let day = |iso: &str| iso.get(..10).and_then(|d| d.parse::<Date>().ok());
    let (start, end) = match evaluated {
        EvaluatedTemporal::Instant(s)
        | EvaluatedTemporal::Date(s)
        | EvaluatedTemporal::BeforeDate(s) => (day(s), day(s)),
        EvaluatedTemporal::DateRange { start, end }
        | EvaluatedTemporal::DateTimeRange { start, end } => (day(start), day(end)),
    };
    let (Some(start), Some(end)) = (start, end) else {
        return spoken_phrase(raw);
    };
    let this_year = today.year();
    let time = match evaluated {
        EvaluatedTemporal::Instant(s) => s.get(11..16),
        _ => None,
    };
    let range = || {
        let with_year = start.year() != this_year && end.year() != this_year;
        if start.year() == end.year() && start.month() == end.month() && start != end {
            return format!("{} – {}", start.day(), short_date(end, with_year, false));
        }
        format!(
            "{} – {}",
            short_date(start, with_year, false),
            short_date(end, with_year, false)
        )
    };
    let month = |date: Date| {
        let year = if date.year() == this_year {
            String::new()
        } else {
            format!(" {}", date.year())
        };
        format!("{}{year}", date.strftime("%B"))
    };
    let absolute = || {
        let shown = short_date(start, start.year() != this_year, false);
        time.map_or_else(|| shown.clone(), |t| format!("{shown}, {t}"))
    };
    if matches!(evaluated, EvaluatedTemporal::BeforeDate(_)) && !raw.eq_ignore_ascii_case("overdue")
    {
        return format!("Before {}", absolute());
    }
    match TemporalSpec::parse(raw) {
        Ok(TemporalSpec::Overdue) => "Overdue".to_owned(),
        Ok(TemporalSpec::Now) => "Now".to_owned(),
        Ok(
            TemporalSpec::ExactDate(_)
            | TemporalSpec::ExactDateWithTime(_, _)
            | TemporalSpec::MonthDay { .. }
            | TemporalSpec::DayOfMonth { .. },
        ) => absolute(),
        Ok(TemporalSpec::ExactMonth(..) | TemporalSpec::MonthOnly { .. }) => month(start),
        Ok(TemporalSpec::ExactYear(year)) => year.to_string(),
        Ok(TemporalSpec::Period {
            unit: PeriodUnit::Month | PeriodUnit::Year,
            ..
        }) => spoken_phrase(raw),
        _ if start != end => format!("{}, {}", spoken_phrase(raw), range()),
        _ => {
            let named_day = raw
                .to_ascii_lowercase()
                .split_whitespace()
                .any(|w| w.ends_with("day") && w.len() > 5 && w != "yesterday");
            format!(
                "{}, {}",
                spoken_phrase(raw),
                short_date(start, false, !named_day)
            )
        }
    }
}

pub(crate) fn spoken_date(date: Date) -> String {
    format!("{} {} {}", date.day(), date.strftime("%B"), date.year())
}

pub(crate) fn with_header(header: &str, body: &str) -> String {
    if header.is_empty() {
        body.to_owned()
    } else {
        format!("{header}\n\n{body}")
    }
}

pub(crate) fn singular_count(kind: &str, body: String) -> String {
    if body == format!("1 {}", kind_label(kind, 2)) {
        format!("1 {}", kind_label(kind, 1))
    } else {
        body
    }
}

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
    if cards.len() == 1
        && (total == 1 || query.limit == Some(1))
        && cards[0].entity == "note"
        && !cards[0].subtitle.trim().is_empty()
    {
        let excerpt = clean_excerpt(&cards[0].subtitle, 160);
        if total == 1 {
            if excerpt.is_empty() {
                return format!("Found 1 note: {}.", cards[0].title);
            }
            return format!("Found 1 note: {} — {excerpt}", cards[0].title);
        }
        if !excerpt.is_empty() {
            return format!("{} — {excerpt}", cards[0].title);
        }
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
    let words: Vec<&str> = u
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has_word = |targets: &[&str]| words.iter().any(|w| targets.contains(w));
    let has_fuzzy = |targets: &[&str]| {
        words.iter().any(|w| {
            targets
                .iter()
                .any(|t| crate::turn_guards::fuzzy_word_eq(w, t))
        })
    };
    let has_col = |name: &str| {
        cols.iter()
            .any(|c| matches!(c, SelectItem::Column(col) if col == name))
    };
    let wants_email = has_col("email") || has_word(&["email", "mail"]) || has_fuzzy(&["email"]);
    let wants_phone = has_col("phone")
        || has_word(&[
            "phone", "mobile", "cell", "number", "digits", "call", "reach", "contact",
        ])
        || has_fuzzy(&["phone", "mobile", "number"]);
    let wants_birthday = has_col("birthday")
        || has_word(&["birthday", "bday", "birth", "born", "turn", "turns", "age"])
        || (has_word(&["big"]) && has_word(&["day"]))
        || has_fuzzy(&["birthday"]);
    let wants_address = has_col("address")
        || has_word(&["address", "live", "lives", "living", "city", "home"])
        || has_fuzzy(&["address"]);
    let wants_org = has_col("org")
        || has_word(&[
            "company",
            "org",
            "organization",
            "organisation",
            "employer",
            "firm",
            "work",
            "works",
            "working",
            "clinic",
            "studio",
            "hospital",
        ]);
    let wants_met = has_col("met")
        || has_word(&["met", "meet", "introduced", "know"])
        || (has_word(&["how"]) && has_word(&["know"]));
    let wants_last_contact = has_word(&["spoke", "spoken", "talk", "talked", "contact", "since"])
        || (has_word(&["how"]) && has_word(&["long"]));
    if !(wants_email
        || wants_phone
        || wants_birthday
        || wants_address
        || wants_org
        || wants_met
        || wants_last_contact)
    {
        return None;
    }
    let said = strip_wiki_links(&card.said);
    let picked: Vec<&str> = said
        .split(" · ")
        .map(str::trim)
        .filter(|seg| {
            let l = seg.to_ascii_lowercase();
            let is_contact_or_meta = l.contains("email")
                || l.contains('@')
                || l.contains("phone")
                || l.contains("birthday")
                || l.contains("address")
                || l.starts_with("met:")
                || l.starts_with("last contact:");
            (wants_email && (l.contains("email") || l.contains('@')))
                || (wants_phone && l.contains("phone"))
                || (wants_birthday && l.contains("birthday"))
                || (wants_address && l.contains("address"))
                || (wants_met && l.starts_with("met:"))
                || (wants_last_contact && l.starts_with("last contact:"))
                || (wants_org && !seg.is_empty() && !is_contact_or_meta)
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
    if card.entity == "note" {
        return title;
    }
    if card.entity == "document" {
        let folder = card
            .meta
            .split(" · ")
            .chain(card.said.split(" · "))
            .map(str::trim)
            .find(|seg| seg.starts_with("in "));
        return match folder {
            Some(f) => format!("{title} ({f})"),
            None => title,
        };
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
        let said = said.trim_matches(|c: char| c == ' ' || c == '·').trim();
        if said.is_empty() {
            title
        } else {
            format!("{title} ({said})")
        }
    }
}

pub(crate) fn kind_label(kind: &str, count: u64) -> &str {
    KINDS
        .iter()
        .find(|k| k.id == kind)
        .map_or(if count == 1 { "item" } else { "items" }, |k| {
            if count == 1 { k.name } else { k.plural }
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn_eval::{eval_temporal_filter, resolve_now};

    #[test]
    fn a_date_is_named_as_said_with_the_day_it_means() {
        let now = resolve_now(Some("2026-12-23T10:00:00"), "UTC");
        for (raw, label) in [
            ("tomorrow", "Tomorrow, Thu 24 Dec"),
            ("next week", "Next week, 28 Dec – 3 Jan"),
            ("last friday", "Last Friday, 18 Dec"),
            ("this month", "This month"),
            ("november 2026", "November"),
            ("november 2025", "November 2025"),
            ("2026-10-15", "15 Oct"),
            ("2025-10-15", "15 Oct 2025"),
            ("overdue", "Overdue"),
        ] {
            assert_eq!(eval_temporal_filter(raw, &now).unwrap().1, label, "{raw}");
        }
    }

    #[test]
    fn only_a_count_of_one_is_made_singular() {
        assert_eq!(singular_count("task_list", "1 lists".to_owned()), "1 list");
        assert_eq!(
            singular_count("task_list", "11 lists".to_owned()),
            "11 lists"
        );
        assert_eq!(singular_count("event", "2 events".to_owned()), "2 events");
    }

    #[test]
    fn format_query_summary_renders_note_excerpt_for_limit_one() {
        let mut card = Card::new("notes", "note", "n1", "Daily Reflection");
        card.subtitle = "Walked along the lake after rain.".to_owned();

        let no_limit = ReadPlan {
            kind: "note".to_owned(),
            ..Default::default()
        };
        assert_eq!(
            format_query_summary(&no_limit, "note", 1, std::slice::from_ref(&card)),
            "Found 1 note: Daily Reflection — Walked along the lake after rain."
        );
        assert_eq!(
            format_query_summary(&no_limit, "note", 5, std::slice::from_ref(&card)),
            "Found 5 notes, including Daily Reflection."
        );

        let limit_one = ReadPlan {
            kind: "note".to_owned(),
            limit: Some(1),
            ..Default::default()
        };
        assert_eq!(
            format_query_summary(&limit_one, "note", 5, std::slice::from_ref(&card)),
            "Daily Reflection — Walked along the lake after rain."
        );

        let mut empty_card = card.clone();
        empty_card.subtitle = "   ".to_owned();
        assert_eq!(
            format_query_summary(&limit_one, "note", 5, &[empty_card]),
            "Daily Reflection."
        );
    }
}
