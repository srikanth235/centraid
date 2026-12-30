//! Suggested opening questions for an empty chat: the fixed general ones, a few per app.
//! The starters Chat opens with, built from what the vault holds today, are the core's
//! (`centraid_core::assist::starters`); these fill whatever those leave open.
//!
//! Deterministic and read-only: never names a vault row and never triggers a write.

/// How many suggestions the chat offers.
pub const SUGGESTIONS: usize = 3;

/// One suggested starting prompt and the app it targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub app: String,
    pub text: String,
}

fn say(app: &str, text: &str) -> Suggestion {
    Suggestion {
        app: app.to_owned(),
        text: text.to_owned(),
    }
}

fn candidates(app: &str) -> Vec<Suggestion> {
    let questions: [&str; 3] = match app {
        "reminders" => [
            "What is due today?",
            "What is coming up?",
            "What is overdue?",
        ],
        "calendar" => [
            "What is on my calendar this week?",
            "What is on tomorrow?",
            "What is on today?",
        ],
        "people" => [
            "Who is in my circle?",
            "Who did I talk to lately?",
            "Who have I starred?",
        ],
        "photos" => [
            "Show my newest photos",
            "What albums do I have?",
            "Which photos are starred?",
        ],
        "notes" => [
            "What notes did I write lately?",
            "What notebooks do I have?",
            "Which notes are starred?",
        ],
        "money" => [
            "How much did I spend this month?",
            "What was my biggest expense this month?",
            "What came in this month?",
        ],
        "health" => [
            "How did I sleep over the last 7 nights?",
            "How many steps did I take today?",
            "What workouts did I do lately?",
        ],
        "docs" => [
            "What documents changed lately?",
            "What folders do I have?",
            "Which documents are starred?",
        ],
        _ => return Vec::new(),
    };
    questions
        .into_iter()
        .map(|question| say(app, question))
        .collect()
}

const OPENING_ORDER: [&str; 6] = ["reminders", "calendar", "people", "photos", "notes", "docs"];

fn push_new(out: &mut Vec<Suggestion>, suggestion: Suggestion) {
    if out.len() < SUGGESTIONS && out.iter().all(|held| held.text != suggestion.text) {
        out.push(suggestion);
    }
}

/// Three suggestions: from `scope` when specified (never Locker), else across [`OPENING_ORDER`].
#[must_use]
pub fn suggest_in(scope: Option<&str>) -> Vec<Suggestion> {
    match scope {
        Some(app) => {
            let mut out = Vec::new();
            for suggestion in candidates(app) {
                push_new(&mut out, suggestion);
            }
            out
        }
        None => general(SUGGESTIONS),
    }
}

/// Up to `limit` general questions across [`OPENING_ORDER`], one from each app before a second
/// from any (never Locker).
#[must_use]
pub fn general(limit: usize) -> Vec<Suggestion> {
    let per_app: Vec<Vec<Suggestion>> = OPENING_ORDER.iter().map(|app| candidates(app)).collect();
    let mut out = Vec::new();
    for rank in 0..3 {
        for list in &per_app {
            if let Some(suggestion) = list.get(rank)
                && out.len() < limit
                && out
                    .iter()
                    .all(|held: &Suggestion| held.text != suggestion.text)
            {
                out.push(suggestion.clone());
            }
        }
    }
    out
}
