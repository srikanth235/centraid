//! WHAT A TYPED FIGURE CAN BE. An impossible one is refused at its field; an odd one is asked about
//! once, with the last value to compare, and saved when the member says so.

use super::screen::{Nav, Outcome, Sure};
use crate::strings::{Locale::En as EN, fill, shared};

const DAY_MINUTES: f64 = 1_440.0;
const FAR_FROM_LAST: f64 = 0.2;

/// The sentence for a figure nobody can have, in the metric's stored unit.
pub fn impossible(metric: &str, value: f64) -> Option<String> {
    match metric {
        "sleep_min" | "exercise_min" if value > DAY_MINUTES => Some(shared::value_day_hours(EN)),
        "weight_kg" | "blood_pressure" | "glucose_mmol" | "body_temp_c" | "resting_hr_bpm"
        | "heart_bpm"
            if value <= 0.0 =>
        {
            Some(shared::value_above_zero(EN))
        }
        _ if value < 0.0 => Some(shared::value_not_negative(EN)),
        _ => None,
    }
}

fn usual(metric: &str) -> std::ops::RangeInclusive<f64> {
    match metric {
        "steps" => 0.0..=100_000.0,
        "sleep_min" => 0.0..=960.0,
        "exercise_min" => 0.0..=480.0,
        "active_energy_kcal" | "energy_kcal" => 0.0..=5_000.0,
        "resting_hr_bpm" => 30.0..=130.0,
        "heart_bpm" => 40.0..=220.0,
        "weight_kg" => 20.0..=250.0,
        "blood_pressure" => 70.0..=220.0,
        "diastolic" => 40.0..=130.0,
        "glucose_mmol" => 2.0..=25.0,
        "body_temp_c" => 34.0..=42.0,
        "moving_min" => 0.0..=720.0,
        "distance_m" => 0.0..=300_000.0,
        "water_ml" => 0.0..=5_000.0,
        _ => f64::MIN..=f64::MAX,
    }
}

/// Whether the member should be asked. Weight is judged by the last one, when there is one.
pub fn odd(metric: &str, value: f64, last: Option<f64>) -> bool {
    match last {
        Some(last) if metric == "weight_kg" && last > 0.0 => {
            ((value - last) / last).abs() > FAR_FROM_LAST
        }
        _ => !usual(metric).contains(&value),
    }
}

/// Why the member is asked about a value.
pub enum Why {
    Unusual,
    /// Far from the last one, which reads like this.
    Last(String),
    /// A day or a time that is still ahead.
    Ahead,
}

/// One odd value: what it is called, how it reads, and why it is asked about.
pub struct Odd {
    pub name: String,
    pub value: String,
    pub why: Why,
}

fn as_typed(value: &str) -> String {
    value.replace(".0 ", " ")
}

/// Asks about `odd` before `anyway` saves; `None` when nothing is odd.
pub fn ask(odd: &[Odd], anyway: &str) -> Option<Outcome> {
    let (title, body) = match odd {
        [] => return None,
        [one] => {
            let name = one.name.to_lowercase();
            (
                fill(&shared::odd_title(EN), &[("value", &as_typed(&one.value))]),
                match &one.why {
                    Why::Last(last) => {
                        fill(&shared::odd_last(EN), &[("name", &name), ("value", last)])
                    }
                    Why::Unusual => fill(&shared::odd_unusual(EN), &[("name", &name)]),
                    Why::Ahead => shared::odd_ahead(EN),
                },
            )
        }
        many => (
            shared::odd_titles(EN),
            many.iter()
                .map(|one| format!("{}: {}", one.name, as_typed(&one.value)))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    };
    Some(Outcome {
        nav: Nav::Sure(Sure {
            title,
            body,
            anyway: anyway.to_owned(),
        }),
        ..Outcome::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_figures_are_told_from_odd_ones() {
        assert_eq!(
            impossible("sleep_min", 4_500.0).as_deref(),
            Some("A day has 24 hours.")
        );
        assert_eq!(
            impossible("weight_kg", 0.0).as_deref(),
            Some("Enter a number more than 0.")
        );
        assert_eq!(
            impossible("steps", -1.0).as_deref(),
            Some("Enter 0 or more.")
        );
        for (metric, value) in [("steps", 0.0), ("sleep_min", 1_440.0), ("weight_kg", 250.0)] {
            assert_eq!(impossible(metric, value), None, "{metric}");
        }
        assert!(odd("weight_kg", 250.0, Some(72.4)));
        assert!(!odd("weight_kg", 71.0, Some(72.4)));
        assert!(!odd("weight_kg", 72.4, None));
        assert!(odd("weight_kg", 7.2, None));
        assert!(odd("resting_hr_bpm", 250.0, None));
        assert!(!odd("sleep_min", 480.0, None));
    }
}
