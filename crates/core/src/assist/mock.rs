//! A deterministic stand-in for the on-device model (owner ruling 2026-12-01, #1217): a debug
//! build run with `CENTRAID_MOCK_MODEL=1`, and tests, answer a whole chat without weights. It is
//! compiled out of release builds.
//!
//! | The question holds | The turn |
//! | --- | --- |
//! | `remind me to <x>` | proposes a reminder titled `<x>` (a change card) |
//! | `plumber` | a read that matches no row ("events · \"plumber\"\n\nNothing in your vault answers that.") |
//! | `due` | a read of the reminders |
//! | `weather` | a route no one can read ("I didn’t understand that.") |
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
        let asked = resolved(&request.dynamic_prompt).to_lowercase();
        if asked.contains("break the model") {
            return Err(ModelError::Engine("asked to fail".to_owned()));
        }
        if request.gbnf_grammar.is_some() {
            return Ok(output(route(&asked)));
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

fn route(asked: &str) -> String {
    if let Some(at) = asked.find("remind me to ") {
        let title: String = asked[at + "remind me to ".len()..]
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
    if asked.contains("plumber") {
        return centraid_domain::chat_dialect::select_where("*", "events", "about('plumber')");
    }
    if asked.contains("due") {
        return centraid_domain::chat_dialect::select_where("*", "tasks", "status = 'open'");
    }
    if asked.contains("weather") {
        return "no tool fits".to_owned();
    }
    "CHAT()".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_is_the_last_line_of_the_user_block() {
        let prompt = "<|im_start|>user\nSTATE: @p0\nRecent: remind me to x\nWhat is due?<|im_end|>\n<|im_start|>assistant\n";
        assert_eq!(question(prompt), "What is due?");
    }

    #[test]
    fn each_set_prompt_routes_to_its_turn() {
        assert_eq!(
            route("remind me to bring ana a card."),
            "do(task.add(title='bring ana a card'))"
        );
        assert!(route("when did i last see the plumber?").contains("FROM events"));
        assert!(route("what is due this week?").contains("FROM tasks"));
        assert_eq!(route("hello"), "CHAT()");
    }
}
