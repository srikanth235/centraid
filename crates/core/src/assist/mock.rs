//! A deterministic stand-in for the on-device model (owner ruling 2026-12-01, #1217): a debug
//! build run with `CENTRAID_MOCK_MODEL=1`, and tests, answer a whole chat without weights. It is
//! compiled out of release builds.
//!
//! | The question holds | The turn |
//! | --- | --- |
//! | `remind me to <x>` | proposes a reminder titled `<x>` (a change card) |
//! | a phrase of [`COMMANDS`] | its SQL+do command, on the date the question names when it names one |
//! | `move them to <a date>` | a new date for open tasks (one card, every row) |
//! | `weather` | a route no one can read ("I didn’t understand. Did you mean:") |
//! | `break the model` | a model failure ("Didn’t finish.") |
//! | anything else | a short reply, streamed word by word (`CENTRAID_MOCK_MODEL_PACE_MS` slows it) |

use centraid_assist::model::{GenerateOutput, GenerateRequest, Model, ModelError};

pub const ENV: &str = "CENTRAID_MOCK_MODEL";

/// Milliseconds to wait between streamed words, so a person can reach Stop in a simulator.
pub const PACE_ENV: &str = "CENTRAID_MOCK_MODEL_PACE_MS";

pub const REPLY: &str =
    "This answer comes from the test model on this phone. It streams one word at a time.";

#[must_use]
pub fn wanted() -> bool {
    std::env::var(ENV).is_ok_and(|value| value == "1")
}

const COMMANDS: &[(&str, &str, &str, &str)] = &[
    ("plumber", "*", "events", "about('plumber')"),
    ("than last month", "*", "workouts", ""),
    ("due", "*", "tasks", "status = 'open'"),
    ("sleep", "*", "daily_figures", "metric = 'sleep_min'"),
    ("steps", "*", "daily_figures", "metric = 'steps'"),
    (
        "eating out",
        "sum(amount)",
        "transactions",
        "flow = 'spending' AND category = 'eating out'",
    ),
    ("spend", "sum(amount)", "transactions", "flow = 'spending'"),
    ("photos", "*", "photos", ""),
    ("ravi", "*", "people", "about('Ravi')"),
    ("lunch", "*", "events", "about('Lunch with Ana')"),
    ("lease", "*", "notes", "about('lease')"),
    ("today", "*", "events", ""),
];

pub struct MockModel;

impl Model for MockModel {
    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let typed = resolved(&request.dynamic_prompt);
        let asked = typed.to_lowercase();
        if asked.contains("break the model") {
            return Err(ModelError::Engine("asked to fail".to_owned()));
        }
        if request.gbnf_grammar.is_some() {
            return Ok(output(route(&typed)));
        }
        let pace = std::env::var(PACE_ENV)
            .ok()
            .and_then(|ms| ms.parse::<u64>().ok())
            .map(std::time::Duration::from_millis);
        for piece in REPLY.split_inclusive(' ') {
            if request.cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            on_token(piece);
            if let Some(pace) = pace {
                std::thread::sleep(pace);
            }
        }
        Ok(output(REPLY.to_owned()))
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

fn output(text: String) -> GenerateOutput {
    GenerateOutput {
        tokens_generated: u32::try_from(text.split_whitespace().count()).unwrap_or(u32::MAX),
        text,
        decision_prob: Some(1.0),
    }
}

/// The member's words: the last line of the user block, after everything the harness grounded.
fn question(prompt: &str) -> &str {
    let user = prompt
        .rsplit_once("<|im_end|>")
        .map_or(prompt, |(user, _)| user);
    user.rsplit_once('\n').map_or(user, |(_, last)| last).trim()
}

/// The question with each value handle the grounder swapped in (`@n1`) put back from the
/// prompt's `VALUES:` line, so a number the member typed reaches the title as typed.
fn resolved(prompt: &str) -> String {
    let mut asked = question(prompt).to_owned();
    let Some(values) = prompt.lines().find_map(|line| line.strip_prefix("VALUES:")) else {
        return asked;
    };
    for pair in values.split(" @").map(|p| p.trim_start_matches('@')) {
        if let Some((handle, value)) = pair.split_once('=') {
            asked = asked.replace(&format!("@{handle}"), value.trim());
        }
    }
    asked
}

fn date_phrase(asked: &str) -> Option<String> {
    for phrase in [
        "day after tomorrow",
        "day before yesterday",
        "this week",
        "last week",
        "next week",
        "this month",
        "last month",
        "next month",
        "this year",
        "last year",
        "tomorrow",
        "yesterday",
        "today",
    ] {
        if asked.contains(phrase) {
            return Some(phrase.to_owned());
        }
    }
    asked
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .find(|tok| {
            tok.len() == 10
                && tok.as_bytes()[4] == b'-'
                && tok.as_bytes()[7] == b'-'
                && tok
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        })
        .map(str::to_owned)
}

fn route(typed: &str) -> String {
    let asked = typed.to_ascii_lowercase();
    if let Some(at) = asked.find("remind me to ") {
        let title: String = typed[at + "remind me to ".len()..]
            .trim()
            .trim_end_matches(['.', '?', '!'])
            .chars()
            .filter(|c| !matches!(c, '\'' | '\\'))
            .collect();
        let title = if title.is_empty() {
            "A reminder".to_owned()
        } else {
            title
        };
        return format!("do(task.add(title='{title}'))");
    }
    if asked.contains("weather") {
        return "no tool fits".to_owned();
    }
    if let Some(at) = asked.find("move them to ") {
        let when = asked[at + "move them to ".len()..]
            .trim()
            .trim_end_matches(['.', '?', '!']);
        let when = date_phrase(when).unwrap_or_else(|| when.to_owned());
        let open = centraid_domain::chat_dialect::subquery_ids("tasks", Some("status = 'open'"));
        return format!("do(task.edit(id={open}, due=at('{when}')))");
    }
    let Some((_, cols, table, base_where)) =
        COMMANDS.iter().find(|(held, ..)| asked.contains(held))
    else {
        return "CHAT()".to_owned();
    };
    let during = date_phrase(&asked).map(|phrase| format!("during('{phrase}')"));
    match (base_where.is_empty(), during) {
        (true, None) => centraid_domain::chat_dialect::select_cols(cols, table),
        (true, Some(d)) => centraid_domain::chat_dialect::select_where(cols, table, &d),
        (false, None) => centraid_domain::chat_dialect::select_where(cols, table, base_where),
        (false, Some(d)) => centraid_domain::chat_dialect::select_where(
            cols,
            table,
            &format!("{base_where} AND {d}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_domain::chat_dialect;

    #[test]
    fn the_question_is_the_last_line_of_the_user_block() {
        let prompt = "<|im_start|>user\nSTATE: @p0\nRecent: remind me to x\nWhat is due?<|im_end|>\n<|im_start|>assistant\n";
        assert_eq!(question(prompt), "What is due?");
    }

    #[test]
    fn each_set_prompt_routes_to_its_turn() {
        assert_eq!(
            route("Remind me to bring Ana a card."),
            "do(task.add(title='bring Ana a card'))"
        );
        assert!(route("when did i last see the plumber?").contains("FROM events"));
        assert_eq!(
            route("what is due this week?"),
            chat_dialect::select_where("*", "tasks", "status = 'open' AND during('this week')")
        );
        assert_eq!(
            route("what is due?"),
            chat_dialect::select_where("*", "tasks", "status = 'open'")
        );
        assert_eq!(route("hello"), "CHAT()");
    }
}
