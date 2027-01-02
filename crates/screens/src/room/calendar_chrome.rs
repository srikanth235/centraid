//! Calendar's chrome around its grid (`Calendar.dc.html`, `CalendarMonth.dc.html`): the finished day
//! labels, the month in whole weeks, the week strip, the view menu and the period words.

use centraid_api_proto::core_v1 as wire;

use super::blocks;
use super::selector::{Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, calendar as words, fill};

pub const VIEWS: [&str; 6] = ["day", "three", "week", "month", "year", "list"];

/// The columns Three days shows, and how far one step moves it.
pub const THREE: i64 = 3;

#[must_use]
pub fn weekday_initial(locale: Locale, day: &str) -> String {
    match civil::iso_weekday_of(day) {
        Some(1) => words::weekday_initial_mon(locale),
        Some(2) => words::weekday_initial_tue(locale),
        Some(3) => words::weekday_initial_wed(locale),
        Some(4) => words::weekday_initial_thu(locale),
        Some(5) => words::weekday_initial_fri(locale),
        Some(6) => words::weekday_initial_sat(locale),
        Some(7) => words::weekday_initial_sun(locale),
        _ => String::new(),
    }
}

#[must_use]
pub fn weekday_header(locale: Locale, first_weekday: u32) -> Vec<String> {
    let initials = [
        words::weekday_initial_mon(locale),
        words::weekday_initial_tue(locale),
        words::weekday_initial_wed(locale),
        words::weekday_initial_thu(locale),
        words::weekday_initial_fri(locale),
        words::weekday_initial_sat(locale),
        words::weekday_initial_sun(locale),
    ];
    let start = first_weekday.clamp(1, 7) as usize - 1;
    (0..7).map(|i| initials[(start + i) % 7].clone()).collect()
}

#[must_use]
pub fn number_label(day: &str) -> String {
    civil::day_of_month_of(day).map_or_else(String::new, |dom| dom.to_string())
}

#[must_use]
pub fn is_weekend(day: &str) -> bool {
    matches!(civil::iso_weekday_of(day), Some(6 | 7))
}

/// The first day of the week holding `day`, weeks starting on the ISO weekday `first_weekday`.
#[must_use]
pub fn week_start_of(day: &str, first_weekday: u32) -> String {
    let back = civil::iso_weekday_of(day).map_or(0, |weekday| {
        i64::from((weekday + 7 - first_weekday.clamp(1, 7)) % 7)
    });
    civil::plus_days(day, -back).unwrap_or_else(|| day.to_owned())
}

/// The whole weeks that hold the month's days, and no week of the next month alone.
#[must_use]
pub fn month_grid_days(anchor: &str, first_weekday: u32) -> Vec<String> {
    let first = format!("{}-01", anchor.get(..7).unwrap_or(anchor));
    let start = week_start_of(&first, first_weekday);
    let month = first.get(..7).unwrap_or_default();
    (0..6)
        .map(|week| {
            (0..7)
                .filter_map(|day| civil::plus_days(&start, week * 7 + day))
                .collect::<Vec<_>>()
        })
        .take_while(|week| week.iter().any(|day| day.starts_with(month)))
        .flatten()
        .collect()
}

#[must_use]
pub fn week_days(anchor: &str, first_weekday: u32) -> Vec<String> {
    let start = week_start_of(anchor, first_weekday);
    (0..7)
        .filter_map(|offset| civil::plus_days(&start, offset))
        .collect()
}

#[must_use]
pub fn three_days(anchor: &str) -> Vec<String> {
    (0..THREE)
        .filter_map(|offset| civil::plus_days(anchor, offset))
        .collect()
}

/// An item of a day's all-day row, named the same on every day it runs over.
pub struct AllDay {
    pub what: String,
    pub item: wire::RoomCalendarItem,
}

const BAR_ROWS: usize = 2;

/// The all-day row over `columns`: each item once, across the days it runs over, in the first free
/// row. Also how many items of each day found no row.
#[must_use]
pub fn bars(columns: Vec<Vec<AllDay>>) -> (Vec<wire::RoomCalendarBar>, Vec<usize>) {
    let days = columns.len();
    let named: Vec<std::collections::BTreeSet<String>> = columns
        .iter()
        .map(|items| items.iter().map(|all_day| all_day.what.clone()).collect())
        .collect();
    let mut taken = vec![[false; BAR_ROWS]; days];
    let mut left_out = vec![0; days];
    let mut bars = Vec::new();
    for (column, items) in columns.into_iter().enumerate() {
        for AllDay { what, item } in items {
            if column > 0 && named[column - 1].contains(&what) {
                continue;
            }
            let span = named[column..]
                .iter()
                .take_while(|day| day.contains(&what))
                .count();
            let over = column..column + span;
            let free = (0..BAR_ROWS).find(|row| taken[over.clone()].iter().all(|day| !day[*row]));
            if let Some(row) = free {
                for day in &mut taken[over] {
                    day[row] = true;
                }
                bars.push(wire::RoomCalendarBar {
                    item: Some(item),
                    column: column as u32,
                    span: span as u32,
                    row: row as u32,
                });
            } else {
                for hidden in &mut left_out[over] {
                    *hidden += 1;
                }
            }
        }
    }
    (bars, left_out)
}

/// The period under the title and the way one level up from it: Day, Week and List to Month, Month
/// to Year. Year has nowhere to go and says its year as a plain subtitle.
#[must_use]
pub fn period_line(sel: &mut Sel, locale: Locale, lens: &str, anchor: &str) -> wire::RoomKey {
    let year = anchor.get(..4).unwrap_or_default();
    let period = if lens == "three" {
        let last = civil::plus_days(anchor, THREE - 1).unwrap_or_else(|| anchor.to_owned());
        civil::days_through(locale, anchor, &last)
    } else {
        civil::month_year(locale, anchor)
    };
    let (up, spoken) = if lens == "month" {
        (
            "view:year",
            fill(&words::show_year(locale), &[("period", year)]),
        )
    } else {
        (
            "view:month",
            fill(&words::show_month(locale), &[("period", &period)]),
        )
    };
    wire::RoomKey {
        selector_id: sel.on("header/period", Handler::Tag(up.to_owned())),
        role: wire::RoomKeyRole::Verb as i32,
        icon: "ChevronDown".to_owned(),
        a11y_label: spoken,
        label: period,
        enabled: true,
        menu: None,
    }
}

/// What a sideways swipe, or its screen-reader actions, say: one step back and one on.
#[must_use]
pub fn step_labels(locale: Locale, lens: &str) -> (String, String) {
    match lens {
        "three" => (words::previous_three(locale), words::next_three(locale)),
        "week" => (words::previous_week(locale), words::next_week(locale)),
        "month" => (words::previous_month(locale), words::next_month(locale)),
        "year" => (words::previous_year(locale), words::next_year(locale)),
        _ => (words::previous_day(locale), words::next_day(locale)),
    }
}

fn view_label(locale: Locale, lens: &str) -> String {
    match lens {
        "three" => words::view_three(locale),
        "week" => words::view_week(locale),
        "month" => words::view_month(locale),
        "list" => words::view_list(locale),
        "year" => words::view_year(locale),
        _ => words::view_day(locale),
    }
}

/// Day, 3 days, Week, Month and Year by their length, then List.
pub fn view_menu(sel: &mut Sel, locale: Locale, id: &str, lens: &str) -> wire::RoomMenu {
    let views = VIEWS
        .iter()
        .map(|view| {
            let mut item = blocks::menu_item(
                sel,
                &format!("{id}/{view}"),
                &view_label(locale, view),
                Handler::Tag(format!("view:{view}")),
            );
            item.checked = lens == *view;
            item
        })
        .collect();
    blocks::menu(
        id,
        vec![blocks::menu_section(&words::view_label(locale), views)],
        sel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_shows_only_the_weeks_that_hold_its_days() {
        let days = month_grid_days("2026-11-29", 1);
        assert_eq!(days.len(), 42);
        assert_eq!(month_grid_days("2026-10-05", 1).len(), 35);
        assert_eq!(month_grid_days("2027-02-05", 1).len(), 28);
        assert_eq!(days.first().map(String::as_str), Some("2026-10-26"));
        assert_eq!(days.last().map(String::as_str), Some("2026-12-06"));
        let sunday_first = month_grid_days("2026-11-29", 7);
        assert_eq!(sunday_first.first().map(String::as_str), Some("2026-11-01"));
        assert_eq!(sunday_first.last().map(String::as_str), Some("2026-12-05"));
    }

    #[test]
    fn a_week_starts_on_the_regions_first_weekday() {
        assert_eq!(week_start_of("2026-12-04", 1), "2026-11-30");
        assert_eq!(week_start_of("2026-12-04", 7), "2026-11-29");
        assert_eq!(week_start_of("2026-12-04", 6), "2026-11-28");
        assert_eq!(week_start_of("2026-11-29", 7), "2026-11-29");
        assert_eq!(
            weekday_header(Locale::En, 7),
            ["S", "M", "T", "W", "T", "F", "S"]
        );
        assert_eq!(
            weekday_header(Locale::En, 1).first().map(String::as_str),
            Some("M")
        );
    }

    fn all_day(names: &[&str]) -> Vec<AllDay> {
        names
            .iter()
            .map(|name| AllDay {
                what: (*name).to_owned(),
                item: wire::RoomCalendarItem {
                    title: (*name).to_owned(),
                    ..wire::RoomCalendarItem::default()
                },
            })
            .collect()
    }

    #[test]
    fn an_all_day_item_is_one_bar_over_the_days_it_runs() {
        let (drawn, left_out) = bars(vec![
            all_day(&["birthday"]),
            all_day(&["visit", "fair", "sale"]),
            all_day(&["fair", "visit", "party"]),
        ]);
        let placed: Vec<_> = drawn
            .iter()
            .map(|bar| {
                let title = bar.item.as_ref().expect("item").title.as_str();
                (title, bar.column, bar.span, bar.row)
            })
            .collect();
        assert_eq!(
            placed,
            [("birthday", 0, 1, 0), ("visit", 1, 2, 0), ("fair", 1, 2, 1)]
        );
        assert_eq!(left_out, [0, 1, 1]);
    }

    #[test]
    fn a_day_carries_its_number_and_initial() {
        assert_eq!(number_label("2026-11-09"), "9");
        assert_eq!(weekday_initial(Locale::En, "2026-11-29"), "S");
        assert!(is_weekend("2026-11-29"));
        assert_eq!(
            week_days("2026-11-29", 1).first().map(String::as_str),
            Some("2026-11-23")
        );
    }
}
