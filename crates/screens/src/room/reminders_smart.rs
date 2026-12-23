//! Reminders' smart lists (`AndroidReminders.dc.html`, `Today.dc.html`): the four tiles on the
//! root, the Completed row under My Lists, and Today's groups (main's `reminders/buckets.rs`).

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminders::SmartCounts;

use super::blocks;
use super::selector::{Handler, Sel};
use crate::strings::{Locale, fill, reminders as words};

pub const SMART_PREFIX: &str = "reminders/smart/";
pub const SMART_LISTS: [&str; 5] = ["today", "scheduled", "all", "starred", "completed"];

/// Morning ends, and Afternoon begins, at this hour; Tonight begins at the next. The cuts are the
/// product's call until the owner rules.
const AFTERNOON_FROM: &str = "12:00";
const TONIGHT_FROM: &str = "18:00";

#[must_use]
pub fn label(locale: Locale, list: &str) -> String {
    match list {
        "scheduled" => words::list_scheduled(locale),
        "all" => words::list_all(locale),
        "starred" => words::list_starred(locale),
        "completed" => words::list_completed(locale),
        _ => words::list_today(locale),
    }
}

fn tile(
    sel: &mut Sel,
    locale: Locale,
    list: &str,
    count: Option<i64>,
    (icon, hue): (&str, &str),
) -> wire::RoomCategoryTile {
    let name = label(locale, list);
    let count_label = count.map(|n| n.max(0).to_string()).unwrap_or_default();
    let a11y_label = if count_label.is_empty() {
        name.clone()
    } else {
        fill(
            &words::smart_spoken(locale),
            &[("list", &name), ("count", &count_label)],
        )
    };
    wire::RoomCategoryTile {
        selector_id: sel.on(
            format!("smart/{list}"),
            Handler::Open(format!("{SMART_PREFIX}{list}")),
        ),
        label: name,
        count_label,
        glyph: Some(wire::RoomGlyph {
            icon: icon.to_owned(),
            hue_key: hue.to_owned(),
            tinted: false,
            filled: false,
            mark: None,
        }),
        a11y_label,
    }
}

#[must_use]
pub fn smart_lists(sel: &mut Sel, locale: Locale, counts: SmartCounts) -> wire::RoomBlock {
    let lists = vec![
        tile(sel, locale, "today", Some(counts.today), ("Window", "blue")),
        tile(
            sel,
            locale,
            "scheduled",
            Some(counts.scheduled),
            ("CalendarGrid", "violet"),
        ),
        tile(sel, locale, "all", Some(counts.all), ("Inbox", "graphite")),
        tile(
            sel,
            locale,
            "starred",
            Some(counts.starred),
            ("Star", "mustard"),
        ),
    ];
    wire::RoomBlock {
        kind: Some(wire::room_block::Kind::CategoryGrid(
            wire::RoomCategoryGrid {
                tiles: lists,
                choices: false,
            },
        )),
    }
}

#[must_use]
pub fn completed_row(sel: &mut Sel, locale: Locale) -> wire::RoomBlock {
    let row = blocks::row(
        sel,
        "smart/completed",
        &label(locale, "completed"),
        Handler::Open(format!("{SMART_PREFIX}completed")),
    )
    .mark(blocks::round_glyph_mark("Check", "graphite"))
    .chevron()
    .into_block();
    blocks::section(sel, "section/completed", "")
        .block(row)
        .into_block()
}

/// Which of Today's groups a task due today falls in: its clock time cut at 12:00 and 18:00, or the
/// untimed head ("Today") when it has no time.
#[must_use]
pub fn part_of(time: &str) -> usize {
    if time.is_empty() {
        0
    } else if time < AFTERNOON_FROM {
        1
    } else if time < TONIGHT_FROM {
        2
    } else {
        3
    }
}

#[must_use]
pub fn part_heading(locale: Locale, part: usize) -> String {
    match part {
        1 => words::part_morning(locale),
        2 => words::part_afternoon(locale),
        3 => words::part_tonight(locale),
        _ => words::list_today(locale),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_cuts_at_noon_and_six() {
        assert_eq!(part_of(""), 0);
        assert_eq!(part_of("09:30"), 1);
        assert_eq!(part_of("12:00"), 2);
        assert_eq!(part_of("17:59"), 2);
        assert_eq!(part_of("18:00"), 3);
    }

    #[test]
    fn smart_tiles_carry_no_app_or_state_hue() {
        let mut sel = Sel::new();
        let block = smart_lists(
            &mut sel,
            Locale::En,
            SmartCounts {
                inbox: 0,
                today: 1,
                scheduled: 2,
                all: 3,
                starred: 4,
                overdue: 0,
            },
        );
        let Some(wire::room_block::Kind::CategoryGrid(grid)) = block.kind else {
            panic!("the smart lists are a category grid");
        };
        for tile in grid.tiles.iter() {
            let hue = tile
                .glyph
                .as_ref()
                .map_or("", |glyph| glyph.hue_key.as_str());
            assert!(!hue.is_empty(), "{} has a list colour", tile.label);
            assert!(
                !hue.starts_with("app.") && !matches!(hue, "red" | "amber" | "green" | "raspberry"),
                "{} wears {hue}, a colour that means an app or a state",
                tile.label
            );
        }
    }
}
