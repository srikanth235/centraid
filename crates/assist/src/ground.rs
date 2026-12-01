use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::{ToSpan, Zoned};
use serde::{Deserialize, Serialize};

use crate::escape::vault_text;
use crate::manifest::{CatalogManifest, compiled_manifest};
use crate::state::{EntityHandle, SALIENCE_RING_CAP, SessionState};

const TOP_K_CANDIDATES: usize = 10;
const SIF_DIM: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueKind {
    Date,
    Money,
    Number,
    Phone,
    Email,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedValue {
    pub handle: String,
    pub kind: ValueKind,
    pub raw: String,
    pub normalized: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbiguousGroup {
    pub handle: String,
    pub surface: String,
    pub candidates: Vec<EntityHandle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CeixHit {
    pub kind: String,
    pub entity_id: String,
    pub title: String,
    pub exact: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenFocus {
    pub app: Option<String>,
    pub entity: Option<EntityHandle>,
    pub visible_cards: Vec<EntityHandle>,
    pub event_start_iso: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroundedTurn {
    pub user_text: String,
    pub ocr_lines: Vec<String>,
    pub values: Vec<ExtractedValue>,
    pub entities: Vec<EntityHandle>,
    pub ambiguous: Vec<AmbiguousGroup>,
    pub candidate_ops: Vec<String>,
}

impl GroundedTurn {
    #[must_use]
    pub fn render_dynamic_prompt(&self) -> String {
        self.render_dynamic_prompt_inner(None, None)
    }

    #[must_use]
    pub fn render_dynamic_prompt_with_state(
        &self,
        state: &SessionState,
        catalog: &CatalogManifest,
    ) -> String {
        self.render_dynamic_prompt_inner(Some(state), Some(catalog))
    }

    fn render_dynamic_prompt_inner(
        &self,
        state: Option<&SessionState>,
        catalog: Option<&CatalogManifest>,
    ) -> String {
        let mut out = String::new();
        out.push_str("<|im_start|>user\n");
        if let Some(cat) = catalog
            && !self.candidate_ops.is_empty()
        {
            out.push_str("TOOLS:\n");
            for op in &self.candidate_ops {
                if let Some(card) = cat.action(op) {
                    out.push_str(&card.render_micro_card());
                    out.push('\n');
                } else if let Some(read) = cat.read(op) {
                    out.push_str("read:");
                    out.push_str(&read.render_micro_card());
                    out.push('\n');
                } else if let Some(guide) = cat.guide(op) {
                    out.push_str(&guide.render_micro_card());
                    out.push('\n');
                }
            }
        }
        if let Some(st) = state {
            out.push_str(&st.render_session_state());
        }
        if !self.values.is_empty() {
            out.push_str("VALUES:");
            for value in &self.values {
                out.push(' ');
                out.push_str(&value.handle);
                out.push('=');
                out.push_str(&vault_text(&value.normalized));
            }
            out.push('\n');
        }
        if !self.entities.is_empty() || !self.ambiguous.is_empty() {
            out.push_str("ENTITIES:");
            for (idx, entity) in self.entities.iter().enumerate() {
                out.push(' ');
                out.push_str(&entity.handle);
                out.push('=');
                out.push_str(&vault_text(&entity.title));
                if idx < 6 {
                    out.push_str(&format!("[#{}]", idx + 1));
                }
                if entity.exact {
                    out.push_str("[EXACT]");
                }
                if entity.last_committed {
                    out.push_str("[LAST_COMMITTED]");
                }
                if entity.deleted {
                    out.push_str("[DELETED]");
                }
            }
            for group in &self.ambiguous {
                let refs: Vec<&str> = group.candidates.iter().map(|c| c.handle.as_str()).collect();
                out.push(' ');
                out.push_str(&group.handle);
                out.push('=');
                out.push_str(&vault_text(&group.surface));
                out.push_str("[AMBIGUOUS: ");
                out.push_str(&refs.join(", "));
                out.push(']');
            }
            out.push('\n');
        }
        if !self.ocr_lines.is_empty() {
            out.push_str("OCR:\n");
            for line in &self.ocr_lines {
                out.push_str(&vault_text(line));
                out.push('\n');
            }
        }
        out.push_str(&vault_text(&self.user_text));
        out.push_str("<|im_end|>\n<|im_start|>assistant\n");
        out
    }
}

#[derive(Debug, Default)]
pub struct PreGrounder;

impl PreGrounder {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    #[must_use]
    pub fn ground(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        state: &SessionState,
        tz: &str,
    ) -> GroundedTurn {
        self.ground_with_catalog(
            user_text,
            ocr_lines,
            state,
            compiled_manifest(),
            &[],
            None,
            tz,
            None,
        )
    }

    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn ground_with_catalog(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        state: &SessionState,
        catalog: &CatalogManifest,
        ceix_hits: &[CeixHit],
        focus: Option<&ScreenFocus>,
        tz: &str,
        now_iso: Option<&str>,
    ) -> GroundedTurn {
        let mut combined_ocr = state.active_ocr_lines();
        for line in ocr_lines {
            if !combined_ocr.contains(line) {
                combined_ocr.push(line.clone());
            }
        }

        let (entities, ambiguous) = link_entities(user_text, state, ceix_hits, focus);
        let event_anchor = focus.and_then(|f| f.event_start_iso.as_deref());
        let values = extract_values(user_text, &combined_ocr, state, tz, now_iso, event_anchor);
        let candidate_ops = retrieve_top_candidates(user_text, &combined_ocr, state, catalog);

        GroundedTurn {
            user_text: user_text.to_owned(),
            ocr_lines: combined_ocr,
            values,
            entities,
            ambiguous,
            candidate_ops,
        }
    }
}

fn link_entities(
    user_text: &str,
    state: &SessionState,
    ceix_hits: &[CeixHit],
    focus: Option<&ScreenFocus>,
) -> (Vec<EntityHandle>, Vec<AmbiguousGroup>) {
    let mut merged: Vec<EntityHandle> = Vec::new();
    let lower_text = user_text.to_ascii_lowercase();

    let mut push_unique = |mut ent: EntityHandle| {
        if ent.kind == "locker" || ent.kind == "locker_item" {
            return;
        }
        if let Some(existing) = merged.iter_mut().find(|e| e.entity_id == ent.entity_id) {
            existing.exact |= ent.exact;
            existing.last_committed |= ent.last_committed;
            existing.deleted |= ent.deleted;
            return;
        }
        if !ent.title.is_empty()
            && contains_whole_phrase(&lower_text, &ent.title.to_ascii_lowercase())
        {
            ent.exact = true;
        }
        merged.push(ent);
    };

    if let Some(f) = focus {
        for card in f.visible_cards.iter().take(6) {
            push_unique(card.clone());
        }
        if let Some(ent) = &f.entity {
            push_unique(ent.clone());
        }
    }

    for hit in ceix_hits {
        push_unique(EntityHandle {
            handle: String::new(),
            kind: hit.kind.clone(),
            entity_id: hit.entity_id.clone(),
            title: hit.title.clone(),
            exact: hit.exact,
            last_committed: false,
            deleted: false,
        });
    }

    for ent in &state.salience_ring {
        push_unique(ent.clone());
    }

    merged.truncate(SALIENCE_RING_CAP);
    for (idx, ent) in merged.iter_mut().enumerate() {
        ent.handle = format!("@e{}", idx + 1);
    }

    let mut by_first: BTreeMap<String, Vec<EntityHandle>> = BTreeMap::new();
    for ent in &merged {
        if let Some(first) = ent.title.split_whitespace().next() {
            let key = first
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_ascii_lowercase();
            if key.len() >= 2 {
                by_first.entry(key).or_default().push(ent.clone());
            }
        }
    }

    let mut ambiguous = Vec::new();
    let mut amb_idx = 1usize;
    for (surface, group) in by_first {
        if group.len() < 2 {
            continue;
        }
        if !contains_whole_phrase(&lower_text, &surface) {
            continue;
        }
        let has_exact_disambiguator = group.iter().any(|e| e.exact);
        if !has_exact_disambiguator {
            ambiguous.push(AmbiguousGroup {
                handle: format!("@?{amb_idx}"),
                surface,
                candidates: group,
            });
            amb_idx += 1;
        }
    }

    (merged, ambiguous)
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + nlen;
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn extract_values(
    user_text: &str,
    ocr_lines: &[String],
    state: &SessionState,
    tz: &str,
    now_iso: Option<&str>,
    event_anchor: Option<&str>,
) -> Vec<ExtractedValue> {
    let mut out = Vec::new();
    let mut email_idx = 1usize;
    let mut phone_idx = 1usize;
    let mut money_idx = 1usize;
    let mut date_idx = 1usize;
    let mut num_idx = 1usize;

    let mut texts: Vec<&str> = Vec::with_capacity(1 + ocr_lines.len());
    texts.push(user_text);
    for line in ocr_lines {
        texts.push(line.as_str());
    }

    let anchor_dt = resolve_anchor_datetime(tz, now_iso);
    let focus_date = state.date_focus.as_deref().and_then(parse_iso_date_prefix);
    let event_dt = event_anchor.and_then(parse_iso_datetime_or_date);

    for text in texts {
        let mut consumed: Vec<(usize, usize)> = Vec::new();

        // 1. Emails (@em*)
        for (start, end, raw) in find_emails(text) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@em{email_idx}"),
                kind: ValueKind::Email,
                raw: raw.to_owned(),
                normalized: raw.to_ascii_lowercase(),
            });
            email_idx += 1;
        }

        // 2. Money (@m*)
        for (start, end, raw, norm) in find_money(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@m{money_idx}"),
                kind: ValueKind::Money,
                raw,
                normalized: norm,
            });
            money_idx += 1;
        }

        // 3. Dates & Times (@d*)
        for (start, end, raw, norm) in
            find_dates_and_times(text, anchor_dt, focus_date, event_dt, &consumed)
        {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@d{date_idx}"),
                kind: ValueKind::Date,
                raw,
                normalized: norm,
            });
            date_idx += 1;
        }

        // 4. Phones (@p*)
        for (start, end, raw, norm) in find_phones(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@p{phone_idx}"),
                kind: ValueKind::Phone,
                raw,
                normalized: norm,
            });
            phone_idx += 1;
        }

        // 5. Numbers & Units (@n*)
        for (start, end, raw, norm) in find_numbers(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@n{num_idx}"),
                kind: ValueKind::Number,
                raw,
                normalized: norm,
            });
            num_idx += 1;
        }
    }

    for (idx, prev) in state.prev_money.iter().enumerate() {
        out.push(ExtractedValue {
            handle: format!("@m_prev{}", idx + 1),
            kind: ValueKind::Money,
            raw: prev.clone(),
            normalized: prev.clone(),
        });
    }

    out
}

fn overlaps(start: usize, end: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().any(|(s, e)| start < *e && end > *s)
}

fn find_emails(text: &str) -> Vec<(usize, usize, &str)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut start = i;
            while start > 0 && is_email_local(bytes[start - 1]) {
                start -= 1;
            }
            let mut end = i + 1;
            while end < bytes.len() && is_email_domain(bytes[end]) {
                end += 1;
            }
            while end > i + 1 && matches!(bytes[end - 1], b'.' | b',' | b';' | b')') {
                end -= 1;
            }
            if start < i && end > i + 3 {
                let candidate = &text[start..end];
                let domain = &text[i + 1..end];
                if domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') {
                    found.push((start, end, candidate));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn find_money(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut idx = 0;
    while idx < chars.len() {
        let (byte_pos, ch) = chars[idx];
        let cur = match ch {
            '$' => Some("USD"),
            '€' => Some("EUR"),
            '£' => Some("GBP"),
            '₹' => Some("INR"),
            _ => None,
        };
        if let Some(code) = cur {
            let num_start = byte_pos + ch.len_utf8();
            let mut end = num_start;
            let bytes = text.as_bytes();
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || bytes[end] == b'.' || bytes[end] == b',')
            {
                end += 1;
            }
            while end > num_start && matches!(bytes[end - 1], b'.' | b',') {
                end -= 1;
            }
            if end > num_start && !overlaps(byte_pos, end, consumed) {
                let cleaned = text[num_start..end].replace(',', "");
                if let Ok(val) = cleaned.parse::<f64>() {
                    found.push((
                        byte_pos,
                        end,
                        text[byte_pos..end].to_owned(),
                        format!("{val:.2} {code}"),
                    ));
                    while idx < chars.len() && chars[idx].0 < end {
                        idx += 1;
                    }
                    continue;
                }
            }
        }
        idx += 1;
    }

    // Suffix currency forms: "45 USD", "12.50 dollars", "20 bucks", "100 EUR"
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            let mut num_end = i;
            while num_end < bytes.len()
                && (bytes[num_end].is_ascii_digit()
                    || bytes[num_end] == b'.'
                    || bytes[num_end] == b',')
            {
                num_end += 1;
            }
            let mut ws = num_end;
            while ws < bytes.len() && bytes[ws] == b' ' {
                ws += 1;
            }
            let mut word_end = ws;
            while word_end < bytes.len() && bytes[word_end].is_ascii_alphabetic() {
                word_end += 1;
            }
            if word_end > ws {
                let word = text[ws..word_end].to_ascii_lowercase();
                let code = match word.as_str() {
                    "usd" | "dollar" | "dollars" | "buck" | "bucks" => Some("USD"),
                    "eur" | "euro" | "euros" => Some("EUR"),
                    "gbp" | "pound" | "pounds" => Some("GBP"),
                    "inr" | "rupee" | "rupees" => Some("INR"),
                    _ => None,
                };
                if let Some(code) = code
                    && !overlaps(start, word_end, consumed)
                    && !found.iter().any(|(s, e, _, _)| start < *e && word_end > *s)
                {
                    let cleaned = text[start..num_end].replace(',', "");
                    if let Ok(val) = cleaned.parse::<f64>() {
                        found.push((
                            start,
                            word_end,
                            text[start..word_end].to_owned(),
                            format!("{val:.2} {code}"),
                        ));
                        i = word_end;
                        continue;
                    }
                }
            }
            i = num_end;
        } else {
            i += 1;
        }
    }

    found.sort_by_key(|(s, _, _, _)| *s);
    found
}

fn resolve_anchor_datetime(tz: &str, now_iso: Option<&str>) -> DateTime {
    if let Some(iso) = now_iso
        && let Some(dt) = parse_iso_datetime_or_date(iso)
    {
        return dt;
    }
    if let Ok(zoned) = Zoned::now().in_tz(tz) {
        return zoned.datetime();
    }
    Zoned::now().datetime()
}

fn parse_iso_date_prefix(s: &str) -> Option<Date> {
    if s.len() < 10 {
        return None;
    }
    let y: i16 = s.get(0..4)?.parse().ok()?;
    if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let m: i8 = s.get(5..7)?.parse().ok()?;
    let d: i8 = s.get(8..10)?.parse().ok()?;
    Date::new(y, m, d).ok()
}

fn parse_iso_datetime_or_date(s: &str) -> Option<DateTime> {
    let date = parse_iso_date_prefix(s)?;
    if s.len() >= 16 && matches!(s.as_bytes().get(10), Some(b'T' | b' ')) {
        let hh: i8 = s.get(11..13)?.parse().ok()?;
        let mm: i8 = s.get(14..16)?.parse().ok()?;
        if let Ok(t) = Time::new(hh, mm, 0, 0) {
            return Some(date.to_datetime(t));
        }
    }
    Some(date.to_datetime(Time::new(9, 0, 0, 0).expect("valid time")))
}

fn find_dates_and_times(
    text: &str,
    anchor: DateTime,
    focus_date: Option<Date>,
    event_dt: Option<DateTime>,
    consumed: &[(usize, usize)],
) -> Vec<(usize, usize, String, String)> {
    let mut found: Vec<(usize, usize, String, String)> = Vec::new();
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();

    // ISO dates YYYY-MM-DD[THH:MM]
    let mut i = 0;
    while i + 10 <= bytes.len() {
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes[i + 4] == b'-'
            && bytes[i + 7] == b'-'
        {
            let mut end = i + 10;
            if end + 6 <= bytes.len()
                && bytes[end] == b'T'
                && bytes[end + 3] == b':'
                && bytes[end + 1].is_ascii_digit()
                && bytes[end + 2].is_ascii_digit()
                && bytes[end + 4].is_ascii_digit()
                && bytes[end + 5].is_ascii_digit()
            {
                end += 6;
            }
            if !overlaps(i, end, consumed) && parse_iso_date_prefix(&text[i..end]).is_some() {
                let raw = text[i..end].to_owned();
                found.push((i, end, raw.clone(), raw));
                i = end;
                continue;
            }
        }
        i += 1;
    }

    // Relative context shifts ("that day", "next day", "the next day", "N hours later", "N minutes later")
    let ref_date = event_dt
        .map(DateTime::date)
        .or(focus_date)
        .unwrap_or_else(|| anchor.date());
    let ref_dt = event_dt.unwrap_or_else(|| {
        focus_date.map_or(anchor, |d| {
            d.to_datetime(Time::new(9, 0, 0, 0).expect("valid time"))
        })
    });

    for (phrase, days_offset) in [
        ("the next day", 1i64),
        ("next day", 1i64),
        ("that day", 0i64),
        ("tomorrow", 1i64),
        ("yesterday", -1i64),
        ("today", 0i64),
    ] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(phrase) {
            let start = search_from + pos;
            let end = start + phrase.len();
            let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok
                && right_ok
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                let base = if phrase == "that day" || phrase.contains("next day") {
                    ref_date
                } else {
                    anchor.date()
                };
                if let Ok(resolved) = base.checked_add(days_offset.days()) {
                    found.push((
                        start,
                        end,
                        text[start..end].to_owned(),
                        resolved.to_string(),
                    ));
                }
            }
            search_from = end;
        }
    }

    // "N hours later" / "N minutes later" / "in N days"
    for (unit, multiplier_mins, is_days) in [
        ("hours later", 60i64, false),
        ("hour later", 60i64, false),
        ("minutes later", 1i64, false),
        ("minute later", 1i64, false),
        ("mins later", 1i64, false),
    ] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(unit) {
            let unit_start = pos + hit;
            let unit_end = unit_start + unit.len();
            let prefix = lower[..unit_start].trim_end();
            let num_start = prefix
                .rfind(|c: char| !c.is_ascii_digit())
                .map_or(0, |p| p + 1);
            if num_start < prefix.len()
                && let Ok(n) = prefix[num_start..].parse::<i64>()
                && !overlaps(num_start, unit_end, consumed)
                && !found
                    .iter()
                    .any(|(s, e, _, _)| num_start < *e && unit_end > *s)
            {
                let _ = is_days;
                if let Ok(shifted) = ref_dt.checked_add((n * multiplier_mins).minutes()) {
                    let norm = format!(
                        "{}T{:02}:{:02}",
                        shifted.date(),
                        shifted.hour(),
                        shifted.minute()
                    );
                    found.push((
                        num_start,
                        unit_end,
                        text[num_start..unit_end].to_owned(),
                        norm,
                    ));
                }
            }
            pos = unit_end;
        }
    }

    // "next <weekday>"
    for (name, wd) in [
        ("next monday", Weekday::Monday),
        ("next tuesday", Weekday::Tuesday),
        ("next wednesday", Weekday::Wednesday),
        ("next thursday", Weekday::Thursday),
        ("next friday", Weekday::Friday),
        ("next saturday", Weekday::Saturday),
        ("next sunday", Weekday::Sunday),
    ] {
        if let Some(start) = lower.find(name) {
            let end = start + name.len();
            if !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                let mut d = anchor.date();
                for step in 1..=7i64 {
                    if let Ok(cand) = d.checked_add(step.days())
                        && cand.weekday() == wd
                    {
                        d = cand;
                        break;
                    }
                }
                found.push((start, end, text[start..end].to_owned(), d.to_string()));
            }
        }
    }

    // Clock times like "3pm", "3:30 pm", "14:00"
    let mut ti = 0;
    while ti < bytes.len() {
        if bytes[ti].is_ascii_digit() && (ti == 0 || !bytes[ti - 1].is_ascii_alphanumeric()) {
            let start = ti;
            let mut p = ti;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            let hour_str = &text[start..p];
            let mut min_val = 0i8;
            let mut has_colon = false;
            if p < bytes.len() && bytes[p] == b':' {
                let mstart = p + 1;
                if mstart + 2 <= bytes.len()
                    && bytes[mstart].is_ascii_digit()
                    && bytes[mstart + 1].is_ascii_digit()
                    && let Ok(m) = text[mstart..mstart + 2].parse::<i8>()
                {
                    min_val = m;
                    p = mstart + 2;
                    has_colon = true;
                }
            }
            let mut ampm_p = p;
            while ampm_p < bytes.len() && bytes[ampm_p] == b' ' {
                ampm_p += 1;
            }
            let mut ampm = None;
            if ampm_p + 2 <= bytes.len() {
                let tag = text[ampm_p..ampm_p + 2].to_ascii_lowercase();
                if (tag == "am" || tag == "pm")
                    && (ampm_p + 2 == bytes.len() || !bytes[ampm_p + 2].is_ascii_alphanumeric())
                {
                    ampm = Some(tag);
                    p = ampm_p + 2;
                }
            }
            if (has_colon || ampm.is_some())
                && let Ok(mut hour) = hour_str.parse::<i8>()
            {
                if let Some(tag) = ampm {
                    if tag == "pm" && hour < 12 {
                        hour += 12;
                    } else if tag == "am" && hour == 12 {
                        hour = 0;
                    }
                }
                if (0..=23).contains(&hour)
                    && (0..=59).contains(&min_val)
                    && !overlaps(start, p, consumed)
                    && !found.iter().any(|(s, e, _, _)| start < *e && p > *s)
                {
                    found.push((
                        start,
                        p,
                        text[start..p].to_owned(),
                        format!("{ref_date}T{hour:02}:{min_val:02}"),
                    ));
                    ti = p;
                    continue;
                }
            }
            ti = p.max(ti + 1);
        } else {
            ti += 1;
        }
    }

    found.sort_by_key(|(s, _, _, _)| *s);
    found
}

fn find_phones(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] == b'+' || bytes[i] == b'(' || bytes[i].is_ascii_digit())
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let start = i;
            let mut end = i;
            let mut digits = 0usize;
            let mut has_sep = false;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_digit() {
                    digits += 1;
                    end += 1;
                } else if matches!(b, b'-' | b' ' | b'(' | b')' | b'.')
                    || (b == b'+' && end == start)
                {
                    if b != b'+' {
                        has_sep = true;
                    }
                    end += 1;
                } else {
                    break;
                }
            }
            while end > start && !bytes[end - 1].is_ascii_digit() {
                end -= 1;
            }
            let raw = &text[start..end];
            if (7..=15).contains(&digits)
                && (has_sep || raw.starts_with('+'))
                && !overlaps(start, end, consumed)
            {
                let mut norm = String::new();
                if raw.starts_with('+') {
                    norm.push('+');
                }
                for c in raw.chars() {
                    if c.is_ascii_digit() {
                        norm.push(c);
                    }
                }
                found.push((start, end, raw.to_owned(), norm));
                i = end;
                continue;
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    found
}

fn find_numbers(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            let mut end = i;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || bytes[end] == b'.' || bytes[end] == b',')
            {
                end += 1;
            }
            while end > start && matches!(bytes[end - 1], b'.' | b',') {
                end -= 1;
            }
            if !overlaps(start, end, consumed) {
                let num_clean = text[start..end].replace(',', "");
                if num_clean.parse::<f64>().is_ok() {
                    let mut full_end = end;
                    let mut unit = String::new();
                    let mut ws = end;
                    while ws < bytes.len() && bytes[ws] == b' ' {
                        ws += 1;
                    }
                    let mut wend = ws;
                    while wend < bytes.len()
                        && (bytes[wend].is_ascii_alphabetic() || bytes[wend] == b'%')
                    {
                        wend += 1;
                    }
                    if wend > ws {
                        let cand = text[ws..wend].to_ascii_lowercase();
                        if matches!(
                            cand.as_str(),
                            "km" | "mi"
                                | "miles"
                                | "mile"
                                | "min"
                                | "mins"
                                | "minutes"
                                | "hr"
                                | "hrs"
                                | "hour"
                                | "hours"
                                | "kg"
                                | "lb"
                                | "lbs"
                                | "days"
                                | "day"
                                | "ml"
                                | "oz"
                                | "%"
                        ) {
                            unit = cand;
                            full_end = wend;
                        }
                    }
                    let norm = if unit.is_empty() {
                        num_clean
                    } else {
                        format!("{num_clean} {unit}")
                    };
                    found.push((start, full_end, text[start..full_end].to_owned(), norm));
                    i = full_end;
                    continue;
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    found
}

struct DocEntry {
    id: String,
    app: String,
    tokens: Vec<String>,
    trigrams: BTreeSet<String>,
    is_guide: bool,
}

fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn char_trigrams(text: &str) -> BTreeSet<String> {
    let clean: Vec<char> = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let mut out = BTreeSet::new();
    if clean.len() < 3 {
        if !clean.is_empty() {
            out.insert(clean.into_iter().collect());
        }
        return out;
    }
    for win in clean.windows(3) {
        out.insert(win.iter().collect());
    }
    out
}

fn sif_vector(tokens: &[String], df: &BTreeMap<String, usize>, n_docs: usize) -> [f32; SIF_DIM] {
    let mut vec = [0.0f32; SIF_DIM];
    let n = (n_docs.max(1)) as f32;
    let a = 0.05f32;
    for tok in tokens {
        let freq = (*df.get(tok).unwrap_or(&1) as f32) / n;
        let weight = a / (a + freq);
        let hash = blake3::hash(tok.as_bytes());
        let bytes = hash.as_bytes();
        for dim in 0..SIF_DIM {
            let b = bytes[dim % 32];
            let bit = (b >> ((dim / 32) % 8)) & 1;
            let sign = if bit == 1 { 1.0f32 } else { -1.0f32 };
            vec[dim] += weight * sign;
        }
    }
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

fn cosine(a: &[f32; SIF_DIM], b: &[f32; SIF_DIM]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .max(0.0)
}

fn retrieve_top_candidates(
    user_text: &str,
    ocr_lines: &[String],
    state: &SessionState,
    catalog: &CatalogManifest,
) -> Vec<String> {
    let mut query_text = user_text.to_owned();
    for line in ocr_lines {
        query_text.push(' ');
        query_text.push_str(line);
    }
    let q_tokens = tokenize(&query_text);
    let q_trigrams = char_trigrams(&query_text);
    let lower_q = query_text.to_ascii_lowercase();

    let locker_intent = ["password", "passkey", "locker", "totp", "2fa", "secret"]
        .iter()
        .any(|kw| lower_q.contains(kw));

    let mut docs =
        Vec::with_capacity(catalog.actions.len() + catalog.reads.len() + catalog.guides.len());
    for a in &catalog.actions {
        let text = format!("{} {} {}", a.app, a.op, a.render_micro_card());
        docs.push(DocEntry {
            id: a.op.clone(),
            app: a.app.clone(),
            tokens: tokenize(&text),
            trigrams: char_trigrams(&text),
            is_guide: false,
        });
    }
    for r in &catalog.reads {
        let text = format!("{} {} {}", r.app, r.kind, r.render_micro_card());
        docs.push(DocEntry {
            id: r.kind.clone(),
            app: r.app.clone(),
            tokens: tokenize(&text),
            trigrams: char_trigrams(&text),
            is_guide: false,
        });
    }
    for g in &catalog.guides {
        let text = format!("{} {} {} {}", g.app, g.id, g.title, g.gloss);
        docs.push(DocEntry {
            id: g.id.clone(),
            app: g.app.clone(),
            tokens: tokenize(&text),
            trigrams: char_trigrams(&text),
            is_guide: true,
        });
    }

    if docs.is_empty() {
        return Vec::new();
    }

    let n_docs = docs.len();
    let mut df: BTreeMap<String, usize> = BTreeMap::new();
    let mut total_len = 0usize;
    for doc in &docs {
        total_len += doc.tokens.len();
        let uniq: BTreeSet<&String> = doc.tokens.iter().collect();
        for tok in uniq {
            *df.entry(tok.clone()).or_insert(0) += 1;
        }
    }
    let avg_dl = (total_len.max(1) as f32) / (n_docs as f32);
    let q_vec = sif_vector(&q_tokens, &df, n_docs);

    let k1 = 1.2f32;
    let b = 0.75f32;

    let mut scored: Vec<(f32, String)> = docs
        .iter()
        .map(|doc| {
            let dl = doc.tokens.len().max(1) as f32;
            let mut bm25 = 0.0f32;
            for qt in &q_tokens {
                let tf = doc.tokens.iter().filter(|t| *t == qt).count() as f32;
                if tf > 0.0 {
                    let df_t = *df.get(qt).unwrap_or(&0) as f32;
                    let idf = (((n_docs as f32) - df_t + 0.5) / (df_t + 0.5) + 1.0).ln();
                    bm25 += idf * (tf * (k1 + 1.0)) / (tf + k1 * (1.0 - b + b * (dl / avg_dl)));
                }
            }
            let bm25_norm = bm25 / (bm25 + 3.0);

            let inter = q_trigrams.intersection(&doc.trigrams).count() as f32;
            let union = q_trigrams.union(&doc.trigrams).count().max(1) as f32;
            let trigram = inter / union;

            let d_vec = sif_vector(&doc.tokens, &df, n_docs);
            let sif = cosine(&q_vec, &d_vec);

            let mut score = 0.45 * bm25_norm + 0.25 * trigram + 0.30 * sif;
            if state.scope_app.as_deref() == Some(doc.app.as_str()) {
                score += 0.12;
            }
            if locker_intent && doc.is_guide && doc.app == "locker" {
                score += 0.50;
            }
            (score, doc.id.clone())
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });

    let mut selected: Vec<String> = Vec::with_capacity(TOP_K_CANDIDATES);
    for (_, id) in scored.iter().take(TOP_K_CANDIDATES) {
        if !selected.contains(id) {
            selected.push(id.clone());
        }
    }

    // Sibling closure: pull structural companions for multi-step chains.
    let chain_cue = [
        "tag", "note", "guest", "invite", "remind", "star", "pin", "link", "with", "also", "and",
        "then",
    ]
    .iter()
    .any(|kw| lower_q.contains(kw));

    let seeds: Vec<String> = selected.iter().take(3).cloned().collect();
    let mut siblings_to_add = Vec::new();
    for seed in &seeds {
        for sib in catalog.siblings_for(seed) {
            if !selected.iter().any(|s| s == sib) && !siblings_to_add.iter().any(|s| s == sib) {
                siblings_to_add.push(sib.to_owned());
            }
        }
    }

    if chain_cue && !siblings_to_add.is_empty() {
        let keep = selected
            .len()
            .min(TOP_K_CANDIDATES.saturating_sub(siblings_to_add.len().min(3)));
        selected.truncate(keep);
        for sib in siblings_to_add.into_iter().take(3) {
            if selected.len() < TOP_K_CANDIDATES {
                selected.push(sib);
            }
        }
    } else {
        for sib in siblings_to_add {
            if selected.len() < TOP_K_CANDIDATES {
                selected.push(sib);
            }
        }
    }

    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_money_dates_relative_shifts_phones_emails_and_numbers() {
        let state = SessionState {
            date_focus: Some("2026-12-01".to_owned()),
            prev_money: vec!["19.99 USD".to_owned()],
            ..SessionState::default()
        };
        let focus = ScreenFocus {
            event_start_iso: Some("2026-12-01T14:00".to_owned()),
            ..ScreenFocus::default()
        };
        let g = PreGrounder::new().ground_with_catalog(
            "Email alex@example.com or call +1 (555) 123-4567 about $45.50, 2 hours later, 5 km",
            &["Receipt total $12.00".to_owned()],
            &state,
            compiled_manifest(),
            &[],
            Some(&focus),
            "UTC",
            Some("2026-12-01T09:00"),
        );

        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@em1" && v.normalized == "alex@example.com")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@p1" && v.normalized == "+15551234567")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m1" && v.normalized == "45.50 USD")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m2" && v.normalized == "12.00 USD")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m_prev1" && v.normalized == "19.99 USD")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.kind == ValueKind::Date && v.normalized == "2026-12-01T16:00")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.kind == ValueKind::Number && v.normalized == "5 km")
        );
    }

    #[test]
    fn links_homonyms_as_ambiguous_and_exact_full_name_as_exact() {
        let state = SessionState::default();
        let hits = vec![
            CeixHit {
                kind: "person".to_owned(),
                entity_id: "p1".to_owned(),
                title: "Alex Chen".to_owned(),
                exact: false,
            },
            CeixHit {
                kind: "person".to_owned(),
                entity_id: "p2".to_owned(),
                title: "Alex Rivera".to_owned(),
                exact: false,
            },
        ];
        let g = PreGrounder::new().ground_with_catalog(
            "Had coffee with Alex",
            &[],
            &state,
            compiled_manifest(),
            &hits,
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        assert_eq!(g.ambiguous.len(), 1);
        assert_eq!(g.ambiguous[0].handle, "@?1");
        assert_eq!(g.ambiguous[0].candidates.len(), 2);
        let rendered = g.render_dynamic_prompt();
        assert!(rendered.contains("@?1=alex[AMBIGUOUS: @e1, @e2]"));

        let g_exact = PreGrounder::new().ground_with_catalog(
            "Had coffee with Alex Chen",
            &[],
            &state,
            compiled_manifest(),
            &hits,
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        assert!(g_exact.ambiguous.is_empty());
        assert!(
            g_exact
                .entities
                .iter()
                .any(|e| e.title == "Alex Chen" && e.exact)
        );
    }
}
