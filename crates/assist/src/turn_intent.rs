use std::borrow::Cow;

use jiff::Zoned;
use jiff::civil::DateTime;

use crate::ast::{
    BoolExpr, CmpOp, DoStep, DoValue, EvalExpr, EvalProgram, PredValue, RefTarget, SelectStmt,
    Statement, TableSelect,
};
use crate::temporal::{
    DaySuffix, EvaluatedTemporal, IntervalSpec, RollingUnit, TemporalSpec, parse_month_name,
};
use crate::turn_eval::{eval_temporal_zoned, temporal_start_str};
use crate::turn_guards::{
    is_destructive_op, normalize_spaced_words, normalized_words, user_asks_for_destructive,
    write_has_mutation_cue,
};

fn says(spaced: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| spaced.contains(&format!(" {p} ")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meridiem {
    Am,
    Pm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Clock {
    hour: i8,
    minute: i8,
    meridiem: Option<Meridiem>,
    twenty_four: bool,
}

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn follows_a_bare_hour(word: &str) -> bool {
    WEEKDAYS.contains(&word)
        || matches!(
            word,
            "on" | "for"
                | "with"
                | "in"
                | "and"
                | "to"
                | "tomorrow"
                | "today"
                | "tonight"
                | "this"
                | "next"
                | "every"
                | "daily"
                | "weekly"
                | "each"
                | "please"
                | "sharp"
                | "then"
                | "from"
                | "until"
                | "till"
                | "but"
                | "instead"
                | "morning"
                | "afternoon"
                | "evening"
                | "night"
        )
}

fn clock_token(raw: &str) -> Option<(i8, Option<i8>, Option<Meridiem>, bool)> {
    let (body, meridiem) = if let Some(b) = raw.strip_suffix("am") {
        (b, Some(Meridiem::Am))
    } else if let Some(b) = raw.strip_suffix("pm") {
        (b, Some(Meridiem::Pm))
    } else {
        (raw, None)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h, Some(m)),
        None => (body, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(h) || h.len() > 2 {
        return None;
    }
    let hour: i8 = h.parse().ok()?;
    let minute = match m {
        Some(m) if digits(m) && m.len() == 2 => Some(m.parse::<i8>().ok().filter(|m| *m < 60)?),
        Some(_) => return None,
        None => None,
    };
    if hour > 23 || (meridiem.is_some() && !(1..=12).contains(&hour)) {
        return None;
    }
    Some((hour, minute, meridiem, h.len() == 2 && h.starts_with('0')))
}

fn small_number(word: &str) -> Option<i8> {
    const WORDS: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    WORDS
        .iter()
        .position(|w| *w == word)
        .and_then(|i| i8::try_from(i + 1).ok())
}

fn hour_said(word: &str) -> Option<i8> {
    small_number(word).or_else(|| word.parse().ok().filter(|h| (1..=12).contains(h)))
}

fn minutes_said(words: &[&str]) -> Option<(i8, usize)> {
    match words {
        ["twenty", "five", ..] => Some((25, 2)),
        ["quarter", ..] => Some((15, 1)),
        ["half", ..] => Some((30, 1)),
        ["five" | "5", ..] => Some((5, 1)),
        ["ten" | "10", ..] => Some((10, 1)),
        ["twenty" | "20", ..] => Some((20, 1)),
        ["twenty-five" | "25", ..] => Some((25, 1)),
        _ => None,
    }
}

fn minutes_after_the_hour(words: &[&str]) -> Option<(i8, usize)> {
    match words {
        ["forty", "five", ..] => Some((45, 2)),
        ["forty-five", ..] => Some((45, 1)),
        ["thirty", ..] => Some((30, 1)),
        ["fifteen", ..] => Some((15, 1)),
        _ => None,
    }
}

/// The minutes in a length of time said with "half", and how many words said it.
fn length_said(words: &[&str]) -> Option<(String, usize)> {
    let (minutes, used) = match words {
        ["half", "an" | "a", "hour", ..] => (30, 3),
        ["half-an-hour", ..] => (30, 1),
        ["an" | "one", "hour", "and", "a", "half", ..] => (90, 5),
        ["one" | "1", "and", "a", "half", "hours", ..] => (90, 5),
        _ => return None,
    };
    Some((format!("{minutes} minutes"), used))
}

/// The digits for a time that starts at `words[0]`, and how many words said it.
fn clock_said(before: Option<&str>, words: &[&str], in_range: bool) -> Option<(String, usize)> {
    if matches!(words, ["noon" | "midday", ..]) {
        return Some(("12pm".to_owned(), 1));
    }
    let timed = matches!(
        before,
        Some("at" | "by" | "around" | "about" | "before" | "after" | "until" | "till")
    );
    let article = usize::from(matches!(words, ["a", "quarter", ..]));
    if let Some((minutes, used)) = minutes_said(&words[article..]) {
        let at = article + used;
        let hour = |i: usize| words.get(i).copied().and_then(hour_said);
        match words.get(at).copied() {
            Some("past") => {
                if let Some(hour) = hour(at + 1) {
                    return Some((format!("{hour}:{minutes:02}"), at + 2));
                }
            }
            Some("to") if minutes != 30 && !in_range && (timed || minutes == 15) => {
                if let Some(hour) = hour(at + 1) {
                    let hour = if hour == 1 { 12 } else { hour - 1 };
                    return Some((format!("{hour}:{:02}", 60 - minutes), at + 2));
                }
            }
            Some(_) if minutes == 30 && timed => {
                if let Some(hour) = hour(at) {
                    return Some((format!("{hour}:30"), at + 1));
                }
            }
            _ => {}
        }
    }
    let hour = small_number(words.first()?)?;
    let (digits, used) = minutes_after_the_hour(&words[1..])
        .map_or((hour.to_string(), 1), |(minutes, used)| {
            (format!("{hour}:{minutes:02}"), used + 1)
        });
    let next = words.get(used).copied();
    let marked = matches!(
        next,
        Some("am" | "pm" | "a.m" | "p.m" | "o'clock" | "oclock")
    );
    let digits = if before == Some("after") && used == 1 && !marked {
        format!("{digits}:00")
    } else {
        digits
    };
    (marked || (timed && next.is_none_or(follows_a_bare_hour))).then_some((digits, used))
}

/// A time or a length said in words, in the digits the model and every later check read: "half past seven"
/// is "7:30". A note's own words and quoted text stay as they were written.
pub(crate) fn time_in_digits(user_text: &str) -> Cow<'_, str> {
    let spaced = normalize_spaced_words(user_text);
    if user_text.contains(['"', '\u{201c}'])
        || says(
            &spaced,
            &[
                "note", "notes", "jot", "journal", "called", "titled", "says", "look at",
            ],
        )
    {
        return Cow::Borrowed(user_text);
    }
    let lowered = user_text.to_lowercase().replace('\u{2019}', "'");
    let raw: Vec<&str> = user_text.split(' ').collect();
    let cores: Vec<&str> = lowered
        .split(' ')
        .map(|w| w.trim_end_matches(['.', ',', ';', '!', '?']))
        .collect();
    let in_range = says(&spaced, &["from", "between"]);
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    let mut i = 0;
    let mut changed = false;
    while i < raw.len() {
        let before = i.checked_sub(1).map(|p| cores[p]);
        if let Some((digits, used)) =
            length_said(&cores[i..]).or_else(|| clock_said(before, &cores[i..], in_range))
        {
            let last = raw[i + used - 1];
            let stop = last.trim_end_matches(['.', ',', ';', '!', '?']).len();
            out.push(format!("{digits}{}", &last[stop..]));
            i += used;
            changed = true;
        } else {
            out.push(raw[i].to_owned());
            i += 1;
        }
    }
    if changed {
        Cow::Owned(out.join(" "))
    } else {
        Cow::Borrowed(user_text)
    }
}

fn spoken_clock(text: &str) -> Option<Clock> {
    let lowered = text
        .to_lowercase()
        .replace("a.m.", "am")
        .replace("p.m.", "pm")
        .replace("a.m", "am")
        .replace("p.m", "pm")
        .replace("o'clock", " oclock")
        .replace("o\u{2019}clock", " oclock");
    let tokens: Vec<(&str, bool)> = lowered
        .split_whitespace()
        .map(|t| {
            let start = t.trim_start_matches(['(', '"', '\'']);
            let core = start.trim_end_matches(['.', ',', ';', '!', '?', ')', '"', '\'']);
            (core, core.len() != start.len())
        })
        .collect();
    let has_from = tokens.iter().any(|(t, _)| *t == "from");
    let mut found = Vec::new();
    for (i, (token, closes)) in tokens.iter().enumerate() {
        let Some((hour, minute, mut meridiem, leading_zero)) = clock_token(token) else {
            continue;
        };
        let prev = i.checked_sub(1).map(|p| tokens[p].0);
        let next = if *closes { None } else { tokens.get(i + 1) };
        let next_word = next.map(|n| n.0);
        let next_meridiem = match next_word {
            Some("am") => Some(Meridiem::Am),
            Some("pm") => Some(Meridiem::Pm),
            _ => None,
        };
        let marked = minute.is_some()
            || meridiem.is_some()
            || next_meridiem.is_some()
            || next_word == Some("oclock");
        let bare_at = prev == Some("at") && next_word.is_none_or(follows_a_bare_hour);
        if !marked && !bare_at {
            continue;
        }
        if has_from && matches!(prev, Some("to" | "until" | "till")) {
            return None;
        }
        meridiem = meridiem.or(next_meridiem);
        found.push(Clock {
            hour,
            minute: minute.unwrap_or(0),
            meridiem,
            twenty_four: leading_zero,
        });
    }
    match found.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

fn resolve_clock(clock: Clock, user_text: &str) -> Option<(i8, i8)> {
    let Clock {
        hour,
        minute,
        meridiem,
        twenty_four,
    } = clock;
    if let Some(m) = meridiem {
        let hour = hour % 12 + if m == Meridiem::Pm { 12 } else { 0 };
        return Some((hour, minute));
    }
    if twenty_four || hour == 0 || hour > 12 {
        return Some((hour, minute));
    }
    let spaced = normalize_spaced_words(user_text);
    let late = says(&spaced, &["tonight", "night"]);
    let pm = late
        || says(
            &spaced,
            &["evening", "afternoon", "dinner", "supper", "drinks"],
        );
    let am = says(&spaced, &["morning"]);
    let hour = match (am, pm) {
        (false, true) if hour == 12 && late => return None,
        (false, true) if hour == 12 => 12,
        (false, true) => hour + 12,
        (true, false) if hour == 12 => return None,
        (true, false) => hour,
        _ if (1..=6).contains(&hour) => hour + 12,
        _ => hour,
    };
    Some((hour, minute))
}

#[derive(Debug, Clone, Copy)]
struct SpokenTime {
    plain: (i8, i8),
    ahead: Option<(i8, i8)>,
}

impl SpokenTime {
    fn on(self, raw: &str, now: &Zoned) -> (i8, i8) {
        let today = |day: &str| {
            day.parse::<jiff::civil::Date>()
                .is_ok_and(|d| d == now.date())
        };
        let same_day = TemporalSpec::parse(raw).is_ok()
            && eval_temporal_zoned(raw, now)
                .is_ok_and(|e| temporal_start_str(&e).get(..10).is_some_and(today));
        self.ahead.filter(|_| same_day).unwrap_or(self.plain)
    }
}

fn names_another_day(spaced: &str) -> bool {
    spaced.split_whitespace().any(|w| {
        matches!(w, "tomorrow" | "yesterday" | "next" | "last")
            || WEEKDAYS.contains(&w.trim_end_matches('s'))
            || (w != "may" && parse_month_name(w).is_some())
            || ["st", "nd", "rd", "th"]
                .iter()
                .any(|end| w.strip_suffix(end).is_some_and(|n| n.parse::<u8>().is_ok()))
    })
}

fn still_to_come(clock: Clock, user_text: &str, now: &Zoned) -> Option<(i8, i8)> {
    let spaced = normalize_spaced_words(user_text);
    let cued = says(
        &spaced,
        &[
            "morning",
            "afternoon",
            "evening",
            "tonight",
            "night",
            "dinner",
            "supper",
            "drinks",
        ],
    );
    let past = speaks_of_the_past(&spaced)
        || says(&spaced, &["did", "was", "were", "happened", "went", "ago"]);
    if clock.meridiem.is_some()
        || clock.twenty_four
        || !(1..=12).contains(&clock.hour)
        || cued
        || past
        || says_it_repeats(&spaced)
        || names_another_day(&spaced)
    {
        return None;
    }
    let (hour, minute) = resolve_clock(clock, user_text)?;
    let other = (hour + 12) % 24;
    let time = (now.hour(), now.minute());
    ((hour, minute) <= time && (other, minute) > time).then_some((other, minute))
}

fn spoken_time(user_text: &str, now: &Zoned) -> Option<SpokenTime> {
    let clock = spoken_clock(user_text)?;
    Some(SpokenTime {
        plain: resolve_clock(clock, user_text)?,
        ahead: still_to_come(clock, user_text, now),
    })
}

fn does_arithmetic(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text).replace(" day after ", " ");
    if says(
        &spaced,
        &[
            "before", "after", "earlier", "later", "hour", "hours", "hr", "hrs", "minute",
            "minutes", "min", "mins", "half", "quarter", "past",
        ],
    ) {
        return true;
    }
    let words: Vec<&str> = spaced.split_whitespace().collect();
    words.iter().enumerate().any(|(i, w)| {
        matches!(*w, "to" | "until" | "till")
            && words
                .get(i + 1)
                .is_some_and(|n| n.len() <= 2 && n.parse::<u8>().is_ok())
            && !matches!(words.get(i + 2), Some(&("am" | "pm" | "oclock")))
    })
}

fn written_clock(value: &str) -> Option<(i8, i8)> {
    let mut clocks = value.split_whitespace().filter_map(|token| {
        let (h, m) = token.split_once(':')?;
        Some((h.parse::<i8>().ok()?, m.parse::<i8>().ok()?))
    });
    clocks.next().filter(|_| clocks.next().is_none())
}

fn set_clock(value: &mut String, clock: (i8, i8)) {
    let tokens: Vec<String> = value
        .split_whitespace()
        .map(|token| {
            if written_clock(token).is_some() {
                format!("{:02}:{:02}", clock.0, clock.1)
            } else {
                token.to_owned()
            }
        })
        .collect();
    *value = tokens.join(" ");
}

fn say_the_clock(value: &mut String, spoken: SpokenTime, add: bool, now: &Zoned) {
    let clock = spoken.on(value, now);
    match written_clock(value) {
        Some(written) if written != clock => set_clock(value, clock),
        None if add => {
            if let Some(timed) = timed_value(value, clock, now) {
                *value = timed;
            }
        }
        _ => {}
    }
}

fn correct_filter(expr: &mut BoolExpr, spoken: SpokenTime, add: bool, now: &Zoned) {
    match expr {
        BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
            correct_filter(a, spoken, add, now);
            correct_filter(b, spoken, add, now);
        }
        BoolExpr::During(t) => say_the_clock(t, spoken, add, now),
        BoolExpr::Cmp {
            column,
            value: PredValue::At(t),
            ..
        } => {
            let add = add && matches!(column.as_str(), "start" | "starts" | "due");
            say_the_clock(t, spoken, add, now);
        }
        _ => {}
    }
}

const DATED_TABLES: [&str; 6] = [
    "events",
    "tasks",
    "transactions",
    "photos",
    "daily_figures",
    "workouts",
];

fn is_time_phrase(text: &str) -> bool {
    !matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "may" | "now" | "focus"
    ) && TemporalSpec::parse(text).is_ok()
}

fn is_relative_day(text: &str) -> bool {
    let words = normalized_words(text);
    let last = words.last().map_or("", String::as_str);
    let day = WEEKDAYS.contains(&last);
    let relative = words
        .first()
        .is_some_and(|w| matches!(w.as_str(), "next" | "this" | "last"));
    (day || relative) && is_time_phrase(text)
}

fn date_the_time_phrase(expr: &mut BoolExpr) {
    match expr {
        BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
            date_the_time_phrase(a);
            date_the_time_phrase(b);
        }
        BoolExpr::About(text) if is_time_phrase(text) => {
            *expr = BoolExpr::During(std::mem::take(text));
        }
        BoolExpr::Ref(RefTarget::Name(text)) if is_relative_day(text) => {
            *expr = BoolExpr::During(std::mem::take(text));
        }
        _ => {}
    }
}

fn correct_select(sel: &mut TableSelect, spoken: Option<SpokenTime>, user_text: &str, now: &Zoned) {
    let Some(filter) = &mut sel.filter else {
        return;
    };
    if DATED_TABLES.contains(&sel.table.as_str()) {
        date_the_time_phrase(filter);
        time_on_the_day_asked(filter, user_text);
    }
    if let Some(spoken) = spoken {
        let add = matches!(sel.table.as_str(), "events" | "tasks");
        correct_filter(filter, spoken, add, now);
    }
    if sel.table == "events"
        && let Some(side) = side_of_the_clock(user_text)
    {
        keep_the_side(filter, side);
    }
}

pub(crate) fn correct_reading(stmt: &mut Statement, user_text: &str, now: &Zoned) {
    let spoken = spoken_time(user_text, now).filter(|_| !does_arithmetic(user_text));
    match stmt {
        Statement::Select(SelectStmt::Table(sel)) => correct_select(sel, spoken, user_text, now),
        Statement::Select(SelectStmt::FreeAt(t)) => {
            if let Some(spoken) = spoken {
                say_the_clock(t, spoken, true, now);
            }
        }
        Statement::Eval(prog) => {
            for sel in &mut prog.bindings {
                correct_select(sel, spoken, user_text, now);
            }
        }
        _ => {}
    }
}

fn says_delete(spaced: &str) -> bool {
    says(
        spaced,
        &[
            "delete",
            "deleted",
            "remove",
            "trash",
            "erase",
            "bin",
            "get rid of",
            "throw away",
            "throw out",
            "throw it away",
            "throw it out",
            "scrap",
            "clear out",
            "deleting",
            "removing",
        ],
    )
}

pub(crate) fn asks_to_delete(user_text: &str) -> bool {
    user_asks_for_destructive(user_text) || says_delete(&normalize_spaced_words(user_text))
}

fn states_a_plan(user_text: &str, spaced: &str) -> bool {
    let asks = user_text.contains('?')
        || spaced.split_whitespace().next().is_none_or(|first| {
            matches!(
                first,
                "my" | "show"
                    | "open"
                    | "list"
                    | "find"
                    | "see"
                    | "view"
                    | "tell"
                    | "give"
                    | "what"
                    | "whats"
                    | "when"
                    | "whens"
                    | "where"
                    | "wheres"
                    | "which"
                    | "who"
                    | "whos"
                    | "how"
                    | "why"
                    | "is"
                    | "are"
                    | "was"
                    | "were"
                    | "am"
                    | "do"
                    | "does"
                    | "did"
                    | "have"
                    | "has"
                    | "can"
                    | "will"
                    | "any"
                    | "anything"
            )
        });
    !asks && (says(spaced, &["with"]) || spoken_clock(user_text).is_some())
}

/// "did yoga for 30 minutes", and not "did I do yoga".
fn says_it_was_done(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    let words = words.strip_prefix(&["i".to_owned()]).unwrap_or(&words);
    matches!(words, [did, what, ..] if did == "did"
        && !user_text.contains('?')
        && !matches!(what.as_str(), "i" | "we" | "you" | "he" | "she" | "they" | "it" | "my" | "the" | "anyone"))
}

pub(crate) fn asks_for_a_change(steps: &[DoStep], user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    let every = |ops: &[&str]| steps.iter().all(|s| ops.contains(&s.op.as_str()));
    write_has_mutation_cue(user_text)
        || asks_to_delete(user_text)
        || is_done_report(user_text)
        || (every(&["touch.log"]) && speaks_of_the_past(&spaced))
        || (every(&["event.edit", "task.edit", "event.move", "task.snooze"])
            && said_direction(&spaced).is_some())
        || (every(&["event.propose"]) && states_a_plan(user_text, &spaced))
        || (every(&["workout.log"]) && says_it_was_done(user_text))
        || (every(&["transaction.add"])
            && !user_text.contains('?')
            && user_text.chars().any(|c| c.is_ascii_digit())
            && [
                " went on ",
                " went to ",
                " went towards ",
                " cost me ",
                " spent ",
                " paid ",
            ]
            .iter()
            .any(|cue| spaced.contains(cue)))
        || spaced.starts_with(" ping me ")
}

fn trash_instead_of_cancel(step: DoStep, spaced: &str) -> (DoStep, Option<&'static str>) {
    let kind = match step.op.as_str() {
        "task.cancel" => "task",
        "event.cancel" if says_delete(spaced) && !says(spaced, &["cancel", "cancelled"]) => "event",
        _ => return (step, None),
    };
    let args = step.args.into_iter().filter(|(k, _)| k == "id").collect();
    (
        DoStep {
            op: "entity.trash".to_owned(),
            args,
        },
        Some(kind),
    )
}

fn says_it_repeats(spaced: &str) -> bool {
    says(
        spaced,
        &[
            "every",
            "everyday",
            "each",
            "daily",
            "weekly",
            "fortnightly",
            "monthly",
            "quarterly",
            "yearly",
            "annually",
            "nightly",
            "hourly",
            "repeat",
            "repeats",
            "repeating",
            "recur",
            "recurring",
            "recurrence",
            "weekdays",
            "weekends",
            "mondays",
            "tuesdays",
            "wednesdays",
            "thursdays",
            "fridays",
            "saturdays",
            "sundays",
            "once a",
            "twice a",
            "times a",
            "per",
        ],
    )
}

fn says_priority(user_text: &str) -> bool {
    user_text.contains("!!")
        || says(
            &normalize_spaced_words(user_text),
            &[
                "priority",
                "prioritise",
                "prioritize",
                "urgent",
                "urgently",
                "important",
                "asap",
                "high",
                "low",
                "medium",
                "normal",
                "critical",
                "crucial",
                "vital",
                "top",
                "bump",
                "raise",
                "lower",
            ],
        )
}

fn drop_invented(step: &mut DoStep, repeats: bool, priority: bool) {
    step.args.retain(|(k, _)| match k.as_str() {
        "rule" => repeats,
        "priority" => priority,
        _ => true,
    });
}

fn said_direction(spaced: &str) -> Option<i64> {
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let apart = |verb: &[&str], particle: &str| {
        words.iter().enumerate().any(|(i, w)| {
            verb.contains(w) && words.iter().skip(i + 1).take(5).any(|x| *x == particle)
        })
    };
    let without_day_after = spaced.replace(" day after ", " ");
    let later = says(
        &without_day_after,
        &[
            "later",
            "delay",
            "delayed",
            "postpone",
            "postponed",
            "after",
        ],
    ) || apart(&["push", "pushed"], "back");
    let earlier = says(spaced, &["earlier", "sooner"])
        || apart(&["bring", "brought", "pull"], "forward")
        || says(spaced, &["move up", "move it up"]);
    match (later, earlier) {
        (true, false) => Some(1),
        (false, true) => Some(-1),
        _ => None,
    }
}

fn point_shift(step: &mut DoStep, direction: i64) {
    for (k, value) in &mut step.args {
        if k == "shift"
            && let DoValue::Interval(raw) = value
            && let Ok(spec) = IntervalSpec::parse(raw)
            && spec.signed_amount.signum() != direction
            && let Some(unit) = raw.split_whitespace().nth(1)
        {
            *raw = format!("{} {unit}", spec.signed_amount.abs() * direction);
        }
    }
}

fn has_clock(spec: &TemporalSpec) -> bool {
    matches!(
        spec,
        TemporalSpec::Now
            | TemporalSpec::TimeOnly(_)
            | TemporalSpec::ExactDateWithTime(_, _)
            | TemporalSpec::DayNamedWithSuffix {
                suffix: DaySuffix::Time(_),
                ..
            }
            | TemporalSpec::Weekday {
                part: Some(DaySuffix::Time(_)),
                ..
            }
            | TemporalSpec::Rolling {
                unit: RollingUnit::Minute | RollingUnit::Hour,
                ..
            }
    )
}

fn timed_value(raw: &str, clock: (i8, i8), now: &Zoned) -> Option<String> {
    if has_clock(&TemporalSpec::parse(raw).ok()?) {
        return None;
    }
    let day = match eval_temporal_zoned(raw, now).ok()? {
        EvaluatedTemporal::Date(day) => day,
        EvaluatedTemporal::DateTimeRange { start, end } if start.get(..10) == end.get(..10) => {
            start.get(..10)?.to_owned()
        }
        _ => return None,
    };
    Some(format!("{day} {:02}:{:02}", clock.0, clock.1))
}

fn minutes_of(clock: (i8, i8)) -> i16 {
    i16::from(clock.0) * 60 + i16::from(clock.1)
}

fn move_end(step: &mut DoStep, moved: i16) {
    for (k, v) in &mut step.args {
        if k == "ends"
            && let DoValue::At(raw) = v
            && let Some(end) = written_clock(raw)
            && let total = minutes_of(end) + moved
            && (0..24 * 60).contains(&total)
            && let (Ok(hour), Ok(minute)) = (i8::try_from(total / 60), i8::try_from(total % 60))
        {
            set_clock(raw, (hour, minute));
        }
    }
}

/// The one length of time the words give, in seconds: "45 min", "1 hour 10 minutes".
fn seconds_said(user_text: &str) -> Option<u32> {
    let words = normalized_words(user_text);
    let unit = |w: &str| match w {
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(3600),
        "m" | "min" | "mins" | "minute" | "minutes" => Some(60),
        "s" | "sec" | "secs" | "second" | "seconds" => Some(1),
        _ => None,
    };
    let mut found: Vec<(usize, u32, u32)> = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let digits = word.len() - word.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (number, rest) = word.split_at(digits);
        let Ok(number) = number.parse::<u32>() else {
            continue;
        };
        let (each, end) = if rest.is_empty() {
            (words.get(i + 1).and_then(|w| unit(w)), i + 2)
        } else if rest == "m" {
            (None, i)
        } else {
            (unit(rest), i + 1)
        };
        if let Some(each) = each {
            let end = end + usize::from(words.get(end).is_some_and(|w| w == "and"));
            if found
                .last()
                .is_some_and(|(next, unit, _)| *next != i || *unit <= each)
            {
                return None;
            }
            found.push((end, each, number.checked_mul(each)?));
        }
    }
    (!found.is_empty()).then(|| found.iter().map(|(_, _, seconds)| seconds).sum())
}

fn keep_said_length(steps: &mut [DoStep], user_text: &str) {
    let Some(seconds) = seconds_said(user_text) else {
        return;
    };
    let mut lengths = steps
        .iter_mut()
        .flat_map(|step| &mut step.args)
        .filter(|(k, _)| k == "moving_s");
    if let (Some((_, value)), None) = (lengths.next(), lengths.next()) {
        *value = DoValue::Number(seconds.to_string());
    }
}

/// "before 5pm" or "after 5pm", when the words give one such side of one time.
fn side_of_the_clock(user_text: &str) -> Option<CmpOp> {
    let lowered = user_text.to_lowercase();
    let words: Vec<&str> = lowered.split_whitespace().collect();
    let ends = ['.', ',', '?', '!'];
    let mut sides = words.windows(2).enumerate().filter_map(|(i, pair)| {
        let (_, minute, meridiem, _) = clock_token(pair[1].trim_end_matches(ends))?;
        let next = words.get(i + 2).copied();
        if minute.is_none()
            && meridiem.is_none()
            && !pair[1].ends_with(ends)
            && !next.is_none_or(|w| {
                follows_a_bare_hour(w) || matches!(w, "am" | "pm" | "o'clock" | "oclock")
            })
        {
            return None;
        }
        match pair[0] {
            "before" => Some(CmpOp::Lt),
            "after" => Some(CmpOp::Ge),
            _ => None,
        }
    });
    sides.next().filter(|_| sides.next().is_none())
}

/// "friday before 5pm" written as friday at 5pm: what is on that day, on the side asked for.
fn keep_the_side(expr: &mut BoolExpr, side: CmpOp) {
    match expr {
        BoolExpr::And(a, b) => {
            keep_the_side(a, side);
            keep_the_side(b, side);
            let same_day = matches!((&**a, &**b), (BoolExpr::During(day), BoolExpr::And(also, _))
                if matches!(&**also, BoolExpr::During(other) if other == day));
            if same_day
                && let BoolExpr::And(_, rest) =
                    std::mem::replace(&mut **b, BoolExpr::During(String::new()))
            {
                *b = rest;
            }
        }
        BoolExpr::During(t) if written_clock(t).is_some() => {
            let day = t
                .split_whitespace()
                .filter(|token| written_clock(token).is_none())
                .collect::<Vec<_>>()
                .join(" ");
            if is_time_phrase(&day) {
                let at = std::mem::take(t);
                *expr = BoolExpr::And(
                    Box::new(BoolExpr::During(day)),
                    Box::new(BoolExpr::Cmp {
                        column: "start".to_owned(),
                        op: side,
                        value: PredValue::At(at),
                    }),
                );
            }
        }
        _ => {}
    }
}

fn todays_clock(raw: &str) -> Option<&str> {
    raw.strip_prefix("today ")
        .filter(|clock| written_clock(clock).is_some())
}

/// "tomorrow after 4" written as tomorrow, from today at 4: the time belongs to the day asked for.
fn time_on_the_day_asked(expr: &mut BoolExpr, user_text: &str) {
    fn days<'a>(expr: &'a BoolExpr, out: &mut Vec<&'a str>) {
        match expr {
            BoolExpr::And(a, b) => {
                days(a, out);
                days(b, out);
            }
            BoolExpr::During(t) if todays_clock(t).is_none() => out.push(t),
            _ => {}
        }
    }
    fn place(expr: &mut BoolExpr, day: &str) {
        match expr {
            BoolExpr::And(a, b) => {
                place(a, day);
                place(b, day);
            }
            BoolExpr::During(t)
            | BoolExpr::Cmp {
                value: PredValue::At(t),
                ..
            } => {
                if let Some(clock) = todays_clock(t) {
                    *t = format!("{day} {clock}");
                }
            }
            _ => {}
        }
    }
    let mut asked = Vec::new();
    days(expr, &mut asked);
    let [day] = asked.as_slice() else { return };
    let day = day.trim().to_ascii_lowercase();
    let weekday = day
        .split_whitespace()
        .last()
        .is_some_and(|w| WEEKDAYS.contains(&w));
    if (weekday || day == "tomorrow" || day == "yesterday")
        && !says(&normalize_spaced_words(user_text), &["today", "tonight"])
    {
        place(expr, &day);
    }
}

fn keep_spoken_time(steps: &mut [DoStep], user_text: &str, now: &Zoned) {
    let Some(spoken) = spoken_time(user_text, now) else {
        return;
    };
    let dated = |k: &str, v: &DoValue| matches!(v, DoValue::At(_)) && (k == "due" || k == "starts");
    let count = steps
        .iter()
        .flat_map(|step| &step.args)
        .filter(|(k, v)| dated(k, v))
        .count();
    if count != 1 {
        return;
    }
    let today = says(&normalize_spaced_words(user_text), &["today"]);
    let arithmetic = does_arithmetic(user_text);
    for step in steps {
        let edit = step.op.ends_with(".edit");
        let mut moved = None;
        for (k, v) in &mut step.args {
            let DoValue::At(raw) = v else { continue };
            if k != "due" && k != "starts" {
                continue;
            }
            let clock = spoken.on(raw, now);
            if let Some(written) = written_clock(raw) {
                if written != clock && !arithmetic {
                    set_clock(raw, clock);
                    moved = Some(minutes_of(clock) - minutes_of(written));
                }
            } else if edit && raw.trim().eq_ignore_ascii_case("today") && !today {
                *raw = format!("{:02}:{:02}", clock.0, clock.1);
            } else if let Some(value) = timed_value(raw, clock, now) {
                *raw = value;
            }
        }
        if let Some(moved) = moved {
            move_end(step, moved);
        }
    }
}

fn said_day(user_text: &str) -> Option<String> {
    let words = normalized_words(user_text);
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    let part = |w: &str| matches!(w, "morning" | "afternoon" | "evening");
    let mut days = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = word(i);
        let day = if w == "day" && word(i + 1) == "after" && word(i + 2) == "tomorrow" {
            i += 2;
            Some("day after tomorrow".to_owned())
        } else if w == "this" && part(word(i + 1)) {
            i += 1;
            Some(format!("today {}", word(i)))
        } else if matches!(w, "today" | "tomorrow") && part(word(i + 1)) {
            i += 1;
            Some(format!("{w} {}", word(i)))
        } else if matches!(w, "today" | "tonight" | "tomorrow") {
            Some(w.to_owned())
        } else if WEEKDAYS.contains(&w) {
            let next = i.checked_sub(1).is_some_and(|p| word(p) == "next");
            Some(format!("{}{w}", if next { "next " } else { "" }))
        } else {
            None
        };
        days.extend(day);
        i += 1;
    }
    days.dedup();
    match days.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

fn spans_days(raw: &str, now: &Zoned) -> bool {
    matches!(
        eval_temporal_zoned(raw, now),
        Ok(EvaluatedTemporal::DateRange { start, end }
            | EvaluatedTemporal::DateTimeRange { start, end })
            if start.get(..10) != end.get(..10)
    )
}

fn keep_the_said_day(step: &mut DoStep, user_text: &str, now: &Zoned) {
    let Some(day) = said_day(user_text) else {
        return;
    };
    for (k, v) in &mut step.args {
        if let DoValue::At(raw) = v
            && (k == "due" || k == "starts")
            && spans_days(raw, now)
            && !said_phrase(user_text, raw)
        {
            raw.clone_from(&day);
        }
    }
}

fn said_amount(user_text: &str) -> Option<(i64, &'static str)> {
    let spaced = normalize_spaced_words(user_text)
        .replace(" half an hour ", " 30 minutes ")
        .replace(" half hour ", " 30 minutes ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let number = |w: &str| match w {
        "a" | "an" | "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "ten" => Some(10),
        "fifteen" => Some(15),
        "thirty" => Some(30),
        other => other.parse::<i64>().ok().filter(|n| (1..=999).contains(n)),
    };
    let unit = |w: &str| match w {
        "minute" | "minutes" | "min" | "mins" => Some("minutes"),
        "hour" | "hours" | "hr" | "hrs" => Some("hours"),
        "day" | "days" => Some("days"),
        "week" | "weeks" => Some("weeks"),
        _ => None,
    };
    let mut found = words
        .windows(2)
        .filter_map(|w| Some((number(w[0])?, unit(w[1])?)));
    found.next().filter(|_| found.next().is_none())
}

fn move_by_the_said_amount(step: &mut DoStep, user_text: &str, direction: Option<i64>) {
    let moves = |k: &str| matches!(k, "starts" | "due" | "shift");
    if !matches!(step.op.as_str(), "event.edit" | "task.edit")
        || !step.args.iter().any(|(k, _)| moves(k))
        || spoken_clock(user_text).is_some()
    {
        return;
    }
    let (Some(direction), Some((amount, unit))) = (direction, said_amount(user_text)) else {
        return;
    };
    step.args.retain(|(k, _)| !moves(k) && k != "ends");
    step.args.push((
        "shift".to_owned(),
        DoValue::Interval(format!("{} {unit}", amount * direction)),
    ));
}

fn speaks_of_the_past(spaced: &str) -> bool {
    says(
        spaced,
        &[
            "had",
            "met",
            "called",
            "spoke",
            "talked",
            "texted",
            "messaged",
            "saw",
            "log",
            "logged",
            "record",
            "recorded",
            "caught up",
            "chatted",
            "visited",
            "phoned",
            "rang",
            "spent",
        ],
    )
}

fn asks_to_schedule(spaced: &str) -> bool {
    says(
        spaced,
        &[
            "schedule", "book", "set up", "arrange", "plan to", "plan a", "plan",
        ],
    )
}

fn lies_ahead(raw: &str, now: &Zoned) -> bool {
    let Ok(eval) = eval_temporal_zoned(raw, now) else {
        return false;
    };
    let start = temporal_start_str(&eval);
    if let Ok(moment) = start.parse::<DateTime>()
        && start.len() > 10
    {
        return moment > now.datetime();
    }
    start
        .parse::<jiff::civil::Date>()
        .is_ok_and(|day| day > now.date())
}

fn starts_on_a_bare_weekday(raw: &str) -> bool {
    raw.split_whitespace()
        .next()
        .is_some_and(|w| WEEKDAYS.contains(&w.to_ascii_lowercase().as_str()))
}

fn begins_time_phrase(words: &[String], at: usize) -> bool {
    let word = words[at].as_str();
    let next = words.get(at + 1).map_or("", String::as_str);
    let numeric = |w: &str| w.starts_with(|c: char| c.is_ascii_digit());
    let weekday = |w: &str| WEEKDAYS.contains(&w.trim_end_matches('s'));
    let part = |w: &str| {
        matches!(
            w,
            "morning" | "afternoon" | "evening" | "night" | "week" | "weekend" | "month" | "year"
        )
    };
    let clock = numeric(word)
        && (word.ends_with("am")
            || word.ends_with("pm")
            || word.contains(':')
            || ["st", "nd", "rd", "th"].iter().any(|s| word.ends_with(s))
            || matches!(next, "am" | "pm"));
    matches!(
        word,
        "today" | "tonight" | "tomorrow" | "yesterday" | "noon" | "midnight" | "every"
    ) || weekday(word)
        || clock
        || (parse_month_name(word).is_some() && numeric(next))
        || (matches!(word, "at" | "by" | "from") && numeric(next))
        || (word == "at" && matches!(next, "noon" | "midnight"))
        || (word == "on" && (weekday(next) || numeric(next) || parse_month_name(next).is_some()))
        || (matches!(word, "next" | "this" | "last") && (weekday(next) || part(next)))
        || (word == "in" && numeric(next))
        || (matches!(word, "in" | "on")
            && next == "the"
            && words.get(at + 2).is_some_and(|w| numeric(w) || part(w)))
        || (word == "day" && next == "after")
}

fn event_title(user_text: &str, name: Option<&str>, kind: &str) -> String {
    let cleaned: Vec<&str> = user_text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    let lower: Vec<String> = cleaned.iter().map(|w| w.to_lowercase()).collect();
    let lead = |w: &str| {
        matches!(
            w,
            "please"
                | "can"
                | "could"
                | "you"
                | "schedule"
                | "plan"
                | "book"
                | "set"
                | "up"
                | "arrange"
                | "add"
                | "put"
                | "create"
                | "make"
                | "new"
                | "a"
                | "an"
                | "i"
                | "i'm"
                | "im"
                | "am"
                | "i've"
                | "ive"
                | "we"
                | "we're"
                | "have"
                | "got"
                | "need"
                | "want"
                | "to"
                | "going"
                | "me"
        )
    };
    let start = lower.iter().take_while(|w| lead(w)).count();
    let mut end = (start..lower.len())
        .find(|i| begins_time_phrase(&lower, *i))
        .unwrap_or(lower.len());
    if let Some(calendar) = (start..end).find(|i| lower[*i] == "calendar")
        && let Some(cut) = (start..calendar)
            .rev()
            .find(|i| matches!(lower[*i].as_str(), "in" | "on" | "to"))
    {
        end = cut;
    }
    while end > start
        && matches!(
            lower[end - 1].as_str(),
            "on" | "at" | "for" | "this" | "next" | "in" | "from" | "the" | "a" | "by"
        )
    {
        end -= 1;
    }
    let name_words: Vec<&str> = name.map_or_else(Vec::new, |n| n.split_whitespace().collect());
    let title: Vec<String> = (start..end)
        .map(|i| {
            name_words
                .iter()
                .find(|n| n.to_lowercase() == lower[i])
                .map_or_else(|| cleaned[i].to_owned(), |n| (*n).to_owned())
        })
        .collect();
    let useful = lower[start..end].iter().any(|w| {
        !name_words.iter().any(|n| n.to_lowercase() == *w)
            && !matches!(
                w.as_str(),
                "with" | "a" | "an" | "the" | "something" | "anything" | "it" | "time" | "me"
            )
    });
    if useful {
        return capitalised(&title.join(" "));
    }
    let noun = match kind {
        "call" => "Call",
        "message" => "Message",
        "video_call" => "Video call",
        _ => "Meeting",
    };
    name.map_or_else(|| noun.to_owned(), |n| format!("{noun} with {n}"))
}

pub(crate) fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn last_weekday_when_past(step: &mut DoStep, spaced: &str) {
    if step.op != "touch.log" || !speaks_of_the_past(spaced) {
        return;
    }
    for (k, value) in &mut step.args {
        if let DoValue::At(raw) = value
            && matches!(k.as_str(), "starts" | "when")
            && starts_on_a_bare_weekday(raw)
        {
            *raw = format!("last {raw}");
        }
    }
}

fn plan_as_event(step: DoStep, user_text: &str, spaced: &str, now: &Zoned) -> DoStep {
    if step.op != "touch.log" || speaks_of_the_past(spaced) {
        return step;
    }
    let arg = |names: &[&str]| {
        step.args
            .iter()
            .find(|(k, _)| names.contains(&k.as_str()))
            .map(|(_, v)| v)
    };
    let starts = arg(&["starts", "when"]).cloned();
    let ahead = matches!(&starts, Some(DoValue::At(raw)) if lies_ahead(raw, now));
    if !ahead && !asks_to_schedule(spaced) {
        return step;
    }
    let name = match arg(&["people"]) {
        Some(DoValue::Ref(RefTarget::Name(n)) | DoValue::Str(n)) => Some(n.as_str()),
        Some(DoValue::StrList(list)) => list.first().map(String::as_str),
        _ => None,
    };
    let kind = match arg(&["kind"]) {
        Some(DoValue::Ident(k) | DoValue::Str(k)) => k.as_str(),
        _ => "",
    };
    let mut args = vec![(
        "title".to_owned(),
        DoValue::Str(event_title(user_text, name, kind)),
    )];
    if let Some(starts) = starts {
        args.push(("starts".to_owned(), starts));
    }
    if let Some(ends) = arg(&["ends"]) {
        args.push(("ends".to_owned(), ends.clone()));
    }
    DoStep {
        op: "event.propose".to_owned(),
        args,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Normalised {
    pub(crate) steps: Vec<DoStep>,
    pub(crate) kinds: Vec<Option<&'static str>>,
}

fn deduped(pairs: Vec<(DoStep, Option<&'static str>)>) -> Vec<(DoStep, Option<&'static str>)> {
    let mut out: Vec<(DoStep, Option<&'static str>)> = Vec::with_capacity(pairs.len());
    for pair in pairs {
        match out.iter_mut().find(|held| held.0 == pair.0) {
            Some(held) => held.1 = held.1.or(pair.1),
            None => out.push(pair),
        }
    }
    out
}

pub(crate) fn normalise_do(steps: Vec<DoStep>, user_text: &str, now: &Zoned) -> Normalised {
    let spaced = normalize_spaced_words(user_text);
    let repeats = says_it_repeats(&spaced) || says(&spaced, &["birthday", "anniversary"]);
    let priority = says_priority(user_text);
    let direction = said_direction(&spaced);
    let pairs = steps
        .into_iter()
        .map(|step| {
            let (mut step, kind) = trash_instead_of_cancel(step, &spaced);
            drop_invented(&mut step, repeats, priority);
            if let Some(direction) = direction {
                point_shift(&mut step, direction);
            }
            move_by_the_said_amount(&mut step, user_text, direction);
            keep_the_said_day(&mut step, user_text, now);
            last_weekday_when_past(&mut step, &spaced);
            (step, kind)
        })
        .collect();
    let (mut steps, kinds): (Vec<_>, Vec<_>) = deduped(pairs).into_iter().unzip();
    keep_spoken_time(&mut steps, user_text, now);
    keep_said_length(&mut steps, user_text);
    let pairs = steps
        .into_iter()
        .zip(kinds)
        .map(|(step, kind)| (plan_as_event(step, user_text, &spaced, now), kind))
        .collect();
    let (steps, kinds) = deduped(pairs).into_iter().unzip();
    Normalised { steps, kinds }
}

pub(crate) fn says_the_same(one: &[DoStep], other: &[DoStep]) -> bool {
    let within = |a: &DoStep, b: &DoStep| a.args.iter().all(|arg| b.args.contains(arg));
    one.len() == other.len()
        && one.iter().zip(other).all(|(a, b)| {
            a.op == b.op
                && (a == b
                    || (!is_destructive_op(&a.op)
                        && !a.args.is_empty()
                        && !b.args.is_empty()
                        && (within(a, b) || within(b, a))))
        })
}

fn date_phrase(expr: &EvalExpr) -> Option<&str> {
    match expr {
        EvalExpr::DateOf(phrase) => Some(phrase),
        EvalExpr::Weekday(inner) => date_phrase(inner),
        _ => None,
    }
}

pub(crate) fn deletes_the_pointed_one(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    let rest = spaced.trim_start();
    let rest = rest.strip_prefix("please ").unwrap_or(rest);
    pointed_ordinal(user_text).is_some()
        && [
            "delete ",
            "remove ",
            "trash ",
            "erase ",
            "bin ",
            "get rid of ",
        ]
        .iter()
        .any(|verb| rest.starts_with(verb))
}

pub(crate) fn invents_a_date(prog: &EvalProgram, user_text: &str) -> bool {
    let said = normalized_words(user_text);
    prog.bindings.is_empty()
        && date_phrase(&prog.expr).is_some_and(|phrase| {
            !said_phrase(user_text, phrase)
                && phrase
                    .split(|c: char| !c.is_ascii_digit())
                    .filter(|digits| !digits.is_empty())
                    .any(|digits| {
                        let bare = digits.trim_start_matches('0');
                        !said.iter().any(|w| {
                            let number = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                            number.trim_start_matches('0') == bare && !number.is_empty()
                        })
                    })
        })
}

pub(crate) fn whose_birthday(user_text: &str) -> Option<String> {
    let words = normalized_words(user_text);
    let at = words
        .iter()
        .position(|w| matches!(w.as_str(), "birthday" | "bday"))?;
    let name = content_words(&words[..at].join(" "))
        .split_whitespace()
        .filter(|w| !matches!(*w, "when" | "whens" | "which" | "day" | "date"))
        .collect::<Vec<_>>()
        .join(" ");
    (!name.is_empty()).then_some(name)
}

pub(crate) fn asks_when(user_text: &str) -> Option<String> {
    let spaced = normalize_spaced_words(user_text);
    if ![
        " when is ",
        " when s ",
        " whens ",
        " when are ",
        " when do ",
        " when does ",
    ]
    .iter()
    .any(|opening| spaced.starts_with(opening))
    {
        return None;
    }
    let subject = content_words(user_text)
        .split_whitespace()
        .filter(|w| {
            !matches!(
                *w,
                "when"
                    | "whens"
                    | "next"
                    | "due"
                    | "first"
                    | "last"
                    | "thing"
                    | "things"
                    | "one"
                    | "free"
                    | "there"
                    | "day"
                    | "time"
                    | "week"
                    | "month"
                    | "overdue"
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    (!subject.is_empty()).then_some(subject)
}

pub(crate) fn asks_to_restore(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    says(
        &spaced,
        &[
            "restore",
            "restored",
            "undelete",
            "untrash",
            "unbin",
            "undo",
            "recover",
            "recovered",
            "trash",
            "trashed",
            "bin",
            "binned",
            "deleted",
            "bring back",
            "get back",
            "put back",
        ],
    ) || ((spaced.contains(" bring ") || spaced.contains(" put ") || spaced.contains(" get "))
        && says(&spaced, &["back", "out of"]))
}

const IRREGULAR: [(&str, &str); 27] = [
    ("paid", "pay"),
    ("bought", "buy"),
    ("sent", "send"),
    ("made", "make"),
    ("took", "take"),
    ("got", "get"),
    ("did", "do"),
    ("done", "do"),
    ("went", "go"),
    ("gave", "give"),
    ("wrote", "write"),
    ("met", "meet"),
    ("spoke", "speak"),
    ("told", "tell"),
    ("found", "find"),
    ("left", "leave"),
    ("brought", "bring"),
    ("sold", "sell"),
    ("ran", "run"),
    ("fed", "feed"),
    ("built", "build"),
    ("chose", "choose"),
    ("drove", "drive"),
    ("swept", "sweep"),
    ("hung", "hang"),
    ("saw", "see"),
    ("sorted", "sort"),
];

fn is_past_verb(word: &str) -> bool {
    IRREGULAR.iter().any(|(past, _)| *past == word)
        || (word.len() > 3 && word.ends_with("ed") && !matches!(word, "need" | "feed" | "seed"))
}

pub(crate) fn is_done_report(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    let spaced = normalize_spaced_words(user_text);
    if [" is done ", " are done ", " is finished ", " is sorted "]
        .iter()
        .any(|end| spaced.ends_with(end))
    {
        return !words.first().is_some_and(|w| {
            matches!(
                w.as_str(),
                "what"
                    | "whats"
                    | "which"
                    | "who"
                    | "how"
                    | "when"
                    | "why"
                    | "where"
                    | "is"
                    | "show"
                    | "tell"
                    | "list"
            )
        });
    }
    let Some(first) = words.first() else {
        return false;
    };
    if is_past_verb(first) && says(&spaced, &["just now", "already"]) {
        return !user_text.contains(|c: char| c.is_ascii_digit());
    }
    if !matches!(
        first.as_str(),
        "i" | "ive" | "just" | "already" | "we" | "weve"
    ) {
        return false;
    }
    words
        .iter()
        .skip(usize::from(!matches!(first.as_str(), "just" | "already")))
        .find(|w| {
            !matches!(
                w.as_str(),
                "ve" | "have" | "just" | "already" | "also" | "finally" | "now"
            )
        })
        .is_some_and(|w| is_past_verb(w))
}

fn is_filler(word: &str) -> bool {
    matches!(
        word,
        "i" | "ive"
            | "ve"
            | "we"
            | "weve"
            | "have"
            | "has"
            | "had"
            | "just"
            | "already"
            | "also"
            | "finally"
            | "now"
            | "my"
            | "our"
            | "the"
            | "a"
            | "an"
            | "some"
            | "his"
            | "her"
            | "their"
            | "your"
            | "is"
            | "are"
            | "was"
            | "it"
            | "that"
            | "this"
            | "today"
            | "yesterday"
            | "tonight"
            | "morning"
            | "to"
            | "for"
            | "of"
            | "and"
            | "with"
            | "on"
            | "at"
            | "in"
            | "from"
            | "me"
            | "s"
    )
}

pub(crate) fn done_search_words(user_text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in normalized_words(user_text) {
        if is_filler(&word) || matches!(word.as_str(), "done" | "finished" | "sorted") {
            continue;
        }
        if let Some((_, base)) = IRREGULAR.iter().find(|(past, _)| *past == word) {
            out.push((*base).to_owned());
        } else if let Some(stem) = word.strip_suffix("ed").filter(|s| s.len() > 2) {
            out.push(stem.to_owned());
        }
        out.push(word);
    }
    out
}

fn same_word(title: &str, said: &str) -> bool {
    let grows = |short: &str, long: &str| {
        short.len() >= 3
            && long.strip_prefix(short).is_some_and(|rest| {
                matches!(rest, "s" | "es" | "ed" | "ing")
                    || (rest == "d" && short.ends_with('e'))
                    || short
                        .chars()
                        .next_back()
                        .is_some_and(|c| rest == format!("{c}ed"))
            })
    };
    title == said
        || grows(title, said)
        || grows(said, title)
        || IRREGULAR
            .iter()
            .any(|(past, base)| *past == said && *base == title)
        || said
            .strip_suffix("ied")
            .is_some_and(|stem| title.strip_suffix('y') == Some(stem))
}

pub(crate) fn done_score(title: &str, user_text: &str) -> usize {
    let said: Vec<String> = normalized_words(user_text)
        .into_iter()
        .filter(|w| !is_filler(w))
        .collect();
    let title: Vec<String> = normalized_words(title)
        .into_iter()
        .filter(|w| !is_filler(w))
        .collect();
    let mut score = 0;
    let mut names_the_object = title.len() == 1;
    for word in &title {
        if let Some(hit) = said.iter().find(|s| same_word(word, s)) {
            score += 1;
            names_the_object |= !is_past_verb(hit);
        }
    }
    if names_the_object { score } else { 0 }
}

pub(crate) fn content_words(user_text: &str) -> String {
    normalized_words(user_text)
        .into_iter()
        .filter(|w| {
            !is_filler(w)
                && !matches!(
                    w.as_str(),
                    "can"
                        | "you"
                        | "could"
                        | "would"
                        | "please"
                        | "sum"
                        | "up"
                        | "summarise"
                        | "summarize"
                        | "summary"
                        | "show"
                        | "tell"
                        | "about"
                        | "what"
                        | "whats"
                        | "does"
                        | "do"
                        | "did"
                        | "say"
                        | "says"
                        | "find"
                        | "open"
                        | "read"
                        | "get"
                        | "give"
                        | "where"
                        | "wheres"
                        | "put"
                        | "keep"
                        | "kept"
                        | "leave"
                        | "left"
                        | "save"
                        | "saved"
                        | "store"
                        | "stored"
                        | "place"
                        | "placed"
                        | "search"
                        | "pull"
                        | "how"
                        | "many"
                        | "much"
                        | "any"
                        | "all"
                        | "note"
                        | "notes"
                        | "reminder"
                        | "reminders"
                        | "task"
                        | "tasks"
                        | "todo"
                        | "event"
                        | "events"
                        | "meeting"
                        | "meetings"
                        | "appointment"
                        | "appointments"
                        | "person"
                        | "people"
                        | "contact"
                        | "contacts"
                        | "document"
                        | "documents"
                        | "doc"
                        | "docs"
                        | "photo"
                        | "photos"
                        | "picture"
                        | "pictures"
                        | "workout"
                        | "workouts"
                        | "account"
                        | "accounts"
                        | "transaction"
                        | "transactions"
                )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn asks_for_own_item(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    let mut rest = spaced.trim_start();
    for polite in ["please ", "can you ", "could you "] {
        rest = rest.strip_prefix(polite).unwrap_or(rest);
    }
    [
        "find my ",
        "show me my ",
        "show my ",
        "where is my ",
        "where s my ",
        "wheres my ",
        "where are my ",
        "where did i ",
        "where have i ",
        "search for my ",
        "pull up my ",
    ]
    .iter()
    .any(|opening| rest.starts_with(opening))
}

pub(crate) fn asks_who_this_is(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    let mut rest = spaced.trim();
    for greeting in ["hi ", "hello ", "hey ", "so "] {
        rest = rest.strip_prefix(greeting).unwrap_or(rest);
    }
    matches!(
        rest.trim_end_matches(" exactly")
            .trim_end_matches(" please"),
        "who are you"
            | "who r u"
            | "who are u"
            | "what are you"
            | "what is your name"
            | "whats your name"
            | "what s your name"
    )
}

pub(crate) fn asks_what_is_held(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    if says(
        &spaced,
        &[
            "budget",
            "budgets",
            "leave",
            "balance the",
            "balance my books",
        ],
    ) {
        return false;
    }
    if says(&spaced, &["balance", "balances"]) {
        return true;
    }
    let Some((_, asked)) = spaced.split_once(" how much ") else {
        return false;
    };
    if (asked.contains(" altogether ") || asked.contains(" across "))
        && (asked.contains(" money ")
            || asked.contains(" account ")
            || asked.contains(" accounts "))
        && !asked.split_whitespace().any(|w| MOVES_MONEY.contains(&w))
    {
        return true;
    }
    let Some((held, _)) = asked.split_once(" in ") else {
        return false;
    };
    let words: Vec<&str> = held.split_whitespace().collect();
    words.iter().any(|w| {
        matches!(
            *w,
            "is" | "s" | "are" | "have" | "ve" | "got" | "left" | "sits" | "remains"
        )
    }) && !words.iter().any(|w| MOVES_MONEY.contains(w))
}

/// "and in the wallet?" after a question about what an account holds.
pub(crate) fn asks_what_is_held_too(user_text: &str, last_asked: Option<&str>) -> bool {
    let spaced = normalize_spaced_words(user_text);
    [" and ", " what about ", " how about "]
        .iter()
        .any(|opening| spaced.starts_with(opening))
        && !spaced.split_whitespace().any(|w| MOVES_MONEY.contains(&w))
        && last_asked.is_some_and(asks_what_is_held)
}

fn searched_names(stmt: &Statement) -> Vec<&str> {
    fn walk<'a>(expr: &'a BoolExpr, out: &mut Vec<&'a str>) {
        match expr {
            BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
                walk(a, out);
                walk(b, out);
            }
            BoolExpr::About(name)
            | BoolExpr::Ref(RefTarget::Name(name))
            | BoolExpr::Cmp {
                value: PredValue::Str(name) | PredValue::Ref(RefTarget::Name(name)),
                ..
            } => out.push(name),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Statement::Select(SelectStmt::Table(sel)) = stmt
        && let Some(filter) = &sel.filter
    {
        walk(filter, &mut out);
    }
    out
}

fn is_said(name: &str, user_text: &str) -> bool {
    let stem = |w: &str| w.strip_suffix('s').unwrap_or(w).to_owned();
    let said: Vec<String> = normalized_words(user_text)
        .iter()
        .map(|w| stem(w))
        .collect();
    normalized_words(name)
        .iter()
        .any(|w| w.len() > 2 && !is_filler(w) && said.contains(&stem(w)))
}

fn stands_alone(user_text: &str) -> bool {
    let spaced = normalize_spaced_words(user_text);
    let points_back = [
        " and ",
        " or ",
        " what about ",
        " how about ",
        " only ",
        " just ",
    ]
    .iter()
    .any(|opening| spaced.starts_with(opening))
        || says(
            &spaced,
            &[
                "it", "its", "that", "this", "those", "these", "them", "they", "their", "one",
                "ones", "there", "same", "he", "she", "him", "her", "his", "else", "also",
                "instead", "again",
            ],
        );
    !points_back && !content_words(user_text).is_empty()
}

/// A complete new question answered with the search of the question before it.
pub(crate) fn repeats_the_last_search(
    stmt: &Statement,
    prev_stmt: Option<&str>,
    user_text: &str,
) -> bool {
    let names = searched_names(stmt);
    let Some(prev) = prev_stmt.map(str::to_lowercase) else {
        return false;
    };
    !names.is_empty()
        && names.iter().all(|name| {
            prev.contains(&format!("'{}'", name.to_lowercase())) && !is_said(name, user_text)
        })
        && stands_alone(user_text)
}

pub(crate) fn searches_what_was_said(stmt: &Statement, user_text: &str) -> bool {
    searched_names(stmt)
        .iter()
        .any(|name| is_said(name, user_text))
}

/// Verbs that ask what an account saw pass through it, not what it holds.
const MOVES_MONEY: [&str; 18] = [
    "spend",
    "spent",
    "spending",
    "pay",
    "paid",
    "cost",
    "costs",
    "put",
    "moved",
    "sent",
    "transferred",
    "received",
    "earned",
    "came",
    "coming",
    "went",
    "going",
    "due",
];

pub(crate) fn balance_of_everything(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    let has_balance_term = words
        .iter()
        .any(|w| matches!(w.as_str(), "balance" | "balances"));
    let has_money_across = words
        .iter()
        .any(|w| matches!(w.as_str(), "money" | "account" | "accounts"))
        && words
            .iter()
            .any(|w| matches!(w.as_str(), "altogether" | "across" | "total"));
    (has_balance_term || has_money_across)
        && words.iter().all(|w| {
            matches!(
                w.as_str(),
                "balance"
                    | "balances"
                    | "account"
                    | "accounts"
                    | "bank"
                    | "money"
                    | "cash"
                    | "total"
                    | "altogether"
                    | "across"
                    | "current"
                    | "overall"
                    | "available"
                    | "my"
                    | "the"
                    | "a"
                    | "all"
                    | "what"
                    | "whats"
                    | "s"
                    | "is"
                    | "are"
                    | "do"
                    | "i"
                    | "have"
                    | "got"
                    | "how"
                    | "much"
                    | "show"
                    | "me"
                    | "tell"
                    | "check"
                    | "of"
                    | "in"
                    | "right"
                    | "now"
                    | "today"
                    | "please"
                    | "can"
                    | "you"
            )
        })
}

pub(crate) fn account_score(title: &str, kind: &str, user_text: &str) -> usize {
    let words = normalized_words(user_text);
    let said = |w: &str| {
        !matches!(w, "account" | "bank" | "the" | "my" | "of")
            && words
                .iter()
                .any(|x| x == w || x.strip_suffix('s') == Some(w))
    };
    let mut named = normalized_words(title);
    named.extend(normalized_words(kind));
    named.sort();
    named.dedup();
    named.iter().filter(|w| said(w)).count()
}

pub(crate) fn ordinal_reference(surface: &str) -> Option<Ordinal> {
    let words = normalized_words(surface);
    let core: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| !matches!(*w, "the" | "that" | "one" | "item"))
        .collect();
    match core.as_slice() {
        [only] => ordinal_word(only),
        _ => None,
    }
}

fn ordinal_word(word: &str) -> Option<Ordinal> {
    let nth = match word {
        "first" => 1,
        "second" => 2,
        "third" => 3,
        "fourth" => 4,
        "fifth" => 5,
        "sixth" => 6,
        "seventh" => 7,
        "eighth" => 8,
        "ninth" => 9,
        "tenth" => 10,
        "last" => return Some(Ordinal::Last),
        other => ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|s| other.strip_suffix(s))?
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)?,
    };
    Some(Ordinal::Nth(nth))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ordinal {
    Nth(usize),
    Last,
}

pub(crate) fn pointed_ordinal(user_text: &str) -> Option<Ordinal> {
    let words = normalized_words(user_text);
    words.windows(3).find_map(|w| {
        if !matches!(w[0].as_str(), "the" | "that") || w[2] != "one" {
            return None;
        }
        ordinal_word(&w[1])
    })
}

pub(crate) fn said_phrase(user_text: &str, phrase: &str) -> bool {
    normalize_spaced_words(user_text).contains(&normalize_spaced_words(phrase))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_statement;
    use crate::turn_eval::resolve_now;

    fn events(filter: &str) -> String {
        centraid_domain::chat_dialect::select_where("*", "events", filter)
    }

    fn now() -> Zoned {
        resolve_now(Some("2026-12-23T10:00:00"), "UTC")
    }

    fn clock(text: &str) -> Option<(i8, i8)> {
        spoken_clock(text).and_then(|c| resolve_clock(c, text))
    }

    fn steps(stmt: &str) -> Vec<DoStep> {
        match parse_statement(stmt).unwrap() {
            Statement::Do(steps) => steps,
            other => panic!("{other}"),
        }
    }

    fn normal(stmt: &str, said: &str) -> String {
        Statement::Do(normalise_do(steps(stmt), said, &now()).steps).to_string()
    }

    fn written(stmt: &str) -> String {
        Statement::Do(steps(stmt)).to_string()
    }

    #[test]
    fn one_spoken_clock_time_is_read() {
        for (said, expected) in [
            ("call mum at 9", (9, 0)),
            ("call mum at 8:30", (8, 30)),
            ("call mum at 9pm", (21, 0)),
            ("call mum at 21:00", (21, 0)),
            ("call mum 9 p.m.", (21, 0)),
            ("call mum at 7 o'clock", (7, 0)),
            ("stretch at 5 tomorrow", (17, 0)),
            ("lunch at 12", (12, 0)),
            ("take it tonight at 9", (21, 0)),
            ("this evening at 6:15 water the basil", (18, 15)),
            ("run in the morning at 6", (6, 0)),
            ("standup at 09:00 tonight", (9, 0)),
        ] {
            assert_eq!(clock(said), Some(expected), "{said}");
        }
    }

    #[test]
    fn a_number_that_is_not_one_time_is_left_alone() {
        for said in [
            "meet at 9 baker street",
            "a table at 5 people",
            "buy 9 eggs",
            "from 3 to 4pm",
            "at 3pm or at 5pm",
            "see you tonight at 12",
            "gate 21",
        ] {
            assert_eq!(clock(said), None, "{said}");
        }
    }

    #[test]
    fn a_dropped_time_joins_the_one_date() {
        assert_eq!(
            normal(
                "do(task.add(title='Meds', due=at('tonight')))",
                "remind me tonight at 9"
            ),
            written("do(task.add(title='Meds', due=at('2026-12-23 21:00')))")
        );
        for (stmt, said) in [
            (
                "do(task.add(title='Meds', due=at('tonight')))",
                "remind me tonight",
            ),
            (
                "do(task.add(title='Meds', due=at('tomorrow 07:00')))",
                "remind me an hour before 9",
            ),
            (
                "do(task.add(title='A', due=at('tomorrow')), task.add(title='B', due=at('friday')))",
                "two things at 9",
            ),
        ] {
            assert_eq!(normal(stmt, said), written(stmt), "{said}");
        }
    }

    #[test]
    fn a_value_twelve_hours_from_the_said_time_is_corrected() {
        let write = |v: &str| format!("do(event.propose(title='A', starts=at('{v}')))");
        for (said, model, fixed) in [
            ("walk at 11:15", "today 23:15", "today 11:15"),
            ("walk tomorrow at 8:15", "tomorrow 20:15", "tomorrow 08:15"),
            ("walk at 8:15pm", "today 08:15", "today 20:15"),
            ("tonight at 7", "today 07:00", "today 19:00"),
            ("dinner at 8", "friday 20:00", "friday 20:00"),
            ("walk at 11:15", "today 13:00", "today 11:15"),
            ("walk an hour before at 11", "today 10:00", "today 10:00"),
            ("move my 9am standup to 10", "today 10:00", "today 10:00"),
            ("walk later", "today 20:15", "today 20:15"),
        ] {
            assert_eq!(
                normal(&write(model), said),
                written(&write(fixed)),
                "{said} {model}"
            );
        }
    }

    #[test]
    fn a_cancelled_task_goes_to_trash_and_a_cancelled_event_stays() {
        let task = "do(task.cancel(id=ref('plumber')))";
        let gone = normalise_do(steps(task), "cancel the plumber thing", &now());
        assert_eq!(gone.steps[0].op, "entity.trash");
        assert_eq!(gone.kinds, [Some("task")]);
        let event = "do(event.cancel(id=ref('coffee')))";
        assert_eq!(normal(event, "cancel coffee with leo"), written(event));
        assert_eq!(normal(event, "coffee is off"), written(event));
        assert_eq!(
            normal(event, "get rid of the coffee with leo"),
            written("do(entity.trash(id=ref('coffee')))")
        );
    }

    #[test]
    fn an_unsaid_repeat_or_priority_is_dropped_and_a_said_one_stays() {
        let stmt = "do(task.add(title='Bins', rule='FREQ=WEEKLY', priority=high))";
        assert_eq!(
            normal(stmt, "remind me about the bins"),
            written("do(task.add(title='Bins'))")
        );
        assert_eq!(normal(stmt, "urgent, bins every week"), written(stmt));
        assert_eq!(
            normal(stmt, "bins on mondays, high priority"),
            written(stmt)
        );
    }

    #[test]
    fn the_sign_of_a_shift_follows_the_words() {
        let shift = |v: &str| format!("do(event.edit(id=ref(it), shift=interval '{v}'))");
        for (said, model, fixed) in [
            ("push it back 30 minutes", "-30 minutes", "30 minutes"),
            ("an hour later", "-1 hours", "1 hours"),
            ("delay it by a day", "-1 days", "1 days"),
            ("bring it forward an hour", "1 hours", "-1 hours"),
            ("an hour earlier", "1 hours", "-1 hours"),
            ("move it by an hour", "-1 hours", "-1 hours"),
            ("move it to the day after tomorrow", "-1 days", "-1 days"),
        ] {
            assert_eq!(
                normal(&shift(model), said),
                written(&shift(fixed)),
                "{said}"
            );
        }
    }

    #[test]
    fn a_plan_becomes_an_event_and_a_past_catch_up_stays_logged() {
        let log = |when: &str| {
            format!("do(touch.log(people=ref('Priya'), kind=in_person, starts=at('{when}')))")
        };
        assert_eq!(
            normal(&log("friday 13:00"), "lunch with priya on friday at 1pm"),
            written("do(event.propose(title='Lunch with Priya', starts=at('friday 13:00')))")
        );
        assert_eq!(
            normal(&log("today"), "set up something with priya"),
            written("do(event.propose(title='Meeting with Priya', starts=at('today')))")
        );
        assert_eq!(
            normal(&log("friday"), "met priya on friday"),
            written(&log("last friday"))
        );
        for (when, said) in [
            ("yesterday", "had lunch with priya yesterday"),
            ("today", "coffee with priya today"),
            ("tonight", "logged dinner with priya tonight"),
        ] {
            assert_eq!(normal(&log(when), said), written(&log(when)), "{said}");
        }
    }

    #[test]
    fn event_titles_come_from_the_words() {
        assert_eq!(
            event_title("call with rohan on monday at 4pm", Some("Rohan"), "call"),
            "Call with Rohan"
        );
        assert_eq!(
            event_title("schedule a review next week", None, ""),
            "Review"
        );
        assert_eq!(
            event_title(
                "put drinks with sam in my calendar tomorrow",
                Some("Sam"),
                ""
            ),
            "Drinks with Sam"
        );
    }

    #[test]
    fn a_report_of_something_done_is_recognised() {
        for said in [
            "i renewed my passport",
            "ive paid the electricity bill",
            "i've watered the plants",
            "just sent the invoice",
            "the laundry is done",
        ] {
            assert!(is_done_report(said), "{said}");
        }
        for said in [
            "i need to renew my passport",
            "renew passport",
            "what is done",
            "i want the electricity bill back",
        ] {
            assert!(!is_done_report(said), "{said}");
        }
    }

    #[test]
    fn a_done_report_scores_the_task_it_names() {
        let said = "i renewed my passport";
        assert_eq!(done_score("Renew passport", said), 2);
        assert_eq!(done_score("Passport", said), 1);
        assert_eq!(done_score("Renew insurance", said), 0);
        assert_eq!(
            done_score("Pay electricity bill", "ive paid the electricity bill"),
            3
        );
        assert_eq!(done_score("Pay rent", "ive paid the electricity bill"), 0);
        assert_eq!(done_score("Card", "i parked the car"), 0);
    }

    #[test]
    fn restoring_must_be_asked_for() {
        for said in [
            "restore my note",
            "bring the note back",
            "take it out of trash",
        ] {
            assert!(asks_to_restore(said), "{said}");
        }
        for said in ["i renewed my passport", "i paid him back"] {
            assert!(!asks_to_restore(said), "{said}");
        }
    }

    #[test]
    fn own_items_and_ordinals_are_recognised() {
        assert!(asks_for_own_item("where did i put the spare keys"));
        assert!(asks_for_own_item("can you find my visa letter"));
        assert!(!asks_for_own_item("how do i find my way"));
        assert_eq!(
            content_words("where did i put the spare keys"),
            "spare keys"
        );
        assert_eq!(
            pointed_ordinal("where is the second one"),
            Some(Ordinal::Nth(2))
        );
        assert_eq!(pointed_ordinal("open the last one"), Some(Ordinal::Last));
        assert_eq!(pointed_ordinal("the 3rd one"), Some(Ordinal::Nth(3)));
        assert_eq!(pointed_ordinal("my second meeting"), None);
        assert_eq!(pointed_ordinal("i only need one"), None);
    }

    #[test]
    fn a_time_still_to_come_takes_the_other_half_of_today() {
        let task = |v: &str| format!("do(task.add(title='A', due=at('{v}')))");
        for (said, model, fixed) in [
            ("remind me at 7 to call dad", "today 07:00", "today 19:00"),
            ("remind me at 7 to call dad", "today", "today 19:00"),
            ("remind me at 11 to call dad", "today", "2026-12-23 11:00"),
            (
                "remind me tomorrow at 7",
                "tomorrow 17:00",
                "tomorrow 07:00",
            ),
            ("remind me at 7am", "today 19:00", "today 07:00"),
            ("remind me every day at 7", "today 07:00", "today 07:00"),
        ] {
            let got = normal(&task(model), said);
            let want = if model == "today" && fixed.starts_with("today") {
                written(&task("2026-12-23 19:00"))
            } else {
                written(&task(fixed))
            };
            assert_eq!(got, want, "{said} {model}");
        }
    }

    #[test]
    fn a_read_keeps_the_said_time_and_dates_a_time_phrase() {
        let read = |said: &str, stmt: &str| {
            let mut stmt = parse_statement(stmt).unwrap();
            correct_reading(&mut stmt, said, &now());
            stmt.to_string()
        };
        let same = |stmt: &str| parse_statement(stmt).unwrap().to_string();
        let free =
            |v: &str| centraid_domain::chat_dialect::select_scalar(&format!("free_at('{v}')"));
        assert_eq!(
            read("am i free on Dec 25 at 4pm", &free("2026-12-25")),
            same(&free("2026-12-25 16:00"))
        );
        assert_eq!(
            read("am i free on Dec 25", &free("2026-12-25")),
            same(&free("2026-12-25"))
        );
        let stmt = read("and Friday?", &events("about('friday')"));
        assert_eq!(stmt, same(&events("during('friday')")));
        for kept in [events("about('standup')"), events("about('may')")] {
            assert_eq!(read("anything", &kept), same(&kept));
        }
    }

    #[test]
    fn a_span_nobody_said_gives_way_to_the_said_day() {
        let task = |v: &str| format!("do(task.add(title='A', due=at('{v}')))");
        assert_eq!(
            normal(&task("this week"), "email Farah this evening at 6:45"),
            written(&task("2026-12-23 18:45"))
        );
        assert_eq!(
            normal(&task("next week"), "email Farah next week"),
            written(&task("next week"))
        );
        assert_eq!(
            normal(&task("this weekend"), "email Farah today or friday"),
            written(&task("this weekend"))
        );
    }

    #[test]
    fn a_said_amount_becomes_a_shift_on_an_edit() {
        let edit = |args: &str| format!("do(event.edit(id=ref('Standup'), {args}))");
        let shift = |v: &str| written(&edit(&format!("shift=interval '{v}'")));
        let timed = edit("starts=at('today 13:00')");
        assert_eq!(normal(&timed, "make it an hour later"), shift("1 hours"));
        assert_eq!(
            normal(&timed, "bring it forward by half an hour"),
            shift("-30 minutes")
        );
        assert_eq!(normal(&timed, "move it to 1pm"), written(&timed));
        assert_eq!(normal(&timed, "move it later"), written(&timed));
    }

    #[test]
    fn a_birthday_keeps_its_repeat_and_more_words_delete() {
        let task = "do(task.add(title='A', rule='FREQ=YEARLY'))";
        assert_eq!(normal(task, "add dads birthday on 3 May"), written(task));
        assert_eq!(
            normal(task, "add a dentist visit on 3 May"),
            written("do(task.add(title='A'))")
        );
        let event = "do(event.cancel(id=ref('coffee')))";
        assert_eq!(
            normalise_do(steps(event), "throw out the coffee", &now()).steps[0].op,
            "entity.trash"
        );
    }

    #[test]
    fn a_title_keeps_a_place_that_starts_like_a_time() {
        for (said, title) in [
            (
                "lunch with Priya in the park on friday",
                "Lunch with Priya in the park",
            ),
            (
                "lunch with Priya on the terrace",
                "Lunch with Priya on the terrace",
            ),
            ("lunch with Priya in the evening", "Lunch with Priya"),
            ("lunch with Priya on the 5th", "Lunch with Priya"),
        ] {
            assert_eq!(event_title(said, Some("Priya"), ""), title, "{said}");
        }
    }

    #[test]
    fn a_time_said_in_words_is_read_in_digits() {
        for (said, read) in [
            (
                "feed the cat tomorrow at half past six",
                "feed the cat tomorrow at 6:30",
            ),
            ("call Priya at quarter to nine.", "call Priya at 8:45."),
            (
                "lunch at a quarter past one, please",
                "lunch at 1:15, please",
            ),
            ("leave at ten to six tomorrow", "leave at 5:50 tomorrow"),
            ("train at twenty five past 7", "train at 7:25"),
            ("be there by quarter to one", "be there by 12:45"),
            ("gym at seven thirty tonight", "gym at 7:30 tonight"),
            ("lock up at eleven tonight", "lock up at 11 tonight"),
            ("supper at half eight", "supper at 8:30"),
            (
                "ring Sam at five o\u{2019}clock",
                "ring Sam at 5 o\u{2019}clock",
            ),
            ("stretch at noon tomorrow", "stretch at 12pm tomorrow"),
            (
                "events after seven in the evening",
                "events after 7:00 in the evening",
            ),
            ("I ran for half an hour", "I ran for 30 minutes"),
            (
                "swam for an hour and a half today",
                "swam for 90 minutes today",
            ),
        ] {
            assert_eq!(time_in_digits(said), read, "{said}");
        }
        for kept in [
            "ten to six people are coming",
            "open from ten to six",
            "invite two friends to dinner at three oaks",
            "spent a quarter to half of it",
            "leave half an apple",
            "add a note: the bus leaves at half past six",
            "event \"Half past six club\" on friday",
            "remind me at 7pm",
        ] {
            assert_eq!(time_in_digits(kept), kept);
        }
    }

    #[test]
    fn a_said_length_keeps_its_unit() {
        for (said, seconds) in [
            ("I ran for 30 minutes", Some(1800)),
            ("swam 45min today", Some(2700)),
            ("hiked 1 hour 10 minutes", Some(4200)),
            ("hiked 2 hours and 5 min", Some(7500)),
            ("ran 5 km", None),
            ("ran 400m", None),
            ("ran 30 minutes then walked 20 minutes", None),
        ] {
            assert_eq!(seconds_said(said), seconds, "{said}");
        }
        let logged = |said: &str| {
            let step = DoStep {
                op: "workout.log".to_owned(),
                args: vec![
                    ("title".to_owned(), DoValue::Str("Run".to_owned())),
                    ("moving_s".to_owned(), DoValue::Number("30".to_owned())),
                ],
            };
            let now = "2026-12-23T17:00[Asia/Kolkata]".parse().unwrap();
            let steps = normalise_do(vec![step], said, &now).steps;
            steps[0]
                .args
                .iter()
                .find(|(k, _)| k == "moving_s")
                .map(|(_, v)| v.clone())
        };
        for (said, done) in [
            ("did yoga for 30 minutes today", true),
            ("I did 20 minutes of rowing", true),
            ("did I do yoga today", false),
            ("did the run go well", false),
        ] {
            assert_eq!(says_it_was_done(said), done, "{said}");
        }
        let number = |n: &str| Some(DoValue::Number(n.to_owned()));
        assert_eq!(logged("log a 30 minute run"), number("1800"));
        assert_eq!(logged("log a 30 second sprint run"), number("30"));
    }

    #[test]
    fn before_and_after_a_time_are_kept() {
        let read = |said: &str, during: &str| {
            let mut stmt = parse_statement(&events(&format!("during('{during}')"))).unwrap();
            let now = "2026-12-23T17:00[Asia/Kolkata]".parse().unwrap();
            correct_reading(&mut stmt, said, &now);
            stmt.to_string()
        };
        let before = read("what's on friday before 5pm", "friday 17:00");
        assert!(
            before.contains("during('friday')") && before.contains("start < at('friday 17:00')")
        );
        let after = read(
            "anything on friday after 7:00 in the evening?",
            "friday 19:00",
        );
        assert!(
            after.contains("during('friday')") && after.contains("start >= at('friday 19:00')")
        );
        let split = read(
            "what's on friday before 10",
            "friday') AND during('today 10:00",
        );
        assert!(split.contains("start < at('friday 10:00')") && !split.contains("today"));
        assert_eq!(split.matches("during(").count(), 1);
        assert!(read("what's on friday at 5pm", "friday 17:00").contains("during('friday 17:00')"));
        assert!(
            read(
                "who is free after 3 meetings on friday at 5pm",
                "friday 17:00"
            )
            .contains("during('friday 17:00')")
        );
    }

    #[test]
    fn a_time_on_another_day_is_not_todays() {
        let filter = |day: &str| {
            BoolExpr::And(
                Box::new(BoolExpr::During(day.to_owned())),
                Box::new(BoolExpr::Cmp {
                    column: "start".to_owned(),
                    op: CmpOp::Ge,
                    value: PredValue::At("today 16:00".to_owned()),
                }),
            )
        };
        let placed = |day: &str, said: &str| {
            let mut expr = filter(day);
            time_on_the_day_asked(&mut expr, said);
            expr.to_string()
        };
        assert!(placed("tomorrow", "anything on tomorrow after 4").contains("tomorrow 16:00"));
        assert!(placed("tomorrow", "from today at 4 to tomorrow").contains("today 16:00"));
        assert!(placed("this week", "this week after 4").contains("today 16:00"));
    }

    #[test]
    fn a_new_question_is_not_the_one_before_it() {
        let vault = |search: &str| {
            centraid_domain::chat_dialect::select_where("*", "vault", &format!("about('{search}')"))
        };
        let repeats = |search: &str, said: &str| {
            let stmt = parse_statement(&vault(search)).unwrap();
            repeats_the_last_search(&stmt, Some(&vault("Spare keys")), said)
        };
        assert!(repeats(
            "spare keys",
            "what does my lease say about parking"
        ));
        for said in [
            "where did i put the spare key",
            "when did i write that",
            "and the parking?",
            "only the notes",
            "show me",
        ] {
            assert!(!repeats("spare keys", said), "{said}");
        }
        assert!(!repeats("parking", "what does my lease say about parking"));
        let last = Some("how much is in my HDFC account");
        assert!(asks_what_is_held_too("and in the wallet", last));
        assert!(!asks_what_is_held_too("and spent in the wallet", last));
        assert!(!asks_what_is_held_too(
            "and in the wallet",
            Some("what did I spend")
        ));
    }

    #[test]
    fn identity_balances_and_ordinal_refs_are_recognised() {
        for said in ["who are you", "hey what are you", "whats your name?"] {
            assert!(asks_who_this_is(said), "{said}");
        }
        for said in ["who are you meeting", "what are you doing friday"] {
            assert!(!asks_who_this_is(said), "{said}");
        }
        for said in [
            "whats my cash balance",
            "how much money is in HDFC savings",
            "how much is sitting in my HDFC account",
            "how much have we still got in the PPF",
            "how much money do I have left in Wallet",
        ] {
            assert!(asks_what_is_held(said), "{said}");
        }
        for said in [
            "how much have I spent in HDFC this month",
            "how much is going in to savings",
            "how much is due in January",
            "how much did I put in the wallet",
        ] {
            assert!(!asks_what_is_held(said), "{said}");
        }
        for said in [
            "how much is left in my groceries budget",
            "what is my leave balance",
            "help me balance the books",
            "how much did i spend",
        ] {
            assert!(
                !asks_what_is_held(said)
                    || (!balance_of_everything(said) && account_score("HDFC", "", said) == 0),
                "{said}"
            );
        }
        assert_eq!(ordinal_reference("the second one"), Some(Ordinal::Nth(2)));
        assert_eq!(ordinal_reference("last"), Some(Ordinal::Last));
        assert_eq!(ordinal_reference("second draft"), None);
    }
}
