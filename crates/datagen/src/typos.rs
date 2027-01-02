use crate::rng::SeededRng;

const ABBREVS: &[(&str, &str)] = &[
    ("tomorrow", "tmrw"),
    ("minutes", "mins"),
    ("minute", "min"),
    ("please", "pls"),
    ("appointment", "appt"),
    ("between", "btwn"),
    ("thanks", "thx"),
    ("through", "thru"),
    ("probably", "prob"),
    ("morning", "morn"),
    ("meeting", "mtg"),
    ("restaurant", "rest"),
    ("birthday", "bday"),
    ("information", "info"),
    ("message", "msg"),
    ("account", "acct"),
    ("transaction", "txn"),
    ("document", "doc"),
    ("schedule", "sched"),
    ("weekend", "wknd"),
    ("address", "addr"),
    ("calendar", "cal"),
    ("because", "bc"),
    ("about", "abt"),
    ("people", "ppl"),
    ("without", "w/o"),
];

const VOWELS: &[u8] = b"aeiou";

fn qwerty_neighbors(c: char) -> &'static [char] {
    match c.to_ascii_lowercase() {
        'q' => &['w', 'a'],
        'w' => &['q', 'e', 's'],
        'e' => &['w', 'r', 'd'],
        'r' => &['e', 't', 'f'],
        't' => &['r', 'y', 'g'],
        'y' => &['t', 'u', 'h'],
        'u' => &['y', 'i', 'j'],
        'i' => &['u', 'o', 'k'],
        'o' => &['i', 'p', 'l'],
        'p' => &['o', 'l'],
        'a' => &['q', 'w', 's', 'z'],
        's' => &['a', 'w', 'd', 'x'],
        'd' => &['s', 'e', 'f', 'c'],
        'f' => &['d', 'r', 'g', 'v'],
        'g' => &['f', 't', 'h', 'b'],
        'h' => &['g', 'y', 'j', 'n'],
        'j' => &['h', 'u', 'k', 'm'],
        'k' => &['j', 'i', 'l'],
        'l' => &['k', 'o', 'p'],
        'z' => &['a', 's', 'x'],
        'x' => &['z', 's', 'd', 'c'],
        'c' => &['x', 'd', 'f', 'v'],
        'v' => &['c', 'f', 'g', 'b'],
        'b' => &['v', 'g', 'h', 'n'],
        'n' => &['b', 'h', 'j', 'm'],
        'm' => &['n', 'j', 'k'],
        _ => &[],
    }
}

fn match_case(orig: char, repl: char) -> char {
    if orig.is_ascii_uppercase() {
        repl.to_ascii_uppercase()
    } else {
        repl
    }
}

fn is_protected_token(tok: &str) -> bool {
    let trimmed = tok.trim_matches(|c: char| matches!(c, ',' | '?' | '!' | ';'));
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.chars().any(|c| {
        c.is_ascii_digit()
            || matches!(
                c,
                '₹' | '$' | '€' | '£' | '%' | '@' | ':' | '/' | '.' | '+' | '-' | '_'
            )
    }) {
        return true;
    }
    let alpha_only = trimmed.chars().all(|c| c.is_ascii_alphabetic());
    !alpha_only || trimmed.len() < 4
}

fn is_quoted_span(text: &str, start: usize, end: usize) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in text.char_indices() {
        if idx >= start {
            break;
        }
        match ch {
            '\'' if !in_double => {
                let prev = text[..idx].chars().next_back();
                let next = text[idx + 1..].chars().next();
                let apostrophe = prev.is_some_and(|c| c.is_ascii_alphanumeric())
                    && next.is_some_and(|c| c.is_ascii_alphanumeric());
                if !apostrophe {
                    in_single = !in_single;
                }
            }
            '"' if !in_single => in_double = !in_double,
            _ => {}
        }
    }
    let _ = end;
    in_single || in_double
}

fn corrupt_word(word: &str, rng: &mut SeededRng) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    if let Some((_, abbrev)) = ABBREVS.iter().find(|(from, _)| *from == lower)
        && rng.gen_range(10) < 6
    {
        if word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            let mut chars = abbrev.chars();
            let head = chars.next()?.to_ascii_uppercase().to_string();
            return Some(format!("{head}{}", chars.as_str()));
        }
        return Some((*abbrev).to_owned());
    }
    let bytes = word.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    match rng.gen_range(4) {
        0 => {
            let pos = 1 + rng.gen_range(bytes.len() - 2);
            let ch = bytes[pos] as char;
            let nbrs = qwerty_neighbors(ch);
            if nbrs.is_empty() {
                return None;
            }
            let repl = match_case(ch, nbrs[rng.gen_range(nbrs.len())]);
            let mut out = word.to_owned();
            out.replace_range(pos..=pos, &repl.to_string());
            Some(out)
        }
        1 => {
            let pos = 1 + rng.gen_range(bytes.len() - 3);
            if bytes[pos].eq_ignore_ascii_case(&bytes[pos + 1]) {
                return None;
            }
            let mut out = bytes.to_vec();
            out.swap(pos, pos + 1);
            String::from_utf8(out).ok()
        }
        2 => {
            let mut drop_idx = None;
            for (i, &b) in bytes.iter().enumerate().take(bytes.len() - 1).skip(1) {
                if VOWELS.contains(&b.to_ascii_lowercase()) {
                    drop_idx = Some(i);
                    if rng.gen_range(2) == 0 {
                        break;
                    }
                }
            }
            let pos = drop_idx.unwrap_or(1 + rng.gen_range(bytes.len() - 2));
            let mut out = word.to_owned();
            out.remove(pos);
            Some(out)
        }
        _ => {
            let pos = 1 + rng.gen_range(bytes.len() - 2);
            let ch = bytes[pos] as char;
            let mut out = word.to_owned();
            out.insert(pos, ch);
            Some(out)
        }
    }
}

fn token_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(s) = start.take() {
                spans.push((s, idx));
            }
        } else if start.is_none() {
            start = Some(idx);
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

fn apply_one_typo(text: &str, rng: &mut SeededRng) -> Option<String> {
    let spans = token_spans(text);
    let mut eligible = Vec::new();
    for (s, e) in spans {
        let tok = &text[s..e];
        if is_protected_token(tok) || is_quoted_span(text, s, e) {
            continue;
        }
        let lead = tok.len()
            - tok
                .trim_start_matches(|c: char| !c.is_ascii_alphabetic())
                .len();
        let trail_trim = tok[lead..].trim_end_matches(|c: char| !c.is_ascii_alphabetic());
        let ws = s + lead;
        let we = ws + trail_trim.len();
        if trail_trim.len() >= 4 && trail_trim.is_ascii() {
            eligible.push((ws, we));
        }
    }
    if eligible.is_empty() {
        return None;
    }
    rng.shuffle(&mut eligible);
    for (ws, we) in eligible {
        let word = &text[ws..we];
        if let Some(mutated) = corrupt_word(word, rng)
            && mutated != word
        {
            let mut out = text.to_owned();
            out.replace_range(ws..we, &mutated);
            return Some(out);
        }
    }
    None
}

pub fn maybe_apply_typo(text: &str, is_train: bool, rng: &mut SeededRng) -> (String, bool) {
    let rate_pct = if is_train { 17 } else { 11 };
    if rng.gen_range(100) >= rate_pct {
        return (text.to_owned(), false);
    }
    let Some(mut cur) = apply_one_typo(text, rng) else {
        return (text.to_owned(), false);
    };
    if text.split_whitespace().count() >= 10
        && rng.gen_range(4) == 0
        && let Some(second) = apply_one_typo(&cur, rng)
    {
        cur = second;
    }
    (cur, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_numbers_currency_times_and_quoted_spans() {
        let mut rng = SeededRng::new(99);
        let sample = "Pay ₹1250 at 18:30 on 2026-06-15 for 'Kaveri Roasters' #2";
        for _ in 0..80 {
            let (out, _) = maybe_apply_typo(sample, true, &mut rng);
            assert!(out.contains("₹1250"), "{out}");
            assert!(out.contains("18:30"), "{out}");
            assert!(out.contains("2026-06-15"), "{out}");
            assert!(out.contains("'Kaveri Roasters'"), "{out}");
            assert!(out.contains("#2"), "{out}");
        }
    }

    #[test]
    fn deterministic_and_hits_target_rates() {
        let samples = [
            "check my groceries budget for november please",
            "remind me tomorrow morning to renew the apartment policy",
            "could you schedule a meeting with the dentist next friday",
            "how much did i spend on dining out this month",
        ];
        let mut r1 = SeededRng::new(12345);
        let mut r2 = SeededRng::new(12345);
        let mut train_hits = 0usize;
        let mut eval_hits = 0usize;
        for i in 0..400 {
            let src = samples[i % samples.len()];
            let (a, ha) = maybe_apply_typo(src, true, &mut r1);
            let (b, hb) = maybe_apply_typo(src, true, &mut r2);
            assert_eq!((&a, ha), (&b, hb));
            assert!(!a.trim().is_empty());
            if ha {
                train_hits += 1;
            }
        }
        let mut r3 = SeededRng::new(54321);
        for i in 0..400 {
            let (_, h) = maybe_apply_typo(samples[i % samples.len()], false, &mut r3);
            if h {
                eval_hits += 1;
            }
        }
        assert!((48..=92).contains(&train_hits), "train_hits={train_hits}");
        assert!((24..=68).contains(&eval_hits), "eval_hits={eval_hits}");
    }
}
