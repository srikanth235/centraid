//! THE WIDGET FOLD (Home's board): which widgets, in what order, how much of the board each is owed
//! and how they pack into rows. Pure over `RoomWidget`s, never over a read.
//!
//! Home is a grid of widgets on four columns, like the phone's own: a small widget is one column, a
//! medium two, a large all four. Each app has one widget except Calendar, which has two: the day,
//! and what is owed today (Reminders). An app's widget wears that app's colour; the shells take it
//! from `app_key`, and `widget_key` is the identity.
//!
//! ONE LAYOUT AT EVERY STAGE (owner, 2026-11-17): a widget is its own size ([`content_size`]) whether
//! it holds something or only invites, and the order is [`CONTENT_ORDER`], so the grid never
//! rearranges as the vault fills. What changes with the stage is only the welcome card above it, on
//! day zero (`first::day_one`).

use centraid_api_proto::core_v1 as wire;
use wire::RoomWidgetSize as Size;

/// Columns on the grid: a small widget takes one, a medium two, a large four.
pub const COLUMNS: u32 = 4;

/// The widget of what Reminders is owed today.
pub const REMINDERS: &str = "reminders";

/// The widgets in the order they sit at every stage: the day and what is owed, the photographs, the
/// glances, then the two that read as a line. Arrival decides nothing.
pub const CONTENT_ORDER: [&str; 9] = [
    "calendar", REMINDERS, "photos", "money", "health", "people", "locker", "notes", "docs",
];

/// How wide a size is, in columns.
#[must_use]
pub fn span(size: Size) -> u32 {
    match size {
        Size::Small | Size::Unspecified => 1,
        Size::Medium => 2,
        Size::Large => COLUMNS,
    }
}

/// How much of the board a widget is owed, whether it holds something or only invites.
#[must_use]
pub fn content_size(widget: &str) -> Size {
    match widget {
        "photos" => Size::Large,
        "calendar" | REMINDERS | "notes" | "docs" => Size::Medium,
        _ => Size::Small,
    }
}

/// Whether a widget holds a list or a strip, so it is two rows high: the calendar, the reminders and
/// the photographs.
#[must_use]
pub fn is_tall(widget: &str) -> bool {
    matches!(widget, "calendar" | REMINDERS | "photos")
}

/// Put the widgets in the board's order, size each and cut them into rows.
#[must_use]
pub fn fold(mut widgets: Vec<wire::RoomWidget>) -> wire::RoomWidgets {
    let place = |widget: &str| {
        CONTENT_ORDER
            .iter()
            .position(|known| *known == widget)
            .unwrap_or(CONTENT_ORDER.len())
    };
    widgets.sort_by_key(|widget| place(&widget.widget_key));
    for widget in &mut widgets {
        widget.size = content_size(&widget.widget_key) as i32;
        widget.tall = is_tall(&widget.widget_key);
    }
    let rows = rows(&widgets);
    wire::RoomWidgets { widgets, rows }
}

/// The widgets cut into rows of [`COLUMNS`] columns, in order: a row takes the next widget, then the
/// earliest later ones that still fit beside it, so a wide widget between small ones leaves no hole.
#[must_use]
pub fn rows(widgets: &[wire::RoomWidget]) -> Vec<wire::RoomWidgetRow> {
    let mut queue: Vec<&wire::RoomWidget> = widgets.iter().collect();
    let mut out = Vec::new();
    while !queue.is_empty() {
        let first = queue.remove(0);
        let mut left = COLUMNS.saturating_sub(span(first.size()));
        let mut keys = vec![first.widget_key.clone()];
        while left > 0 {
            let Some(at) = queue.iter().position(|widget| span(widget.size()) <= left) else {
                break;
            };
            let next = queue.remove(at);
            left -= span(next.size());
            keys.push(next.widget_key.clone());
        }
        out.push(wire::RoomWidgetRow { widget_keys: keys });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use wire::RoomWidgetState as State;

    /// The reading order of the apps, to prove the fold is not the arrival order.
    const READ_ORDER: [&str; 9] = [
        "photos",
        "docs",
        "calendar",
        "reminders",
        "notes",
        "money",
        "health",
        "people",
        "locker",
    ];

    fn widget(key: &str, state: State) -> wire::RoomWidget {
        wire::RoomWidget {
            widget_key: key.to_owned(),
            app_key: key.to_owned(),
            state: state as i32,
            holds: state == State::Content,
            ..wire::RoomWidget::default()
        }
    }

    fn of(keys: &[&str], state: State) -> Vec<wire::RoomWidget> {
        keys.iter().map(|key| widget(key, state)).collect()
    }

    fn ids(rows: &[wire::RoomWidgetRow]) -> Vec<Vec<&str>> {
        rows.iter()
            .map(|row| row.widget_keys.iter().map(String::as_str).collect())
            .collect()
    }

    fn order(folded: &wire::RoomWidgets) -> Vec<&str> {
        folded
            .widgets
            .iter()
            .map(|widget| widget.widget_key.as_str())
            .collect()
    }

    #[test]
    fn the_content_board_sits_in_the_boards_order_and_rows() {
        let folded = fold(of(&READ_ORDER, State::Content));
        assert_eq!(order(&folded), CONTENT_ORDER);
        assert_eq!(
            ids(&folded.rows),
            vec![
                vec!["calendar", "reminders"],
                vec!["photos"],
                vec!["money", "health", "people", "locker"],
                vec!["notes", "docs"],
            ]
        );
    }

    #[test]
    fn each_widget_has_the_size_and_height_the_board_gives_it() {
        let folded = fold(of(&CONTENT_ORDER, State::Content));
        let shape = |key: &str| {
            let widget = folded
                .widgets
                .iter()
                .find(|widget| widget.widget_key == key)
                .expect("the widget is on the board");
            (widget.size(), widget.tall)
        };
        assert_eq!(shape("calendar"), (Size::Medium, true));
        assert_eq!(shape("reminders"), (Size::Medium, true));
        assert_eq!(shape("photos"), (Size::Large, true));
        for small in ["money", "health", "people", "locker"] {
            assert_eq!(shape(small), (Size::Small, false), "{small}");
        }
        assert_eq!(shape("notes"), (Size::Medium, false));
        assert_eq!(shape("docs"), (Size::Medium, false));
    }

    #[test]
    fn the_layout_is_the_same_at_every_stage() {
        // THE 2026-11-17 RULING: one Home layout from day zero to full. The order, the sizes, the
        // heights and the rows do not depend on what the vault holds.
        let full = fold(of(&READ_ORDER, State::Content));
        for state in [State::Empty, State::Unknown, State::Loading] {
            let folded = fold(of(&READ_ORDER, state));
            assert_eq!(order(&folded), CONTENT_ORDER, "{state:?}");
            assert_eq!(ids(&folded.rows), ids(&full.rows), "{state:?}");
            for (widget, full) in folded.widgets.iter().zip(&full.widgets) {
                assert_eq!(
                    (widget.size(), widget.tall),
                    (full.size(), full.tall),
                    "{} at {state:?}",
                    widget.widget_key
                );
            }
        }
        // Money, Health, People and Locker stay glances even while they only invite.
        let day_zero = fold(of(&READ_ORDER, State::Empty));
        for key in ["money", "health", "people", "locker"] {
            let widget = day_zero
                .widgets
                .iter()
                .find(|widget| widget.widget_key == key)
                .expect("the widget is on the board");
            assert_eq!(widget.size(), Size::Small, "{key}");
        }
    }

    #[test]
    fn the_calendar_takes_the_next_widgets_that_fit_beside_it() {
        let folded = fold(of(
            &["calendar", "photos", "money", "health", "notes"],
            State::Content,
        ));
        // The photographs need the whole row, so the smalls come up beside the calendar rather
        // than leaving a hole.
        assert_eq!(
            ids(&folded.rows),
            vec![
                vec!["calendar", "money", "health"],
                vec!["photos"],
                vec!["notes"],
            ]
        );
    }

    #[test]
    fn no_row_is_wider_than_the_grid_and_every_widget_is_in_exactly_one() {
        for state in [State::Content, State::Empty, State::Loading] {
            let folded = fold(of(&READ_ORDER, state));
            let mut seen: Vec<&str> = Vec::new();
            for row in &folded.rows {
                let width: u32 = row
                    .widget_keys
                    .iter()
                    .map(|key| {
                        span(
                            folded
                                .widgets
                                .iter()
                                .find(|widget| widget.widget_key == *key)
                                .expect("a row names a widget on the board")
                                .size(),
                        )
                    })
                    .sum();
                assert!(width <= COLUMNS, "{row:?}");
                seen.extend(row.widget_keys.iter().map(String::as_str));
            }
            assert_eq!(seen.len(), folded.widgets.len());
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), folded.widgets.len(), "a widget sits twice");
        }
    }
}
