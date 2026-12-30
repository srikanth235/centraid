//! QUESTIONS NO COMMAND CAN ANSWER, told by their shape before the model sees them: it would pick a
//! command that answers something else. Each says so and offers what does work.

use serde::{Deserialize, Serialize};

use super::say::{self, Context, Days};
use super::{Button, Page, Piece, Reply, Tap, Told};
use crate::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cannot {
    CompareMonths,
    Largest,
    BudgetLeft,
    GoalProgress,
}

const MONEY: [&str; 6] = ["spend", "spending", "spent", "expense", "expenses", "costs"];
const FIGURES: [(&str, &[&str]); 4] = [
    ("steps", &["walk", "walking", "walked", "steps"]),
    ("sleep_min", &["sleep", "sleeping", "slept"]),
    ("exercise_min", &["exercise", "exercising", "exercised"]),
    (
        "active_energy_kcal",
        &["burn", "burning", "burned", "calories"],
    ),
];
const MORE: [&str; 6] = ["more", "less", "better", "worse", "higher", "lower"];
const UP: [&str; 6] = [
    "up",
    "down",
    "increasing",
    "decreasing",
    "rising",
    "falling",
];
const LARGEST: [&str; 4] = ["biggest", "largest", "highest", "priciest"];
const PAID: [&str; 7] = [
    "expense", "expenses", "payment", "purchase", "bill", "spend", "cost",
];

pub(in crate::assist) fn shape(question: &str) -> Option<(Cannot, Option<&'static str>)> {
    let lower = question.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let has = |any: &[&str]| words.iter().any(|word| any.contains(word));
    let next = |a: &str, b: &[&str]| {
        words
            .windows(2)
            .any(|pair| pair[0] == a && b.contains(&pair[1]))
    };
    let how = |much: &[&str]| next("how", much);
    if has(&["budget", "budgets"]) && (has(&["left", "remaining", "remains"])) {
        return Some((Cannot::BudgetLeft, None));
    }
    if has(&["goal", "goals"]) && (how(&["close", "far", "much", "near"]) || has(&["progress"])) {
        return Some((Cannot::GoalProgress, None));
    }
    if has(&LARGEST) && has(&PAID) || next("most", &["expensive"]) {
        return Some((Cannot::Largest, None));
    }
    let compares = has(&MORE) && next("than", &["last", "before", "usual", "in"])
        || next("going", &UP)
        || next("gone", &UP)
        || next("compared", &["to", "with"]);
    if !compares {
        return None;
    }
    if has(&MONEY) {
        return Some((Cannot::CompareMonths, None));
    }
    FIGURES
        .iter()
        .find(|(_, said)| has(said))
        .map(|(metric, _)| (Cannot::CompareMonths, Some(*metric)))
}

pub(super) fn told(cx: &Context, what: Cannot, metric: Option<&str>) -> Told {
    let month = |away: i64| {
        let first = say::shift_month(&cx.today, away)?;
        let days = Days::months_to(&first, 1)?;
        let label = say::month(&first).to_owned();
        let reply = match metric {
            Some(metric) => Reply::Health {
                metric: metric.to_owned(),
                days,
            },
            None => Reply::Spending { days, title: None },
        };
        Some(Button::new(label, Tap::Keep(reply)))
    };
    let (sentence, buttons) = match what {
        Cannot::CompareMonths => (
            words::reply_compare(),
            [month(-1), month(-2)].into_iter().flatten().collect(),
        ),
        Cannot::Largest => (
            words::reply_find_largest(),
            [month(0), month(-1)].into_iter().flatten().collect(),
        ),
        Cannot::BudgetLeft => (
            words::reply_budget_left(),
            vec![Button::new(
                words::reply_open_budgets(),
                Tap::Open(Page::Budgets),
            )],
        ),
        Cannot::GoalProgress => (
            words::reply_goal(),
            vec![Button::new(
                words::reply_open_goals(),
                Tap::Open(Page::Goals),
            )],
        ),
    };
    Told {
        buttons,
        ..Told::says(vec![Piece::text(sentence)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shapes_no_command_answers_are_caught() {
        for (question, what, metric) in [
            (
                "Am I walking more than last month?",
                Cannot::CompareMonths,
                Some("steps"),
            ),
            ("Is my spending going up?", Cannot::CompareMonths, None),
            (
                "Did I sleep better than last week?",
                Cannot::CompareMonths,
                Some("sleep_min"),
            ),
            (
                "What's my biggest expense this month?",
                Cannot::Largest,
                None,
            ),
            (
                "How much is left in my grocery budget?",
                Cannot::BudgetLeft,
                None,
            ),
            (
                "How close am I to the Goa trip goal?",
                Cannot::GoalProgress,
                None,
            ),
        ] {
            assert_eq!(shape(question), Some((what, metric)), "{question}");
        }
        for question in [
            "Am I sleeping enough?",
            "How much did I spend last month?",
            "What's left on the Errands list?",
            "How many reminders do I have left today?",
            "What are my goals?",
            "Set a budget for groceries",
            "Is anyone going up to Coorg?",
            "How is my day going?",
            "Remind me to buy more milk than last time",
        ] {
            assert_eq!(shape(question), None, "{question}");
        }
    }
}
