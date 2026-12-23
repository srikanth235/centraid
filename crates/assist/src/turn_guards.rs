use jiff::Zoned;
use jiff::civil::{Date, Weekday};

use crate::ast::{
    ArithOp, BoolExpr, CmpOp, DoStep, DoValue, EvalExpr, EvalProgram, PredValue, RefTarget,
    SelectStmt, Statement, TableSelect,
};
use crate::lex::LexedTurn;
use crate::manifest::CatalogManifest;
use crate::math::Decimal;
use crate::temporal::{
    DaySuffix, HolidayKind, PartOfDay, PeriodUnit, RelShift, TemporalSpec, parse_month_name,
};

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
    let secret_at = secret_position(&words)?;
    let states_value = states_a_value(user_text);
    let storing_verb = has(" save ")
        || has(" store ")
        || has(" make a note ")
        || has(" note down ")
        || has(" note that ")
        || has(" jot down ")
        || has(" write down ")
        || has(" remember ")
        || has(" keep ");
    let storing = states_value
        || (storing_verb
            && !has(" remind me ")
            && words.find(" with my ").is_some_and(|at| at < secret_at));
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
    if has_entity_framing && !mentions_locker && !storing {
        return None;
    }
    let is_create = storing
        || has(" save ")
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

const SECRET_PHRASES: [&str; 48] = [
    "locker",
    "password",
    "passwords",
    "passcode",
    "passcodes",
    "pw",
    "pwd",
    "bank login",
    "my login",
    "login credentials",
    "login code",
    "verification code",
    "security code",
    "2fa",
    "two factor",
    "totp",
    "otp",
    "recovery code",
    "recovery codes",
    "backup code",
    "backup codes",
    "api key",
    "secret key",
    "private key",
    "ssh key",
    "seed phrase",
    "card number",
    "bank pin",
    "my pin",
    "card pin",
    "atm pin",
    "debit pin",
    "pin number",
    "pin is",
    "pin for my",
    "pin of my",
    "cvv",
    "ssn",
    "social security number",
    "master key",
    "pin code",
    "wifi password",
    "wi fi password",
    "wifi passcode",
    "wifi code",
    "wi fi code",
    "wifi key",
    "wifi pin",
];

fn names_a_postcode(words: &str) -> bool {
    [
        " delivery ",
        " address ",
        " area ",
        " postal ",
        " courier ",
        " shipping ",
    ]
    .iter()
    .any(|w| words.contains(w))
        || words
            .split_whitespace()
            .any(|w| w.len() == 6 && w.bytes().all(|b| b.is_ascii_digit()))
}

fn secret_position(words: &str) -> Option<usize> {
    let phrase_hit = SECRET_PHRASES
        .iter()
        .filter(|phrase| **phrase != "pin code" || !names_a_postcode(words))
        .filter_map(|phrase| words.find(&format!(" {phrase} ")))
        .min();
    if phrase_hit.is_some() {
        return phrase_hit;
    }
    let wifi_pos = words.find(" wifi ").or_else(|| words.find(" wi fi "))?;
    let asks_wifi_secret = [
        " code ",
        " key ",
        " passcode ",
        " password ",
        " pin ",
        " login ",
        " connect ",
        " get on ",
    ]
    .iter()
    .any(|cue| words.contains(cue));
    let non_secret_wifi = [" bill ", " plan ", " router ", " speed "]
        .iter()
        .any(|cue| words.contains(cue));
    (asks_wifi_secret && !non_secret_wifi).then_some(wifi_pos)
}

fn states_a_value(user_text: &str) -> bool {
    let lower = user_text.to_lowercase();
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    let clean = |t: &str| t.trim_matches(|c: char| !c.is_alphanumeric()).to_owned();
    tokens.iter().enumerate().any(|(i, token)| {
        let word = clean(token);
        let names_secret = matches!(
            word.as_str(),
            "password" | "passcode" | "pw" | "pwd" | "pin" | "cvv" | "otp" | "code" | "key"
        ) || (word == "number" && i > 0 && clean(tokens[i - 1]) == "card");
        if !names_secret {
            return false;
        }
        let next = tokens.get(i + 1).map_or("", |t| *t);
        let after = tokens.get(i + 2).map_or(String::new(), |t| clean(t));
        let digits = |t: &str| {
            let t = clean(t);
            t.len() >= 3 && t.bytes().all(|b| b.is_ascii_digit())
        };
        digits(next)
            || (token.ends_with([':', '=']) && !next.is_empty())
            || (matches!(next, ":" | "=") && !after.is_empty())
            || (next == "is"
                && !matches!(
                    after.as_str(),
                    "" | "expiring"
                        | "expired"
                        | "wrong"
                        | "due"
                        | "changing"
                        | "not"
                        | "in"
                        | "on"
                        | "at"
                        | "the"
                        | "too"
                        | "still"
                ))
    })
}

pub(crate) fn names_a_secret(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    let pin_is_a_verb = spaced.contains(" pin this ") || names_a_postcode(&spaced);
    normalized_words(user_text).iter().any(|word| {
        if pin_is_a_verb && matches!(word.as_str(), "pin" | "code") {
            return false;
        }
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
                | "pw"
                | "pwd"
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
                | "salaries"
                | "paycheck"
                | "paychecks"
                | "payroll"
                | "wage"
                | "wages"
                | "earn"
                | "earned"
                | "earning"
                | "earnings"
                | "receive"
                | "received"
                | "inflow"
                | "inflows"
                | "refund"
                | "refunds"
                | "refunded"
                | "reimbursement"
                | "reimbursements"
                | "reimbursed"
                | "deposit"
                | "deposits"
                | "deposited"
                | "credited"
                | "bonus"
                | "bonuses"
                | "dividend"
                | "dividends"
                | "stipend"
                | "pension"
                | "commission"
                | "commissions"
                | "royalty"
                | "royalties"
                | "cashback"
        )
    }) {
        return true;
    }
    let spaced = normalize_spaced_words(user_text);
    spaced.contains(" got paid ")
        || spaced.contains(" take home ")
        || spaced.contains(" brought in ")
        || spaced.contains(" bring in ")
}

pub(crate) fn is_external_send_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    if words.is_empty() {
        return false;
    }
    if matches!(
        words.first().map(String::as_str),
        Some(
            "log"
                | "record"
                | "note"
                | "logged"
                | "recorded"
                | "mark"
                | "complete"
                | "finish"
                | "tick"
                | "check"
                | "delete"
                | "remove"
                | "rename"
                | "cancel"
                | "snooze"
                | "postpone"
                | "reschedule"
        )
    ) || matches!(
        words.last().map(String::as_str),
        Some("done" | "finished" | "completed" | "sorted")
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

pub(crate) fn ungrounded_temporal(
    stmt: &Statement,
    user_text: &str,
    ocr_lines: &[String],
    prev_stmt: Option<&str>,
    now: &Zoned,
) -> Option<String> {
    let mut raws = Vec::new();
    collect_temporals(stmt, &mut raws);
    if raws.is_empty() {
        return None;
    }
    let mut combined = user_text.to_owned();
    for line in ocr_lines {
        combined.push(' ');
        combined.push_str(line);
    }
    let spaced = normalize_spaced_words(&combined);
    let words = normalized_words(&combined);
    let prev_lower = prev_stmt.map(str::to_ascii_lowercase);
    for raw in raws {
        if prev_lower
            .as_deref()
            .is_some_and(|p| p.contains(&raw.to_ascii_lowercase()))
        {
            continue;
        }
        let Ok(spec) = TemporalSpec::parse(&raw) else {
            continue;
        };
        if !temporal_is_grounded(&spec, &words, &spaced, now.date()) {
            return Some(raw);
        }
    }
    None
}

fn collect_temporals(stmt: &Statement, out: &mut Vec<String>) {
    fn walk_bool(expr: &BoolExpr, out: &mut Vec<String>) {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
                walk_bool(a, out);
                walk_bool(b, out);
            }
            BoolExpr::During(raw) => out.push(raw.clone()),
            BoolExpr::Cmp {
                value: PredValue::At(raw),
                ..
            } => out.push(raw.clone()),
            _ => {}
        }
    }
    fn walk_table(t: &TableSelect, out: &mut Vec<String>) {
        if let Some(f) = &t.filter {
            walk_bool(f, out);
        }
    }
    fn walk_eval(e: &EvalExpr, out: &mut Vec<String>) {
        match e {
            EvalExpr::DateOf(raw) | EvalExpr::DaysIn(raw) => out.push(raw.clone()),
            EvalExpr::Weekday(inner)
            | EvalExpr::Sqrt(inner)
            | EvalExpr::Neg(inner)
            | EvalExpr::InUnit { expr: inner, .. } => walk_eval(inner, out),
            EvalExpr::Binary { left, right, .. } => {
                walk_eval(left, out);
                walk_eval(right, out);
            }
            _ => {}
        }
    }
    match stmt {
        Statement::Select(SelectStmt::FreeAt(raw)) => out.push(raw.clone()),
        Statement::Select(SelectStmt::Table(t)) => walk_table(t, out),
        Statement::Eval(prog) => {
            for t in &prog.bindings {
                walk_table(t, out);
            }
            walk_eval(&prog.expr, out);
        }
        Statement::Do(steps) => {
            for s in steps {
                for (_, val) in &s.args {
                    if let DoValue::At(raw) = val {
                        out.push(raw.clone());
                    } else if let DoValue::SelectIds(subq) = val {
                        walk_table(subq, out);
                    }
                }
            }
        }
        _ => {}
    }
}

fn fuzzy_word_eq(word: &str, target: &str) -> bool {
    if word == target {
        return true;
    }
    if target.len() < 5 || word.len() < 4 || !word.is_ascii() || !target.is_ascii() {
        return false;
    }
    let a = word.as_bytes();
    let b = target.as_bytes();
    if a[0] != b[0] || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let mut i = 0;
    let mut j = 0;
    while i < a.len() && j < b.len() && a[i] == b[j] {
        i += 1;
        j += 1;
    }
    if i == a.len() || j == b.len() {
        return true;
    }
    if a.len() == b.len() {
        if a[i + 1..] == b[j + 1..] {
            return true;
        }
        return i + 1 < a.len() && a[i] == b[j + 1] && a[i + 1] == b[j] && a[i + 2..] == b[j + 2..];
    }
    if a.len() > b.len() {
        a[i + 1..] == b[j..]
    } else {
        a[i..] == b[j + 1..]
    }
}

fn fuzzy_month_num(word: &str) -> Option<i8> {
    if let Some(m) = parse_month_name(word) {
        return Some(m);
    }
    const MONTHS: [(&str, i8); 9] = [
        ("january", 1),
        ("february", 2),
        ("march", 3),
        ("april", 4),
        ("august", 8),
        ("september", 9),
        ("october", 10),
        ("november", 11),
        ("december", 12),
    ];
    MONTHS
        .iter()
        .find(|(name, _)| fuzzy_word_eq(word, name))
        .map(|(_, m)| *m)
}

fn temporal_is_grounded(spec: &TemporalSpec, words: &[String], spaced: &str, today: Date) -> bool {
    let has = |needle: &str| spaced.contains(needle);
    let has_word = |w: &str| words.iter().any(|x| fuzzy_word_eq(x, w));
    match spec {
        TemporalSpec::Now
        | TemporalSpec::Today
        | TemporalSpec::Tomorrow
        | TemporalSpec::Focus
        | TemporalSpec::TimeOnly(_)
        | TemporalSpec::Rolling { .. } => true,
        TemporalSpec::Period {
            shift: RelShift::This,
            unit: PeriodUnit::Week | PeriodUnit::Month | PeriodUnit::Year,
        } => true,
        TemporalSpec::Period {
            unit: PeriodUnit::Weekend,
            shift,
        } => {
            let base_ok = has(" weekend ")
                || has(" weekends ")
                || has_word("saturday")
                || has_word("sunday")
                || has_word("sat")
                || has_word("sun");
            if !base_ok {
                return false;
            }
            match shift {
                RelShift::This => true,
                RelShift::Last => {
                    has_past_cue(spaced)
                        || has_word("earlier")
                        || has_word("previous")
                        || has_word("last")
                }
                RelShift::Next => !has_past_cue(spaced),
            }
        }
        TemporalSpec::Period {
            shift: RelShift::Last,
            unit,
        } => {
            let prev_month = (today.month() - 1 + 11) % 12 + 1;
            let prev_year = (today.year() - 1).to_string();
            has_past_cue(spaced)
                || (*unit == PeriodUnit::Month && has_month_num(words, prev_month))
                || (*unit == PeriodUnit::Year && has_word(&prev_year))
        }
        TemporalSpec::Period {
            shift: RelShift::Next,
            unit,
        } => {
            let next_month = (today.month() - 1 + 1) % 12 + 1;
            let next_year = (today.year() + 1).to_string();
            has_future_cue(spaced)
                || (*unit == PeriodUnit::Month && has_month_num(words, next_month))
                || (*unit == PeriodUnit::Year && has_word(&next_year))
        }
        TemporalSpec::Weekday { day, part, .. } => {
            weekday_in_words(*day, words)
                && part.is_none_or(|p| day_suffix_grounded(p, words, spaced))
        }
        TemporalSpec::DayNamedWithSuffix { suffix, .. } => {
            day_suffix_grounded(*suffix, words, spaced)
        }
        TemporalSpec::PartOfDayOnly(part) => part_of_day_grounded(*part, words, spaced),
        TemporalSpec::ExactDate(d) | TemporalSpec::ExactDateWithTime(d, _) => {
            if *d == today {
                return true;
            }
            let m_ok = has_month_num(words, d.month())
                || has_relative_month_matching(spaced, today.month(), d.month())
                || has_numeric_month_in_date(spaced, d.month());
            let d_ok = has_day_num(words, spaced, d.day())
                || has(" today ")
                || has(" tomorrow ")
                || has(" yesterday ")
                || has(" first ")
                || has(" last ")
                || has(" end of ");
            m_ok && d_ok
        }
        TemporalSpec::ExactYear(y) => {
            let ys = y.to_string();
            has_word(&ys)
                || has(" this year ")
                || has(" last year ")
                || has(" next year ")
                || has(" past year ")
                || has(" ytd ")
                || has_word("year")
        }
        TemporalSpec::MonthOnly { month, .. } | TemporalSpec::ExactMonth(_, month) => {
            has_month_num(words, *month)
                || has_relative_month_matching(spaced, today.month(), *month)
        }
        TemporalSpec::MonthDay { month, day, .. } => {
            (has_month_num(words, *month)
                || has_relative_month_matching(spaced, today.month(), *month)
                || has_numeric_month_in_date(spaced, *month))
                && has_day_num(words, spaced, *day)
        }
        TemporalSpec::DayOfMonth(day) => has_day_num(words, spaced, *day),
        TemporalSpec::Holiday { kind, .. } => holiday_grounded(*kind, words, spaced),
        TemporalSpec::Yesterday
        | TemporalSpec::DayBeforeYesterday
        | TemporalSpec::DayAfterTomorrow
        | TemporalSpec::LastNight
        | TemporalSpec::Tonight => match spec {
            TemporalSpec::Tonight => {
                has_word("tonight")
                    || has_word("night")
                    || has_word("evening")
                    || has_word("today")
                    || has_word("sleep")
                    || has_word("slept")
            }
            _ => {
                has_word("yesterday")
                    || has(" last night ")
                    || has_word("night")
                    || has_word("sleep")
                    || has_word("slept")
                    || has(" day before ")
                    || has(" day after ")
                    || has(" 2 days ")
                    || has(" two days ")
                    || has_word("previous")
                    || has_word("ago")
            }
        },
        TemporalSpec::Overdue => {
            has_word("overdue")
                || has_word("late")
                || has_word("missed")
                || has(" past due ")
                || has_word("behind")
                || has_word("pending")
                || has_word("backlog")
                || has_word("unfinished")
                || has_word("incomplete")
        }
    }
}

fn has_past_cue(spaced: &str) -> bool {
    [
        " last ",
        " past ",
        " previous ",
        " prior ",
        " earlier ",
        " ago ",
        " recent ",
        " recently ",
        " lately ",
    ]
    .iter()
    .any(|c| spaced.contains(c))
}

fn has_future_cue(spaced: &str) -> bool {
    [
        " next ",
        " upcoming ",
        " coming ",
        " later ",
        " future ",
        " soon ",
        " plan ",
        " due ",
    ]
    .iter()
    .any(|c| spaced.contains(c))
}

fn weekday_in_words(day: Weekday, words: &[String]) -> bool {
    let alts: &[&str] = match day {
        Weekday::Monday => &["monday", "mondays", "mon"],
        Weekday::Tuesday => &["tuesday", "tuesdays", "tue", "tues"],
        Weekday::Wednesday => &["wednesday", "wednesdays", "wed"],
        Weekday::Thursday => &["thursday", "thursdays", "thu", "thur", "thurs"],
        Weekday::Friday => &["friday", "fridays", "fri"],
        Weekday::Saturday => &["saturday", "saturdays", "sat"],
        Weekday::Sunday => &["sunday", "sundays", "sun"],
    };
    words
        .iter()
        .any(|w| alts.iter().any(|alt| fuzzy_word_eq(w, alt)))
}

fn day_suffix_grounded(suffix: DaySuffix, words: &[String], spaced: &str) -> bool {
    match suffix {
        DaySuffix::Time(_) => true,
        DaySuffix::Part(part) => part_of_day_grounded(part, words, spaced),
    }
}

fn part_of_day_grounded(part: PartOfDay, words: &[String], spaced: &str) -> bool {
    let matches_any = |alts: &[&str]| {
        words
            .iter()
            .any(|w| alts.iter().any(|alt| fuzzy_word_eq(w, alt)))
    };
    match part {
        PartOfDay::Morning => matches_any(&["morning", "mornings", "am", "breakfast"]),
        PartOfDay::Afternoon => matches_any(&["afternoon", "afternoons", "lunch", "pm"]),
        PartOfDay::Evening => matches_any(&["evening", "evenings", "dinner", "pm"]),
        PartOfDay::Night => {
            matches_any(&["night", "nights", "tonight", "sleep", "slept", "bed"])
                || spaced.contains(" last night ")
        }
    }
}

fn has_month_num(words: &[String], month: i8) -> bool {
    words.iter().any(|w| fuzzy_month_num(w) == Some(month))
}

fn has_relative_month_matching(spaced: &str, current_month: i8, target_month: i8) -> bool {
    let prev = (current_month - 1 + 11) % 12 + 1;
    let next = (current_month - 1 + 1) % 12 + 1;
    (target_month == current_month && spaced.contains(" this month "))
        || (target_month == prev
            && (spaced.contains(" last month ")
                || spaced.contains(" past month ")
                || spaced.contains(" previous month ")))
        || (target_month == next && spaced.contains(" next month "))
}

fn has_numeric_month_in_date(spaced: &str, month: i8) -> bool {
    let m = month.to_string();
    let m2 = format!("{month:02}");
    spaced.split_whitespace().any(|w| w == m || w == m2)
}

fn has_day_num(words: &[String], spaced: &str, day: i8) -> bool {
    let d_str = day.to_string();
    let d2 = format!("{day:02}");
    let ord = match day {
        1 => Some("first"),
        2 => Some("second"),
        3 => Some("third"),
        4 => Some("fourth"),
        5 => Some("fifth"),
        6 => Some("sixth"),
        7 => Some("seventh"),
        8 => Some("eighth"),
        9 => Some("ninth"),
        10 => Some("tenth"),
        11 => Some("eleventh"),
        12 => Some("twelfth"),
        13 => Some("thirteenth"),
        14 => Some("fourteenth"),
        15 => Some("fifteenth"),
        16 => Some("sixteenth"),
        17 => Some("seventeenth"),
        18 => Some("eighteenth"),
        19 => Some("nineteenth"),
        20 => Some("twentieth"),
        30 => Some("thirtieth"),
        _ => None,
    };
    let compound_ord = match day {
        21 => Some(" twenty first "),
        22 => Some(" twenty second "),
        23 => Some(" twenty third "),
        24 => Some(" twenty fourth "),
        25 => Some(" twenty fifth "),
        26 => Some(" twenty sixth "),
        27 => Some(" twenty seventh "),
        28 => Some(" twenty eighth "),
        29 => Some(" twenty ninth "),
        31 => Some(" thirty first "),
        _ => None,
    };
    if ord.is_some_and(|o| words.iter().any(|w| w == o))
        || compound_ord.is_some_and(|co| spaced.contains(co))
    {
        return true;
    }
    words.iter().any(|w| {
        let stripped = ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|suf| w.strip_suffix(suf))
            .unwrap_or(w.as_str());
        stripped == d_str || stripped == d2
    })
}

fn holiday_grounded(kind: HolidayKind, words: &[String], spaced: &str) -> bool {
    let has_word = |w: &str| words.iter().any(|x| x == w);
    match kind {
        HolidayKind::Christmas => {
            has_word("christmas")
                || has_word("xmas")
                || (has_month_num(words, 12) && has_day_num(words, spaced, 25))
        }
        HolidayKind::ChristmasEve => {
            spaced.contains(" christmas eve ")
                || spaced.contains(" xmas eve ")
                || (has_month_num(words, 12) && has_day_num(words, spaced, 24))
        }
        HolidayKind::NewYear => {
            spaced.contains(" new year ")
                || spaced.contains(" new years ")
                || spaced.contains(" nye ")
                || (has_month_num(words, 1) && has_day_num(words, spaced, 1))
                || (has_month_num(words, 12) && has_day_num(words, spaced, 31))
        }
        HolidayKind::NewYearsEve => {
            spaced.contains(" new year ")
                || spaced.contains(" new years ")
                || spaced.contains(" nye ")
                || (has_month_num(words, 12) && has_day_num(words, spaced, 31))
        }
        HolidayKind::ValentinesDay => {
            has_word("valentine")
                || has_word("valentines")
                || has_word("fourteenth")
                || has_word("14th")
                || has_word("14")
        }
    }
}

pub(crate) fn unsupported_negation_or_missing_field(stmt: &Statement, user_text: &str) -> bool {
    fn has_ne(expr: &BoolExpr) -> bool {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => has_ne(a) || has_ne(b),
            BoolExpr::Cmp { op: CmpOp::Ne, .. } => true,
            _ => false,
        }
    }
    let filters_have_ne = match stmt {
        Statement::Select(SelectStmt::Table(t)) => t.filter.as_ref().is_some_and(has_ne),
        Statement::Eval(prog) if !prog.bindings.is_empty() => prog
            .bindings
            .iter()
            .any(|t| t.filter.as_ref().is_some_and(has_ne)),
        _ => return false,
    };
    if filters_have_ne {
        return false;
    }
    let cleaned = user_text
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"")
        .to_lowercase();
    let padded = format!(" {cleaned} ");
    const EXCLUSION_CUES: &[&str] = &[
        " apart from ",
        " other than ",
        " except for ",
        " except ",
        " excluding ",
        " not counting ",
        " not including ",
    ];
    const MISSING_FIELD_CUES: &[&str] = &[
        "without a due date",
        "without due date",
        "no due date",
        "without a phone",
        "without phone",
        "without an email",
        "without email",
        "without a category",
        "uncategorized",
        "untagged",
        "with no due",
        "with no phone",
        "with no email",
        "with no tag",
        "with no category",
    ];
    EXCLUSION_CUES.iter().any(|c| padded.contains(c))
        || MISSING_FIELD_CUES.iter().any(|c| cleaned.contains(c))
}

pub(crate) fn unsupported_open_date_range(stmt: &Statement, user_text: &str) -> bool {
    fn has_during(expr: &BoolExpr) -> bool {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => has_during(a) || has_during(b),
            BoolExpr::During(_) => true,
            _ => false,
        }
    }
    let uses_during = match stmt {
        Statement::Select(SelectStmt::Table(t)) => t.filter.as_ref().is_some_and(has_during),
        Statement::Eval(prog) if !prog.bindings.is_empty() => prog
            .bindings
            .iter()
            .any(|t| t.filter.as_ref().is_some_and(has_during)),
        _ => return false,
    };
    if !uses_during {
        return false;
    }
    let spaced = normalize_spaced_words(user_text);
    if [
        " days since ",
        " weeks since ",
        " months since ",
        " how long since ",
        " long since ",
    ]
    .iter()
    .any(|c| spaced.contains(c))
    {
        return false;
    }
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let is_anchor = |w: &str| {
        parse_month_name(w).is_some()
            || (w.len() == 4
                && w.bytes().all(|b| b.is_ascii_digit())
                && w.parse::<u16>().is_ok_and(|y| (1900..=2099).contains(&y)))
            || matches!(
                w,
                "monday"
                    | "tuesday"
                    | "wednesday"
                    | "thursday"
                    | "friday"
                    | "saturday"
                    | "sunday"
                    | "last"
                    | "yesterday"
            )
    };
    for (idx, w) in words.iter().enumerate() {
        if *w == "since"
            && let Some(next) = words.get(idx + 1)
            && is_anchor(next)
        {
            return true;
        }
        if *w == "from"
            && let Some(anchor) = words.get(idx + 1)
            && is_anchor(anchor)
            && words
                .get(idx + 2)
                .is_some_and(|n| matches!(*n, "onwards" | "onward"))
        {
            return true;
        }
    }
    false
}

pub(crate) fn ungrounded_daily_rate(prog: &EvalProgram, user_text: &str) -> bool {
    fn divides_by_days_in(expr: &EvalExpr) -> bool {
        match expr {
            EvalExpr::Binary {
                op: ArithOp::Div,
                right,
                ..
            } => matches!(right.as_ref(), EvalExpr::DaysIn(_)),
            EvalExpr::Sqrt(inner)
            | EvalExpr::Neg(inner)
            | EvalExpr::Weekday(inner)
            | EvalExpr::InUnit { expr: inner, .. } => divides_by_days_in(inner),
            EvalExpr::Binary { left, right, .. } => {
                divides_by_days_in(left) || divides_by_days_in(right)
            }
            _ => false,
        }
    }
    if !divides_by_days_in(&prog.expr) {
        return false;
    }
    let spaced = normalize_spaced_words(user_text);
    let has_daily = [
        " per day ",
        " a day ",
        " daily ",
        " each day ",
        " every day ",
    ]
    .iter()
    .any(|c| spaced.contains(c));
    if has_daily {
        return false;
    }
    let has_non_daily = [
        " each month ",
        " per month ",
        " monthly ",
        " a month ",
        " each week ",
        " per week ",
        " weekly ",
        " a week ",
        " per year ",
        " yearly ",
        " annual ",
        " annually ",
    ]
    .iter()
    .any(|c| spaced.contains(c));
    if has_non_daily {
        return true;
    }
    let queries_transactions = prog.bindings.iter().any(|b| b.table == "transactions");
    let has_avg = spaced.contains(" average ") || spaced.contains(" avg ");
    queries_transactions && !has_avg
}

pub(crate) fn ungrounded_health_metric(
    stmt: &Statement,
    user_text: &str,
    prev_stmt: Option<&str>,
) -> bool {
    if prev_stmt.is_some_and(|p| p.contains("daily_figures")) {
        return false;
    }
    fn collect_metrics(expr: &BoolExpr, out: &mut Vec<String>) {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
                collect_metrics(a, out);
                collect_metrics(b, out);
            }
            BoolExpr::Cmp {
                column,
                value: PredValue::Str(v),
                ..
            } if column == "metric" => {
                if !out.contains(v) {
                    out.push(v.clone());
                }
            }
            _ => {}
        }
    }
    let mut metrics = Vec::new();
    match stmt {
        Statement::Select(SelectStmt::Table(t)) if t.table == "daily_figures" => {
            if let Some(f) = &t.filter {
                collect_metrics(f, &mut metrics);
            }
        }
        Statement::Eval(prog) => {
            for b in &prog.bindings {
                if b.table == "daily_figures"
                    && let Some(f) = &b.filter
                {
                    collect_metrics(f, &mut metrics);
                }
            }
        }
        _ => return false,
    }
    if metrics.is_empty() {
        return false;
    }
    let words = normalized_words(user_text);
    let has_any = |cues: &[&str]| {
        words
            .iter()
            .any(|w| cues.iter().any(|cue| fuzzy_word_eq(w, cue)))
    };
    let has_general = has_any(&[
        "health", "fitness", "figure", "figures", "metric", "metrics", "vitals",
    ]);
    if metrics.len() > 2
        && !has_any(&["all", "summary", "overview", "health", "figures", "metrics"])
    {
        return true;
    }
    if has_general {
        return false;
    }
    metrics.iter().any(|metric| {
        let cues: &[&str] = match metric.as_str() {
            "steps" => &["step", "steps", "walk", "walked", "walking", "pedometer"],
            "sleep_min" => &[
                "sleep", "slept", "sleeping", "bed", "nap", "rest", "rested", "night", "hours",
            ],
            "active_energy_kcal" => &[
                "calorie", "calories", "kcal", "energy", "burn", "burned", "active",
            ],
            "exercise_min" => &[
                "exercise",
                "exercised",
                "workout",
                "workouts",
                "active",
                "training",
                "move",
                "moving",
                "minutes",
            ],
            "resting_hr_bpm" => &["heart", "hr", "rhr", "bpm", "pulse", "resting"],
            "weight_kg" => &[
                "weight", "weigh", "weighed", "kg", "lb", "lbs", "pound", "pounds", "bmi", "scale",
            ],
            _ => return false,
        };
        !has_any(cues)
    })
}

pub(crate) fn ungrounded_money_flow(
    stmt: &Statement,
    user_text: &str,
    prev_stmt: Option<&str>,
) -> bool {
    if prev_stmt.is_some_and(|p| p.contains("transactions")) {
        return false;
    }
    fn expr_flow_and_about(expr: &BoolExpr, flows: &mut Vec<String>, has_about: &mut bool) {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
                expr_flow_and_about(a, flows, has_about);
                expr_flow_and_about(b, flows, has_about);
            }
            BoolExpr::Cmp {
                column,
                value: PredValue::Str(v),
                ..
            } if column == "flow" => flows.push(v.clone()),
            BoolExpr::About(_) => *has_about = true,
            _ => {}
        }
    }
    let mentions_income = user_mentions_income(user_text);
    let spaced = normalize_spaced_words(user_text);
    let words = normalized_words(user_text);
    let has_spending_alloc = [
        " went to ",
        " spent on ",
        " spending ",
        " toward ",
        " towards ",
    ]
    .iter()
    .any(|c| spaced.contains(c));
    let has_spending_cue = spaced.contains(" went to ")
        || words.iter().any(|w| {
            matches!(
                w.as_str(),
                "spend"
                    | "spent"
                    | "spending"
                    | "paid"
                    | "pay"
                    | "cost"
                    | "costs"
                    | "bought"
                    | "buy"
                    | "purchase"
                    | "purchases"
                    | "expense"
                    | "expenses"
                    | "bill"
                    | "bills"
                    | "rent"
                    | "groceries"
                    | "food"
                    | "coffee"
                    | "taxi"
                    | "net"
                    | "save"
                    | "saved"
                    | "savings"
                    | "left"
            )
        });

    match stmt {
        Statement::Select(SelectStmt::Table(t)) if t.table == "transactions" => {
            let Some(f) = &t.filter else {
                return false;
            };
            let mut flows = Vec::new();
            let mut has_about = false;
            expr_flow_and_about(f, &mut flows, &mut has_about);
            let wants_income = flows.iter().any(|v| v == "income" || v == "inflow");
            let wants_spending = flows.iter().any(|v| v == "spending" || v == "outflow");
            (wants_income && !mentions_income)
                || (wants_spending && mentions_income && !has_spending_cue)
        }
        Statement::Eval(prog) => {
            let txn_bindings: Vec<&TableSelect> = prog
                .bindings
                .iter()
                .filter(|b| b.table == "transactions")
                .collect();
            if txn_bindings.is_empty() {
                return false;
            }
            for b in &txn_bindings {
                let Some(f) = &b.filter else {
                    continue;
                };
                let mut flows = Vec::new();
                let mut has_about = false;
                expr_flow_and_about(f, &mut flows, &mut has_about);
                let wants_income = flows.iter().any(|v| v == "income" || v == "inflow");
                if wants_income && !mentions_income {
                    return true;
                }
                if txn_bindings.len() >= 2 && has_about && wants_income && has_spending_alloc {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

pub(crate) fn write_has_mutation_cue(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    const SINGLE_CUES: &[&str] = &[
        "add",
        "added",
        "create",
        "created",
        "make",
        "new",
        "log",
        "logged",
        "record",
        "recorded",
        "save",
        "saved",
        "store",
        "keep",
        "remember",
        "remind",
        "note",
        "jot",
        "write",
        "schedule",
        "book",
        "booked",
        "plan",
        "set",
        "move",
        "reschedule",
        "push",
        "shift",
        "snooze",
        "postpone",
        "delay",
        "defer",
        "bump",
        "extend",
        "change",
        "modify",
        "alter",
        "update",
        "edit",
        "rename",
        "replace",
        "reset",
        "raise",
        "lower",
        "increase",
        "decrease",
        "mark",
        "complete",
        "finish",
        "done",
        "check",
        "tick",
        "untick",
        "uncheck",
        "toggle",
        "append",
        "prepend",
        "put",
        "insert",
        "delete",
        "remove",
        "trash",
        "cancel",
        "drop",
        "clear",
        "archive",
        "unarchive",
        "star",
        "unstar",
        "pin",
        "unpin",
        "flag",
        "unflag",
        "tag",
        "untag",
        "link",
        "unlink",
        "merge",
        "transfer",
        "reopen",
        "restore",
        "undo",
        "paid",
        "pay",
        "spent",
        "bought",
        "buy",
        "earned",
        "received",
        "deposited",
        "deposit",
        "withdraw",
        "credited",
        "refund",
        "reimburse",
        "lend",
        "borrow",
        "budget",
        "cap",
        "limit",
        "met",
        "called",
        "spoke",
        "talked",
        "chatted",
        "texted",
        "emailed",
        "visited",
        "ran",
        "walked",
        "cycled",
        "biked",
        "swam",
        "lifted",
        "slept",
        "weigh",
        "weighed",
        "measure",
        "measured",
        "ate",
        "drank",
        "fix",
        "correct",
        "adjust",
        "assign",
        "invite",
        "split",
        "start",
        "stop",
        "pause",
        "resume",
        "enable",
        "disable",
        "turn",
        "enter",
        "track",
        "capture",
        "categorize",
        "categorise",
        "reconcile",
        "settle",
        "duplicate",
        "copy",
        "swap",
        "flip",
    ];
    if words
        .iter()
        .any(|w| SINGLE_CUES.iter().any(|cue| fuzzy_word_eq(w, cue)))
    {
        return true;
    }
    let spaced = normalize_spaced_words(user_text);
    const PHRASE_CUES: &[&str] = &[
        " caught up ",
        " hung out ",
        " worked out ",
        " follow up ",
        " catch up ",
        " hold on ",
    ];
    PHRASE_CUES.iter().any(|p| spaced.contains(p))
}

pub(crate) fn user_asks_for_destructive(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    const SINGLE_CUES: &[&str] = &[
        "delete",
        "remove",
        "trash",
        "cancel",
        "drop",
        "clear",
        "erase",
        "wipe",
        "discard",
        "rid",
        "unschedule",
        "scratch",
        "empty",
        "purge",
        "uncheck",
        "untick",
        "forget",
    ];
    if words.iter().any(|w| SINGLE_CUES.contains(&w.as_str())) {
        return true;
    }
    let lower = user_text
        .replace(['\u{2018}', '\u{2019}'], "'")
        .to_ascii_lowercase();
    [
        "call off",
        "cross off",
        "take off",
        "clean out",
        "no longer",
        "never mind",
        "don't need",
        "dont need",
    ]
    .iter()
    .any(|p| lower.contains(p))
}

fn looks_like_phone(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() == 4 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    let mut digits = 0usize;
    let mut phone_chars = 0usize;
    let mut total = 0usize;
    for ch in trimmed.chars() {
        total += 1;
        if ch.is_ascii_digit() {
            digits += 1;
            phone_chars += 1;
        } else if matches!(ch, ' ' | '+' | '-' | '(' | ')' | '.') {
            phone_chars += 1;
        }
    }
    digits >= 7 && total > 0 && phone_chars * 100 >= total * 85
}

fn looks_like_email(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.contains(' ') {
        return false;
    }
    trimmed
        .split_once('@')
        .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'))
}

fn text_has_phone_span(user_text: &str) -> bool {
    let mut digits = 0usize;
    let mut groups = 0usize;
    let mut cur_digits = 0usize;
    for ch in user_text.chars() {
        if ch.is_ascii_digit() {
            cur_digits += 1;
            digits += 1;
        } else if matches!(ch, ' ' | '-' | '(' | ')' | '+' | '.') {
            if cur_digits > 0 {
                groups += 1;
                cur_digits = 0;
            }
        } else {
            if digits >= 9 || (digits >= 7 && groups >= 2) {
                return true;
            }
            digits = 0;
            groups = 0;
            cur_digits = 0;
        }
    }
    if cur_digits > 0 {
        groups += 1;
    }
    digits >= 9 || (digits >= 7 && groups >= 2)
}

pub(crate) fn has_slot_type_mismatch(steps: &[DoStep], user_text: &str, lexed: &LexedTurn) -> bool {
    const NON_CONTACT_SLOTS: &[&str] = &[
        "department",
        "role",
        "org",
        "nickname",
        "prefix",
        "suffix",
        "given",
        "middle",
        "family",
        "met",
        "location",
        "category",
    ];
    for step in steps {
        for (k, v) in &step.args {
            if NON_CONTACT_SLOTS.contains(&k.as_str())
                && let DoValue::Str(s) = v
                && (looks_like_phone(s) || looks_like_email(s))
            {
                return true;
            }
        }
    }
    let has_person_add = steps.iter().any(|s| s.op == "person.add");
    let has_save_contact = steps.iter().any(|s| s.op == "person.save_contact_point");
    let mentions_contact_detail =
        !lexed.phones.is_empty() || !lexed.emails.is_empty() || text_has_phone_span(user_text);
    has_person_add && !has_save_contact && mentions_contact_detail
}

pub(crate) fn is_schema_attribute_term(kind: &str, term: &str) -> bool {
    let norm = normalize_spaced_words(term).trim().to_owned();
    const UNIVERSAL: &[&str] = &[
        "all",
        "recent",
        "latest",
        "pinned",
        "starred",
        "recurring",
        "repeating",
    ];
    if UNIVERSAL.contains(&norm.as_str()) {
        return true;
    }
    match kind {
        "task" => matches!(
            norm.as_str(),
            "important"
                | "urgent"
                | "critical"
                | "high priority"
                | "top priority"
                | "priority"
                | "overdue"
                | "late"
                | "open"
                | "completed"
                | "done"
                | "finished"
                | "pending"
                | "unticked"
                | "unchecked"
                | "remaining"
        ),
        "event" => matches!(
            norm.as_str(),
            "first"
                | "first event"
                | "next"
                | "next event"
                | "last"
                | "last event"
                | "upcoming"
                | "busy"
                | "free"
                | "all day"
        ),
        "transaction" => matches!(
            norm.as_str(),
            "biggest"
                | "largest"
                | "cheapest"
                | "smallest"
                | "priciest"
                | "expensive"
                | "most"
                | "least"
                | "spending"
                | "spent"
                | "income"
                | "earned"
                | "subscription"
                | "subscriptions"
        ),
        "person" => matches!(
            norm.as_str(),
            "reconnect"
                | "birthday"
                | "birthdays"
                | "phone"
                | "email"
                | "number"
                | "address"
                | "contact"
                | "contacts"
        ),
        "note" => matches!(norm.as_str(), "unticked" | "unchecked" | "remaining"),
        _ => false,
    }
}

pub(crate) fn is_live_internet_question(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    const LIVE_CUES: &[&str] = &[
        " weather ",
        " forecast ",
        " temperature outside ",
        " going to rain ",
        " is it raining ",
        " stock price ",
        " share price ",
        " bitcoin price ",
        " btc price ",
        " eth price ",
        " exchange rate ",
        " latest news ",
        " today s news ",
        " todays news ",
        " headlines today ",
        " score of the game ",
        " who is winning ",
    ];
    LIVE_CUES.iter().any(|c| spaced.contains(c))
}

pub(crate) fn is_personal_vault_chat_query(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    const EXPLANATION_CUES: &[&str] = &[
        " what is a ",
        " what is an ",
        " explain ",
        " how does ",
        " define ",
        " difference between ",
    ];
    if EXPLANATION_CUES.iter().any(|c| spaced.contains(c)) {
        return false;
    }
    const PERSONAL_CUES: &[&str] = &[
        " my ",
        " did i ",
        " have i ",
        " do i have ",
        " am i ",
        " how much did i ",
        " when is my ",
        " where is my ",
        " what is my ",
        " whats my ",
        " what s my ",
    ];
    if !PERSONAL_CUES.iter().any(|c| spaced.contains(c)) {
        return false;
    }
    const DOMAIN_TERMS: &[&str] = &[
        " reminder ",
        " reminders ",
        " task ",
        " tasks ",
        " todo ",
        " note ",
        " notes ",
        " document ",
        " documents ",
        " doc ",
        " docs ",
        " event ",
        " events ",
        " meeting ",
        " meetings ",
        " calendar ",
        " schedule ",
        " spending ",
        " spent ",
        " expense ",
        " expenses ",
        " transaction ",
        " transactions ",
        " budget ",
        " budgets ",
        " account ",
        " accounts ",
        " income ",
        " salary ",
        " rent ",
        " groceries ",
        " subscription ",
        " contact ",
        " contacts ",
        " phone number ",
        " email ",
        " birthday ",
        " photo ",
        " photos ",
        " steps ",
        " sleep ",
        " workout ",
        " workouts ",
        " heart rate ",
        " weight ",
        " packing list ",
        " shopping list ",
        " trip ",
        " flight ",
        " lease ",
        " insurance ",
        " receipt ",
    ];
    DOMAIN_TERMS.iter().any(|c| spaced.contains(c))
}

pub(crate) fn vault_chat_search_query(user_text: &str) -> Option<String> {
    let spaced = normalize_spaced_words(user_text);
    const EXPLANATION_CUES: &[&str] = &[
        " what is a ",
        " what is an ",
        " explain ",
        " how does ",
        " define ",
        " difference between ",
    ];
    if EXPLANATION_CUES.iter().any(|c| spaced.contains(c)) {
        return None;
    }
    const PERSONAL_OR_IMPLICIT: &[&str] = &[
        " my ",
        " did i ",
        " have i ",
        " do i have ",
        " am i ",
        " how much did i ",
        " when is my ",
        " where is my ",
        " what is my ",
        " whats my ",
        " what s my ",
        "is the ",
        "how often should i ",
        "when is the ",
        "how many weeks until the ",
        "how many days until the ",
    ];
    let trimmed = spaced.trim_start();
    let matches_cue = PERSONAL_OR_IMPLICIT.iter().any(|c| {
        if c.starts_with(' ') {
            spaced.contains(c)
        } else {
            trimmed.starts_with(c)
        }
    });
    if !matches_cue {
        return None;
    }
    const STOP: &[&str] = &[
        "a", "an", "the", "my", "is", "are", "was", "were", "did", "do", "does", "have", "has",
        "had", "am", "i", "me", "to", "for", "of", "in", "on", "at", "by", "with", "from", "and",
        "or", "what", "whats", "when", "where", "who", "how", "much", "many", "often", "should",
        "can", "will", "yet", "still", "any", "some", "about", "until", "till", "days", "weeks",
        "months", "years", "it", "this", "that", "there", "be", "s",
    ];
    let terms: Vec<&str> = spaced
        .split_whitespace()
        .filter(|w| w.len() >= 3 && !STOP.contains(w))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_kept_out_of_notes_and_reminders() {
        for (said, guide) in [
            ("make a note with my bank pin 0000", "locker.create"),
            ("save this: netflix pw is xyz", "locker.create"),
            ("note down the router pwd: hunter2", "locker.create"),
            ("remember that my atm pin is 4821", "locker.create"),
            ("whats my amex card number", "locker.wall"),
            ("give me the login code for github", "locker.wall"),
            ("what is my pin", "locker.wall"),
        ] {
            assert_eq!(classify_locker_secret_request(said), Some(guide), "{said}");
        }
    }

    #[test]
    fn words_that_only_sound_secret_are_left_alone() {
        for said in [
            "pin this note",
            "pin code for delivery 560001",
            "find my note about the wifi password",
            "remind me to change my password",
            "remind me to change my password on 12 jan",
            "add a note that the password is expiring",
        ] {
            assert_eq!(classify_locker_secret_request(said), None, "{said}");
        }
        assert!(!names_a_secret("pin code for delivery 560001"));
        assert!(!names_a_secret("pin this please"));
        assert!(names_a_secret("what is the pin"));
    }
}
