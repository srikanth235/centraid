//! Calendar's chrome around its grid (`Calendar.dc.html`, `CalendarMonth.dc.html`): the finished day
//! labels, the month in whole weeks, the week strip, the view menu and the period words.

use centraid_api_proto::core_v1 as wire;

use super::blocks;
use super::selector::{Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, calendar as words, fill};

pub const VIEWS: [&str; 5] = ["day", "week", "month", "year", "list"];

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

/// The period under the title and the way one level up from it: Day, Week and List to Month, Month
/// to Year. Year has nowhere to go and says its year as a plain subtitle.
#[must_use]
pub fn period_line(sel: &mut Sel, locale: Locale, lens: &str, anchor: &str) -> wire::RoomKey {
    let year = anchor.get(..4).unwrap_or_default();
    let period = civil::month_year(locale, anchor);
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
        "week" => (words::previous_week(locale), words::next_week(locale)),
        "month" => (words::previous_month(locale), words::next_month(locale)),
        "year" => (words::previous_year(locale), words::next_year(locale)),
        _ => (words::previous_day(locale), words::next_day(locale)),
    }
}

fn view_label(locale: Locale, lens: &str) -> String {
    match lens {
        "week" => words::view_week(locale),
        "month" => words::view_month(locale),
        "list" => words::view_list(locale),
        "year" => words::view_year(locale),
        _ => words::view_day(locale),
    }
}

/// Day, Week, Month and Year by their length, then List.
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
