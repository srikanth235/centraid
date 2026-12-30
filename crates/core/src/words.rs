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
    plain starter_sleep_question = ("How did I sleep this week?", "How did I sleep this week?");
    plain starter_sleep_meta = ("Last 7 nights", "Last 7 nights");
    plain starter_spent_question = ("What did I spend on {category} this month?", "What did I spend on {category} this month?");
    plain starter_spent_meta = ("This month", "This month");

    plain said_today = ("today", "today");
    plain said_tomorrow = ("tomorrow", "tomorrow");
    plain said_yesterday = ("yesterday", "yesterday");
    plain said_months = ("Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec", "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec");

    plain reply_numbers = ("one two three four five six seven eight nine ten", "one two three four five six seven eight nine ten");
    plain reply_weekdays = ("Sunday Monday Tuesday Wednesday Thursday Friday Saturday", "Sunday Monday Tuesday Wednesday Thursday Friday Saturday");
    plain reply_months = ("January February March April May June July August September October November December", "January February March April May June July August September October November December");
    plain reply_day = ("{weekday} {n} {month}", "{weekday} {n} {month}");
    plain reply_day_year = ("{weekday} {n} {month} {year}", "{weekday} {n} {month} {year}");
    plain reply_on = ("on {day}", "on {day}");
    plain reply_range = ("{from} to {to}", "{from} to {to}");
    plain reply_from = ("from {range}", "from {range}");
    plain reply_in = ("in {month}", "in {month}");
    plain reply_this_week = ("this week", "this week");
    plain reply_last_week = ("last week", "last week");
    plain reply_last_days = ("in the last {n} days", "in the last {n} days");
    plain reply_last_nights = ("over the last {n} nights", "over the last {n} nights");
    plain reply_last_months = ("in the last {n} months", "in the last {n} months");
    plain reply_so_far = ("so far {when}", "so far {when}");
    plain reply_since_monday = ("since Monday", "since Monday");
    plain reply_times = ("{from} to {to}", "{from} to {to}");
    plain reply_slept_last = ("You slept {d} last night, {n} {way} your average {when}.", "You slept {d} last night, {n} {way} your average {when}.");
    plain reply_slept_same = ("You slept {d} last night, the same as your average {when}.", "You slept {d} last night, the same as your average {when}.");
    plain reply_slept_only = ("You slept {d} last night.", "You slept {d} last night.");
    plain reply_slept_average = ("You slept {d} a night {when}.", "You slept {d} a night {when}.");
    plain reply_slept_day = ("You slept {d} {when}.", "You slept {d} {when}.");
    plain reply_slept_none = ("There is no sleep data {when}.", "There is no sleep data {when}.");
    plain reply_above = ("above", "above");
    plain reply_below = ("below", "below");
    plain reply_minute = ("{n} minute", "{n} minute");
    plain reply_minutes = ("{n} minutes", "{n} minutes");
    plain reply_hours_minutes = ("{h} h {m}", "{h} h {m}");
    plain reply_hours = ("{h} h", "{h} h");
    plain reply_steps = ("{n} steps {when}.", "{n} steps {when}.");
    plain reply_energy = ("{n} kcal of active energy {when}.", "{n} kcal of active energy {when}.");
    plain reply_exercise = ("{n} of exercise {when}.", "{n} of exercise {when}.");
    plain reply_steps_none = ("There are no steps {when}.", "There are no steps {when}.");
    plain reply_energy_none = ("There is no active energy {when}.", "There is no active energy {when}.");
    plain reply_exercise_none = ("There is no exercise {when}.", "There is no exercise {when}.");
    plain reply_best_day = ("{day} was your best day, with {n}.", "{day} was your best day, with {n}.");
    plain reply_best_month = ("{day} was your best month, with {n}.", "{day} was your best month, with {n}.");
    plain reply_kcal = ("{n} kcal", "{n} kcal");
    plain reply_caption_last_night = ("last night", "last night");
    plain reply_caption_night = ("a night, on average", "a night, on average");
    plain reply_caption_steps = ("steps {when}", "steps {when}");
    plain reply_caption_energy = ("of active energy {when}", "of active energy {when}");
    plain reply_caption_exercise = ("of exercise {when}", "of exercise {when}");
    plain reply_graph_spoken = ("Highest {high} {high_day}, lowest {low} {low_day}.", "Highest {high} {high_day}, lowest {low} {low_day}.");
    plain reply_graph_empty = ("Nothing in these days.", "Nothing in these days.");
    plain reply_resting = ("Your resting heart rate was {n} bpm {when}.", "Your resting heart rate was {n} bpm {when}.");
    plain reply_weight = ("You weighed {n} {when}.", "You weighed {n} {when}.");
    plain reply_kg = ("{n} kg", "{n} kg");
    plain reply_lb = ("{n} lb", "{n} lb");
    plain reply_day_totals = ("You slept {d} a night and walked {n} steps {when}.", "You slept {d} a night and walked {n} steps {when}.");
    plain reply_day_totals_one = ("You slept {d} and walked {n} steps {when}.", "You slept {d} and walked {n} steps {when}.");
    plain reply_spent = ("You spent {amount} {when}.", "You spent {amount} {when}.");
    plain reply_spent_on = ("You spent {amount} on {what} {when}.", "You spent {amount} on {what} {when}.");
    plain reply_spent_none = ("You spent nothing {when}.", "You spent nothing {when}.");
    plain reply_spent_none_on = ("You spent nothing on {what} {when}.", "You spent nothing on {what} {when}.");
    plain reply_largest = ("The largest was {title}, {amount}.", "The largest was {title}, {amount}.");
    plain reply_caption_spent = ("spent, by {step}", "spent, by {step}");
    plain reply_caption_spent_on = ("on {what}, by {step}", "on {what}, by {step}");
    plain reply_by_day = ("day", "day");
    plain reply_by_week = ("week", "week");
    plain reply_by_month = ("month", "month");
    plain reply_payments_one = ("1 payment, {range}", "1 payment, {range}");
    plain reply_payments = ("{n} payments, {range}", "{n} payments, {range}");
    plain reply_source_sleep = ("Sleep, {range}", "Sleep, {range}");
    plain reply_source_steps = ("Steps, {range}", "Steps, {range}");
    plain reply_source_energy = ("Active energy, {range}", "Active energy, {range}");
    plain reply_source_exercise = ("Exercise, {range}", "Exercise, {range}");
    plain reply_only = ("Only {what}", "Only {what}");
    plain reply_only_with = ("Only with {name}", "Only with {name}");
    plain reply_with = ("With {name}", "With {name}");
    plain reply_event = ("{title} is {when}.", "{title} is {when}.");
    plain reply_event_past = ("{title} was {when}.", "{title} was {when}.");
    plain reply_event_place = ("{title} is {when} at {place}.", "{title} is {when} at {place}.");
    plain reply_event_place_past = ("{title} was {when} at {place}.", "{title} was {when} at {place}.");
    plain reply_event_repeats = ("{title} repeats. The next is {when}.", "{title} repeats. The next is {when}.");
    plain reply_event_repeats_over = ("{title} repeated. It has ended.", "{title} repeated. It has ended.");
    plain reply_at_time = ("{day} at {time}", "{day} at {time}");
    plain reply_task_due = ("{title} is due {when}.", "{title} is due {when}.");
    plain reply_task_overdue = ("{title} was due {when}.", "{title} was due {when}.");
    plain reply_task_open = ("{title} has no date.", "{title} has no date.");
    plain reply_task_done = ("You finished {title} {when}.", "You finished {title} {when}.");
    plain reply_task_cancelled = ("{title} is cancelled.", "{title} is cancelled.");
    plain reply_paid = ("{title} was {amount}, {when}.", "{title} was {amount}, {when}.");
    plain reply_came_in = ("{title} came in {when}, {amount}.", "{title} came in {when}, {amount}.");
    plain reply_workout = ("{title} was {when}, {n}.", "{title} was {when}, {n}.");
    plain reply_workout_far = ("{title} was {when}, {far} in {n}.", "{title} was {when}, {far} in {n}.");
    plain reply_workout_plain = ("{title} was {when}.", "{title} was {when}.");
    plain reply_km = ("{n} km", "{n} km");
    plain reply_mi = ("{n} mi", "{n} mi");
    plain reply_person_turns = ("{name} turns {age} {when}.", "{name} turns {age} {when}.");
    plain reply_person_turns_role = ("{name}, {role}, turns {age} {when}.", "{name}, {role}, turns {age} {when}.");
    plain reply_person_birthday = ("{name} has a birthday {when}.", "{name} has a birthday {when}.");
    plain reply_person_birthday_role = ("{name}, {role}, has a birthday {when}.", "{name}, {role}, has a birthday {when}.");
    plain reply_person_role = ("{name}, {role}.", "{name}, {role}.");
    plain reply_person = ("{name} is in People.", "{name} is in People.");
    plain reply_in_days = ("{when}, in {n} days", "{when}, in {n} days");
    plain reply_you_spoke = ("You last spoke {when}.", "You last spoke {when}.");
    plain reply_role_org = ("{role} at {org}", "{role} at {org}");
    plain reply_found = ("I found {title}.", "I found {title}.");
    plain reply_things_on = ("{n} things on {list}.", "{n} things on {list}.");
    plain reply_thing_on = ("One thing on {list}.", "One thing on {list}.");
    plain reply_nothing_on = ("{list} is empty.", "{list} is empty.");
    plain reply_is_for = ("{title} is for {when}.", "{title} is for {when}.");
    plain reply_oldest = ("The oldest is {title}, from {when}.", "The oldest is {title}, from {when}.");
    plain reply_first = ("{title} is first, {when}.", "{title} is first, {when}.");
    plain reply_at = ("at {time}", "at {time}");
    plain reply_listed = ("{n} {things}.", "{n} {things}.");
    plain reply_listed_when = ("{n} {things} {when}.", "{n} {things} {when}.");
    plain reply_is_when = ("{n} {things} is {when}.", "{n} {things} is {when}.");
    plain reply_are_when = ("{n} {things} are {when}.", "{n} {things} are {when}.");
    plain reply_is_about_when = ("{n} {things} {about} is {when}.", "{n} {things} {about} is {when}.");
    plain reply_are_about_when = ("{n} {things} {about} are {when}.", "{n} {things} {about} are {when}.");
    plain reply_listed_about = ("{n} {things} {about}.", "{n} {things} {about}.");
    plain reply_listed_about_when = ("{n} {things} {about} {when}.", "{n} {things} {about} {when}.");
    plain reply_about = ("about {what}", "about {what}");
    plain reply_about_paid = ("for {what}", "for {what}");
    plain reply_about_photo = ("of {what}", "of {what}");
    plain reply_about_named = ("called {what}", "called {what}");
    plain reply_photos_from = ("{n} {things} from {title}, {range}.", "{n} {things} from {title}, {range}.");
    plain reply_photos_from_plain = ("{n} {things} from {title}.", "{n} {things} from {title}.");
    plain reply_photos_when = ("{n} {things}, {range}.", "{n} {things}, {range}.");
    plain reply_total_paid = ("{n} {things} {when}, {amount} in all.", "{n} {things} {when}, {amount} in all.");
    plain reply_which = ("Which {name}?", "Which {name}?");
    plain reply_nothing = ("I found nothing about {what}.", "I found nothing about {what}.");
    plain reply_ask_add = ("Add this {thing}?", "Add this {thing}?");
    plain reply_ask_complete = ("Mark this as done?", "Mark this as done?");
    plain reply_ask_move = ("Move this to {day}?", "Move this to {day}?");
    plain reply_ask_edit = ("Change this {thing}?", "Change this {thing}?");
    plain reply_ask_trash = ("Move this {thing} to Trash?", "Move this {thing} to Trash?");
    plain reply_ask_delete = ("Delete this {thing}?", "Delete this {thing}?");
    plain reply_ask_remove = ("Remove this {thing}?", "Remove this {thing}?");
    plain reply_ask_cancel = ("Cancel this {thing}?", "Cancel this {thing}?");
    plain reply_ask_other = ("Make this change?", "Make this change?");
    plain reply_these_add = ("These {n} are added.", "These {n} are added.");
    plain reply_these_complete = ("These {n} are marked as done.", "These {n} are marked as done.");
    plain reply_these_move = ("These {n} move to {day}.", "These {n} move to {day}.");
    plain reply_these_edit = ("These {n} change.", "These {n} change.");
    plain reply_these_trash = ("These {n} go to Trash.", "These {n} go to Trash.");
    plain reply_these_delete = ("These {n} are deleted.", "These {n} are deleted.");
    plain reply_these_remove = ("These {n} are removed.", "These {n} are removed.");
    plain reply_these_cancel = ("These {n} are cancelled.", "These {n} are cancelled.");
    plain reply_untick = ("Untick any you want to leave.", "Untick any you want to leave.");
    plain reply_do_add = ("Add", "Add");
    plain reply_do_add_n = ("Add {n}", "Add {n}");
    plain reply_do_complete = ("Mark as done", "Mark as done");
    plain reply_do_complete_n = ("Mark {n} as done", "Mark {n} as done");
    plain reply_do_move = ("Move", "Move");
    plain reply_do_move_n = ("Move {n}", "Move {n}");
    plain reply_do_edit = ("Save", "Save");
    plain reply_do_edit_n = ("Save {n}", "Save {n}");
    plain reply_do_trash = ("Move to Trash", "Move to Trash");
    plain reply_do_trash_n = ("Move {n} to Trash", "Move {n} to Trash");
    plain reply_do_delete = ("Delete", "Delete");
    plain reply_do_delete_n = ("Delete {n}", "Delete {n}");
    plain reply_do_remove = ("Remove", "Remove");
    plain reply_do_remove_n = ("Remove {n}", "Remove {n}");
    plain reply_do_cancel = ("Cancel {thing}", "Cancel {thing}");
    plain reply_do_cancel_n = ("Cancel {n}", "Cancel {n}");
    plain reply_did_add = ("{thing} added.", "{thing} added.");
    plain reply_did_add_to = ("Added to {list}.", "Added to {list}.");
    plain reply_did_add_for = ("Added for {day}.", "Added for {day}.");
    plain reply_did_add_to_for = ("Added to {list}, for {day}.", "Added to {list}, for {day}.");
    plain reply_did_add_n = ("Added {n} {things}.", "Added {n} {things}.");
    plain reply_did_complete = ("Marked as done.", "Marked as done.");
    plain reply_did_complete_n = ("Marked {n} {things} as done.", "Marked {n} {things} as done.");
    plain reply_did_move = ("Moved to {day}.", "Moved to {day}.");
    plain reply_did_move_n = ("Moved {n} {things} to {day}.", "Moved {n} {things} to {day}.");
    plain reply_did_edit = ("Changed.", "Changed.");
    plain reply_did_edit_n = ("Changed {n} {things}.", "Changed {n} {things}.");
    plain reply_did_trash = ("Moved to Trash.", "Moved to Trash.");
    plain reply_did_trash_n = ("Moved {n} {things} to Trash.", "Moved {n} {things} to Trash.");
    plain reply_did_delete = ("Deleted.", "Deleted.");
    plain reply_did_delete_n = ("Deleted {n} {things}.", "Deleted {n} {things}.");
    plain reply_did_remove = ("Removed.", "Removed.");
    plain reply_did_remove_n = ("Removed {n} {things}.", "Removed {n} {things}.");
    plain reply_did_cancel = ("Cancelled.", "Cancelled.");
    plain reply_did_cancel_n = ("Cancelled {n} {things}.", "Cancelled {n} {things}.");
    plain reply_did_other = ("Done.", "Done.");
    plain reply_did_n = ("Made {n} changes.", "Made {n} changes.");
    plain reply_stale = ("Nothing changed. {title} was edited since. Ask again.", "Nothing changed. {title} was edited since. Ask again.");
    plain reply_stale_n = ("Nothing changed. Something was edited since. Ask again.", "Nothing changed. Something was edited since. Ask again.");
    plain reply_nothing_about_when = ("I found no {things} {about} {when}.", "I found no {things} {about} {when}.");
    plain reply_add_time = ("Add a time", "Add a time");
    plain reply_inbox = ("Inbox", "Inbox");
    plain reply_add_category = ("Add a category", "Add a category");
    plain reply_now = ("{label}: {to}", "{label}: {to}");
    plain reply_was = ("{label}: {from} → {to}", "{label}: {from} → {to}");
    plain reply_none = ("none", "none");
    plain reply_label_day = ("Day", "Day");
    plain reply_label_ends = ("Ends", "Ends");
    plain reply_label_list = ("List", "List");
    plain reply_label_account = ("Account", "Account");
    plain reply_label_category = ("Category", "Category");
    plain reply_label_calendar = ("Calendar", "Calendar");
    plain reply_label_place = ("Place", "Place");
    plain reply_nothing_plain = ("I found nothing.", "I found nothing.");
    plain reply_nothing_when = ("You have no {things} {when}.", "You have no {things} {when}.");
    plain reply_nothing_at_all = ("I found no {things}.", "I found no {things}.");
    plain reply_looked = ("Looked in {apps}", "Looked in {apps}");
    plain reply_and = ("{a} and {b}", "{a} and {b}");
    plain reply_compare = ("I can’t compare months yet. I can show you each one.", "I can’t compare months yet. I can show you each one.");
    plain reply_find_largest = ("I can’t pick out the largest yet. I can show you a month, with its largest payment.", "I can’t pick out the largest yet. I can show you a month, with its largest payment.");
    plain reply_budget_left = ("I can’t work out what is left in a budget yet. Money shows it.", "I can’t work out what is left in a budget yet. Money shows it.");
    plain reply_goal = ("I can’t follow a goal yet. Money shows it.", "I can’t follow a goal yet. Money shows it.");
    plain reply_open_budgets = ("Open Budgets", "Open Budgets");
    plain reply_open_goals = ("Open Goals", "Open Goals");
    plain reply_overdue = ("overdue", "overdue");
    plain reply_due = ("due {when}", "due {when}");
    plain reply_due_by = ("due by {when}", "due by {when}");
    plain reply_instead = ("{name} instead", "{name} instead");
    plain reply_the = ("the {what}", "the {what}");
    plain reply_your = ("your {what}", "your {what}");
    plain reply_an = ("an {what}", "an {what}");
    plain reply_a = ("a {what}", "a {what}");
    plain reply_task_one = ("reminder", "reminder");
    plain reply_task_many = ("reminders", "reminders");
    plain reply_done_one = ("finished reminder", "finished reminder");
    plain reply_done_many = ("finished reminders", "finished reminders");
    plain reply_open_one = ("open reminder", "open reminder");
    plain reply_open_many = ("open reminders", "open reminders");
    plain reply_event_one = ("event", "event");
    plain reply_event_many = ("events", "events");
    plain reply_note_one = ("note", "note");
    plain reply_note_many = ("notes", "notes");
    plain reply_document_one = ("document", "document");
    plain reply_document_many = ("documents", "documents");
    plain reply_photo_one = ("photo", "photo");
    plain reply_photo_many = ("photos", "photos");
    plain reply_person_one = ("person", "person");
    plain reply_person_many = ("people", "people");
    plain reply_payment_one = ("payment", "payment");
    plain reply_payment_many = ("payments", "payments");
    plain reply_workout_one = ("workout", "workout");
    plain reply_workout_many = ("workouts", "workouts");
    plain reply_item_one = ("item", "item");
    plain reply_item_many = ("items", "items");
    plain reply_more_than = ("More than {n}", "More than {n}");
}

/// `09:00` as the phone words it: `9:00 AM` when `twelve`, the phone's 12-hour setting.
pub(crate) fn clock(hhmm: &str, twelve: bool) -> String {
    if twelve {
        centraid_domain::civil::twelve_hour(hhmm, "AM", "PM").unwrap_or_else(|| hhmm.to_owned())
    } else {
        hhmm.to_owned()
    }
}

pub(crate) fn fill(template: &str, values: &[(&str, &str)]) -> String {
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
