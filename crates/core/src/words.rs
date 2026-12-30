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
    plain share_in_needs_mapping = ("Open Money or Locker to import this and choose which column is which.", "Open Money or Locker to import this and choose which column is which.");
    plain share_in_people_partial = ("Couldn’t read some contacts. The rest are in People. We kept the file.", "Couldn’t read some contacts. The rest are in People. We kept the file.");
    plain share_in_events_partial = ("Couldn’t read some events. The rest are in Calendar. We kept the file.", "Couldn’t read some events. The rest are in Calendar. We kept the file.");
    plain share_in_kept = ("Couldn’t file this item, so it’s still in Share-in.", "Couldn’t file this item, so it’s still in Share-in.");
    plain follow_files_check_failed = ("Couldn’t check your files safely. Try again.", "Couldn’t check your files safely. Try again.");
    plain follow_phone_store_read_failed = ("Couldn’t read from your phone. Try again.", "Couldn’t read from your phone. Try again.");
    plain locker_locked = ("Locker is locked. Unlock it and try again.", "Locker is locked. Unlock it and try again.");
    plain locker_not_saved = ("Couldn’t update Locker. Try again.", "Couldn’t update Locker. Try again.");
    plain file_label = ("File", "File");
    plain file_too_large = ("A file in Locker can be up to 20 MB.", "A file in Locker can be up to 20 MB.");
    plain file_too_many = ("One item can hold up to 50 files.", "One item can hold up to 50 files.");
    plain file_empty = ("There is nothing in that file.", "There is nothing in that file.");
    plain file_kind = ("Locker keeps photos, PDFs and text files.", "Locker keeps photos, PDFs and text files.");
    plain file_unread = ("Couldn’t read that file. Choose it again.", "Couldn’t read that file. Choose it again.");
    plain file_not_here = ("This file has not come back to this phone yet.", "This file has not come back to this phone yet.");
    plain file_not_opened = ("Couldn’t open this file. It may be damaged.", "Couldn’t open this file. It may be damaged.");
    plain file_unnamed = ("Enter a name.", "Enter a name.");
    plain import_gone = ("That file is closed. Choose it again.", "That file is closed. Choose it again.");
    plain notify_invalid_button = ("That button does nothing.", "That button does nothing.");

    plain widget_health_title = ("Health", "Health");
    plain widget_health_stale_title = ("Not updated today", "Not updated today");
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
    plain widget_health_not_connected = ("Connect Health to see today", "Connect Health to see today");
    plain widget_name_steps = ("Steps", "Steps");
    plain widget_name_slept = ("Slept", "Slept");
    plain widget_name_energy = ("Active energy", "Active energy");
    plain widget_name_exercise = ("Exercise", "Exercise");
    plain widget_name_resting_hr = ("Resting heart rate", "Resting heart rate");
    plain widget_steps_today = ("steps today", "steps today");
    plain widget_slept_template = ("Slept {d}", "Slept {d}");
    plain widget_kcal = ("kcal", "kcal");
    plain widget_min = ("min", "min");
    plain widget_bpm = ("bpm", "bpm");

    plain starter_app_reminders = ("Reminders", "Reminders");
    plain starter_app_calendar = ("Calendar", "Calendar");
    plain starter_app_people = ("People", "People");
    plain starter_app_photos = ("Photos", "Photos");
    plain starter_app_notes = ("Notes", "Notes");
    plain starter_app_docs = ("Docs", "Docs");
    plain starter_app_health = ("Health", "Health");
    plain starter_app_money = ("Money", "Money");
    plain starter_due_title = ("What’s due today?", "What’s due today?");
    plain starter_due_question = ("What is due today?", "What is due today?");
    plain starter_due_one = ("1 reminder", "1 reminder");
    plain starter_due_many = ("{count} reminders", "{count} reminders");
    plain starter_event_question = ("Tell me about {title}", "Tell me about {title}");
    plain starter_event_meta = ("Today, {time}", "Today, {time}");
    plain starter_sleep_title = ("How did I sleep?", "How did I sleep?");
    plain starter_sleep_question = ("How did I sleep over the last 7 nights?", "How did I sleep over the last 7 nights?");
    plain starter_sleep_meta = ("Last 7 nights", "Last 7 nights");
    plain starter_spent_question = ("How much did I spend on {category} this month?", "How much did I spend on {category} this month?");
    plain starter_spent_meta = ("This month", "This month");

    plain said_today = ("today", "today");
    plain said_tomorrow = ("tomorrow", "tomorrow");
    plain said_yesterday = ("yesterday", "yesterday");
    plain said_repeats = ("repeats", "repeats");
    plain said_due_template = ("due {when}", "due {when}");
    plain said_at_template = ("{day} at {time}", "{day} at {time}");
    plain said_minutes_template = ("{n} min", "{n} min");
    plain said_weekdays = ("Sun Mon Tue Wed Thu Fri Sat", "Sun Mon Tue Wed Thu Fri Sat");
    plain said_months = ("Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec", "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec");
}

pub(crate) fn said_due(when: &str) -> String {
    fill(said_due_template(), &[("when", when)])
}

/// `09:00` as the phone words it: `9:00 AM` when `twelve`, the phone's 12-hour setting.
pub(crate) fn clock(hhmm: &str, twelve: bool) -> String {
    if twelve {
        centraid_domain::civil::twelve_hour(hhmm, "AM", "PM").unwrap_or_else(|| hhmm.to_owned())
    } else {
        hhmm.to_owned()
    }
}

pub(crate) fn said_at(day: &str, time: &str) -> String {
    fill(said_at_template(), &[("day", day), ("time", time)])
}

pub(crate) fn said_minutes(n: i64) -> String {
    fill(said_minutes_template(), &[("n", &n.to_string())])
}

/// Sunday is 0.
pub(crate) fn said_weekday(index: usize) -> Option<&'static str> {
    said_weekdays().split(' ').nth(index)
}

/// January is 1.
pub(crate) fn said_month(number: usize) -> Option<&'static str> {
    said_months().split(' ').nth(number.checked_sub(1)?)
}

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut rendered = template.to_owned();
    for (name, value) in values {
        rendered = rendered.replace(&format!("{{{name}}}"), value);
    }
    rendered
}

pub(crate) fn widget_slept(d: &str) -> String {
    fill(widget_slept_template(), &[("d", d)])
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
