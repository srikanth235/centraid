//! Core owns this copy to avoid a dependency on Screens.

macro_rules! catalog {
    ($( $kind:ident $name:ident = ($one:literal, $other:literal); )*) => {
        $(
            #[must_use]
            pub(crate) const fn $name() -> &'static str {
                $one
            }
        )*
    };
}

catalog! {
    plain share_in_title_shared = ("Shared", "Shared");
    plain share_in_title_untitled = ("Untitled", "Untitled");
    plain share_in_needs_mapping = ("a spreadsheet of money or Locker items needs its column mapping", "a spreadsheet of money or Locker items needs its column mapping");
    plain share_in_kept = ("This item stayed in Share-in because Centraid could not file it.", "This item stayed in Share-in because Centraid could not file it.");
    plain follow_files_check_failed = ("Files could not be checked safely. Try again.", "Files could not be checked safely. Try again.");
    plain follow_phone_store_read_failed = ("The phone store could not be read. Try again.", "The phone store could not be read. Try again.");
    plain notify_invalid_button = ("That button does nothing.", "That button does nothing.");

    plain widget_health_title = ("Health", "Health");
    plain widget_steps_template = ("{n} steps", "{n} steps");
    plain widget_sleep_hours_minutes_template = ("{h} h {m} min sleep", "{h} h {m} min sleep");
    plain widget_sleep_hours_template = ("{h} h sleep", "{h} h sleep");
    plain widget_sleep_minutes_template = ("{m} min sleep", "{m} min sleep");
    plain widget_resting_hr_template = ("{n} bpm resting", "{n} bpm resting");
    plain widget_active_energy_template = ("{n} kcal active", "{n} kcal active");
    plain widget_exercise_template = ("{n} min exercise", "{n} min exercise");
    plain widget_generic_metric_template = ("{n} {unit}", "{n} {unit}");
    plain widget_workout_one = ("1 workout", "1 workout");
    plain widget_workout_other = ("{count} workouts", "{count} workouts");
    plain widget_no_health_data_today = ("No health data today", "No health data today");
}

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut rendered = template.to_owned();
    for (name, value) in values {
        rendered = rendered.replace(&format!("{{{name}}}"), value);
    }
    rendered
}

pub(crate) fn widget_steps(n: &str) -> String {
    fill(widget_steps_template(), &[("n", n)])
}

pub(crate) fn widget_sleep_hours_minutes(h: &str, m: &str) -> String {
    fill(widget_sleep_hours_minutes_template(), &[("h", h), ("m", m)])
}

pub(crate) fn widget_sleep_hours(h: &str) -> String {
    fill(widget_sleep_hours_template(), &[("h", h)])
}

pub(crate) fn widget_sleep_minutes(m: &str) -> String {
    fill(widget_sleep_minutes_template(), &[("m", m)])
}

pub(crate) fn widget_resting_hr(n: &str) -> String {
    fill(widget_resting_hr_template(), &[("n", n)])
}

pub(crate) fn widget_active_energy(n: &str) -> String {
    fill(widget_active_energy_template(), &[("n", n)])
}

pub(crate) fn widget_exercise(n: &str) -> String {
    fill(widget_exercise_template(), &[("n", n)])
}

pub(crate) fn widget_generic_metric(n: &str, unit: &str) -> String {
    fill(
        widget_generic_metric_template(),
        &[("n", n), ("unit", unit)],
    )
}

pub(crate) fn widget_workout_count(count: usize) -> String {
    if count == 1 {
        widget_workout_one().to_owned()
    } else {
        fill(widget_workout_other(), &[("count", &count.to_string())])
    }
}
