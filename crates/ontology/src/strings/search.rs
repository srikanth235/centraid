pub const HEALTH_METRICS: [(&str, &str); 5] = [
    ("steps", "Steps"),
    ("sleep_min", "Sleep"),
    ("active_energy_kcal", "Active energy"),
    ("exercise_min", "Exercise"),
    ("resting_hr_bpm", "Resting heart rate"),
];

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "note" => "Note",
        "person" => "Person",
        "place" => "Place",
        "event" => "Event",
        "task" => "Reminder",
        "txn" => "Transaction",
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
        "calendar" => "Calendar",
        "locker_item" => "Locker item",
        "metric" => "Metric",
        _ => "Item",
    }
}
