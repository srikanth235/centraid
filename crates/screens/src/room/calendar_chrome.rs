//! Calendar's chrome around its grid (`Calendar.dc.html`, `CalendarMonth.dc.html`): the finished day
//! labels, the six-week month, the week strip, the view menu and the period words.

use centraid_api_proto::core_v1 as wire;

use super::blocks;
use super::selector::{Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, calendar as words, fill};

pub const VIEWS: [&str; 5] = ["day", "week", "month", "list", "year"];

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
pub fn weekday_header(locale: Locale) -> Vec<String> {
    vec![
        words::weekday_initial_mon(locale),
        words::weekday_initial_tue(locale),
        words::weekday_initial_wed(locale),
        words::weekday_initial_thu(locale),
        words::weekday_initial_fri(locale),
        words::weekday_initial_sat(locale),
        words::weekday_initial_sun(locale),
    ]
}

#[must_use]
pub fn number_label(day: &str) -> String {
    civil::day_of_month_of(day).map_or_else(String::new, |dom| dom.to_string())
}

#[must_use]
pub fn is_weekend(day: &str) -> bool {
    matches!(civil::iso_weekday_of(day), Some(6 | 7))
}

/// The Monday on or before `day`.
#[must_use]
pub fn monday_of(day: &str) -> String {
    let back = civil::iso_weekday_of(day).map_or(0, |weekday| i64::from(weekday) - 1);
    civil::plus_days(day, -back).unwrap_or_else(|| day.to_owned())
}

/// Six whole weeks from the Monday on or before the 1st, as the board draws every month.
#[must_use]
pub fn month_grid_days(anchor: &str) -> Vec<String> {
    let first = format!("{}-01", anchor.get(..7).unwrap_or(anchor));
    let start = monday_of(&first);
    (0..42)
        .filter_map(|offset| civil::plus_days(&start, offset))
        .collect()
}

#[must_use]
pub fn week_days(anchor: &str) -> Vec<String> {
    let start = monday_of(anchor);
    (0..7)
        .filter_map(|offset| civil::plus_days(&start, offset))
        .collect()
}

/// Day and Week wear the month chip and the layout key instead of the title and the view pill.
#[must_use]
pub fn has_calendar_header(lens: &str) -> bool {
    matches!(lens, "day" | "week")
}

/// "‹ November": where the Day or Week is, and the way up to its month.
#[must_use]
pub fn month_chip(sel: &mut Sel, locale: Locale, anchor: &str) -> wire::RoomKey {
    let month = civil::month_of(locale, anchor);
    wire::RoomKey {
        selector_id: sel.on("header/month", Handler::Tag("view:month".to_owned())),
        role: wire::RoomKeyRole::Verb as i32,
        icon: "ChevronLeft".to_owned(),
        label: month.clone(),
        enabled: true,
        menu: None,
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

/// Day, Week, Month, List and Year, then what the grid shows.
pub fn view_menu(
    sel: &mut Sel,
    locale: Locale,
    id: &str,
    lens: &str,
    needs_reply: (String, bool, &str),
) -> wire::RoomMenu {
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
    let mut show = blocks::menu_item(
        sel,
        &format!("{id}/needs-reply"),
        &needs_reply.0,
        Handler::Filter(needs_reply.2.to_owned()),
    );
    show.checked = needs_reply.1;
    blocks::menu(
        id,
        vec![
            blocks::menu_section(&words::view_label(locale), views),
            blocks::menu_section(&words::show_heading(locale), vec![show]),
        ],
        sel,
    )
}

/// The view pill's word, its stepper's words and, for List, where the window starts.
pub struct Period {
    pub view_label: String,
    pub prev_label: String,
    pub next_label: String,
    pub range_label: String,
    pub scope: String,
}

#[must_use]
pub fn period(locale: Locale, lens: &str, anchor: &str, today: &str, events: u64) -> Period {
    let year = anchor.get(..4).unwrap_or_default().to_owned();
    let month_year = format!("{} {year}", civil::month_of(locale, anchor));
    let (prev_label, next_label, range_label, period) = match lens {
        "year" => (
            words::previous_year(locale),
            words::next_year(locale),
            String::new(),
            year,
        ),
        "list" => {
            let range = if anchor == today {
                words::from_today(locale)
            } else {
                fill(
                    &words::from_day(locale),
                    &[("day", &civil::short_day(locale, anchor))],
                )
            };
            (
                words::previous_weeks(locale),
                words::next_weeks(locale),
                range,
                month_year,
            )
        }
        _ => (
            words::previous_month(locale),
            words::next_month(locale),
            String::new(),
            month_year,
        ),
    };
    Period {
        view_label: view_label(locale, lens),
        prev_label,
        next_label,
        range_label,
        scope: fill(&words::month_scope(locale, events), &[("period", &period)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_is_six_weeks_from_the_monday_before_the_first() {
        let days = month_grid_days("2026-11-29");
        assert_eq!(days.len(), 42);
        assert_eq!(days.first().map(String::as_str), Some("2026-10-26"));
        assert_eq!(days.last().map(String::as_str), Some("2026-12-06"));
    }

    #[test]
    fn a_day_carries_its_number_and_initial() {
        assert_eq!(number_label("2026-11-09"), "9");
        assert_eq!(weekday_initial(Locale::En, "2026-11-29"), "S");
        assert!(is_weekend("2026-11-29"));
        assert_eq!(
            week_days("2026-11-29").first().map(String::as_str),
            Some("2026-11-23")
        );
    }

    #[test]
    fn the_scope_line_counts_the_month() {
        let p = period(Locale::En, "month", "2026-11-09", "2026-11-09", 8);
        assert_eq!(p.scope, "November 2026 · 8 events");
        assert_eq!(p.view_label, "Month");
    }
}
