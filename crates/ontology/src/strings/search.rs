pub const HEALTH_METRICS: [(&str, &str); 5] = [
    ("steps", "Steps"),
    ("sleep_min", "Sleep"),
    ("active_energy_kcal", "Active energy"),
    ("exercise_min", "Exercise"),
    ("resting_hr_bpm", "Resting heart rate"),
];

/// What a workout without a name of its own is called: its kind by the local hour it began.
pub fn workout_name(kind: &str, hour: u32) -> String {
    let part = match hour {
        5..=11 => "Morning",
        12..=16 => "Afternoon",
        17..=21 => "Evening",
        _ => "Night",
    };
    format!("{part} {}", kind.to_lowercase())
}

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "note" => "Note",
        "person" => "Person",
        "place" => "Place",
        "event" => "Event",
        "task" => "Reminder",
        "transaction" => "Transaction",
        "document" => "Document",
        "photo" => "Photo",
        "account" => "Account",
        "workout" => "Workout",
        "touch" => "Touch",
        "thread" => "Chat",
        "notebook" => "Notebook",
        "folder" => "Folder",
        "album" => "Album",
        "list" | "task_list" => "List",
        "task_filter" => "Filter",
        "calendar" => "Calendar",
        "locker_item" => "Locker item",
        "metric" => "Metric",
        _ => "Item",
    }
}
