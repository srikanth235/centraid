use serde_json::json;

use super::promise_support::{
    command as promise_command, last, open as promise_open, phone as promise_phone, rendered, send,
    tap as tap_event,
};
use super::room_support::{open, passed, phone, text, unlock_wall};

struct Row {
    id: String,
    described: bool,
}

fn more_rows(rendered: &str) -> Vec<Row> {
    rendered
        .lines()
        .skip_while(|line| !line.contains("#band/more/menu"))
        .skip(1)
        .take_while(|line| line.trim_start().starts_with("section") || line.contains("item "))
        .filter(|line| line.contains("item "))
        .map(|line| Row {
            id: line
                .rsplit('#')
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            described: line.contains("secondary="),
        })
        .collect()
}

fn assert_ordered(app: &str, rendered: &str) {
    let rows = more_rows(rendered);
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids.last().copied(),
        Some("more/trash"),
        "{app}: Trash is last: {ids:?}"
    );
    let moves: Vec<usize> = ids
        .iter()
        .enumerate()
        .filter(|(_, id)| id.starts_with("more/import") || id.starts_with("more/export"))
        .map(|(at, _)| at)
        .collect();
    if let (Some(&first), Some(&last)) = (moves.first(), moves.last()) {
        assert_eq!(
            moves.len(),
            last - first + 1,
            "{app}: import and export sit together: {ids:?}"
        );
        assert_eq!(
            last + 1,
            ids.len() - 1,
            "{app}: Trash follows import and export: {ids:?}"
        );
    }
    let connected = ids.iter().filter(|id| id.starts_with("more/follow"));
    for (at, _) in connected.enumerate() {
        assert!(
            ids[at].starts_with("more/follow"),
            "{app}: connection rows come first: {ids:?}"
        );
    }
    for row in rows
        .iter()
        .filter(|row| row.id.starts_with("more/import") || row.id.starts_with("more/export"))
    {
        assert!(row.described, "{app}: {} has a description", row.id);
    }
}

#[test]
fn every_more_sheet_orders_connection_then_import_and_export_then_trash() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "more-sheets");
    let mut checked = 0;
    for app in [
        "docs",
        "notes",
        "people",
        "money",
        "health",
        "calendar",
        "reminders",
    ] {
        assert_ordered(app, &text(&open(&handle, app, true)));
        checked += 1;
    }
    let wall = open(&handle, "locker", true);
    let unlocked = unlock_wall(&handle, &wall, passed());
    assert_ordered("locker", &text(&unlocked));
    assert_eq!(checked, 7);
}

#[test]
fn move_to_is_not_offered_to_a_record_that_has_nowhere_to_go() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = promise_phone(dir.path(), "no-home");
    promise_command(
        &handle,
        "workout.log",
        json!({ "title": "Run", "starts": "2026-11-25T07:00", "type": "running" }),
        "run",
    );
    let account = promise_command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .clone();
    let txn = promise_command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -1250, "title": "Espresso" }),
        "txn",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let workouts = rendered(&promise_open(&handle, "health/workouts"));
    assert!(workouts.contains("/menu/organize"), "{workouts}");
    assert!(!workouts.contains("/menu/move"), "{workouts}");
    let activity = promise_open(&handle, "money");
    let selecting = last(send(&handle, &activity, tap_event("filter/select")));
    let picked = last(send(&handle, &selecting, tap_event(&format!("row/{txn}"))));
    let drawn = rendered(&picked);
    assert!(drawn.contains("#selection/organize"), "{drawn}");
    assert!(!drawn.contains("#selection/move"), "{drawn}");
}
