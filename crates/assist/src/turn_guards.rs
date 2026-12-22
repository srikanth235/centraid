use jiff::Zoned;
use jiff::civil::Date;

use crate::ast::{BoolExpr, DoStep, DoValue, RefTarget, SelectStmt, Statement, TableSelect};
use crate::manifest::CatalogManifest;
use crate::math::Decimal;
use crate::temporal::parse_month_name;
use crate::turn_eval::{eval_temporal_zoned, temporal_start_str};

pub(crate) fn strip_markdown_noise(text: &str) -> String {
    let cleaned = text
        .replace("\\(", "")
        .replace("\\)", "")
        .replace("\\[", "")
        .replace("\\]", "")
        .replace("$$", "");
    let mut lines: Vec<String> = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim_start();
        let no_heading = if trimmed.starts_with('#') {
            trimmed.trim_start_matches('#').trim_start()
        } else {
            line
        };
        let t = no_heading.trim();
        let is_empty_bullet = matches!(t, "-" | "*" | "•")
            || t.strip_suffix('.')
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if is_empty_bullet {
            continue;
        }
        let fixed = if no_heading.matches("**").count() % 2 == 1 {
            no_heading.replace("**", "")
        } else {
            no_heading.to_owned()
        };
        if fixed.trim().is_empty() && lines.last().is_some_and(|l| l.trim().is_empty()) {
            continue;
        }
        lines.push(fixed);
    }
    lines.join("\n").trim().to_owned()
}

pub(crate) fn explicit_kind_in_text(user_text: &str) -> Option<&'static str> {
    let words = normalize_spaced_words(user_text);
    let has = |needle: &str| words.contains(needle);
    if has(" note ") || has(" notes ") {
        Some("note")
    } else if has(" reminder ")
        || has(" reminders ")
        || has(" task ")
        || has(" tasks ")
        || has(" todo ")
        || has(" to do ")
    {
        Some("task")
    } else if has(" event ")
        || has(" events ")
        || has(" meeting ")
        || has(" meetings ")
        || has(" appointment ")
        || has(" appointments ")
    {
        Some("event")
    } else if has(" person ") || has(" people ") || has(" contact ") || has(" contacts ") {
        Some("person")
    } else if has(" document ") || has(" documents ") || has(" doc ") || has(" docs ") {
        Some("document")
    } else if has(" photo ") || has(" photos ") || has(" picture ") || has(" pictures ") {
        Some("photo")
    } else if has(" workout ") || has(" workouts ") || has(" run ") || has(" runs ") {
        Some("workout")
    } else if has(" account ") || has(" accounts ") {
        Some("account")
    } else if has(" transaction ") || has(" transactions ") {
        Some("transaction")
    } else {
        None
    }
}

pub(crate) fn strip_thinking(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("<think>") {
        out.push_str(&rest[..open]);
        let after = &rest[open + "<think>".len()..];
        if let Some(close) = after.find("</think>") {
            rest = &after[close + "</think>".len()..];
        } else {
            return out;
        }
    }
    out.push_str(&rest.replace("</think>", ""));
    out
}

pub(crate) fn is_bare_weekday(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" | "sunday"
    )
}

pub(crate) fn is_between_date_question(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    words.contains(" days between ") || words.contains(" how many days between ")
}

pub(crate) fn user_asks_all_time(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    words.contains(" in total ")
        || words.contains(" all time ")
        || words.contains(" overall ")
        || words.contains(" so far ")
        || words.contains(" ever ")
}

pub(crate) fn user_mentions_explicit_date(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    const DATE_WORDS: &[&str] = &[
        " today ",
        " tonight ",
        " tomorrow ",
        " yesterday ",
        " monday ",
        " tuesday ",
        " wednesday ",
        " thursday ",
        " friday ",
        " saturday ",
        " sunday ",
        " next week ",
        " this week ",
        " weekend ",
    ];
    DATE_WORDS.iter().any(|w| words.contains(w))
}

pub(crate) fn is_bare_hhmm(raw: &str) -> bool {
    let Some((h, m)) = raw.split_once(':') else {
        return false;
    };
    (1..=2).contains(&h.len())
        && m.len() == 2
        && h.bytes().all(|b| b.is_ascii_digit())
        && m.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn parse_human_amount_to_minor(raw: &str) -> Option<i64> {
    let mut num = String::new();
    let mut seen_dot = false;
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else if ch == '.' && !seen_dot && !num.is_empty() {
            num.push('.');
            seen_dot = true;
        } else if ch == ',' && !num.is_empty() && !seen_dot {
            continue;
        } else if !num.is_empty() {
            break;
        }
    }
    if num.is_empty() {
        return None;
    }
    let val = Decimal::parse(&num)?;
    let hundred = Decimal::parse("100")?;
    let scaled = val.checked_mul(hundred)?;
    let s = scaled.format_human().replace(',', "");
    let int_part = s.split('.').next()?;
    int_part.parse::<i64>().ok()
}

#[must_use]
pub fn strip_wiki_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        if let Some(close) = after.find("]]") {
            let inner = &after[..close];
            let shown = inner.split_once('|').map_or(inner, |(_, label)| label);
            out.push_str(shown);
            rest = &after[close + 2..];
        } else {
            out.push_str("[[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn user_asks_to_remove(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "remove",
        "delete",
        "drop",
        "clear",
        "take off",
        "cross off",
        "uncheck",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

pub(crate) fn classify_locker_secret_request(user_text: &str) -> Option<&'static str> {
    let words = normalize_spaced_words(user_text);
    let has = |needle: &str| words.contains(needle);
    let is_explanation = has(" what is a ")
        || has(" what is an ")
        || has(" what s a ")
        || has(" what s an ")
        || has(" explain ")
        || has(" how does ")
        || has(" difference between ")
        || has(" define ")
        || has(" what is locker ")
        || has(" what is the locker ");
    if is_explanation {
        return None;
    }
    let mentions_locker = has(" locker ");
    let has_entity_framing = has(" remind me ")
        || has(" reminder ")
        || has(" reminders ")
        || has(" task ")
        || has(" tasks ")
        || has(" todo ")
        || has(" to do ")
        || has(" note ")
        || has(" notes ")
        || has(" jot down ")
        || has(" document ")
        || has(" doc ")
        || has(" renewal ");
    if has_entity_framing && !mentions_locker {
        return None;
    }
    let has_secret_trigger = mentions_locker
        || has(" password ")
        || has(" passwords ")
        || has(" passcode ")
        || has(" passcodes ")
        || has(" bank login ")
        || has(" my login ")
        || has(" login credentials ")
        || has(" 2fa ")
        || has(" two factor ")
        || has(" totp ")
        || has(" otp ")
        || has(" recovery code ")
        || has(" recovery codes ")
        || has(" backup code ")
        || has(" backup codes ")
        || has(" api key ")
        || has(" secret key ")
        || has(" private key ")
        || has(" ssh key ")
        || has(" seed phrase ")
        || has(" pin code ")
        || has(" atm pin ")
        || has(" cvv ")
        || has(" ssn ")
        || has(" social security number ")
        || has(" master key ");
    if !has_secret_trigger {
        return None;
    }
    let is_create = has(" save ")
        || has(" store ")
        || has(" add ")
        || has(" create ")
        || has(" new password ")
        || has(" new login ");
    Some(if is_create {
        "locker.create"
    } else {
        "locker.wall"
    })
}

pub(crate) fn names_a_secret(user_text: &str) -> bool {
    normalized_words(user_text).iter().any(|word| {
        matches!(
            word.as_str(),
            "locker"
                | "vault"
                | "password"
                | "passwords"
                | "passcode"
                | "passcodes"
                | "passphrase"
                | "passphrases"
                | "login"
                | "logins"
                | "credential"
                | "credentials"
                | "secret"
                | "secrets"
                | "pin"
                | "pins"
                | "code"
                | "codes"
                | "key"
                | "keys"
                | "passport"
                | "passports"
                | "licence"
                | "licences"
                | "license"
                | "licenses"
                | "card"
                | "cards"
                | "token"
                | "tokens"
                | "otp"
                | "totp"
                | "2fa"
                | "cvv"
                | "ssn"
                | "secure"
                | "securely"
                | "safe"
                | "safely"
                | "export"
                | "wifi"
        )
    })
}

pub(crate) fn month_name_for_num(month: i8) -> &'static str {
    match month {
        1 => "january",
        2 => "february",
        3 => "march",
        4 => "april",
        5 => "may",
        6 => "june",
        7 => "july",
        8 => "august",
        9 => "september",
        10 => "october",
        11 => "november",
        12 => "december",
        _ => "january",
    }
}

pub(crate) fn unused_month(stmt: &Statement, months: &[i8], today: Date) -> Option<i8> {
    if !matches!(stmt, Statement::Select(_) | Statement::Eval(_)) {
        return None;
    }
    let text = stmt.to_string().to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let dates: Vec<&str> = text
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .collect();
    months.iter().copied().find(|month| {
        let numbered = format!("{month:02}");
        let named = words.iter().any(|w| parse_month_name(w) == Some(*month));
        let relative = words.windows(2).any(|pair| {
            let shift = match pair {
                ["this", "month"] => 0,
                ["last", "month"] => 11,
                ["next", "month"] => 1,
                _ => return false,
            };
            (today.month() - 1 + shift) % 12 + 1 == *month
        });
        let iso = dates.iter().any(|date| {
            let mut parts = date.split('-');
            parts.next().is_some_and(|year| year.len() == 4)
                && parts.next() == Some(numbered.as_str())
        });
        !(named || relative || iso)
    })
}

pub(crate) fn user_mentions_income(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "income"
                | "salary"
                | "paycheck"
                | "wage"
                | "wages"
                | "earned"
                | "received"
                | "refund"
                | "refunded"
                | "reimbursement"
                | "reimbursed"
                | "deposit"
                | "deposited"
                | "credited"
                | "bonus"
                | "dividend"
                | "cashback"
        )
    }) {
        return true;
    }
    normalize_spaced_words(user_text).contains(" got paid ")
}

pub(crate) fn is_external_send_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    if words.is_empty() {
        return false;
    }
    if matches!(
        words.first().map(String::as_str),
        Some("log" | "record" | "note" | "logged" | "recorded")
    ) || words.iter().any(|w| {
        matches!(
            w.as_str(),
            "remind" | "reminder" | "reminders" | "task" | "todo" | "logged" | "recorded"
        )
    }) {
        return false;
    }
    let lower = user_text.to_ascii_lowercase();
    if lower.contains("don't send") || lower.contains("do not send") {
        return false;
    }
    let tells_person = words.first().map(String::as_str) == Some("tell")
        && words.len() >= 3
        && !matches!(
            words.get(1).map(String::as_str),
            Some(
                "me" | "us"
                    | "about"
                    | "the"
                    | "a"
                    | "an"
                    | "what"
                    | "how"
                    | "why"
                    | "when"
                    | "where"
                    | "which"
                    | "if"
                    | "yourself"
            )
        );
    words
        .iter()
        .any(|w| matches!(w.as_str(), "send" | "email" | "dm" | "whatsapp" | "sms"))
        || matches!(
            words.first().map(String::as_str),
            Some("text" | "message" | "mail" | "reply")
        )
        || tells_person
        || lower.contains("send a message")
        || (lower.contains("text ") && words.iter().any(|w| w == "saying" || w == "that"))
}

pub(crate) fn is_compose_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    words.iter().any(|w| {
        matches!(
            w.as_str(),
            "draft"
                | "compose"
                | "translate"
                | "translation"
                | "rewrite"
                | "rephrase"
                | "paraphrase"
        )
    }) || (words.iter().any(|w| w == "write")
        && words.iter().any(|w| {
            matches!(
                w.as_str(),
                "message"
                    | "text"
                    | "email"
                    | "mail"
                    | "note"
                    | "letter"
                    | "reply"
                    | "apology"
                    | "invite"
                    | "invitation"
                    | "thank"
            )
        }))
}

pub(crate) fn is_capability_question(user_text: &str) -> bool {
    let words = normalize_spaced_words(user_text);
    words.contains(" what can you help ")
        || words.contains(" what can you do ")
        || words.contains(" how can you help ")
        || words.contains(" what do you do ")
        || words.contains(" what apps can ")
}

pub(crate) fn capability_summary(catalog: &CatalogManifest) -> String {
    let human_app = |app: &str| match app {
        "calendar" => "Calendar".to_owned(),
        "tasks" | "reminders" => "Reminders".to_owned(),
        "notes" => "Notes".to_owned(),
        "docs" | "documents" => "Documents".to_owned(),
        "people" => "People".to_owned(),
        "photos" => "Photos".to_owned(),
        "money" => "Money".to_owned(),
        "health" => "Health".to_owned(),
        "settings" => "Settings".to_owned(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    };
    let mut apps = Vec::new();
    for k in centraid_domain::chat::KINDS {
        if !k.app.is_empty() && k.app != "locker" {
            let name = human_app(k.app);
            if !name.is_empty() && !apps.contains(&name) {
                apps.push(name);
            }
        }
    }
    for g in &catalog.guides {
        if !g.app.is_empty() && g.app != "locker" {
            let name = human_app(&g.app);
            if !name.is_empty() && !apps.contains(&name) {
                apps.push(name);
            }
        }
    }
    let list = if apps.is_empty() {
        "Calendar, Reminders, Notes, Documents, People, Photos, Money, and Health".to_owned()
    } else if apps.len() == 1 {
        apps[0].clone()
    } else {
        let last = apps.pop().unwrap_or_default();
        format!("{}, and {last}", apps.join(", "))
    };
    format!(
        "I work on-device with your vault apps ({list}). I work offline, so I can't send external messages, upload files, or search the live web."
    )
}

pub(crate) fn normalize_spaced_words(text: &str) -> String {
    let mut padded = String::with_capacity(text.len() + 2);
    padded.push(' ');
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            padded.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            padded.push(' ');
            prev_space = true;
        }
    }
    if !prev_space {
        padded.push(' ');
    }
    padded
}

pub(crate) fn normalized_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub(crate) fn is_destructive_op(op: &str) -> bool {
    matches!(op, "entity.trash" | "entity.empty_trash")
        || op.ends_with(".cancel")
        || op.ends_with(".delete")
        || op.ends_with(".remove")
}

pub(crate) fn open_guide_is_grounded(guide_id: &str, user_text: &str) -> bool {
    let words = normalized_words(user_text);
    if guide_id.starts_with("locker.") {
        if !names_a_secret(user_text) {
            return false;
        }
        let mentions_locker = words.iter().any(|w| w == "locker");
        let mentions_other_entity = words.iter().any(|w| {
            matches!(
                w.as_str(),
                "note"
                    | "notes"
                    | "document"
                    | "documents"
                    | "doc"
                    | "docs"
                    | "reminder"
                    | "reminders"
                    | "task"
                    | "tasks"
            )
        });
        return mentions_locker || !mentions_other_entity;
    }
    match guide_id {
        "vault.restore" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "restore"
                    | "restoring"
                    | "recover"
                    | "recovery"
                    | "backup"
                    | "backups"
                    | "deleted"
                    | "trash"
            )
        }),
        "backup.troubleshoot" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "backup" | "backups" | "sync" | "syncing" | "gateway" | "sealed" | "troubleshoot"
            )
        }),
        "gateway.setup" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "gateway" | "pair" | "pairing" | "sync" | "syncing" | "server"
            )
        }),
        "privacy.local_first" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "privacy" | "private" | "local" | "offline" | "sovereign" | "encrypted"
            )
        }),
        "health.permissions" => words.iter().any(|w| {
            matches!(
                w.as_str(),
                "health"
                    | "permission"
                    | "permissions"
                    | "apple"
                    | "steps"
                    | "sleep"
                    | "workout"
                    | "workouts"
            )
        }),
        _ => true,
    }
}

pub(crate) fn touch_log_is_future_schedule(steps: &[DoStep], user_text: &str, now: &Zoned) -> bool {
    if !steps.iter().any(|s| s.op == "touch.log") {
        return false;
    }
    let has_future_when = steps.iter().filter(|s| s.op == "touch.log").any(|s| {
        s.args.iter().any(|(k, v)| {
            if !matches!(k.as_str(), "starts" | "ends" | "when") {
                return false;
            }
            let DoValue::At(raw) = v else {
                return false;
            };
            let Ok(eval) = eval_temporal_zoned(raw, now) else {
                return false;
            };
            let Some(day) = temporal_start_str(&eval)
                .get(..10)
                .and_then(|d| d.parse::<Date>().ok())
            else {
                return false;
            };
            day > now.date()
        })
    });
    if has_future_when {
        return true;
    }
    let spaced = normalize_spaced_words(user_text);
    let has_schedule_verb = spaced.contains(" schedule ")
        || spaced.contains(" book ")
        || spaced.contains(" set up ")
        || spaced.contains(" arrange ")
        || spaced.contains(" plan to ")
        || spaced.contains(" plan a ");
    let has_past_touch_verb = spaced.contains(" log ")
        || spaced.contains(" logged ")
        || spaced.contains(" record ")
        || spaced.contains(" recorded ")
        || spaced.contains(" met ")
        || spaced.contains(" called ")
        || spaced.contains(" spoke ")
        || spaced.contains(" texted ")
        || spaced.contains(" had ");
    has_schedule_verb && !has_past_touch_verb
}

fn collect_positive_filter_terms(stmt: &Statement, out: &mut Vec<String>) {
    fn walk_bool(expr: &BoolExpr, out: &mut Vec<String>) {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
                walk_bool(a, out);
                walk_bool(b, out);
            }
            BoolExpr::About(term) | BoolExpr::Ref(RefTarget::Name(term)) => {
                out.push(term.clone());
            }
            _ => {}
        }
    }
    fn walk_table(table: &TableSelect, out: &mut Vec<String>) {
        if let Some(filter) = &table.filter {
            walk_bool(filter, out);
        }
    }
    match stmt {
        Statement::Select(SelectStmt::Table(table)) => walk_table(table, out),
        Statement::Eval(prog) => {
            for table in &prog.bindings {
                walk_table(table, out);
            }
        }
        _ => {}
    }
}

fn significant_exclusion_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| {
            !w.is_empty()
                && !matches!(
                    w.as_str(),
                    "a" | "an" | "the" | "my" | "any" | "some" | "all"
                )
        })
        .collect()
}

pub(crate) fn conflicting_exclusion_term(stmt: &Statement, user_text: &str) -> Option<String> {
    let mut terms = Vec::new();
    collect_positive_filter_terms(stmt, &mut terms);
    if terms.is_empty() {
        return None;
    }

    let cleaned = user_text
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"")
        .to_lowercase();
    const CUES: &[&str] = &[
        "apart from ",
        "other than ",
        "except for ",
        "except ",
        "excluding ",
        "not counting ",
        "not including ",
        "besides ",
        "without ",
    ];
    let mut excluded_phrases: Vec<Vec<String>> = Vec::new();
    for cue in CUES {
        let mut search_from = 0usize;
        while let Some(rel) = cleaned[search_from..].find(cue) {
            let start = search_from + rel;
            let at_boundary = start == 0
                || cleaned[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_alphanumeric());
            if at_boundary {
                let tail = &cleaned[start + cue.len()..];
                let end = tail
                    .find([',', '.', ';', '?', '!', '\n'])
                    .unwrap_or(tail.len());
                let mut phrase = &tail[..end];
                for stop in [
                    " and ", " or ", " in ", " on ", " for ", " from ", " during ", " with ",
                    " this ", " last ", " next ", " that ", " to ",
                ] {
                    if let Some(pos) = phrase.find(stop) {
                        phrase = &phrase[..pos];
                    }
                }
                let toks = significant_exclusion_tokens(phrase);
                if !toks.is_empty() {
                    excluded_phrases.push(toks);
                }
            }
            search_from = start + cue.len();
        }
    }
    if excluded_phrases.is_empty() {
        return None;
    }

    for raw_term in terms {
        let term_toks = significant_exclusion_tokens(&raw_term);
        if term_toks.is_empty() {
            continue;
        }
        if excluded_phrases
            .iter()
            .any(|phrase_toks| term_toks.iter().all(|t| phrase_toks.contains(t)))
        {
            return Some(raw_term);
        }
    }
    None
}
