use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_core::device::{CalendarVisibility, HIDDEN_CALENDARS_KEY};
use centraid_domain::apps::{calendar as reads, entity as entity_reads, reminders as task_reads};
use centraid_domain::read::{Args, Read};
use centraid_search::page::{PageCursor, PageRequest};
use centraid_search::{Answer as SearchAnswer, SearchRequest};
use serde_json::{Map, Value, json};

use super::alert_sheet::{self, AlertSheet, event_lead};
use super::blocks::{self, Confirm, glyph};
use super::calendar_chrome as chrome;
use super::calendar_move;
use super::door::{Door, Refused};
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::new_alerts::{NEW_ALERTS, NewAlerts, NewAlertsRoom};
use super::notify_words;
use super::reminders::{LIST_ICONS as STYLE_ICONS, color_options};
use super::repeat_sheet::{Heard, RepeatSheet};
use super::screen::{Build, Event, Input, LastPage, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler};
use super::zone_sheet::{self, ZoneSheet};
use crate::kit::civil::{self, days_to_ymd, ymd_to_days};
use crate::kit::zones;
use crate::strings::{Locale, calendar as words, fill, home as home_words, shared};
use centraid_vault::alerts::longest_first;
use centraid_vault::lookups::ListColor;
use centraid_vault::model::DEFAULT_CALENDAR_ID;

pub const CALENDAR: &str = "calendar";
pub const CALENDARS: &str = "calendar/calendars";
pub const NEW_EVENT: &str = "calendar/new";
pub const QUICK_ADD: &str = "calendar/quick";
pub const NEW_CALENDAR: &str = "calendar/calendars/new";
pub const IMPORT_ICS: &str = "calendar/import-ics";
const NEUTRAL_DOT: &str = "graphite";

/// The event lines a Month cell holds at the default text size (owner, 2026-12-04).
pub const MONTH_CELL_LINES: usize = 3;

/// How many of a Month day's items its cell draws by name, and the "+N" that stands for the rest.
fn month_lines(items: usize, beyond: u32) -> (u32, String) {
    let total = items + usize::try_from(beyond).unwrap_or(usize::MAX);
    if total <= MONTH_CELL_LINES {
        return (u32::try_from(items).unwrap_or(u32::MAX), String::new());
    }
    let shown = MONTH_CELL_LINES - 1;
    (
        u32::try_from(shown).unwrap_or(u32::MAX),
        more_label(total - shown, &words::month_more(EN)),
    )
}

fn all_day_beyond_two(items: &[wire::RoomCalendarItem]) -> usize {
    let all_day = items.iter().filter(|item| item.all_day).count();
    all_day.saturating_sub(2)
}

fn more_label(hidden: usize, words: &str) -> String {
    if hidden == 0 {
        String::new()
    } else {
        fill(words, &[("n", &hidden.to_string())])
    }
}

/// List's first window, and the least it grows by. Each quiet stretch doubles the next step, and
/// List ends after a quiet year.
const LIST_DAYS: i64 = 14;
const LIST_QUIET_DAYS: i64 = 366;
pub const TRASH: &str = "calendar/trash";

const EN: Locale = Locale::En;
const VIEW_PREF_KEY: &str = "view.calendar";

const MAX_TEXT: usize = 300;
const MAX_NOTES: usize = 4_000;
const MAX_ICS: usize = 64_000;
const MAX_CALENDAR_ROWS: usize = 10_000;

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(CALENDAR, || Box::new(CalendarRoot::default()))
        .exact(CALENDARS, || Box::new(CalendarsPage { loaded: 50 }))
        .exact(NEW_EVENT, || Box::new(EventForm::new_event(None)))
        .with(Box::new(|key| {
            let day = key.strip_prefix(QUICK_ADD)?.strip_prefix('/')?;
            parse_ymd(day)?;
            Some(Box::new(QuickAddRoom::default()) as Box<dyn RoomScreen>)
        }))
        .exact(NEW_CALENDAR, || Box::new(NewCalendarForm::default()))
        .exact(NEW_ALERTS, || Box::new(NewAlertsRoom::default()))
        .exact(IMPORT_ICS, || Box::new(ImportIcsRoom::default()))
        .exact(
            super::reminders::CALENDAR_TODAY,
            super::reminders::calendar_today,
        )
        .with(Box::new(|key| {
            if let Some(rest) = key.strip_prefix("calendar/new/") {
                let (day, slot) = rest.split_once('/').unwrap_or((rest, ""));
                parse_ymd(day)?;
                let mut form = EventForm::new_event(Some(day.to_owned()));
                match slot {
                    "" => {}
                    "all-day" => form.all_day = true,
                    value => {
                        form.initial_minute = Some(value.parse::<u32>().ok().filter(|m| *m < 1440)?)
                    }
                }
                return Some(Box::new(form));
            }
            if let Some(rest) = key.strip_prefix("calendar/calendar/")
                && let Some(id) = rest.strip_suffix("/edit")
            {
                return Some(Box::new(NewCalendarForm::editing(id)));
            }
            if let Some(picks) = key.strip_prefix(TRASH_DAYS) {
                return Some(Box::new(TrashDays {
                    picks: picks.split(',').map(str::to_owned).collect(),
                    rule_before: None,
                    said_day: String::new(),
                }));
            }
            if let Some(rest) = key.strip_prefix("calendar/event/") {
                if let Some(id) = rest.strip_suffix("/cancel-confirm") {
                    return Some(Box::new(EventCancelConfirm {
                        id: id.to_owned(),
                        expected_rev: None,
                        event_title: String::new(),
                        recurring: false,
                        loaded: false,
                    }));
                }
                if let Some(copied) = rest.strip_suffix("/duplicate") {
                    let (id, day) = match copied.split_once("/occurrence/") {
                        Some((id, day)) => (id, Some(day.to_owned())),
                        None => (copied, None),
                    };
                    return Some(Box::new(EventForm::copy_of(id.to_owned(), day)));
                }
                if let Some((id, occurrence)) = rest.split_once("/occurrence/")
                    && let Some(original_start) = occurrence.strip_suffix("/following")
                {
                    return Some(Box::new(EventForm {
                        split_at: Some(original_start.to_owned()),
                        ..EventForm::edit_event(id.to_owned())
                    }));
                }
                if let Some((id, occurrence)) = rest.split_once("/occurrence/")
                    && let Some(original_start) = occurrence.strip_suffix("/edit")
                {
                    return Some(Box::new(OccurrenceTimeForm::new(
                        id.to_owned(),
                        original_start.to_owned(),
                    )));
                }
                if let Some((id, occurrence)) = rest.split_once("/occurrence/") {
                    return Some(Box::new(EventDetailRoom {
                        id: id.to_owned(),
                        occurrence: Some(occurrence.to_owned()),
                        directions: None,
                        reply_to: None,
                        reply_failed: String::new(),
                        attachment_urls: BTreeMap::new(),
                    }));
                }
                if let Some(page) =
                    super::versions::resolve("calendar/event", rest, &words::app_title(EN))
                {
                    return Some(page);
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(EventForm::edit_event(id.to_owned())));
                }
                return Some(Box::new(EventDetailRoom {
                    id: rest.to_owned(),
                    occurrence: None,
                    directions: None,
                    reply_to: None,
                    reply_failed: String::new(),
                    attachment_urls: BTreeMap::new(),
                }));
            }
            None
        }))
}

pub(super) fn parse_ymd(day: &str) -> Option<(i32, u32, u32)> {
    let parts: Vec<&str> = day.get(..10)?.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn fmt_ymd(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

pub(super) fn temporal_delta_ms(from: &str, to: &str) -> Option<i64> {
    use centraid_vault::time::{recurrence::parse_instant_ms, zone::parse_wall_iso};
    if let (Some(from), Some(to)) = (parse_instant_ms(from), parse_instant_ms(to)) {
        return Some(to.saturating_sub(from));
    }
    let (from, to) = (parse_wall_iso(from)?, parse_wall_iso(to)?);
    let wall_ms = |time: centraid_vault::time::zone::WallTime| {
        ymd_to_days(time.year as i32, time.month as u32, time.day as u32)
            .saturating_mul(86_400_000)
            .saturating_add(time.hour.saturating_mul(3_600_000))
            .saturating_add(time.minute.saturating_mul(60_000))
            .saturating_add(time.second.saturating_mul(1_000))
            .saturating_add(time.millisecond)
    };
    Some(wall_ms(to).saturating_sub(wall_ms(from)))
}

pub(super) fn now_minute_of(local: &str) -> u32 {
    let Some(time) = local.get(11..16) else {
        return 0;
    };
    let Some((hour, minute)) = time.split_once(':') else {
        return 0;
    };
    let (Ok(hour), Ok(minute)) = (hour.parse::<u32>(), minute.parse::<u32>()) else {
        return 0;
    };
    hour.saturating_mul(60).saturating_add(minute).min(1439)
}

/// Move the clock on the already loaded timeline. A midnight tick moves the
/// Today marker within the loaded dates without moving the member's selection.
fn timeline_clock(door: &dyn Door, room: &mut wire::Room) {
    let Some(wire::room::State::Ready(ready)) = &mut room.state else {
        return;
    };
    let now = door.now_local();
    let Some(today) = now.get(..10) else {
        return;
    };
    for block in &mut ready.blocks {
        if let Some(wire::room_block::Kind::CalendarGrid(grid)) = &mut block.kind {
            for day in grid.days.iter_mut().chain(&mut grid.strip) {
                day.today = day.day == today;
            }
            if grid.days.iter().any(|day| day.today) {
                grid.now_minute = now_minute_of(&now);
            }
        }
    }
}

fn suggested_times(day: &str, now: &str, minute: Option<u32>, all_day: bool) -> (String, String) {
    if all_day {
        return (day.to_owned(), day.to_owned());
    }
    let start = minute.unwrap_or_else(|| {
        if now.get(..10) == Some(day) {
            ((now_minute_of(now) / 60 + 1) * 60).max(9 * 60)
        } else {
            9 * 60
        }
    });
    let stamp = |minutes: u32| {
        let date = shift_day(day, i64::from(minutes / 1440));
        format!("{date}T{:02}:{:02}", minutes / 60 % 24, minutes % 60)
    };
    (stamp(start), stamp(start + 60))
}

pub(super) fn shift_day(day: &str, delta: i64) -> String {
    let Some((y, m, d)) = parse_ymd(day) else {
        return day.to_owned();
    };
    let (ny, nm, nd) = days_to_ymd(ymd_to_days(y, m, d) + delta);
    fmt_ymd(ny, nm, nd)
}

pub(super) fn shift_month(day: &str, delta: i64, preferred_day: u32) -> String {
    let Some((year, month, day_of_month)) = parse_ymd(day) else {
        return day.to_owned();
    };
    let month_index = i64::from(year) * 12 + i64::from(month) - 1 + delta;
    let year = month_index.div_euclid(12) as i32;
    let month = month_index.rem_euclid(12) as u32 + 1;
    let _ = day_of_month;
    let day = preferred_day.min(days_in_month(year, month));
    fmt_ymd(year, month, day)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn time_minutes(starts: &str) -> Option<(u32, String)> {
    let t = starts.split('T').nth(1)?;
    let hh: u32 = t.get(0..2)?.parse().ok()?;
    let mm: u32 = t.get(3..5)?.parse().ok()?;
    Some((hh * 60 + mm, format!("{hh:02}:{mm:02}")))
}

/// [`time_minutes`] with the label worded as the phone words a time.
fn worded_minutes(door: &dyn Door, starts: &str) -> Option<(u32, String)> {
    time_minutes(starts).map(|(minute, hhmm)| (minute, door.time_at(&hhmm)))
}

pub(super) fn minutes_label(door: &dyn Door, minutes: u32) -> String {
    door.time_at(&format!("{:02}:{:02}", minutes / 60, minutes % 60))
}

fn load_lens(door: &dyn Door) -> String {
    door.device_get(VIEW_PREF_KEY)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.get("lens").and_then(Value::as_str).map(str::to_owned))
        .filter(|lens| chrome::VIEWS.contains(&lens.as_str()))
        .unwrap_or_else(|| "day".to_owned())
}

fn save_lens(door: &dyn Door, lens: &str) {
    let _ = door.device_put(VIEW_PREF_KEY, &json!({ "v": 1, "lens": lens }).to_string());
}

pub(super) fn hidden_calendars(door: &dyn Door) -> std::collections::BTreeSet<String> {
    door.device_get(HIDDEN_CALENDARS_KEY)
        .and_then(|text| serde_json::from_str::<CalendarVisibility>(&text).ok())
        .map(|view| view.hidden)
        .unwrap_or_default()
}

fn save_hidden(door: &dyn Door, hidden: &std::collections::BTreeSet<String>) {
    let _ = door.device_put(
        HIDDEN_CALENDARS_KEY,
        &json!({ "v": 1, "hidden": hidden.iter().collect::<Vec<_>>() }).to_string(),
    );
}

/// Where a new event lands: the first calendar that is shown, else the first.
fn landing_calendar<'a>(
    door: &dyn Door,
    calendars: &'a [reads::CalendarRow],
) -> Option<&'a reads::CalendarRow> {
    let hidden = hidden_calendars(door);
    calendars
        .iter()
        .find(|calendar| !hidden.contains(&calendar.id))
        .or_else(|| calendars.first())
}

fn draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.event"))
}

fn put_event_draft(door: &dyn Door, fields: &Value) {
    if let Some(key) = draft_key(door) {
        let payload = json!({
            "v": 1,
            "kind": "event",
            "fields": fields,
            "saved_at": door.now_ms(),
        });
        let _ = door.device_put(&key, &payload.to_string());
    }
}

fn quick_draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.quick_event"))
}

fn clear_quick_draft(door: &dyn Door) {
    if let Some(key) = quick_draft_key(door) {
        let _ = door.device_delete(&key);
    }
}

fn calendar_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
    let follow_rows = super::follow::items(b, "calendar");
    let sel = &mut b.sel;
    let tabs = vec![
        frame::tab(
            sel,
            "tab/calendar",
            &words::tab_calendar(EN),
            "Calendar",
            active_tab == CALENDAR,
        ),
        frame::tab(
            sel,
            "tab/calendars",
            &words::tab_calendars(EN),
            "List",
            active_tab == CALENDARS,
        ),
    ];
    let more_items = vec![
        super::more::row(
            sel,
            "more/new-alerts",
            &words::new_alerts_title(EN),
            &words::new_alerts_meta(EN),
            "Bell",
            Handler::Open(NEW_ALERTS.to_owned()),
        ),
        super::more::row(
            sel,
            "more/import-ics",
            &words::more_import_ics(EN),
            &words::more_import_ics_meta(EN),
            "CalendarPlus",
            Handler::Open(IMPORT_ICS.to_owned()),
        ),
        super::more::row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ),
        super::more::trash(sel, Handler::Open(TRASH.to_owned())),
    ];
    let more_menu = super::more::sheet(sel, &words::app_title(EN), follow_rows, more_items);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn calendar_failed(b: &mut Build<'_>, sentence: &str) -> wire::Room {
    room(wire::RoomKind::AppPlace, CALENDAR)
        .title(&words::app_title(EN))
        .band(calendar_band(b, CALENDAR))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
        .build()
}

fn event_detail_failed(b: &mut Build<'_>, key: &str, sentence: &str) -> wire::Room {
    room(wire::RoomKind::PushedPage, key)
        .title(&words::app_title(EN))
        .back(&mut b.sel, &words::app_title(EN))
        .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
        .build()
}

fn handle_band_tag(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(outcome) = super::follow::handle(e, tag) {
        return Some(outcome);
    }
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/calendar" => Some(Outcome::replace(CALENDAR)),
        "tab:tab/calendars" => Some(Outcome::replace(CALENDARS)),
        "more:export" => Some(super::export::ask(
            "event.export_ics",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        _ => None,
    }
}

fn view_enum(lens: &str) -> wire::RoomCalendarView {
    match lens {
        "three" => wire::RoomCalendarView::ThreeDays,
        "week" => wire::RoomCalendarView::Week,
        "month" => wire::RoomCalendarView::Month,
        "list" => wire::RoomCalendarView::List,
        "year" => wire::RoomCalendarView::Year,
        _ => wire::RoomCalendarView::Day,
    }
}

fn visible_days(lens: &str, anchor: &str, first_weekday: u32) -> Vec<String> {
    let Some((y, _, _)) = parse_ymd(anchor) else {
        return vec![anchor.to_owned()];
    };
    match lens {
        "three" => chrome::three_days(anchor),
        "week" => chrome::week_days(anchor, first_weekday),
        "month" => chrome::month_grid_days(anchor, first_weekday),
        "year" => {
            let days = if days_in_month(y, 2) == 29 { 366 } else { 365 };
            (0..days)
                .map(|offset| shift_day(&fmt_ymd(y, 1, 1), offset))
                .collect()
        }
        _ => vec![anchor.to_owned()],
    }
}

fn read_all_pages<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    args: Args,
) -> Result<Vec<R>, Refused> {
    let mut rows = Vec::new();
    let mut page_args = args;
    loop {
        let answer = b.run(read, &page_args)?;
        rows.extend(answer.rows);
        if rows.len() > MAX_CALENDAR_ROWS {
            return Err(Refused(shared::read_failed(EN)));
        }
        let Some(cursor) = answer.next else {
            return Ok(rows);
        };
        page_args = page_args.clone().after(cursor);
    }
}

pub(super) fn local_wall(door: &dyn Door, value: &str, timing: &str) -> Option<String> {
    if timing == "zoned" {
        door.wall_time(value)
    } else {
        Some(value.to_owned())
    }
}

fn inherited_occurrence_end(
    start: &str,
    series_start: &str,
    series_end: Option<&str>,
) -> Option<String> {
    let duration = temporal_delta_ms(series_start, series_end?)?;
    let shifted = centraid_vault::time::recurrence::shift_temporal(start, duration);
    Some(centraid_vault::time::temporal::floating_minute(&shifted).unwrap_or(shifted))
}

pub(super) fn task_local_due(task: &task_reads::TaskSummary, door: &dyn Door) -> Option<String> {
    let due = task.due.as_deref()?;
    if task.due_timing.as_deref() == Some("zoned") {
        door.wall_time(due)
    } else {
        Some(due.to_owned())
    }
}

fn event_segment(
    ev: &reads::EventSummary,
    day: &str,
    door: &dyn Door,
) -> Option<(u32, u32, String, bool)> {
    let all_day = ev.timing == "all-day";
    let start = local_wall(door, &ev.starts, &ev.timing)?;
    let start_day = start.get(..10)?;
    let end = ev
        .ends
        .as_deref()
        .and_then(|value| local_wall(door, value, &ev.timing));
    if all_day {
        let end_day = end
            .as_deref()
            .and_then(|value| value.get(..10))
            .unwrap_or(start_day);
        return (start_day <= day && end_day >= day)
            .then(|| (0, 0, words::all_day_label(EN), true));
    }

    let start_minute = time_minutes(&start).map_or(0, |(minute, _)| minute);
    let end = end.unwrap_or_else(|| {
        centraid_vault::time::recurrence::shift_temporal(&start, 60 * 60 * 1000)
    });
    let end_day = end.get(..10)?;
    let end_minute = time_minutes(&end).map_or(0, |(minute, _)| minute);
    let day_start = format!("{day}T00:00");
    let day_end = format!("{}T00:00", shift_day(day, 1));
    if start >= day_end || end <= day_start || end <= start {
        return None;
    }
    let starts_here = start_day == day;
    let starts = if starts_here { start_minute } else { 0 };
    let ends = if end_day == day { end_minute } else { 1440 };
    let time_label = if starts_here {
        worded_minutes(door, &start).map_or_else(String::new, |(_, label)| label)
    } else {
        String::new()
    };
    Some((starts, ends, time_label, false))
}

/// The events of a span of days, each with its key in its series when it repeats, and every series
/// that starts by the end of the span.
struct Span {
    events: Vec<(reads::EventSummary, Option<String>)>,
    series: Vec<reads::EventSummary>,
}

/// What the calendars that are shown hold from `first_day` to `last_day`. Calendar and Home's card
/// both start here, so they never disagree.
fn events_between(b: &mut Build<'_>, first_day: &str, last_day: &str) -> Result<Span, Refused> {
    let low = format!("{}T00:00", shift_day(first_day, -1));
    let high = format!("{}T23:59:59.999Z", shift_day(last_day, 2));
    let visible_start = b.door.day_start(first_day);
    let visible_end = b.door.day_start(&shift_day(last_day, 1));
    let window = || Args::new().text("low", &low).text("high", &high);
    let mut single = read_all_pages(b, &reads::RANGE_SHORT, window())?;
    single.extend(read_all_pages(b, &reads::RANGE_LONG, window())?);
    let recurring = read_all_pages(b, &reads::RECURRING, Args::new().text("high", &high))?;
    let mut event_ids = std::collections::BTreeSet::new();
    let mut events: Vec<(reads::EventSummary, Option<String>)> = Vec::new();
    for event in single {
        if event_ids.insert(event.id.clone()) {
            events.push((event, None));
        }
    }
    let mut seen_occurrences = std::collections::BTreeSet::new();
    for series in &recurring {
        for (event, occurrence_key) in recurrence_span(b, series, &visible_start, &visible_end)? {
            seen_occurrences.insert((series.id.clone(), occurrence_key.clone()));
            events.push((event, Some(occurrence_key)));
        }
    }
    let series_by_id: std::collections::BTreeMap<&str, &reads::EventSummary> = recurring
        .iter()
        .map(|event| (event.id.as_str(), event))
        .collect();
    for moved in read_all_pages(b, &reads::MOVED_OCCURRENCES, window())? {
        if seen_occurrences.contains(&(moved.series_id.clone(), moved.original_start.clone())) {
            continue;
        }
        let Some(series) = series_by_id.get(moved.series_id.as_str()) else {
            continue;
        };
        let mut event = (*series).clone();
        let Some(starts) = moved.starts.clone() else {
            continue;
        };
        event.starts = starts;
        event.ends = moved.ends.clone().or_else(|| {
            let delta = series
                .ends
                .as_deref()
                .and_then(centraid_vault::time::recurrence::parse_instant_ms)
                .zip(centraid_vault::time::recurrence::parse_instant_ms(
                    &series.starts,
                ))
                .map_or(60 * 60 * 1000, |(end, start)| end.saturating_sub(start));
            Some(centraid_vault::time::recurrence::shift_temporal(
                &event.starts,
                delta,
            ))
        });
        if let Some(timing) = moved.timing {
            event.timing = timing;
        }
        if let Some(zone) = moved.zone {
            event.zone = Some(zone);
        }
        if let Some(title) = moved.title {
            event.title = title;
        }
        if let Some(location) = moved.location {
            event.location = Some(location);
        }
        seen_occurrences.insert((moved.series_id, moved.original_start.clone()));
        events.push((event, Some(moved.original_start)));
    }
    let hidden = hidden_calendars(b.door);
    events.retain(|(event, _)| {
        event
            .calendar_id
            .as_deref()
            .is_none_or(|id| !hidden.contains(id))
    });
    Ok(Span {
        events,
        series: recurring,
    })
}

/// One event as Home's calendar card words it: a clock span (the end empty when it runs past
/// midnight), whether it is all day, and its calendar's colour.
pub(super) struct WidgetEvent {
    pub title: String,
    pub from: String,
    pub to: String,
    pub all_day: bool,
    pub ends_minute: u32,
    pub hue_key: String,
}

/// What the day holds, soonest first.
pub(super) fn widget_events(b: &mut Build<'_>, day: &str) -> Result<Vec<WidgetEvent>, Refused> {
    let events = events_between(b, day, day)?.events;
    let mut today: Vec<(u32, WidgetEvent)> = events
        .iter()
        .filter_map(|(event, _)| widget_event(b.door, event, day))
        .collect();
    today.sort_by_key(|(starts, _)| *starts);
    let mut today: Vec<WidgetEvent> = today.into_iter().map(|(_, event)| event).collect();
    colour(b, &mut today);
    Ok(today)
}

fn widget_event(
    door: &dyn Door,
    event: &reads::EventSummary,
    day: &str,
) -> Option<(u32, WidgetEvent)> {
    let (starts, ends, label, all_day) = event_segment(event, day, door)?;
    let all_day = all_day || label.is_empty();
    Some((
        starts,
        WidgetEvent {
            title: event.title.clone(),
            from: label,
            to: if all_day || ends >= 1440 {
                String::new()
            } else {
                minutes_label(door, ends)
            },
            all_day,
            ends_minute: if all_day { 1440 } else { ends },
            hue_key: event.calendar_id.clone().unwrap_or_default(),
        },
    ))
}

fn colour(b: &mut Build<'_>, events: &mut [WidgetEvent]) {
    if events.is_empty() {
        return;
    }
    let calendars = b.all(&reads::CALENDARS, &Args::new()).unwrap_or_default();
    for event in events {
        let colour = calendars
            .iter()
            .find(|calendar| calendar.id == event.hue_key)
            .and_then(|calendar| calendar.color.as_deref());
        event.hue_key = calendar_hue_key(&event.hue_key, colour);
    }
}

/// How far ahead Home looks for the next event, a span at a time so a full calendar reads one week.
const AHEAD: [(i64, i64); 3] = [(1, 7), (8, 60), (61, 400)];

/// The first event that starts after `day`, with the day it starts on.
pub(super) fn next_event(
    b: &mut Build<'_>,
    day: &str,
) -> Result<Option<(String, WidgetEvent)>, Refused> {
    for (from, to) in AHEAD {
        let (first, last) = (shift_day(day, from), shift_day(day, to));
        let events = events_between(b, &first, &last)?.events;
        let soonest = events
            .iter()
            .filter_map(|(event, _)| {
                let start = local_wall(b.door, &event.starts, &event.timing)?;
                let on = start.get(..10)?.to_owned();
                (on >= first && on <= last).then_some((start, on, event))
            })
            .min_by(|a, b| (&a.0, &a.2.id).cmp(&(&b.0, &b.2.id)))
            .and_then(|(_, on, event)| {
                let (_, shown) = widget_event(b.door, event, &on)?;
                Some((on, shown))
            });
        if let Some((on, shown)) = soonest {
            let mut one = [shown];
            colour(b, &mut one);
            let [shown] = one;
            return Ok(Some((on, shown)));
        }
    }
    Ok(None)
}

fn recurrence_key(
    door: &dyn Door,
    zone: Option<&centraid_vault::time::FireZone>,
    value: &str,
    timing: &str,
) -> Option<String> {
    match timing {
        "all-day" => value.get(..10).map(str::to_owned),
        "floating" => value.get(..16).map(str::to_owned),
        _ => {
            let millis = centraid_vault::time::recurrence::parse_instant_ms(value)?;
            let fallback_zone = if zone.is_none() {
                door.time_zone()
            } else {
                None
            };
            let zone = zone.or(fallback_zone.as_ref())?;
            Some(centraid_domain::civil::civil_minute(
                zone.zoned_parts(millis),
            ))
        }
    }
}

fn first_day_key(door: &dyn Door, series: &reads::EventSummary) -> Option<String> {
    let zone = if series.timing == "zoned" {
        series
            .zone
            .as_deref()
            .and_then(|zone| centraid_vault::time::FireZone::named(zone).ok())
    } else {
        None
    };
    recurrence_key(door, zone.as_ref(), &series.starts, &series.timing)
}

/// The Calendar exception table's key shape mirrors Vault's event recurrence command (D3):
/// zoned series use the series-local wall clock (`YYYY-MM-DDTHH:MM:SS`), floating series use the
/// series-local minute, and all-day series use the civil date.
fn recurrence_occurrence_key(
    timing: &str,
    occurrence: &centraid_vault::time::recurrence::Occurrence,
) -> String {
    match timing {
        "zoned" => occurrence.wall_start.clone(),
        "floating" => occurrence.wall_start.chars().take(16).collect(),
        _ => occurrence.wall_start.chars().take(10).collect(),
    }
}

pub(super) fn occurrence_expected_current(exception: Option<&reads::OccurrenceOverride>) -> Value {
    match exception {
        Some(row) => json!({
            "exists": true,
            "series_timing": row.series_timing,
            "cancelled": row.cancelled,
            "starts": row.starts,
            "ends": row.ends,
            "timing": row.timing,
            "zone": row.zone,
            "title": row.title,
            "description": row.description,
            "url": row.url,
            "conference_url": row.conference_url,
            "location": row.location,
            "lat": row.lat,
            "lon": row.lon,
            "place_id": row.place_id,
        }),
        None => json!({
            "exists": false,
            "series_timing": null,
            "cancelled": null,
            "starts": null,
            "ends": null,
            "timing": null,
            "zone": null,
            "title": null,
            "description": null,
            "url": null,
            "conference_url": null,
            "location": null,
            "lat": null,
            "lon": null,
            "place_id": null,
        }),
    }
}

fn occurrence_base_start(
    door: &dyn Door,
    event: &reads::EventDetail,
    original_start: &str,
) -> Result<centraid_vault::time::recurrence::Occurrence, Refused> {
    use centraid_vault::time::recurrence::{ExpandInput, expand};

    let rule = event
        .rule
        .as_deref()
        .ok_or_else(|| Refused(words::occurrence_not_found(EN)))?;
    let semantics = recurrence_semantics(&event.timing);
    let (from, high) = match semantics {
        centraid_vault::time::recurrence::Semantics::Zoned => {
            centraid_vault::time::occurrence::search_window(original_start, 2)
                .ok_or_else(|| Refused(words::occurrence_not_found(EN)))?
        }
        centraid_vault::time::recurrence::Semantics::AllDay => {
            (original_start.to_owned(), shift_day(original_start, 1))
        }
        centraid_vault::time::recurrence::Semantics::Floating => (
            original_start.to_owned(),
            centraid_vault::time::recurrence::shift_temporal(original_start, 60_000),
        ),
    };
    let input = ExpandInput::new(rule, &event.starts, &from, &high)
        .with_semantics(semantics)
        .at_most(16);
    let occurrences = if event.timing == "zoned" {
        let fallback_zone = door.time_zone();
        let zone_name = event
            .zone
            .as_deref()
            .or_else(|| fallback_zone.as_ref().map(|zone| zone.name()))
            .ok_or_else(|| Refused(shared::read_failed(EN)))?;
        let zone = centraid_vault::time::FireZone::named(zone_name)
            .map_err(|_| Refused(shared::read_failed(EN)))?;
        expand(&input.in_zone(&zone))
    } else {
        expand(&input)
    };
    occurrences
        .into_iter()
        .find(|occurrence| recurrence_occurrence_key(&event.timing, occurrence) == original_start)
        .ok_or_else(|| Refused(words::occurrence_not_found(EN)))
}

pub(super) fn effective_occurrence_time(
    door: &dyn Door,
    event: &reads::EventDetail,
    original_start: &str,
    exception: Option<&reads::OccurrenceOverride>,
) -> Result<(String, Option<String>, String, Option<String>), Refused> {
    if exception.is_some_and(|row| row.cancelled) {
        return Err(Refused(words::occurrence_not_found(EN)));
    }
    let base = occurrence_base_start(door, event, original_start)?;
    let timing = exception
        .and_then(|row| row.timing.clone())
        .unwrap_or_else(|| event.timing.clone());
    let zone = exception
        .and_then(|row| row.zone.clone())
        .or_else(|| event.zone.clone());
    let starts = exception
        .and_then(|row| row.starts.clone())
        .unwrap_or(base.start);
    let ends = exception
        .and_then(|row| row.ends.clone())
        .or_else(|| inherited_occurrence_end(&starts, &event.starts, event.ends.as_deref()));
    Ok((starts, ends, timing, zone))
}

fn recurrence_semantics(timing: &str) -> centraid_vault::time::recurrence::Semantics {
    match timing {
        "all-day" => centraid_vault::time::recurrence::Semantics::AllDay,
        "floating" => centraid_vault::time::recurrence::Semantics::Floating,
        _ => centraid_vault::time::recurrence::Semantics::Zoned,
    }
}

pub(super) fn calendar_hue_key(id: &str, color: Option<&str>) -> String {
    match color {
        Some(color) if ListColor::parse(color).is_some() => color.to_owned(),
        _ => {
            let colors = ListColor::ALL;
            let at = centraid_design::identity_hash(id) % colors.len() as u64;
            colors[at as usize].as_str().to_owned()
        }
    }
}

fn guest_status(status: &str) -> String {
    use centraid_vault::lookups::GuestStatus;
    match GuestStatus::parse(status) {
        Some(GuestStatus::NeedsAction) => words::guest_invited(EN),
        Some(GuestStatus::Accepted) => words::guest_accepted(EN),
        Some(GuestStatus::Declined) => words::guest_declined(EN),
        Some(GuestStatus::Tentative) => words::guest_tentative(EN),
        None => words::guest_status_unknown(EN),
    }
}

fn recurrence_span(
    b: &mut Build<'_>,
    event: &reads::EventSummary,
    visible_start: &str,
    visible_end: &str,
) -> Result<Vec<(reads::EventSummary, String)>, Refused> {
    use centraid_vault::time::recurrence::{
        ExceptionAction, ExceptionScope, ExpandInput, RecurrenceException, apply_exceptions,
        expand, shift_temporal,
    };

    let Some(rule) = event.rule.as_deref() else {
        return Ok(Vec::new());
    };
    if centraid_vault::time::rrule::parse(rule).is_none() {
        return Err(Refused(shared::read_failed(EN)));
    }
    let door = b.door;
    let zone = if event.timing == "zoned" {
        let zone = if let Some(name) = event.zone.as_deref() {
            centraid_vault::time::FireZone::named(name)
                .map_err(|_| Refused(shared::read_failed(EN)))?
        } else {
            door.time_zone()
                .ok_or_else(|| Refused(shared::read_failed(EN)))?
        };
        Some(zone)
    } else {
        None
    };
    let semantics = recurrence_semantics(&event.timing);
    let duration_ms = event
        .ends
        .as_deref()
        .and_then(centraid_vault::time::recurrence::parse_instant_ms)
        .zip(centraid_vault::time::recurrence::parse_instant_ms(
            &event.starts,
        ))
        .map_or(0, |(end, start)| end.saturating_sub(start).max(0));
    let range_from = match semantics {
        centraid_vault::time::recurrence::Semantics::Zoned => {
            let millis = centraid_vault::time::recurrence::parse_instant_ms(visible_start)
                .ok_or_else(|| Refused(shared::read_failed(EN)))?;
            centraid_vault::clock::format_iso_ms(millis.saturating_sub(duration_ms))
        }
        centraid_vault::time::recurrence::Semantics::Floating => {
            let wall = door
                .wall_time(visible_start)
                .ok_or_else(|| Refused(shared::read_failed(EN)))?;
            shift_temporal(&wall, -duration_ms)
        }
        centraid_vault::time::recurrence::Semantics::AllDay => {
            let days = duration_ms.div_euclid(86_400_000);
            let start_day = visible_start
                .get(..10)
                .ok_or_else(|| Refused(shared::read_failed(EN)))?;
            shift_day(start_day, -days)
        }
    };
    let range_to = match semantics {
        centraid_vault::time::recurrence::Semantics::Zoned => visible_end.to_owned(),
        centraid_vault::time::recurrence::Semantics::Floating => door
            .wall_time(visible_end)
            .ok_or_else(|| Refused(shared::read_failed(EN)))?,
        centraid_vault::time::recurrence::Semantics::AllDay => visible_end
            .get(..10)
            .ok_or_else(|| Refused(shared::read_failed(EN)))?
            .to_owned(),
    };
    let input = ExpandInput::new(rule, &event.starts, &range_from, &range_to)
        .with_semantics(semantics)
        .at_most(MAX_CALENDAR_ROWS + 1);
    let occurrences = if let Some(zone) = zone.as_ref() {
        expand(&input.in_zone(zone))
    } else {
        expand(&input)
    };
    if occurrences.len() > MAX_CALENDAR_ROWS {
        return Err(Refused(shared::read_failed(EN)));
    }
    if occurrences.is_empty() {
        return Ok(Vec::new());
    }

    let mut exception_wall_keys = std::collections::BTreeMap::new();
    for occurrence in &occurrences {
        exception_wall_keys.insert(
            recurrence_occurrence_key(&event.timing, occurrence),
            occurrence.wall_start.clone(),
        );
    }
    let mut exceptions = Vec::new();
    let mut by_key = std::collections::BTreeMap::new();
    let (occ_low, occ_high) = if let Some(zone) = zone.as_ref() {
        let start_ms = centraid_vault::time::recurrence::parse_instant_ms(&range_from)
            .ok_or_else(|| Refused(shared::read_failed(EN)))?
            - 86_400_000;
        let end_ms = centraid_vault::time::recurrence::parse_instant_ms(&range_to)
            .ok_or_else(|| Refused(shared::read_failed(EN)))?
            + 86_400_000;
        (
            centraid_vault::time::zone::wall_iso(zone.zoned_parts(start_ms), true),
            centraid_vault::time::zone::wall_iso(zone.zoned_parts(end_ms), true),
        )
    } else {
        (range_from, range_to)
    };
    let mut args = Args::new()
        .text("series_id", event.id.clone())
        .text("low", occ_low)
        .text("high", occ_high);
    loop {
        let page = b.run(&reads::OCCURRENCES_BY_SERIES, &args)?;
        for row in page.rows {
            let match_key = exception_wall_keys
                .get(&row.original_start)
                .cloned()
                .unwrap_or_else(|| row.original_start.clone());
            by_key.insert(row.original_start.clone(), row.clone());
            exceptions.push(RecurrenceException {
                original_start: match_key,
                action: if row.cancelled {
                    ExceptionAction::Skip
                } else {
                    ExceptionAction::Override
                },
                scope: ExceptionScope::Occurrence,
                start: row.starts,
            });
        }
        let Some(cursor) = page.next else { break };
        args = args.after(cursor);
        if exceptions.len() > MAX_CALENDAR_ROWS {
            return Err(Refused(shared::read_failed(EN)));
        }
    }
    let expanded = apply_exceptions(&occurrences, &exceptions);
    let base_end_delta = event
        .ends
        .as_deref()
        .and_then(centraid_vault::time::recurrence::parse_instant_ms)
        .zip(centraid_vault::time::recurrence::parse_instant_ms(
            &event.starts,
        ))
        .map_or(60 * 60 * 1000, |(end, start)| end.saturating_sub(start));
    let mut result = Vec::with_capacity(expanded.len());
    for occurrence in expanded {
        let mut event = event.clone();
        let occurrence_key = recurrence_occurrence_key(&event.timing, &occurrence);
        let exception = by_key.get(&occurrence_key);
        event.starts = occurrence.start.clone();
        event.ends = exception
            .and_then(|row| row.ends.clone())
            .or_else(|| Some(shift_temporal(&occurrence.start, base_end_delta)));
        if let Some(row) = exception {
            if let Some(timing) = &row.timing {
                event.timing = timing.clone();
            }
            if let Some(zone) = &row.zone {
                event.zone = Some(zone.clone());
            }
            if let Some(title) = &row.title {
                event.title = title.clone();
            }
            if let Some(location) = &row.location {
                event.location = Some(location.clone());
            }
        }
        result.push((event, occurrence_key));
    }
    Ok(result)
}

fn task_check(
    sel: &mut super::selector::Sel,
    scope: &str,
    task: &task_reads::TaskSummary,
) -> String {
    let command = if task.status == "done" {
        "task.reopen"
    } else {
        "task.complete"
    };
    sel.on(
        format!("{scope}/task/{}/check", task.id),
        Handler::Act(Act::new(command, json!({ "id": task.id }))),
    )
}

/// Later occurrences of the open, schedule-anchored repeating reminders; they have no row to tick.
fn task_projections(
    b: &mut Build<'_>,
    tasks: &[task_reads::TaskSummary],
    visible_start: &str,
    visible_end: &str,
) -> Result<Vec<task_reads::TaskSummary>, Refused> {
    let mut projected = Vec::new();
    for task in tasks {
        let (Some(rule), Some(due), Some(timing)) = (&task.rule, &task.due, &task.due_timing)
        else {
            continue;
        };
        if task.anchor == "completion" {
            continue;
        }
        let series = reads::EventSummary {
            id: task.id.clone(),
            title: task.title.clone(),
            calendar_id: None,
            starts: due.clone(),
            ends: None,
            timing: timing.clone(),
            zone: task.zone.clone(),
            rule: Some(rule.clone()),
            status: String::new(),
            busy: false,
            location: None,
            starred_at: None,
        };
        let current = task_local_due(task, b.door);
        for (occurrence, _) in recurrence_span(b, &series, visible_start, visible_end)? {
            let mut later = task.clone();
            later.due = Some(occurrence.starts);
            let day = task_local_due(&later, b.door);
            if day.as_deref().and_then(|d| d.get(..10))
                > current.as_deref().and_then(|d| d.get(..10))
            {
                projected.push(later);
            }
        }
    }
    Ok(projected)
}

enum Listed {
    Event {
        event: reads::EventSummary,
        day: Option<String>,
        later: bool,
        movable: bool,
    },
    Task(task_reads::TaskSummary),
}

/// What an event's menu depends on, read from its row or from its page.
struct EventState<'a> {
    id: &'a str,
    day: Option<&'a str>,
    later: bool,
    repeats: bool,
    canceled: bool,
    starred: bool,
    movable: bool,
}

fn event_menu<'a>(
    sel: &'a mut super::selector::Sel,
    at: &str,
    event: &EventState<'_>,
) -> ItemMenu<'a> {
    let EventState {
        id,
        day,
        later,
        repeats,
        canceled,
        starred,
        movable,
    } = *event;
    let alerting = sel.has_alert(id);
    let time = (movable && !canceled).then(|| calendar_move::menu_item(sel, at, id, day));
    let page = format!("calendar/event/{id}");
    let mut menu = ItemMenu::new(sel, at, id)
        .share_by(item_menu::share(
            &day.map_or_else(|| id.to_owned(), |day| format!("{id}/{day}")),
        ))
        .star(starred)
        .tag()
        .link()
        .moves()
        .own_items(time)
        .own(
            "duplicate",
            &words::action_duplicate(EN),
            "Copy",
            Handler::Open(day.map_or_else(
                || format!("{page}/duplicate"),
                |day| format!("{page}/occurrence/{day}/duplicate"),
            )),
        );
    if !canceled && alerting {
        menu = menu.own(
            "snooze",
            &words::action_snooze(EN),
            "Clock",
            item_menu::snooze(id),
        );
    }
    if let Some(day) = day.filter(|_| later) {
        menu = menu.own(
            "split",
            &words::action_split(EN),
            "GitBranch",
            Handler::Open(format!("{page}/occurrence/{day}/following")),
        );
    }
    menu = if canceled {
        menu.own(
            "uncancel",
            &if repeats {
                words::action_uncancel_series(EN)
            } else {
                words::action_uncancel_event(EN)
            },
            "Reset",
            Handler::Act(Act::new(
                "event.edit",
                json!({ "id": id, "status": "confirmed" }),
            )),
        )
    } else {
        menu.own(
            "cancel",
            &if repeats {
                words::action_cancel_series(EN)
            } else {
                words::action_cancel_event(EN)
            },
            "XCircle",
            Handler::Open(format!("{page}/cancel-confirm")),
        )
    };
    menu.history(&page)
}

struct SelectionRow<'a> {
    id: &'a str,
    title: &'a str,
    meta: &'a str,
    open: String,
    selected: bool,
    selecting: bool,
    hue: &'a str,
    what: &'a Listed,
}

fn selection_row(sel: &mut super::selector::Sel, row: SelectionRow<'_>) -> wire::RoomBlock {
    let SelectionRow {
        id,
        title,
        meta,
        open,
        selected,
        selecting,
        hue,
        what,
    } = row;
    let task = match what {
        Listed::Task(task) => Some(task),
        Listed::Event { .. } => None,
    };
    let trash_row = if task.is_none() && id.contains('/') {
        Handler::Open(format!("{TRASH_DAYS}{id}"))
    } else {
        item_menu::to_trash(id, false)
    };
    let at = format!("row/{id}/menu");
    let menu = match what {
        Listed::Event {
            event,
            day,
            later,
            movable,
        } => event_menu(
            sel,
            &at,
            &EventState {
                id: &event.id,
                day: day.as_deref(),
                later: *later,
                repeats: event.rule.is_some(),
                canceled: event.status == "cancelled",
                starred: event.starred_at.is_some(),
                movable: *movable,
            },
        )
        .select(id),
        Listed::Task(task) => super::reminders::task_menu(sel, &at, task, &[]).select(id),
    }
    .trash(trash_row.clone())
    .build();
    let mut row = blocks::row(
        sel,
        &format!("row/{id}"),
        title,
        if selecting {
            Handler::Pick(id.to_owned())
        } else {
            Handler::Open(open)
        },
    )
    .meta(meta)
    .selected(selected)
    .mark(blocks::dot_mark(hue));
    if let Some(task) = task.filter(|_| !selecting) {
        let state = if task.status == "done" {
            wire::RoomCheckState::On
        } else {
            wire::RoomCheckState::Off
        };
        row = row.mark(wire::RoomMark {
            kind: Some(wire::room_mark::Kind::Check(wire::RoomCheck {
                selector_id: task_check(sel, "list", task),
                state: state as i32,
                hue_key: hue.to_owned(),
                square: false,
            })),
        });
    }
    if !selecting {
        row = row.menu(menu).swipe(
            sel,
            &format!("row/{id}/swipe"),
            &shared::trash_move(EN),
            trash_row,
        );
    }
    row.into_block()
}

#[derive(Default)]
struct CalendarRoot {
    anchor_day: Option<String>,
    preferred_day: Option<u32>,
    lens_loaded: bool,
    /// Days List shows beyond its first two weeks, grown a page at a time.
    list_more_days: i64,
    list_quiet_days: i64,
}

impl RoomScreen for CalendarRoot {
    fn key(&self) -> String {
        CALENDAR.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        if !self.lens_loaded {
            self.lens_loaded = true;
            if b.ui.lens().is_none() {
                // Without events Day is the only view that offers to connect or fix access.
                let opening = if first::holds(b, "event") {
                    load_lens(b.door)
                } else {
                    "day".to_owned()
                };
                b.ui.set_lens(&opening);
            }
        }
        let anchor = self.anchor_day.clone().unwrap_or_else(|| today.clone());
        let lens = b.ui.lens().unwrap_or("day").to_owned();
        if let Some(found) = search_results(b, CALENDAR) {
            return found;
        }

        let days = match lens.as_str() {
            "day" => chrome::week_days(&anchor, b.door.first_weekday()),
            "list" => (0..LIST_DAYS + self.list_more_days)
                .map(|offset| shift_day(&anchor, offset))
                .collect(),
            _ => visible_days(&lens, &anchor, b.door.first_weekday()),
        };
        let first_day = days.first().cloned().unwrap_or_else(|| anchor.clone());
        let last_day = days.last().cloned().unwrap_or_else(|| anchor.clone());
        // List retains earlier pages. A page advances by at most 365 days.
        let first_visible = days
            .get(days.len().saturating_sub(366))
            .unwrap_or(&first_day);
        let _ = b.door.call(&wire::Request {
            kind: Some(wire::request::Kind::Follow(wire::FollowRequest {
                verb: wire::FollowVerb::Trigger as i32,
                system: "calendar".to_owned(),
                calendar_window: Some(wire::ShellCalendarWindow {
                    first_day: first_visible.clone(),
                    last_day: last_day.clone(),
                    zone: b
                        .door
                        .time_zone()
                        .map_or_else(|| "UTC".to_owned(), |zone| zone.name().to_owned()),
                }),
                ..Default::default()
            })),
        });
        let person_date_counts: std::collections::BTreeMap<String, i64> = if lens == "year" {
            let year = parse_ymd(&first_day).map_or(0, |(year, _, _)| year);
            match b.run(
                &reads::PERSON_DATE_COUNTS_BY_MD,
                &Args::new().int("year", i64::from(year)),
            ) {
                Ok(answer) => reads::person_date_counts_for_year(answer.rows, year)
                    .into_iter()
                    .map(|row| (row.day, row.count))
                    .collect(),
                Err(error) => return calendar_failed(b, &error.0),
            }
        } else {
            std::collections::BTreeMap::new()
        };
        let visible_start = b.door.day_start(&first_day);
        let visible_end = b.door.day_start(&shift_day(&last_day, 1));
        let Span {
            events: all_events,
            series: recurring_series,
        } = match events_between(b, &first_day, &last_day) {
            Ok(span) => span,
            Err(error) => return calendar_failed(b, &error.0),
        };
        let held = if matches!(lens.as_str(), "month" | "year") {
            std::collections::BTreeSet::new()
        } else {
            let shown = all_events.iter().map(|(event, _)| event.id.as_str());
            match calendar_move::held(b, shown) {
                Ok(held) => held,
                Err(error) => return calendar_failed(b, &error.0),
            }
        };
        let first_days: std::collections::BTreeMap<&str, Option<String>> = recurring_series
            .iter()
            .map(|series| (series.id.as_str(), first_day_key(b.door, series)))
            .collect();
        let later =
            |id: &str, key: &Option<String>| key.is_some() && first_days.get(id) != Some(key);
        if matches!(lens.as_str(), "day" | "three" | "week") {
            b.know_alerts(all_events.iter().map(|(event, _)| event.id.clone()));
        }
        let low = shift_day(&first_day, -1);
        let high = shift_day(&last_day, 2);
        let overdue = if lens == "day" && anchor == today {
            let day = super::reminders::smart_day(b.door, &today);
            match b.run(&task_reads::SMART_COUNTS, &day) {
                Ok(answer) => answer.rows.first().map_or(0, |counts| counts.overdue),
                Err(error) => return calendar_failed(b, &error.0),
            }
        } else {
            0
        };
        let task_window = Args::new().text("low", &low).text("high", &high);
        let mut tasks = match read_all_pages(b, &task_reads::OPEN_WINDOW, task_window.clone()) {
            Ok(rows) => rows,
            Err(error) => return calendar_failed(b, &error.0),
        };
        let rules = match read_all_pages(b, &task_reads::OPEN_RULES, Args::new()) {
            Ok(rows) => rows,
            Err(error) => return calendar_failed(b, &error.0),
        };
        tasks.extend(rules);
        tasks.sort_unstable_by(|a, b| (&a.due, &a.id).cmp(&(&b.due, &b.id)));
        let calendars = match b.all(&reads::CALENDARS, &Args::new()) {
            Ok(calendars) => calendars,
            Err(error) => return calendar_failed(b, &error.0),
        };
        let calendar_hues: std::collections::BTreeMap<&str, String> = calendars
            .iter()
            .map(|calendar| {
                let hue = calendar_hue_key(&calendar.id, calendar.color.as_deref());
                (calendar.id.as_str(), hue)
            })
            .collect();
        let hidden = hidden_calendars(b.door);
        let all_hidden = !calendars.is_empty()
            && calendars
                .iter()
                .all(|calendar| hidden.contains(&calendar.id));

        let completed = match read_all_pages(b, &task_reads::DONE_WINDOW, task_window) {
            Ok(rows) => rows,
            Err(error) => return calendar_failed(b, &error.0),
        };
        let projections = match task_projections(b, &tasks, &visible_start, &visible_end) {
            Ok(projections) => projections,
            Err(error) => return calendar_failed(b, &error.0),
        };
        let mut list_hues = std::collections::BTreeMap::new();
        for task in tasks.iter().chain(&completed) {
            let Some(list) = task.parent_id.as_deref() else {
                continue;
            };
            if task_local_due(task, b.door).is_none() || list_hues.contains_key(list) {
                continue;
            }
            let hue = match b.run(&task_reads::LIST_BY_ID, &Args::new().text("id", list)) {
                Ok(answer) => answer.rows.into_iter().next().and_then(|row| row.color),
                Err(error) => return calendar_failed(b, &error.0),
            };
            list_hues.insert(list.to_owned(), hue.unwrap_or_default());
        }
        let task_hue = |task: &task_reads::TaskSummary| {
            task.parent_id
                .as_deref()
                .and_then(|list| list_hues.get(list))
                .cloned()
                .unwrap_or_default()
        };

        let view_menu =
            |sel: &mut super::selector::Sel, id: &str| chrome::view_menu(sel, EN, id, &lens);

        let mut grid_days: Vec<wire::RoomCalendarDay> = Vec::new();

        for day in &days {
            let mut items: Vec<wire::RoomCalendarItem> = Vec::new();
            for (ev, occurrence_key) in &all_events {
                let Some((start_minute, end_minute, start_label, all_day)) =
                    event_segment(ev, day, b.door)
                else {
                    continue;
                };
                let time_label = if all_day || start_label.is_empty() || end_minute >= 1440 {
                    start_label.clone()
                } else {
                    format!("{start_label} – {}", minutes_label(b.door, end_minute))
                };
                let tentative =
                    ev.status == centraid_vault::lookups::EventStatus::Tentative.as_str();
                let a11y_label = words::calendar_item_a11y(
                    EN,
                    &ev.title,
                    &time_label,
                    all_day,
                    tentative,
                    false,
                    false,
                );
                let place = ev.location.clone().unwrap_or_default();
                let (time_label, detail) = if lens != "three" || all_day {
                    (time_label, place)
                } else if start_label.is_empty() || place.is_empty() {
                    (format!("{start_label}{place}"), String::new())
                } else {
                    let line = fill(
                        &words::time_and_place(EN),
                        &[("time", &start_label), ("place", &place)],
                    );
                    (line, String::new())
                };
                let selector = calendar_move::item_selector(day, &ev.id, occurrence_key.as_deref());
                // Only the part of an event that holds its start says when it starts.
                let movable = !all_day && !start_label.is_empty() && !held.contains(&ev.id);
                let menu = (lens == "three" || lens == "week" || lens == "day" && *day == anchor)
                    .then(|| {
                        event_menu(
                            &mut b.sel,
                            &format!("{selector}/menu"),
                            &EventState {
                                id: &ev.id,
                                day: occurrence_key.as_deref(),
                                later: later(&ev.id, occurrence_key),
                                repeats: ev.rule.is_some(),
                                canceled: false,
                                starred: ev.starred_at.is_some(),
                                movable,
                            },
                        )
                        .trash(match occurrence_key {
                            Some(key) => Handler::Open(format!("{TRASH_DAYS}{}/{key}", ev.id)),
                            None => item_menu::to_trash(&ev.id, false),
                        })
                        .build()
                    });
                let sel_id = b.sel.on(
                    selector,
                    Handler::Open(occurrence_key.as_ref().map_or_else(
                        || format!("calendar/event/{}", ev.id),
                        |key| format!("calendar/event/{}/occurrence/{key}", ev.id),
                    )),
                );
                items.push(wire::RoomCalendarItem {
                    selector_id: sel_id,
                    kind: wire::RoomCalendarItemKind::Event as i32,
                    title: ev.title.clone(),
                    time_label,
                    all_day,
                    start_minute,
                    end_minute,
                    hue_key: ev.calendar_id.as_deref().map_or_else(
                        || centraid_design::identity_hue_key(&ev.id).to_owned(),
                        |calendar_id| {
                            calendar_hues
                                .get(calendar_id)
                                .cloned()
                                .unwrap_or_else(|| calendar_hue_key(calendar_id, None))
                        },
                    ),
                    done: false,
                    overdue: false,
                    tentative,
                    a11y_label,
                    detail,
                    movable: movable && menu.is_some(),
                    length_minutes: calendar_move::length(ev),
                    menu,
                    ..wire::RoomCalendarItem::default()
                });
            }

            let due_tasks = tasks
                .iter()
                .chain(&completed)
                .map(|task| (task, false))
                .chain(projections.iter().map(|task| (task, true)));
            for (task, projected) in due_tasks {
                let due = task_local_due(task, b.door);
                let due_day = due.as_deref().and_then(|d| d.get(..10));
                if due_day != Some(day.as_str()) {
                    continue;
                }
                let all_day = task.due_timing.as_deref() == Some("all-day");
                let (start_minute, time_label) = if all_day {
                    (0, words::all_day_label(EN))
                } else {
                    due.as_deref()
                        .and_then(|due| worded_minutes(b.door, due))
                        .unwrap_or((0, String::new()))
                };
                let done = task.status == "done";
                let overdue = !done && !projected && day.as_str() < today.as_str();
                let a11y_label = words::calendar_item_a11y(
                    EN,
                    &task.title,
                    &time_label,
                    all_day,
                    false,
                    done,
                    overdue,
                );
                let check_selector_id = if projected {
                    String::new()
                } else {
                    task_check(&mut b.sel, &format!("cal/{day}"), task)
                };
                let repeats = task
                    .rule
                    .as_deref()
                    .filter(|_| projected)
                    .map(|rule| super::schedule_words::repeat(EN, rule))
                    .unwrap_or_default();
                let sel_id = b.sel.on(
                    format!("cal/{day}/task/{}", task.id),
                    Handler::Open(format!("reminders/task/{}", task.id)),
                );
                items.push(wire::RoomCalendarItem {
                    selector_id: sel_id,
                    kind: wire::RoomCalendarItemKind::Task as i32,
                    title: task.title.clone(),
                    time_label,
                    all_day,
                    start_minute,
                    end_minute: start_minute.saturating_add(30).min(1440),
                    hue_key: task_hue(task),
                    done,
                    overdue,
                    tentative: false,
                    a11y_label,
                    detail: repeats,
                    check_selector_id,
                    projected,
                    ..wire::RoomCalendarItem::default()
                });
            }

            if lens != "year"
                && let Some(md) = day.get(5..10)
                && let Some((date_year, _, _)) = parse_ymd(day)
            {
                let mut dates = match read_all_pages(
                    b,
                    &reads::PERSON_DATES_ON_MD,
                    Args::new().text("md", md).int("year", i64::from(date_year)),
                ) {
                    Ok(dates) => dates,
                    Err(error) => return calendar_failed(b, &error.0),
                };
                if md == "02-28" && !is_leap_year(date_year) {
                    let feb_29 = match read_all_pages(
                        b,
                        &reads::PERSON_DATES_FEB29,
                        Args::new().int("year", i64::from(date_year)),
                    ) {
                        Ok(dates) => dates,
                        Err(error) => return calendar_failed(b, &error.0),
                    };
                    dates.extend(feb_29);
                }
                items.retain(|item| {
                    !item.all_day
                        || !dates.iter().any(|date| {
                            date.kind == "birthday"
                                && names_birthday(&item.title, &date.person_name)
                        })
                });
                for pd in dates {
                    let label = match pd.kind.as_str() {
                        "birthday" => {
                            fill(&words::person_birthday(EN), &[("name", &pd.person_name)])
                        }
                        "anniversary" => {
                            fill(&words::person_anniversary(EN), &[("name", &pd.person_name)])
                        }
                        _ => fill(
                            &words::person_date_labeled(EN),
                            &[
                                ("name", &pd.person_name),
                                ("label", pd.label.as_deref().unwrap_or(&pd.kind)),
                            ],
                        ),
                    };
                    let label = fill(&words::from_people(EN), &[("date", &label)]);
                    let a11y_label = words::calendar_item_a11y(
                        EN,
                        &label,
                        &words::all_day_label(EN),
                        true,
                        false,
                        false,
                        false,
                    );
                    let sel_id = b.sel.on(
                        format!("cal/{day}/person-date/{}", pd.id),
                        Handler::Open(format!("person/{}", pd.person_id)),
                    );
                    items.push(wire::RoomCalendarItem {
                        selector_id: sel_id,
                        kind: wire::RoomCalendarItemKind::PersonDate as i32,
                        title: label.clone(),
                        time_label: words::all_day_label(EN),
                        all_day: true,
                        start_minute: 0,
                        end_minute: 0,
                        hue_key: "people".to_owned(),
                        done: false,
                        overdue: false,
                        tentative: false,
                        a11y_label,
                        ..wire::RoomCalendarItem::default()
                    });
                }
            }

            let more_count = person_date_counts
                .get(day)
                .copied()
                .and_then(|count| u32::try_from(count).ok())
                .unwrap_or(0);
            let label = civil::long(EN, day, &today);
            let item_labels = items
                .iter()
                .map(|item| item.a11y_label.clone())
                .collect::<Vec<_>>();
            let a11y_label = words::calendar_day_a11y(EN, &label, &item_labels, more_count);
            let month_label = if lens == "year" {
                parse_ymd(day)
                    .filter(|(_, _, day_of_month)| *day_of_month == 1)
                    .map_or_else(String::new, |(_, month, _)| match month {
                        1 => shared::month_01(EN),
                        2 => shared::month_02(EN),
                        3 => shared::month_03(EN),
                        4 => shared::month_04(EN),
                        5 => shared::month_05(EN),
                        6 => shared::month_06(EN),
                        7 => shared::month_07(EN),
                        8 => shared::month_08(EN),
                        9 => shared::month_09(EN),
                        10 => shared::month_10(EN),
                        11 => shared::month_11(EN),
                        12 => shared::month_12(EN),
                        _ => String::new(),
                    })
            } else {
                String::new()
            };
            let mut dot_hue_keys: Vec<String> = Vec::new();
            let (month_shown, more_label) = if lens == "month" {
                month_lines(items.len(), more_count)
            } else if lens == "day" {
                {
                    let hidden = Some(all_day_beyond_two(&items)).filter(|hidden| *hidden > 1);
                    (0, more_label(hidden.unwrap_or(0), &words::day_more(EN)))
                }
            } else {
                (0, String::new())
            };
            if lens == "month" {
                if !items.is_empty() {
                    dot_hue_keys.push(NEUTRAL_DOT.to_owned());
                }
            } else {
                for item in &items {
                    if !item.hue_key.is_empty() && !dot_hue_keys.contains(&item.hue_key) {
                        dot_hue_keys.push(item.hue_key.clone());
                    }
                }
            }
            grid_days.push(wire::RoomCalendarDay {
                day: day.clone(),
                label,
                today: *day == today,
                selected: *day == anchor,
                in_scope: lens != "month" || day.get(..7) == anchor.get(..7),
                more_count,
                items,
                a11y_label,
                month_label,
                number_label: chrome::number_label(day),
                weekday_initial: if lens == "three" {
                    civil::weekday_short(EN, day)
                } else {
                    chrome::weekday_initial(EN, day)
                },
                dot_hue_keys,
                weekend: chrome::is_weekend(day),
                more_label,
                month_shown,
            });
        }

        let prev_selector_id = b.sel.on("cal/prev", Handler::Tag("cal:prev".to_owned()));
        let next_selector_id = b.sel.on("cal/next", Handler::Tag("cal:next".to_owned()));
        let at_today = match lens.as_str() {
            "month" => anchor.get(..7) == today.get(..7),
            "year" => anchor.get(..4) == today.get(..4),
            "week" => {
                let first = b.door.first_weekday();
                chrome::week_start_of(&anchor, first) == chrome::week_start_of(&today, first)
            }
            _ => anchor == today,
        };
        let (prev_label, next_label) = chrome::step_labels(EN, &lens);
        let (mut grid_days, strip) = if lens == "day" {
            let strip = grid_days
                .iter()
                .map(|day| wire::RoomCalendarDay {
                    items: Vec::new(),
                    ..day.clone()
                })
                .collect();
            (
                grid_days
                    .into_iter()
                    .filter(|day| day.day == anchor)
                    .collect(),
                strip,
            )
        } else {
            (grid_days, Vec::new())
        };
        let bars = if matches!(lens.as_str(), "three" | "week") {
            let (bars, left_out) = chrome::bars(
                grid_days
                    .iter()
                    .map(|day| {
                        let here = format!("cal/{}/", day.day);
                        day.items
                            .iter()
                            .filter(|item| item.all_day)
                            .map(|item| {
                                // A reminder that repeats is a new one each day.
                                let event = item.kind == wire::RoomCalendarItemKind::Event as i32;
                                let id = item.selector_id.as_str();
                                chrome::AllDay {
                                    what: id
                                        .strip_prefix(&here)
                                        .filter(|_| event)
                                        .unwrap_or(id)
                                        .to_owned(),
                                    item: item.clone(),
                                }
                            })
                            .collect()
                    })
                    .collect(),
            );
            for (day, left_out) in grid_days.iter_mut().zip(left_out) {
                day.more_label = more_label(left_out, &words::month_more(EN));
            }
            bars
        } else {
            Vec::new()
        };
        let create_selector_id = blocks::canvas(&mut b.sel, "cal/grid", "cal:canvas");

        let list_view = lens == "list";
        let grid = wire::RoomCalendarGrid {
            view: view_enum(&lens) as i32,
            anchor_day: anchor.clone(),
            days: if list_view { Vec::new() } else { grid_days },
            now_minute: now_minute_of(&b.door.now_local()),
            bars,
            prev_selector_id,
            next_selector_id,
            create_selector_id,
            weekday_header: chrome::weekday_header(EN, b.door.first_weekday()),
            first_weekday: b.door.first_weekday(),
            strip,
            prev_label,
            next_label,
            all_day_label: words::grid_all_day(EN),
            overdue_label: if overdue > 0 {
                words::overdue_line(EN, overdue.unsigned_abs())
            } else {
                String::new()
            },
            overdue_selector_id: if overdue > 0 {
                b.sel.on(
                    "overdue/open",
                    Handler::Open(super::reminders::CALENDAR_TODAY.to_owned()),
                )
            } else {
                String::new()
            },
        };

        let mut list_rows = Vec::new();
        let mut list_ids = Vec::new();
        if list_view {
            for (event, occurrence_key) in &all_events {
                let id = event.id.clone();
                let date = local_wall(b.door, &event.starts, &event.timing)
                    .unwrap_or_else(|| event.starts.clone());
                let date = date.get(..10).unwrap_or(&date).to_owned();
                if date.as_str() < first_day.as_str() || date.as_str() > last_day.as_str() {
                    continue;
                }
                let (order, time) = if event.timing == "all-day" {
                    (0, words::all_day_label(EN))
                } else {
                    local_wall(b.door, &event.starts, &event.timing)
                        .as_deref()
                        .and_then(|wall| worded_minutes(b.door, wall))
                        .map_or((1, String::new()), |(minute, label)| (minute + 1, label))
                };
                let selector_id = occurrence_key
                    .as_ref()
                    .map_or_else(|| id.clone(), |key| format!("{id}/{key}"));
                let place = event
                    .location
                    .as_deref()
                    .filter(|place| !place.is_empty())
                    .map(str::to_owned)
                    .or_else(|| {
                        let id = event.calendar_id.as_deref()?;
                        let calendar = calendars.iter().find(|calendar| calendar.id == id)?;
                        Some(calendar.title.clone())
                    });
                let meta = match place {
                    Some(place) => format!("{time} · {place}"),
                    None => time,
                };
                list_rows.push((
                    (date.clone(), order),
                    selector_id.clone(),
                    Listed::Event {
                        event: event.clone(),
                        later: later(&id, occurrence_key),
                        day: occurrence_key.clone(),
                        movable: event.timing != "all-day" && !held.contains(&id),
                    },
                    event.title.clone(),
                    meta,
                    occurrence_key.as_ref().map_or_else(
                        || format!("calendar/event/{id}"),
                        |key| format!("calendar/event/{id}/occurrence/{key}"),
                    ),
                    event.calendar_id.as_deref().map_or_else(
                        || centraid_design::identity_hue_key(&id).to_owned(),
                        |calendar_id| {
                            calendar_hues
                                .get(calendar_id)
                                .cloned()
                                .unwrap_or_else(|| calendar_hue_key(calendar_id, None))
                        },
                    ),
                ));
                list_ids.push(selector_id);
            }
            for task in &tasks {
                let Some(local_due) = task_local_due(task, b.door) else {
                    continue;
                };
                let Some(date) = local_due.get(..10) else {
                    continue;
                };
                if date < first_day.as_str() || date > last_day.as_str() {
                    continue;
                }
                let id = task.id.clone();
                let (order, label) = task
                    .due_timing
                    .as_deref()
                    .filter(|_| task.due_timing.as_deref() != Some("all-day"))
                    .and_then(|_| worded_minutes(b.door, &local_due))
                    .map_or_else(
                        || (0, words::all_day_label(EN)),
                        |(minute, time)| (minute + 1, time),
                    );
                list_rows.push((
                    (date.to_owned(), order),
                    id.clone(),
                    Listed::Task(task.clone()),
                    task.title.clone(),
                    label,
                    format!("reminders/task/{id}"),
                    task_hue(task),
                ));
                list_ids.push(id);
            }
        }
        b.ui.list(list_ids);
        b.know_alerts(list_rows.iter().map(|(_, _, what, ..)| match what {
            Listed::Event { event, .. } => event.id.clone(),
            Listed::Task(task) => task.id.clone(),
        }));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let selection = if list_view {
            let mut trash = blocks::menu_item(
                &mut b.sel,
                "selection/trash",
                &shared::trash_move(EN),
                if picked.iter().any(|pick| pick.contains('/')) {
                    Handler::Open(format!("{TRASH_DAYS}{}", picked.join(",")))
                } else {
                    super::selecting::act(
                        &picked,
                        Act::new("entity.trash", json!({ "ids": &picked })),
                    )
                },
            );
            trash.destructive = true;
            vec![trash]
        } else {
            Vec::new()
        };
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        list_rows.sort_by(|a, b| (&a.0, &a.3).cmp(&(&b.0, &b.3)));
        let mut day_sections: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
        for ((date, _), id, what, title, meta, open, hue) in list_rows {
            if day_sections.last().is_none_or(|(day, _)| *day != date) {
                day_sections.push((date.clone(), Vec::new()));
            }
            let Some((_, calendar_rows)) = day_sections.last_mut() else {
                continue;
            };
            calendar_rows.push(selection_row(
                &mut b.sel,
                SelectionRow {
                    id: &id,
                    title: &title,
                    meta: &meta,
                    open,
                    selected: b.ui.is_picked(&id),
                    selecting,
                    hue: &hue,
                    what: &what,
                },
            ));
        }

        self.list_quiet_days = day_sections
            .last()
            .and_then(|(day, _)| days.iter().position(|shown| shown == day))
            .map_or(days.len(), |at| days.len() - 1 - at)
            .try_into()
            .unwrap_or(LIST_QUIET_DAYS);
        let list_goes_on = self.list_quiet_days < LIST_QUIET_DAYS;

        let mut content = Vec::new();
        if all_hidden {
            let show = blocks::action(
                &mut b.sel,
                "calendars/show-all",
                &shared::show_all(EN),
                "",
                Handler::Tag(SHOW_ALL_TAG.to_owned()),
            );
            content.push(blocks::line(&words::calendars_all_hidden(EN), Some(show)));
        }
        let show_first = lens == "day" && self.anchor_day.is_none() && !first::holds(b, "event");
        if show_first {
            let status = super::follow::status(b.door, "calendar");
            if status
                .as_ref()
                .is_some_and(|s| s.enrolled && !super::follow::uncertain(s))
            {
                content.push(first::connected_empty(
                    b,
                    "calendar",
                    blocks::glyph("Calendar", ""),
                    &words::connected_empty(EN),
                ));
            } else {
                content.push(first::first_open_local(
                    b,
                    first::FirstOpen {
                        app: "calendar",
                        icon: "Calendar",
                        hue: "",
                        sentence: home_words::first_open_calendar(EN),
                        action: (
                            first::import("calendar"),
                            home_words::first_open_import_calendar(EN),
                            "Download",
                        ),
                        also: Some((
                            Handler::Open(format!("{QUICK_ADD}/{anchor}")),
                            words::add_event(EN),
                        )),
                    },
                ));
            }
        }

        content.extend(first::access_off(b, "calendar"));
        if !list_view {
            if matches!(lens.as_str(), "day" | "three" | "week") {
                b.clock(timeline_clock);
            }
            content.push(blocks::calendar_grid(grid));
        } else if day_sections.is_empty() {
            let mut section = blocks::section(&mut b.sel, "section/list", "")
                .block(blocks::prose(&words::list_empty(EN)));
            if list_goes_on {
                section = section.next_page(&mut b.sel, "section/list/more");
            }
            content.push(section.into_block());
        }
        let last = day_sections.len();
        for (index, (date, rows)) in day_sections.into_iter().enumerate() {
            let id = format!("section/day/{date}");
            let mut section =
                blocks::section(&mut b.sel, &id, &civil::heading(EN, &date, &b.door.today()))
                    .style(wire::RoomSectionStyle::Day)
                    .blocks(rows);
            if index + 1 == last && list_goes_on {
                section = section.next_page(&mut b.sel, &format!("{id}/more"));
            }
            content.push(section.into_block());
        }

        let mut frame = room(wire::RoomKind::AppPlace, CALENDAR).title(&words::app_title(EN));
        frame = if lens == "year" {
            frame.subtitle(anchor.get(..4).unwrap_or_default())
        } else {
            let lead = chrome::period_line(&mut b.sel, EN, &lens, &anchor);
            frame.lead(lead)
        };
        if !at_today {
            frame = frame.key(
                &mut b.sel,
                "key/today",
                wire::RoomKeyRole::Word,
                "",
                &shared::today(EN),
                Handler::Tag("cal:today".to_owned()),
            );
        }
        let layout = view_menu(&mut b.sel, "key/view/menu");
        frame = frame
            .menu_key_icon(
                &mut b.sel,
                "key/view",
                "Rows",
                &words::view_label(EN),
                layout,
            )
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_event(EN),
                Handler::Open(format!("{QUICK_ADD}/{anchor}")),
            );
        let mut frame = frame.band(calendar_band(b, CALENDAR)).search(
            &mut b.sel,
            b.ui,
            &words::search_placeholder(EN),
        );
        if list_view {
            frame = frame.selection(&mut b.sel, b.ui, &selected_count, selection);
        }
        frame.ready(content).build()
    }

    fn kept(&self) -> Option<String> {
        self.anchor_day.clone()
    }

    fn take_up(&mut self, kept: &str) {
        self.anchor_day = Some(kept.to_owned());
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(out) = handle_band_tag(e, tag) {
            return out;
        }
        if tag == SHOW_ALL_TAG {
            save_hidden(e.door, &std::collections::BTreeSet::new());
            return Outcome::default();
        }
        let lens = e.ui.lens().unwrap_or("day").to_owned();
        if tag.starts_with("next:section/") {
            self.list_more_days += self.list_quiet_days.max(LIST_DAYS);
            return Outcome::default();
        }
        if matches!(tag, "cal:prev" | "cal:next" | "cal:today") {
            self.list_more_days = 0;
        }
        match tag {
            "cal:prev" => {
                let cur = self.anchor_day.clone().unwrap_or_else(|| e.door.today());
                let preferred = self
                    .preferred_day
                    .or_else(|| parse_ymd(&cur).map(|(_, _, day)| day))
                    .unwrap_or(1);
                self.preferred_day = Some(preferred);
                self.anchor_day = Some(match lens.as_str() {
                    "month" => shift_month(&cur, -1, preferred),
                    "year" => shift_month(&cur, -12, preferred),
                    "three" => shift_day(&cur, -chrome::THREE),
                    "week" => shift_day(&cur, -7),
                    _ => shift_day(&cur, -1),
                });
                Outcome::default()
            }
            "cal:next" => {
                let cur = self.anchor_day.clone().unwrap_or_else(|| e.door.today());
                let preferred = self
                    .preferred_day
                    .or_else(|| parse_ymd(&cur).map(|(_, _, day)| day))
                    .unwrap_or(1);
                self.preferred_day = Some(preferred);
                self.anchor_day = Some(match lens.as_str() {
                    "month" => shift_month(&cur, 1, preferred),
                    "year" => shift_month(&cur, 12, preferred),
                    "three" => shift_day(&cur, chrome::THREE),
                    "week" => shift_day(&cur, 7),
                    _ => shift_day(&cur, 1),
                });
                Outcome::default()
            }
            "cal:today" => {
                self.preferred_day = None;
                self.anchor_day = None;
                Outcome::default()
            }
            "cal:canvas" => match input {
                Input::Canvas(wire::room_canvas_event::Kind::CalendarDay(pick)) => {
                    if let Some((year, month, day)) = parse_ymd(&pick.day) {
                        if lens == "year" {
                            let chosen = self.anchor_day.clone().unwrap_or_else(|| e.door.today());
                            let preferred = self
                                .preferred_day
                                .or_else(|| parse_ymd(&chosen).map(|(_, _, day)| day))
                                .unwrap_or(1);
                            self.preferred_day = Some(preferred);
                            self.anchor_day = Some(fmt_ymd(
                                year,
                                month,
                                preferred.min(days_in_month(year, month)),
                            ));
                            e.ui.set_lens("month");
                            save_lens(e.door, "month");
                        } else {
                            self.anchor_day = Some(fmt_ymd(year, month, day));
                            self.preferred_day = Some(day);
                            if lens == "month" {
                                e.ui.set_lens("day");
                                save_lens(e.door, "day");
                            }
                        }
                    }
                    Outcome::default()
                }
                Input::Canvas(wire::room_canvas_event::Kind::CalendarCreate(create)) => {
                    let day = if create.day.is_empty() {
                        e.door.today()
                    } else {
                        create.day.clone()
                    };
                    if lens == "month" {
                        return Outcome::push(&format!("calendar/new/{day}"));
                    }
                    let slot = if create.all_day {
                        "all-day".to_owned()
                    } else {
                        create.minute.min(1439).to_string()
                    };
                    Outcome::push(&format!("calendar/new/{day}/{slot}"))
                }
                Input::Canvas(wire::room_canvas_event::Kind::CalendarMove(moved)) => {
                    calendar_move::dropped(e, moved)
                }
                _ => Outcome::default(),
            },
            other => {
                if let Some(v) = other.strip_prefix("view:") {
                    if v != "list" {
                        e.ui.select_mode(false);
                    }
                    e.ui.set_lens(v);
                    save_lens(e.door, v);
                }
                Outcome::default()
            }
        }
    }
}

/// Whether `title` says only that it is `name`'s birthday, as a phone's birthday calendar does:
/// "Ana Ruiz’s 40th Birthday".
fn names_birthday(title: &str, name: &str) -> bool {
    let title = title.to_lowercase().replace('\'', "’");
    let name = name.trim().to_lowercase().replace('\'', "’");
    let Some(rest) = title
        .trim()
        .strip_prefix(&name)
        .and_then(|rest| rest.strip_prefix("’s ").or_else(|| rest.strip_prefix("’ ")))
        .and_then(|rest| rest.strip_suffix("birthday"))
    else {
        return false;
    };
    let nth = rest.trim();
    !name.is_empty()
        && (nth.is_empty()
            || nth
                .strip_suffix(|last: char| last.is_ascii_alphabetic())
                .and_then(|nth| nth.strip_suffix(|last: char| last.is_ascii_alphabetic()))
                .is_some_and(|age| !age.is_empty() && age.bytes().all(|b| b.is_ascii_digit())))
}

fn search_results(b: &mut Build<'_>, key: &str) -> Option<wire::Room> {
    search_view::page(
        b,
        key,
        search_view::Results {
            title: &words::app_title(EN),
            placeholder: &words::search_placeholder(EN),
            kinds: &["event", "calendar"],
            hue: "",
        },
        calendar_band,
        |b| Ok(search_view::rows(b, false)),
    )
}

struct CalendarsPage {
    loaded: usize,
}

impl RoomScreen for CalendarsPage {
    fn key(&self) -> String {
        CALENDARS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_results(b, CALENDARS) {
            return found;
        }
        let hidden = hidden_calendars(b.door);
        let read = b
            .pages(&reads::CALENDARS, &Args::new(), self.loaded, LastPage::Keep)
            .and_then(|calendars| {
                let hidden_count = if hidden.is_empty() {
                    0
                } else {
                    b.all(&reads::CALENDARS, &Args::new())?
                        .iter()
                        .filter(|cal| hidden.contains(&cal.id))
                        .count()
                };
                Ok((calendars, b.live_of_kind("calendar")?, hidden_count))
            });
        let (calendars, count, hidden_count) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, CALENDARS)
                    .title(&words::tab_calendars(EN))
                    .band(calendar_band(b, CALENDARS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut subtitle = words::calendars_count(EN, count);
        if hidden_count > 0 {
            subtitle = format!(
                "{subtitle} · {}",
                fill(
                    &words::calendars_hidden(EN),
                    &[("n", &hidden_count.to_string())]
                )
            );
        }
        if calendars.rows.is_empty() {
            subtitle = String::new();
        }
        let content = if calendars.rows.is_empty() {
            vec![blocks::empty(
                glyph("Calendar", ""),
                &words::empty_calendars_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "empty/add-calendar",
                    &words::add_calendar(EN),
                    "Plus",
                    Handler::Open(NEW_CALENDAR.to_owned()),
                )),
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = calendars
                .rows
                .iter()
                .map(|cal| {
                    let founding = cal.id == DEFAULT_CALENDAR_ID;
                    let edit = Handler::Open(format!("calendar/calendar/{}/edit", cal.id));
                    let menu = if founding {
                        let menu = format!("cal/{}/menu", cal.id);
                        let item = blocks::iconed_item(
                            blocks::menu_item(
                                &mut b.sel,
                                &format!("{menu}/edit"),
                                &words::action_edit(EN),
                                edit.clone(),
                            ),
                            "Pencil",
                        );
                        let mut stays = blocks::menu_item(
                            &mut b.sel,
                            &format!("{menu}/stays"),
                            &words::calendar_stays(EN),
                            edit.clone(),
                        );
                        stays.enabled = false;
                        blocks::menu(
                            &menu,
                            vec![blocks::menu_section("", vec![item, stays])],
                            &mut b.sel,
                        )
                    } else {
                        ItemMenu::new(&mut b.sel, &format!("cal/{}/menu", cal.id), &cal.id)
                            .own("edit", &words::action_edit(EN), "Pencil", edit.clone())
                            .trash(super::trash::move_question("calendar", &cal.id))
                            .build()
                    };
                    let shown = !hidden.contains(&cal.id);
                    let toggle = Handler::Tag(format!("{VISIBILITY_TAG}{}", cal.id));
                    let mut row = blocks::row(
                        &mut b.sel,
                        &format!("cal/{}", cal.id),
                        &cal.title,
                        toggle.clone(),
                    )
                    .mark(blocks::hued_check_mark(
                        &mut b.sel,
                        &format!("cal/{}/shown", cal.id),
                        if shown {
                            wire::RoomCheckState::On
                        } else {
                            wire::RoomCheckState::Off
                        },
                        &calendar_hue_key(&cal.id, cal.color.as_deref()),
                        toggle,
                    ))
                    .info_key(
                        &mut b.sel,
                        &format!("cal/{}/info", cal.id),
                        &fill(&words::calendar_info(EN), &[("name", &cal.title)]),
                        edit.clone(),
                    )
                    .menu(menu);
                    let swipe = format!("cal/{}/swipe", cal.id);
                    row = if founding {
                        row.swipe_before(
                            &mut b.sel,
                            &swipe,
                            &words::action_edit(EN),
                            "Pencil",
                            edit,
                        )
                    } else {
                        row.swipe(
                            &mut b.sel,
                            &swipe,
                            &shared::trash_move(EN),
                            super::trash::move_question("calendar", &cal.id),
                        )
                    };
                    row.into_block()
                })
                .collect();
            let (all_label, all_tag) = if hidden_count > 0 {
                (shared::show_all(EN), SHOW_ALL_TAG)
            } else {
                (words::calendars_hide_all(EN), HIDE_ALL_TAG)
            };
            let all = blocks::action(
                &mut b.sel,
                "section/calendars/all",
                &all_label,
                "",
                Handler::Tag(all_tag.to_owned()),
            );
            let mut sec = blocks::section(
                &mut b.sel,
                "section/calendars",
                &words::calendars_on_phone(EN),
            )
            .trailing(all)
            .blocks(rows);
            if calendars.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/calendars/more");
            }
            vec![
                sec.into_block(),
                blocks::prose(&words::calendars_hidden_note(EN)),
            ]
        };

        room(wire::RoomKind::AppPlace, CALENDARS)
            .title(&words::tab_calendars(EN))
            .subtitle(&subtitle)
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_calendar(EN),
                Handler::Open(NEW_CALENDAR.to_owned()),
            )
            .band(calendar_band(b, CALENDARS))
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(id) = tag.strip_prefix(VISIBILITY_TAG) {
            let mut hidden = hidden_calendars(e.door);
            if !hidden.remove(id) {
                hidden.insert(id.to_owned());
            }
            save_hidden(e.door, &hidden);
            return Outcome::default();
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        match tag {
            SHOW_ALL_TAG => {
                save_hidden(e.door, &std::collections::BTreeSet::new());
                return Outcome::default();
            }
            HIDE_ALL_TAG => {
                let calendars = e.door.reader().and_then(|reader| {
                    reader
                        .all(&reads::CALENDARS, &Args::new())
                        .map_err(super::door::Refused::unread)
                });
                return match calendars {
                    Ok(calendars) => {
                        save_hidden(e.door, &calendars.into_iter().map(|cal| cal.id).collect());
                        Outcome::default()
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                };
            }
            _ => {}
        }
        handle_band_tag(e, tag).unwrap_or_default()
    }
}

const VISIBILITY_TAG: &str = "cal:shown:";
const SHOW_ALL_TAG: &str = "cal:show-all";
const HIDE_ALL_TAG: &str = "cal:hide-all";

#[derive(Default)]
struct NewCalendarForm {
    color: String,
    mark: String,
    error: Option<String>,
    loaded_draft: bool,
    drafted: bool,
    editing: Option<String>,
    /// The phone's calendar this one reads, which only stopping that follow can remove.
    followed: bool,
    saved: Option<(String, String, String)>,
}

fn calendar_draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.calendar"))
}

impl NewCalendarForm {
    fn editing(id: &str) -> Self {
        Self {
            editing: Some(id.to_owned()),
            ..Self::default()
        }
    }

    fn save_draft(&mut self, e: &Event<'_>) {
        if self.editing.is_some() {
            return;
        }
        let Some(key) = calendar_draft_key(e.door) else {
            return;
        };
        let payload = json!({
            "v": 1,
            "kind": "calendar",
            "fields": {
                "route": NEW_CALENDAR,
                "title": e.ui.fields.value("title").unwrap_or(""),
                "color": self.color,
                "glyph": self.mark,
            },
            "saved_at": e.door.now_ms(),
        });
        self.drafted = e.door.device_put(&key, &payload.to_string()).is_ok();
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.editing.is_some() {
            return;
        }
        if let Some(key) = calendar_draft_key(door) {
            let _ = door.device_delete(&key);
        }
    }

    fn title(&self) -> String {
        if self.editing.is_some() {
            words::edit_calendar(EN)
        } else {
            words::add_calendar(EN)
        }
    }
}

impl RoomScreen for NewCalendarForm {
    fn key(&self) -> String {
        match &self.editing {
            Some(id) => format!("calendar/calendar/{id}/edit"),
            None => NEW_CALENDAR.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(id) = self.editing.clone()
            && self.saved.is_none()
        {
            let calendar = match b.run(&reads::CALENDAR_BY_ID, &Args::new().text("id", &id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(err) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&self.title())
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let followed = match b.run(
                &entity_reads::FOLLOWED_STORES,
                &Args::new().text("system", "calendar"),
            ) {
                Ok(answer) => answer.rows.iter().any(|store| {
                    store.retired_at.is_none() && store.fills.as_deref() == Some(id.as_str())
                }),
                Err(err) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&self.title())
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(calendar) = calendar else {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&self.title())
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            b.ui.fields.get_or("title", &calendar.title);
            self.color = calendar_hue_key(&calendar.id, calendar.color.as_deref());
            self.mark = calendar.icon.unwrap_or_default();
            self.followed = followed;
            self.saved = Some((calendar.title, self.color.clone(), self.mark.clone()));
            self.loaded_draft = true;
        }
        if !self.loaded_draft {
            self.loaded_draft = true;
            if let Some(key) = calendar_draft_key(b.door)
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
                && value.get("v").and_then(Value::as_i64) == Some(1)
                && value.get("kind").and_then(Value::as_str) == Some("calendar")
                && let Some(fields) = value.get("fields")
            {
                if let Some(title) = fields.get("title").and_then(Value::as_str) {
                    b.ui.fields.get_or("title", title);
                    self.drafted = true;
                }
                if let Some(color) = fields.get("color").and_then(Value::as_str) {
                    color.clone_into(&mut self.color);
                }
                if let Some(glyph) = fields.get("glyph").and_then(Value::as_str) {
                    glyph.clone_into(&mut self.mark);
                }
            }
        }
        if ListColor::parse(&self.color).is_none() {
            "blue".clone_into(&mut self.color);
        }
        let mut title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_calendar_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .preview(blocks::glyph(&self.mark, &self.color))
        .required();
        if let Some(err) = &self.error {
            title = title.error(err);
        }
        let color = form::choice(
            &mut b.sel,
            "color",
            &words::field_color(EN),
            wire::RoomChoiceStyle::Swatches,
            color_options(&self.color),
        );
        let mut icons = vec![blocks::option(
            "",
            &words::icon_none(EN),
            self.mark.is_empty(),
        )];
        icons.extend(
            STYLE_ICONS
                .iter()
                .map(|(key, label)| blocks::option(key, &label(EN), self.mark == *key)),
        );
        let icon = form::choice(
            &mut b.sel,
            "glyph",
            &words::field_icon(EN),
            wire::RoomChoiceStyle::Glyphs,
            icons,
        );
        let typed = b.ui.fields.value("title").unwrap_or("").trim().to_owned();
        let dirty = match &self.saved {
            Some((title, color, mark)) => {
                typed != *title || self.color != *color || self.mark != *mark
            }
            None => !typed.is_empty(),
        };
        let save_label = shared::kit_save(EN);
        let save_spec = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("form:cancel".to_owned()),
                save_enabled: !typed.is_empty(),
                dirty,
                drafted: self.drafted,
            },
        );
        let mut content = vec![form::ready_to_type(
            form::form(
                vec![title.build(), color.build(), icon.build()],
                Vec::new(),
                Save::Explicit(save_spec),
            ),
            self.editing.is_none(),
        )];
        if let Some(id) = &self.editing {
            if self.followed {
                content.push(blocks::prose(&words::calendar_phone_note(EN)));
            } else if id == DEFAULT_CALENDAR_ID {
                content.push(blocks::prose(&words::calendar_stays(EN)));
            } else {
                // The editor's header holds only Cancel and Save, so the trash verb is a red word at the foot.
                let mut trash = blocks::action(
                    &mut b.sel,
                    "calendar/trash",
                    &shared::trash_move(EN),
                    "",
                    super::trash::move_question("calendar", id),
                );
                trash.link = true;
                trash.destructive = true;
                content.push(blocks::action_stack(vec![trash]));
            }
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&self.title())
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "color" | "glyph" => {
                if let Input::Option(choice) = input {
                    if tag == "color" {
                        choice.clone_into(&mut self.color);
                    } else {
                        choice.clone_into(&mut self.mark);
                    }
                }
                self.save_draft(e);
                Outcome::default()
            }
            "title" if matches!(input, Input::Text(_)) => {
                self.save_draft(e);
                Outcome::default()
            }
            "form:cancel" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "form:save" => {
                let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
                if title.is_empty() {
                    self.error = Some(words::error_title_required(EN));
                    return Outcome::default();
                }
                self.error = None;
                let icon = (!self.mark.is_empty()).then(|| self.mark.clone());
                if let (Some(id), Some(saved)) = (&self.editing, &self.saved) {
                    return save_calendar(e, id, (&title, &self.color, &self.mark), saved);
                }
                let mut map = Map::new();
                map.insert("kind".to_owned(), json!("calendar"));
                map.insert("title".to_owned(), json!(title));
                map.insert("color".to_owned(), json!(self.color));
                map.insert("icon".to_owned(), json!(icon));
                let act = Act::new("container.create", Value::Object(map));
                match e.door.act(&act) {
                    Ok(done) => {
                        self.clear_draft(e.door);
                        self.drafted = false;
                        Outcome {
                            nav: super::screen::Nav::Pop,
                            status: Some(super::screen::Status {
                                sentence: done.sentence,
                                undo: done.undo,
                                refused: false,
                                seq: 0,
                            }),
                            ..Outcome::default()
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

fn save_calendar(
    e: &mut Event<'_>,
    id: &str,
    (title, color, mark): (&str, &str, &str),
    (was_title, was_color, was_mark): &(String, String, String),
) -> Outcome {
    let mut acts = Vec::new();
    if title != was_title {
        acts.push(Act::new(
            "entity.retitle",
            json!({ "id": id, "title": title }),
        ));
    }
    if color != was_color || mark != was_mark {
        let mut map = Map::new();
        map.insert("id".to_owned(), json!(id));
        map.insert("color".to_owned(), json!(color));
        map.insert("icon".to_owned(), json!((!mark.is_empty()).then_some(mark)));
        acts.push(Act::new("container.style", Value::Object(map)));
    }
    let mut last = None;
    for act in &acts {
        match e.door.act(act) {
            Ok(done) => last = Some(done),
            Err(refused) => return Outcome::refuse(&refused.0),
        }
    }
    match last {
        Some(done) => Outcome {
            nav: super::screen::Nav::Pop,
            status: Some(super::screen::Status {
                sentence: done.sentence,
                undo: done.undo,
                refused: false,
                seq: 0,
            }),
            ..Outcome::default()
        },
        None => Outcome::pop(),
    }
}

/// `calendar/trash-days/{pick},{pick}`: a pick is an event, or `{series}/{day}` for a day of one.
const TRASH_DAYS: &str = "calendar/trash-days/";

struct TrashDays {
    picks: Vec<String>,
    /// The series' rule when it ends before the picked day; none when that is its first.
    rule_before: Option<String>,
    said_day: String,
}

impl TrashDays {
    /// The one day the sheet asks about: its series and its key.
    fn day(&self) -> Option<(&str, &str)> {
        match self.picks.as_slice() {
            [pick] => pick.split_once('/'),
            _ => None,
        }
    }
}

impl RoomScreen for TrashDays {
    fn key(&self) -> String {
        format!("{TRASH_DAYS}{}", self.picks.join(","))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut keys = Vec::new();
        let head = if let Some((id, day)) = self.day() {
            let found = b
                .run(&reads::BY_ID, &Args::new().text("id", id))
                .map(|answer| answer.rows.into_iter().next());
            let event = match found {
                Ok(Some(event)) => event,
                other => {
                    let sentence = other
                        .err()
                        .map_or_else(|| words::error_not_found(EN), |error| error.0);
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::trash_days_title(EN))
                        .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                        .build();
                }
            };
            let zone = event
                .zone
                .clone()
                .or_else(|| b.door.time_zone().map(|zone| zone.name().to_owned()));
            let rule_before = event.rule.as_deref().and_then(|rule| {
                centraid_vault::commands::event::rule_before(
                    &event.starts,
                    &event.timing,
                    zone.as_deref(),
                    rule,
                    day,
                )
            });
            keys.push(blocks::action(
                &mut b.sel,
                "days/only",
                &words::trash_days_only(EN),
                "",
                Handler::Tag("only".to_owned()),
            ));
            if rule_before.is_some() {
                keys.push(blocks::action(
                    &mut b.sel,
                    "days/later",
                    &words::trash_days_following(EN),
                    "",
                    Handler::Tag("following".to_owned()),
                ));
            }
            let wall = local_wall(b.door, day, &event.timing).unwrap_or_else(|| day.to_owned());
            let date = wall.get(..10).unwrap_or(&wall);
            self.said_day = civil::short(EN, date, &b.door.today());
            let line = format!("{}, {}", event.title, self.said_day);
            self.rule_before = rule_before;
            blocks::hero(&words::trash_days_title(EN)).line(&line)
        } else {
            blocks::hero(&words::trash_days_many_title(EN)).line(&words::trash_days_many_body(EN))
        };
        keys.push(blocks::destructive(
            &mut b.sel,
            "days/every",
            &words::trash_days_every(EN),
            "Trash",
            Handler::Tag("every".to_owned()),
        ));
        let mut cancel = blocks::action(
            &mut b.sel,
            "days/cancel",
            &shared::kit_cancel(EN),
            "",
            Handler::Back,
        );
        cancel.link = true;
        keys.push(cancel);
        room(wire::RoomKind::Sheet, &self.key())
            .ready(vec![head.leading().block(), blocks::action_stack(keys)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let (act, sentence) = match (tag, self.day()) {
            ("only", Some((id, day))) => (
                Act::new(
                    "event.edit_occurrence",
                    json!({ "id": id, "original_start": day, "action": "skip" }),
                ),
                Some(fill(
                    &words::status_day_removed(EN),
                    &[("day", &self.said_day)],
                )),
            ),
            ("following", Some((id, _))) => (
                Act::new("event.edit", json!({ "id": id, "rule": self.rule_before })),
                Some(fill(
                    &words::status_days_removed(EN),
                    &[("day", &self.said_day)],
                )),
            ),
            ("every", _) => {
                let ids: std::collections::BTreeSet<&str> = self
                    .picks
                    .iter()
                    .map(|pick| pick.split_once('/').map_or(pick.as_str(), |(id, _)| id))
                    .collect();
                (Act::new("entity.trash", json!({ "ids": ids })), None)
            }
            _ => return Outcome::default(),
        };
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: self.day().map_or(super::screen::Nav::Pop, |(id, _)| {
                    super::screen::Nav::Leave(id.to_owned())
                }),
                ..Outcome::done(&sentence.unwrap_or(done.sentence), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct EventCancelConfirm {
    id: String,
    expected_rev: Option<i64>,
    event_title: String,
    recurring: bool,
    loaded: bool,
}

impl RoomScreen for EventCancelConfirm {
    fn key(&self) -> String {
        format!("calendar/event/{}/cancel-confirm", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            let revision = match b.run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            ) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::cancel_event_title(EN))
                        .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(revision) = revision else {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::cancel_event_title(EN))
                    .failed(
                        &mut b.sel,
                        &words::error_not_found(EN),
                        &shared::kit_retry(EN),
                    )
                    .build();
            };
            let event = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::cancel_event_title(EN))
                        .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(event) = event else {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::cancel_event_title(EN))
                    .failed(
                        &mut b.sel,
                        &words::error_not_found(EN),
                        &shared::kit_retry(EN),
                    )
                    .build();
            };
            self.expected_rev = Some(revision.seq);
            self.event_title = event.title;
            self.recurring = event.rule.as_deref().is_some_and(|rule| !rule.is_empty());
            self.loaded = true;
        }
        let recurring = self.recurring;
        let body = if recurring {
            fill(
                &words::cancel_series_body(EN),
                &[("title", &self.event_title)],
            )
        } else {
            fill(
                &words::cancel_event_body(EN),
                &[("title", &self.event_title)],
            )
        };
        let confirm_label = if recurring {
            words::action_cancel_series(EN)
        } else {
            words::action_cancel_event(EN)
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::cancel_event_title(EN),
                body: &body,
                warning: "",
                confirm_label: &confirm_label,
                confirm: Handler::Tag("event:cancel:confirm".to_owned()),
                cancel_label: &words::keep_event(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::cancel_event_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "event:cancel:confirm" {
            return Outcome::default();
        }
        let Some(expected_rev) = self.expected_rev else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        match e.door.act(&Act::new(
            "event.cancel",
            json!({ "id": self.id, "expected_rev": expected_rev }),
        )) {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                status: Some(super::screen::Status {
                    sentence: done.sentence,
                    undo: done.undo,
                    refused: false,
                    seq: 0,
                }),
                ..Outcome::default()
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct EventDetailRoom {
    id: String,
    occurrence: Option<String>,
    directions: Option<String>,
    /// What "Reply in Calendar" opens for an invite from the phone's calendar, or "Reply in Mail"
    /// opens (the organizer's `mailto:`) for any other invite.
    reply_to: Option<String>,
    /// What the status line says when the phone cannot open it.
    reply_failed: String,
    attachment_urls: BTreeMap<String, String>,
}

impl RoomScreen for EventDetailRoom {
    fn key(&self) -> String {
        match self.occurrence.as_deref() {
            Some(original_start) => {
                format!("calendar/event/{}/occurrence/{original_start}", self.id)
            }
            None => format!("calendar/event/{}", self.id),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        // A change between these reads must leave the page with the earlier revision.
        let rev_head = match b.run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &self.id),
        ) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let mut event = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(ev) => ev,
                None => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&words::app_title(EN))
                        .back(&mut b.sel, &words::app_title(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                }
            },
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::app_title(EN))
                    .back(&mut b.sel, &words::app_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let series_starts = event.starts.clone();
        let series_timing = event.timing.clone();
        let series_zone = event.zone.clone();
        if let Some(original_start) = self.occurrence.as_deref() {
            let exception = match b.run(
                &reads::OCCURRENCE_BY_KEY,
                &Args::new()
                    .text("series_id", &self.id)
                    .text("original_start", original_start),
            ) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => return event_detail_failed(b, &self.key(), &error.0),
            };
            if let Err(error) = held_on_day(b.door, &mut event, original_start, exception) {
                return event_detail_failed(b, &self.key(), &error.0);
            }
        }
        let guests = match b.run(&reads::GUESTS, &Args::new().text("event_id", &self.id)) {
            Ok(answer) => answer.rows,
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let alerts: Vec<_> = match b.run(&reads::REMINDERS, &Args::new().text("event_id", &self.id))
        {
            Ok(answer) => answer.rows.into_iter().rev().collect(),
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let snooze = match b.run(&reads::SNOOZE, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let cal_title = if let Some(cid) = event.calendar_id.as_deref() {
            match b.run(&reads::CALENDAR_BY_ID, &Args::new().text("id", cid)) {
                Ok(answer) => answer
                    .rows
                    .into_iter()
                    .next()
                    .map(|calendar| calendar.title),
                Err(error) => return event_detail_failed(b, &self.key(), &error.0),
            }
        } else {
            None
        };
        let attachments = match b.all(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            Ok(answer) => answer,
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let url_attachments =
            match b.run(&reads::ATTACHMENTS, &Args::new().text("event_id", &self.id)) {
                Ok(answer) => answer.rows,
                Err(error) => return event_detail_failed(b, &self.key(), &error.0),
            };
        self.attachment_urls = url_attachments
            .iter()
            .map(|att| (att.id.clone(), att.url.clone()))
            .collect();
        let canceled = event.status == "cancelled";

        let starred = event.starred_at.is_some();
        let first_occurrence = if series_timing == "zoned" {
            series_zone
                .as_deref()
                .and_then(|zone| centraid_vault::time::FireZone::named(zone).ok())
        } else {
            None
        };
        let first_occurrence_key = recurrence_key(
            b.door,
            first_occurrence.as_ref(),
            &series_starts,
            &series_timing,
        );
        let later = event.rule.is_some()
            && self
                .occurrence
                .as_deref()
                .is_some_and(|key| Some(key) != first_occurrence_key.as_deref());
        let trash = match self.occurrence.clone().or(first_occurrence_key) {
            Some(day) if event.rule.is_some() => {
                Handler::Open(format!("{TRASH_DAYS}{}/{day}", self.id))
            }
            _ => item_menu::to_trash(&self.id, true),
        };
        b.know_alerts([self.id.clone()]);
        let held = match calendar_move::held(b, std::iter::once(self.id.as_str())) {
            Ok(held) => held,
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let page_menu = event_menu(
            &mut b.sel,
            "menu",
            &EventState {
                id: &self.id,
                day: self.occurrence.as_deref(),
                later,
                repeats: event.rule.is_some(),
                canceled,
                starred,
                movable: event.timing != "all-day" && !held.contains(&self.id),
            },
        )
        .trash(trash)
        .build();

        let start = local_wall(b.door, &event.starts, &event.timing)
            .unwrap_or_else(|| event.starts.clone());
        let end = event
            .ends
            .as_deref()
            .filter(|end| !end.is_empty())
            .map(|end| local_wall(b.door, end, &event.timing).unwrap_or_else(|| end.to_owned()));
        let today = b.door.today();
        let all_day = event.timing == "all-day";
        let mut when_text = when_line(b.door, &start, end.as_deref(), all_day, &today);
        if all_day {
            when_text = format!("{when_text} · {}", words::all_day_label(EN));
        }
        let meta_line = if canceled {
            format!("{} · {when_text}", words::event_canceled(EN))
        } else {
            when_text
        };
        let editable = self.occurrence.is_none()
            && cal_title.is_some()
            && b.run(&reads::INLINE_ELIGIBLE, &Args::new().text("id", &self.id))
                .is_ok_and(|answer| answer.rows.first() == Some(&true));
        let edit = rev_head
            .as_ref()
            .filter(|_| editable)
            .map(|head| super::inline::Edit::new("event.edit", &self.id, head.seq));
        let mut hero = blocks::hero(&event.title).leading().line(&meta_line);
        let mut add_notes = None;
        let notes = event.description.as_deref().unwrap_or_default();
        if let Some(edit) = edit {
            hero = hero.title_edit(edit.line(
                b,
                "title",
                &event.title,
                &words::field_title(EN),
                MAX_TEXT,
            ));
            (hero, add_notes) =
                edit.description(b, hero, notes, &words::field_notes(EN), MAX_NOTES);
        }
        let rule = event.rule.as_deref().filter(|s| !s.is_empty());

        let mut facts = Vec::new();
        if let Some(rule) = rule {
            facts.push(blocks::fact(
                &words::field_repeats(EN),
                &words::calendar_repeat_rule(EN, rule),
                wire::RoomFactKind::Text,
            ));
        }
        let calendar_word = words::fact_calendar(EN);
        if let Some(cal) = cal_title.as_ref().filter(|title| **title != calendar_word) {
            facts.push(blocks::fact(&calendar_word, cal, wire::RoomFactKind::Text));
        }
        if let Some(inviter) = guests
            .iter()
            .find(|g| g.organizer)
            .and_then(|g| g.name.as_deref().or(g.address.as_deref()))
        {
            facts.push(blocks::fact(
                &words::fact_invited_by(EN),
                inviter,
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(edit) = edit {
            facts.push(edit.hint(&words::field_location_hint(EN)).optional_line(
                b,
                "location",
                event.location.as_deref(),
                &words::fact_location(EN),
                MAX_TEXT,
            ));
        } else if let Some(loc) = event.location.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(
                &words::fact_location(EN),
                loc,
                wire::RoomFactKind::Address,
            ));
        }
        if let (Some(lat), Some(lon)) = (event.lat, event.lon) {
            facts.push(blocks::fact(
                &words::field_coordinates(EN),
                &format!("{lat:.5}, {lon:.5}"),
                wire::RoomFactKind::Text,
            ));
        }
        let mut links: Vec<&str> = [event.conference_url.as_deref(), event.url.as_deref()]
            .into_iter()
            .flatten()
            .filter(|link| !link.is_empty())
            .collect();
        links.dedup();
        for (at, (label, link)) in [words::field_join_link(EN), words::field_url(EN)]
            .iter()
            .zip(links)
            .enumerate()
        {
            let id = format!("link{at}");
            let address = super::locker::website(link);
            let open = address
                .is_some()
                .then(|| Handler::Tag(format!("att_url:{id}")));
            let fact = blocks::fact(label, link, wire::RoomFactKind::Link);
            facts.push(blocks::fact_actions(&mut b.sel, fact, &id, open, None));
            self.attachment_urls
                .extend(address.map(|address| (id, address)));
        }
        facts.push(blocks::fact(
            &words::field_show_as(EN),
            &if event.busy {
                words::show_busy(EN)
            } else {
                words::show_free(EN)
            },
            wire::RoomFactKind::Text,
        ));
        if let Some(minutes) = event.travel_min.filter(|m| *m > 0) {
            facts.push(blocks::fact(
                &words::field_travel(EN),
                &notify_words::lead(minutes, &words::alert_none(EN)),
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(sn) = snooze.as_ref().filter(|_| !canceled) {
            facts.push(blocks::fact(
                &words::fact_snoozed(EN),
                &super::said::moment(EN, b.door, &sn.until),
                wire::RoomFactKind::Text,
            ));
        }

        facts.extend(add_notes);
        let mut content = vec![hero.block(), blocks::inline_facts(facts)];
        self.directions = directions_url(
            &b.door.platform(),
            event.location.as_deref(),
            event.lat.zip(event.lon),
        );
        if self.directions.is_some() {
            let directions = blocks::action(
                &mut b.sel,
                "event/directions",
                &words::directions(EN),
                "MapPin",
                Handler::Tag("event:directions".to_owned()),
            );
            content.push(blocks::action_pills(vec![directions]));
        }
        // The event can become an invitation or be linked to a phone calendar
        // while the member types. Keep the refused draft visible without controls.
        if edit.is_none()
            && let Some(name) = b.ui.inline.active_name()
            && let Some(draft) = b.ui.fields.value(&name).filter(|value| !value.is_empty())
        {
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/unsaved",
                    &shared::autosave_not_saved(EN),
                )
                .block(blocks::prose(draft))
                .into_block(),
            );
        }

        let ahead = rule.is_some() || start.get(..10).is_some_and(|day| day >= &*b.door.today());
        if ahead && !canceled && !alerts.is_empty() {
            content.extend(notify_words::alert_off(b));
        }
        if let Ok(block) = super::organize::tag_block(b, std::slice::from_ref(&self.id), false) {
            content.push(block);
        }

        if edit.is_none() && !notes.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/notes", &words::section_notes(EN))
                    .block(blocks::prose(notes))
                    .into_block(),
            );
        }

        if !guests.is_empty() {
            let guest_fallback = words::guest_fallback(EN);
            let guest_rows: Vec<wire::RoomBlock> = guests
                .iter()
                .map(|g| {
                    let label = g
                        .name
                        .as_deref()
                        .or(g.address.as_deref())
                        .or(g.person_id.as_deref())
                        .unwrap_or(&guest_fallback);
                    let status = guest_status(&g.status);
                    if let Some(pid) = &g.person_id {
                        blocks::row(
                            &mut b.sel,
                            &format!("guest/{}", g.id),
                            label,
                            Handler::Open(format!("person/{pid}")),
                        )
                        .trailing(&status, wire::RoomTone::Neutral)
                        .into_block()
                    } else {
                        blocks::still_row(&mut b.sel, &format!("guest/{}", g.id), label)
                            .trailing(&status, wire::RoomTone::Neutral)
                            .into_block()
                    }
                })
                .collect();
            let sec = blocks::section(&mut b.sel, "section/guests", &words::section_guests(EN))
                .style(wire::RoomSectionStyle::Eyebrow)
                .blocks(guest_rows);
            content.push(sec.into_block());
        }
        let differences = match b.run(
            &entity_reads::PHONE_DIFFERENCES,
            &Args::new().text("id", &event.id),
        ) {
            Ok(answer) => answer,
            Err(error) => return event_detail_failed(b, &self.key(), &error.0),
        };
        let owner = super::health::owner_id(b).unwrap_or_default();
        let organizer = guests.iter().find(|g| g.organizer);
        let phone_source = differences.rows.iter().find(|s| s.system == "calendar");
        let (reply_to, reply_label, reply_failed) = match (organizer, phone_source) {
            (Some(organizer), Some(source))
                if organizer.person_id.as_deref().is_none_or(|id| id != owner) =>
            {
                let url = occurrence_start_ms(b.door, &event).and_then(|start| {
                    phone_calendar_url(&b.door.platform(), &source.external_id, start)
                });
                (
                    url,
                    words::reply_in_calendar(EN),
                    words::reply_in_calendar_failed(EN),
                )
            }
            (Some(organizer), None) => (
                organizer
                    .address
                    .as_deref()
                    .and_then(|address| mailto(address, &event.title)),
                words::reply_in_mail(EN),
                words::reply_in_mail_failed(EN),
            ),
            _ => (None, String::new(), String::new()),
        };
        self.reply_to = reply_to;
        if self.reply_to.is_some() {
            let reply = blocks::action(
                &mut b.sel,
                "reply",
                &reply_label,
                "Calendar",
                Handler::Tag("event:reply".to_owned()),
            );
            content.push(blocks::action_pills(vec![reply]));
        }
        self.reply_failed = reply_failed;

        if !alerts.is_empty() && !canceled {
            let alert_rows: Vec<wire::RoomBlock> = alerts
                .iter()
                .map(|a| {
                    let label = event_lead(b.door, a.offset_min, event.timing == "all-day");
                    blocks::still_row(&mut b.sel, &format!("alert/{}", a.id), &label).into_block()
                })
                .collect();
            let mut section =
                blocks::section(&mut b.sel, "section/alerts", &words::section_alerts(EN))
                    .blocks(alert_rows);
            if b.sel.has_alert(&self.id) {
                section = section.trailing(blocks::action(
                    &mut b.sel,
                    "alert/snooze",
                    &words::action_snooze(EN),
                    "Bell",
                    item_menu::snooze(&self.id),
                ));
            }
            content.push(section.into_block());
        }

        if !url_attachments.is_empty() {
            let rows: Vec<wire::RoomBlock> = url_attachments
                .iter()
                .map(|att| {
                    let title = att
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&att.url);
                    let meta: Vec<&str> = [
                        att.media_type.as_deref(),
                        att.title
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(|_| att.url.as_str()),
                    ]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect();
                    let mut row = blocks::row(
                        &mut b.sel,
                        &format!("att_url/{}", att.id),
                        title,
                        Handler::Tag(format!("att_url:{}", att.id)),
                    );
                    if !meta.is_empty() {
                        row = row.meta(&meta.join(" · "));
                    }
                    row.into_block()
                })
                .collect();
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/attachments",
                    &words::section_attachments(EN),
                )
                .blocks(rows)
                .into_block(),
            );
        }

        {
            let rows: Vec<wire::RoomRow> = attachments
                .iter()
                .map(|att| {
                    super::attachments::item(
                        &mut b.sel,
                        att,
                        Handler::Open(super::home::route_for_entity(&att.kind, &att.id)),
                        "calendar",
                    )
                })
                .collect();
            let add = super::attachments::add_menu(b);
            content.push(blocks::attachments(rows, Some(add)));
        }

        match super::link_picker::connected(b, &self.id) {
            Ok(connected) => {
                content.extend(connected.linked);
                content.extend(connected.around);
            }
            Err(sentence) => return event_detail_failed(b, &self.key(), &sentence),
        }

        if let Some(head) = rev_head
            && head.count > 0
        {
            content.push(blocks::earlier_versions(
                &mut b.sel,
                u32::try_from(head.count).unwrap_or(u32::MAX),
                Handler::Open(format!("calendar/event/{}/versions", self.id)),
            ));
        }

        if let Some(via) = event.arrived_via.as_deref() {
            let line = if via == "ics" {
                words::origin_ics(EN)
            } else {
                fill(
                    &words::origin_labeled(EN),
                    &[("label", event.arrived_label.as_deref().unwrap_or(via))],
                )
            };
            content.push(blocks::origin(&mut b.sel, &line, None));
        }

        for source in differences
            .rows
            .iter()
            .filter(|source| source.system == "calendar")
        {
            let attendees_answer =
                match b.run(&reads::GUESTS, &Args::new().text("event_id", &event.id)) {
                    Ok(answer) => answer,
                    Err(error) => return event_detail_failed(b, &self.key(), &error.0),
                };
            let attendees = (attendees_answer.rows.len() < 100).then(|| {
                Value::Array(
                    attendees_answer
                        .rows
                        .into_iter()
                        .filter_map(|guest| {
                            let email = guest.address?;
                            let mut value = json!({ "email": email, "role": guest.role, "state": guest.status });
                            if let Some(name) = guest.name {
                                value["name"] = json!(name);
                            }
                            if guest.organizer {
                                value["organizer"] = Value::Bool(true);
                            }
                            Some(value)
                        })
                        .collect(),
                )
            });
            let reminders_answer =
                match b.run(&reads::REMINDERS, &Args::new().text("event_id", &event.id)) {
                    Ok(answer) => answer,
                    Err(error) => return event_detail_failed(b, &self.key(), &error.0),
                };
            let reminders = (reminders_answer.rows.len() < 20).then(|| {
                if reminders_answer.rows.is_empty() {
                    Value::Null
                } else {
                    json!(
                        reminders_answer
                            .rows
                            .iter()
                            .map(|alert| alert.offset_min)
                            .collect::<Vec<_>>()
                    )
                }
            });
            let mut current = vec![
                (
                    "title",
                    words::field_title(EN),
                    Value::String(event.title.clone()),
                ),
                (
                    "starts",
                    words::field_starts(EN),
                    Value::String(event.starts.clone()),
                ),
                (
                    "ends",
                    words::field_ends(EN),
                    event.ends.clone().map(Value::String).unwrap_or(Value::Null),
                ),
                (
                    "location",
                    words::field_location(EN),
                    event
                        .location
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                (
                    "description",
                    words::field_notes(EN),
                    event
                        .description
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                (
                    "url",
                    words::field_url(EN),
                    event.url.clone().map(Value::String).unwrap_or(Value::Null),
                ),
                (
                    "rule",
                    words::field_repeat(EN),
                    event.rule.clone().map(Value::String).unwrap_or(Value::Null),
                ),
                (
                    "timing",
                    words::field_timing(EN),
                    Value::String(event.timing.clone()),
                ),
                (
                    "zone",
                    words::field_zone(EN),
                    event.zone.clone().map(Value::String).unwrap_or(Value::Null),
                ),
                ("busy", words::field_busy(EN), Value::Bool(event.busy)),
            ];
            if let Some(attendees) = attendees {
                current.push(("attendees", words::section_guests(EN), attendees));
            }
            if let Some(reminders) = reminders {
                current.push(("reminders", words::section_alerts(EN), reminders));
            }
            if let Some(says) =
                super::follow::phone_says(&mut b.sel, b.door, &event.id, source, &current)
            {
                content.push(says);
            }
        }

        let edit = match self.occurrence.as_deref() {
            Some(original_start) => format!(
                "calendar/event/{}/occurrence/{original_start}/edit",
                self.id
            ),
            None => format!("calendar/event/{}/edit", self.id),
        };
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&event.title)
            .back(&mut b.sel, &words::app_title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), page_menu)
            .key(
                &mut b.sel,
                "key/edit",
                wire::RoomKeyRole::Word,
                "",
                &words::action_edit(EN),
                Handler::Open(edit),
            )
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&self.id), tag) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if let Some(outcome) = notify_words::alert_settings(tag) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(att_id) = tag.strip_prefix("att_url:")
            && let Some(url) = self.attachment_urls.get(att_id).cloned()
        {
            return Outcome::effect(
                "event:replied",
                wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl { url }),
            );
        }
        if tag == "event:directions"
            && let Some(url) = self.directions.clone()
        {
            return Outcome::effect(
                "event:directions-opened",
                wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl { url }),
            );
        }
        if tag == "event:reply"
            && let Some(url) = self.reply_to.clone()
        {
            return Outcome::effect(
                "event:replied",
                wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl { url }),
            );
        }
        if matches!(tag, "event:replied" | "event:directions-opened") {
            return match input {
                Input::Effect(result)
                    if !matches!(
                        result.outcome,
                        Some(wire::shell_effect_result::Outcome::Done(_))
                    ) =>
                {
                    if tag == "event:directions-opened" {
                        Outcome::refuse(&words::directions_failed(EN))
                    } else {
                        Outcome::refuse(&self.reply_failed)
                    }
                }
                _ => Outcome::default(),
            };
        }
        if let Some(outcome) = handle_band_tag(e, tag) {
            return outcome;
        }
        Outcome::default()
    }
}

/// Turns the series into the one of its days that `original_start` names.
fn held_on_day(
    door: &dyn Door,
    event: &mut reads::EventDetail,
    original_start: &str,
    exception: Option<reads::OccurrenceOverride>,
) -> Result<(), Refused> {
    (event.starts, event.ends, event.timing, event.zone) =
        effective_occurrence_time(door, event, original_start, exception.as_ref())?;
    let Some(row) = exception else {
        return Ok(());
    };
    if let Some(title) = row.title {
        event.title = title;
    }
    event.location = row.location.or(event.location.take());
    event.url = row.url.or(event.url.take());
    event.conference_url = row.conference_url.or(event.conference_url.take());
    if row.lat.is_some() && row.lon.is_some() {
        event.lat = row.lat;
        event.lon = row.lon;
    }
    event.description = row.description.or(event.description.take());
    Ok(())
}

/// `id` is an event's, or one day of its series as `<event>/<original start>`.
pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    match to_send(e.door, id) {
        Ok((title, text)) => {
            super::export::share(&title, "event", Some(&text), &words::event_shared(EN))
        }
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

fn to_send(door: &dyn Door, id: &str) -> Result<(String, String), Refused> {
    let (id, day) = match id.split_once('/') {
        Some((id, day)) => (id, Some(day)),
        None => (id, None),
    };
    let unread = |_| Refused(shared::read_failed(EN));
    let reader = door.reader().map_err(unread)?;
    let mut event = reader
        .run(&reads::BY_ID, &Args::new().text("id", id))
        .map_err(|_| Refused(shared::read_failed(EN)))?
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| Refused(words::error_not_found(EN)))?;
    if let Some(day) = day {
        let exception = reader
            .run(
                &reads::OCCURRENCE_BY_KEY,
                &Args::new()
                    .text("series_id", id)
                    .text("original_start", day),
            )
            .map_err(|_| Refused(shared::read_failed(EN)))?;
        held_on_day(door, &mut event, day, exception.rows.into_iter().next())?;
    }
    let wall =
        |value: &str| local_wall(door, value, &event.timing).unwrap_or_else(|| value.to_owned());
    let end = event
        .ends
        .as_deref()
        .filter(|end| !end.is_empty())
        .map(wall);
    let when = when_line(
        door,
        &wall(&event.starts),
        end.as_deref(),
        event.timing == "all-day",
        SENT_AWAY,
    );
    let lines = [Some(when), event.location.clone()];
    let text = lines
        .into_iter()
        .flatten()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((event.title, text))
}

/// The day text is read on once it leaves the phone: unknown, so a date there is never relative.
const SENT_AWAY: &str = "";

fn when_line(
    door: &dyn Door,
    start: &str,
    end: Option<&str>,
    all_day: bool,
    today: &str,
) -> String {
    let day = |value: &str| civil::short(EN, value.get(..10).unwrap_or(value), today);
    let format_when = |value: &str| match worded_minutes(door, value).filter(|_| !all_day) {
        Some((_, time)) => format!("{} {time}", day(value)),
        None => day(value),
    };
    let same_day = end.is_none_or(|end| end.get(..10) == start.get(..10));
    match (all_day, same_day, end) {
        (true, true, _) => day(start),
        (false, true, end) => {
            let from = worded_minutes(door, start).map(|(_, label)| label);
            let to = end
                .and_then(|end| worded_minutes(door, end))
                .map(|(_, label)| label);
            match (from, to) {
                (Some(from), Some(to)) => format!("{} · {from}–{to}", day(start)),
                (Some(from), None) => format!("{} · {from}", day(start)),
                _ => day(start),
            }
        }
        (_, false, Some(end)) => format!("{} – {}", format_when(start), format_when(end)),
        (_, false, None) => format_when(start),
    }
}

/// The travel times the editor offers, in minutes before the start.
const TRAVEL_LEADS: &[i64] = &[5, 10, 15, 30, 45, 60, 90, 120];

/// The travel menu: None, the presets, and the loaded time when it is none of them.
fn travel_options(selected: &str) -> Vec<wire::RoomOption> {
    let mut leads = TRAVEL_LEADS.to_vec();
    if let Ok(own) = selected.parse::<i64>()
        && !leads.contains(&own)
    {
        leads.push(own);
        leads.sort_unstable();
    }
    let mut options = vec![blocks::option(
        "none",
        &words::alert_none(EN),
        selected == "none",
    )];
    options.extend(leads.into_iter().map(|minutes| {
        let code = minutes.to_string();
        blocks::option(
            &code,
            &notify_words::lead(minutes, &words::alert_none(EN)),
            selected == code,
        )
    }));
    options
}

struct EventClock<'a> {
    all_day: bool,
    floating: bool,
    zone: Option<&'a str>,
    /// The city the zone was chosen by, else its own.
    city: Option<&'a str>,
    original_start: Option<&'a str>,
    can_clear_end: bool,
}

impl EventClock<'_> {
    fn start(&self, door: &dyn Door, wall: &str) -> Option<String> {
        if let Some(original) = self.original_start
            && civil::editor_wall(original, "zoned", self.zone, door.time_zone()).as_deref()
                == Some(wall)
        {
            return Some(original.to_owned());
        }
        civil::editor_instant(wall, self.zone, door.time_zone())
    }

    fn suggestion(&self, door: &dyn Door, wall: &str) -> Option<String> {
        if self.all_day {
            return civil::editor_wall(wall, "all-day", None, None);
        }
        if self.floating {
            return civil::editor_wall(wall, "floating", None, None)
                .map(|start| hour_after(&start));
        }
        let start = self.start(door, wall)?;
        let end = centraid_vault::time::recurrence::shift_temporal(&start, 3_600_000);
        civil::editor_wall(&end, "zoned", self.zone, door.time_zone())
    }

    fn end(&self, door: &dyn Door, start: &str, wall: &str) -> Option<String> {
        if self.can_clear_end {
            let suggested = centraid_vault::time::recurrence::shift_temporal(start, 3_600_000);
            if civil::editor_wall(&suggested, "zoned", self.zone, door.time_zone()).as_deref()
                == Some(wall)
            {
                return Some(suggested);
            }
        }
        civil::editor_instant(wall, self.zone, door.time_zone())
    }
}

fn time_fields(
    b: &mut Build<'_>,
    clock: EventClock<'_>,
    starts_error: Option<&str>,
    ends_error: Option<&str>,
) -> (form::Field, form::Field) {
    fn key(name: &str) -> &str {
        name.strip_prefix("Etc/").unwrap_or(name)
    }
    let phone = b.door.time_zone();
    let local = phone.as_ref().map(|zone| key(zone.name()));
    let all_day = clock.all_day;
    let other = clock
        .zone
        .filter(|name| !all_day && !name.is_empty() && Some(key(name)) != local)
        .map(|name| clock.city.map_or_else(|| zones::city(name), str::to_owned));
    let mut row = |name: &str, label: String, error: Option<&str>| {
        let value = b.ui.fields.value(name).unwrap_or("");
        let (label, when) = if let Some(city) = other.as_deref() {
            (
                fill(
                    &words::time_in_zone(EN),
                    &[("field", &label), ("zone", city)],
                ),
                form::When::DatedTime(value),
            )
        } else if all_day {
            (label, form::When::Day(value))
        } else {
            (label, form::When::DayTime(value))
        };
        let field = form::moment(&mut b.sel, b.door, name, &label, when);
        if let Some(error) = error {
            field.error(error)
        } else {
            field
        }
    };
    let starts = row("starts", words::field_starts(EN), starts_error);
    let mut ends = row("ends", words::field_ends(EN), ends_error).when_empty(&words::set_end(EN));
    if clock.can_clear_end {
        ends = ends.removable();
    }
    if b.ui.fields.value("ends").unwrap_or("").is_empty() {
        ends = ends
            .suggest_moment(clock.suggestion(b.door, b.ui.fields.value("starts").unwrap_or("")));
    }
    (starts, ends)
}

struct AttachmentDraft {
    slot: usize,
    url: String,
    title: String,
    media_type: Option<String>,
}

/// The event a new one starts as, or one day of its series.
struct Copying {
    id: String,
    day: Option<String>,
    /// Where the copied place stands on the map, while the place is still that one.
    place: Option<(String, f64, f64)>,
}

struct EventForm {
    editing_id: Option<String>,
    /// The day a repeating event is cut at when saved: that day and the later ones change.
    split_at: Option<String>,
    copying: Option<Copying>,
    recurring_edit: bool,
    expected_rev: Option<i64>,
    initial_day: Option<String>,
    initial_minute: Option<u32>,
    loaded: bool,
    all_day: bool,
    original_timing: Option<String>,
    initial_start: Option<String>,
    original_zone: Option<String>,
    original_rule: Option<String>,
    original_busy: bool,
    original_travel: Option<i64>,
    starts_changed: bool,
    ends_changed: bool,
    location_changed: bool,
    url_changed: bool,
    conference_url_changed: bool,
    /// The event's links that have a field: one, unless it holds both.
    links: Vec<&'static str>,
    notes_changed: bool,
    repeat_changed: bool,
    reminders_changed: bool,
    attachments_changed: bool,
    calendar_id: String,
    guest_person_id: Option<String>,
    guest_person_title: Option<String>,
    guest_search_query: String,
    guest_search_next: Option<PageCursor>,
    guest_page_due: bool,
    guest_page_failed: bool,
    guest_results: Vec<(String, String)>,
    repeat: String,
    /// The rule behind "custom": loaded, or built by the Custom repeat sheet.
    rule: Option<String>,
    /// The alerts to save, in the order they sound.
    alerts: Vec<i64>,
    /// What new events start with, read once when a new event's form opens.
    new_alerts: NewAlerts,
    alert_sheet: Option<AlertSheet>,
    zone_sheet: Option<ZoneSheet>,
    zone_city: Option<&'static str>,
    busy: bool,
    travel: String,
    zone: String,
    attachments: Vec<AttachmentDraft>,
    next_att_slot: usize,
    /// The Custom repeat sheet, shown in place of the editor while it is open.
    sheet: Option<RepeatSheet>,
    drafted: bool,
    title_error: Option<String>,
    starts_error: Option<String>,
    ends_error: Option<String>,
    loaded_values: Vec<String>,
    /// The saved title, which heads an edit as the board draws it.
    /// A quick add never touches the half-written draft of the full editor.
    keeps_draft: bool,
    /// More details is open.
    more: bool,
}

/// An hour after a `YYYY-MM-DDTHH:MM` start, on the next day when it passes midnight.
fn hour_after(starts: &str) -> String {
    let (day, time) = starts.split_at(starts.len().min(10));
    let hour: u32 = time.get(1..3).and_then(|h| h.parse().ok()).unwrap_or(0);
    let minute = time.get(4..6).unwrap_or("00");
    if hour >= 23 {
        format!("{}T00:{minute}", shift_day(day, 1))
    } else {
        format!("{day}T{:02}:{minute}", hour + 1)
    }
}

#[derive(Default)]
struct QuickAddRoom {
    /// The day chosen for a date the parser did not read.
    chosen: Option<String>,
    loaded: bool,
}

struct Quick {
    title: String,
    /// A day, a wall time, or empty while the date is unread.
    starts: String,
    time: Option<String>,
    note: String,
}

impl QuickAddRoom {
    fn read(&self, door: &dyn Door, typed: &str) -> Quick {
        let today = door.today();
        let when = super::reminders_typed::read_day(typed, &door.now_local());
        let words: Vec<&str> = when.words.split_whitespace().collect();
        let date_like = words.iter().position(|word| {
            let lower = word.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "next" | "last" | "this" | "today" | "tomorrow" | "yesterday"
            ) || super::reminders::is_month_name(&lower)
                || WEEKDAY_NAMES.contains(&lower.as_str())
        });
        let unread = when.date.is_none()
            && (when.time.is_none()
                || super::reminders::contains_date_word(&when.words)
                || words
                    .iter()
                    .any(|word| WEEKDAY_NAMES.contains(&word.to_ascii_lowercase().as_str())));
        let day = self
            .chosen
            .clone()
            .or_else(|| when.date.clone())
            .or_else(|| (!unread).then(|| today.clone()));
        let starts = match (&day, &when.time) {
            (Some(day), Some(time)) => format!("{day}T{time}"),
            (Some(day), None) => day.clone(),
            (None, _) => String::new(),
        };
        let typed_words: Vec<&str> = typed.split_whitespace().collect();
        let consumed = typed_words[words.len().min(typed_words.len())..].join(" ");
        let note = if unread && self.chosen.is_none() {
            date_like.map_or_else(String::new, |at| {
                fill(
                    &words::quick_unread(EN),
                    &[("words", &words[at..].join(" "))],
                )
            })
        } else if when.date.is_some() || when.time.is_some() {
            super::said::read_from(EN, door, &starts, &consumed)
        } else {
            String::new()
        };
        Quick {
            title: when.words,
            starts,
            time: when.time,
            note,
        }
    }

    fn typed(&self, ui: &super::ui::Ui) -> String {
        ui.fields.value("quick").unwrap_or("").to_owned()
    }
}

const WEEKDAY_NAMES: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

impl RoomScreen for QuickAddRoom {
    fn key(&self) -> String {
        QUICK_ADD.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let calendars = match b.run(&reads::CALENDARS, &Args::new()) {
            Ok(answer) => answer.rows,
            Err(error) => {
                return room(wire::RoomKind::Sheet, QUICK_ADD)
                    .title(&words::add_event(EN))
                    .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if !self.loaded {
            self.loaded = true;
            if let Some(key) = quick_draft_key(b.door)
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(draft) = serde_json::from_str::<Value>(&raw)
                && draft.get("v").and_then(Value::as_i64) == Some(1)
                && let Some(typed) = draft.get("typed").and_then(Value::as_str)
            {
                b.ui.fields.get_or("quick", typed);
            }
        }
        let today = b.door.today();
        let quick = self.read(b.door, &self.typed(b.ui));
        let mut entry = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "quick",
            "",
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .hint(&fill(
            &words::quick_hint(EN),
            &[("time", &civil::typed_time("13:00", b.door.hour_cycle()))],
        ))
        .focused();
        if !quick.note.is_empty() {
            entry = entry.note(&quick.note);
        }
        let mut content = vec![form::form(vec![entry.build()], Vec::new(), Save::None)];
        let ready = !quick.title.is_empty() && !quick.starts.is_empty();
        if !quick.title.is_empty() {
            let mut parts = Vec::new();
            let day = quick.starts.get(..10).filter(|day| !day.is_empty());
            let span = quick.time.as_deref().map(|time| {
                let start = format!("{today}T{time}");
                format!(
                    "{} – {}",
                    b.door.time_at(time),
                    b.door.time_at(hour_after(&start).get(11..).unwrap_or(time))
                )
            });
            let when = match (day, span) {
                (Some(day), Some(span)) => {
                    Some(format!("{}, {span}", civil::short(EN, day, &today)))
                }
                (Some(day), None) => Some(civil::short(EN, day, &today)),
                (None, span) => span,
            };
            parts.extend(when);
            let mut row = blocks::still_row(&mut b.sel, "quick/preview", &quick.title);
            if let Some(calendar) = landing_calendar(b.door, &calendars) {
                parts.push(calendar.title.clone());
                row = row.mark(blocks::dot_mark(&calendar_hue_key(
                    &calendar.id,
                    calendar.color.as_deref(),
                )));
            }
            content.push(row.meta(&parts.join(" · ")).into_block());
            if quick.starts.is_empty() || self.chosen.is_some() {
                let day = self.chosen.clone().unwrap_or_default();
                let chooser = form::moment(
                    &mut b.sel,
                    b.door,
                    "quick_date",
                    &words::quick_date_label(EN),
                    form::When::Day(&day),
                )
                .when_empty(&words::quick_choose_date(EN));
                content.push(form::form(vec![chooser.build()], Vec::new(), Save::None));
            }
        }
        let mut add = blocks::action(
            &mut b.sel,
            "quick/add",
            &words::quick_add(EN),
            "",
            Handler::Tag("quick:add".to_owned()),
        );
        add.primary = true;
        add.enabled = ready;
        let mut more = blocks::action(
            &mut b.sel,
            "quick/more",
            &words::quick_more_options(EN),
            "",
            Handler::Tag("quick:more".to_owned()),
        );
        more.link = true;
        content.push(blocks::action_stack(vec![add, more]));
        room(wire::RoomKind::Sheet, QUICK_ADD)
            .title(&words::add_event(EN))
            .back(&mut b.sel, "")
            .ready(content)
            .build()
    }

    fn unsaved(&self, ui: &super::ui::Ui) -> bool {
        !self.typed(ui).trim().is_empty()
    }

    fn discarded(&mut self, door: &dyn Door) {
        clear_quick_draft(door);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "quick" => {
                let typed = self.typed(e.ui);
                if typed.trim().is_empty() {
                    clear_quick_draft(e.door);
                } else if let Some(key) = quick_draft_key(e.door) {
                    let _ = e
                        .door
                        .device_put(&key, &json!({ "v": 1, "typed": typed }).to_string());
                }
                Outcome::default()
            }
            "quick_date" => {
                if let Input::Moment(day) = input {
                    self.chosen = day.get(..10).map(str::to_owned);
                }
                Outcome::default()
            }
            "quick:add" => {
                let quick = self.read(e.door, &self.typed(e.ui));
                if quick.title.is_empty() || quick.starts.is_empty() {
                    return Outcome::refuse(&words::quick_needs_date(EN));
                }
                let mut form = EventForm::new_event(None);
                form.keeps_draft = true;
                form.all_day = quick.starts.len() == 10;
                form.zone = e
                    .door
                    .time_zone()
                    .map_or_else(|| "Etc/UTC".to_owned(), |zone| zone.name().to_owned());
                let calendars = e.door.reader().and_then(|reader| {
                    reader
                        .run(&reads::CALENDARS, &Args::new())
                        .map_err(super::door::Refused::unread)
                });
                form.calendar_id = match calendars {
                    Ok(answer) => landing_calendar(e.door, &answer.rows)
                        .map(|calendar| calendar.id.clone())
                        .unwrap_or_default(),
                    Err(refused) => return Outcome::refuse(&refused.0),
                };
                match NewAlerts::read(e.door) {
                    Ok(read) => form.new_alerts = read,
                    Err(refused) => return Outcome::refuse(&refused.0),
                }
                form.start_alerts();
                let ends = if form.all_day {
                    quick.starts.clone()
                } else {
                    hour_after(&quick.starts)
                };
                for (name, value) in [
                    ("title", &quick.title),
                    ("starts", &quick.starts),
                    ("ends", &ends),
                ] {
                    e.ui.fields.reset(name, value);
                }
                let outcome = form.on(e, "form:save", &Input::Tap);
                match form.starts_error.or(form.ends_error) {
                    Some(sentence) => Outcome::refuse(&sentence),
                    None => {
                        if matches!(outcome.nav, super::screen::Nav::Pop) {
                            clear_quick_draft(e.door);
                        }
                        outcome
                    }
                }
            }
            "quick:more" => {
                let typed = self.typed(e.ui);
                if !typed.trim().is_empty() {
                    let quick = self.read(e.door, &typed);
                    let mut fields = json!({ "route": NEW_EVENT, "title": quick.title });
                    if !quick.starts.is_empty() {
                        let all_day = quick.starts.len() == 10;
                        fields["all_day"] = json!(all_day);
                        fields["ends"] = json!(if all_day {
                            quick.starts.clone()
                        } else {
                            hour_after(&quick.starts)
                        });
                        fields["starts"] = json!(quick.starts);
                    }
                    put_event_draft(e.door, &fields);
                    clear_quick_draft(e.door);
                }
                Outcome::swap(NEW_EVENT)
            }
            _ => Outcome::default(),
        }
    }
}

struct OccurrenceTimeForm {
    id: String,
    original_start: String,
    loaded: bool,
    expected_rev: Option<i64>,
    expected_current: Value,
    event_title: String,
    timing: String,
    series_timing: String,
    zone: Option<String>,
    all_day: bool,
    loaded_values: Vec<String>,
    starts_before: String,
    can_clear_end: bool,
    original_instants: Option<(String, Option<String>)>,
    ends_changed: bool,
    /// Which of the event's two links the one field holds.
    join: &'static str,
    join_changed: bool,
    starts_error: Option<String>,
    ends_error: Option<String>,
}

impl OccurrenceTimeForm {
    fn new(id: String, original_start: String) -> Self {
        Self {
            id,
            original_start,
            loaded: false,
            expected_rev: None,
            expected_current: Value::Null,
            event_title: String::new(),
            timing: "zoned".to_owned(),
            series_timing: "zoned".to_owned(),
            zone: None,
            all_day: false,
            loaded_values: Vec::new(),
            starts_before: String::new(),
            can_clear_end: false,
            original_instants: None,
            ends_changed: false,
            join: "conference_url",
            join_changed: false,
            starts_error: None,
            ends_error: None,
        }
    }
}

impl OccurrenceTimeForm {
    /// What stays with the whole series, read only.
    fn series_facts(&self, b: &mut Build<'_>) -> Result<[wire::RoomBlock; 2], String> {
        let event = b
            .run(&reads::BY_ID, &Args::new().text("id", &self.id))
            .map_err(|error| error.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| words::error_not_found(EN))?;
        let calendar = b
            .all(&reads::CALENDARS, &Args::new())
            .map_err(|error| error.0)?
            .into_iter()
            .find(|calendar| Some(calendar.id.as_str()) == event.calendar_id.as_deref());
        let reminders = b
            .run(&reads::REMINDERS, &Args::new().text("event_id", &self.id))
            .map_err(|error| error.0)?
            .rows;
        let guests = b
            .run(&reads::GUESTS, &Args::new().text("event_id", &self.id))
            .map_err(|error| error.0)?
            .rows;
        let text = wire::RoomFactKind::Text;
        let mut facts = vec![blocks::fact(&words::field_title(EN), &event.title, text)];
        if let Some(place) = event.location.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(&words::field_location(EN), place, text));
        }
        if let Some(rule) = event.rule.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(
                &words::field_repeats(EN),
                &words::calendar_repeat_rule(EN, rule),
                text,
            ));
        }
        if let Some(calendar) = calendar {
            facts.push(blocks::fact(
                &words::field_calendar(EN),
                &calendar.title,
                text,
            ));
        }
        let mut leads: Vec<i64> = reminders.iter().map(|r| r.offset_min).collect();
        leads.sort_unstable_by(|a, b| b.cmp(a));
        if !leads.is_empty() {
            let alerts = leads
                .iter()
                .map(|lead| event_lead(b.door, *lead, self.all_day))
                .collect::<Vec<_>>()
                .join(", ");
            facts.push(blocks::fact(&words::field_reminder(EN), &alerts, text));
        }
        let names = guests
            .iter()
            .filter(|guest| !guest.organizer)
            .filter_map(|guest| guest.name.as_deref().or(guest.address.as_deref()))
            .collect::<Vec<_>>()
            .join(", ");
        if !names.is_empty() {
            facts.push(blocks::fact(&words::section_guests(EN), &names, text));
        }
        let edit = blocks::row(
            &mut b.sel,
            "series/edit",
            &words::edit_series(EN),
            Handler::Tag("series:edit".to_owned()),
        )
        .chevron();
        Ok([
            blocks::section(&mut b.sel, "section/series", &words::whole_series(EN))
                .style(wire::RoomSectionStyle::Eyebrow)
                .block(blocks::inline_facts(facts))
                .into_block(),
            blocks::section(&mut b.sel, "section/series-edit", "")
                .block(edit.into_block())
                .into_block(),
        ])
    }

    fn clock(&self) -> EventClock<'_> {
        EventClock {
            all_day: self.all_day,
            floating: self.timing == "floating",
            zone: self.zone.as_deref().filter(|_| self.timing != "floating"),
            city: None,
            original_start: self
                .original_instants
                .as_ref()
                .map(|(start, _)| start.as_str()),
            can_clear_end: self.can_clear_end,
        }
    }

    fn values(&self, fields: &super::field::Fields) -> Vec<String> {
        let mut values = fields.values(&["starts", "ends", "join"]);
        values.push(self.all_day.to_string());
        values
    }
}

/// Says under Ends that it is before Starts, and takes that back once it is not.
fn mind_order(fields: &super::field::Fields, all_day: bool, error: &mut Option<String>) {
    let [starts, ends] = ["starts", "ends"].map(|name| fields.value(name).unwrap_or("").trim());
    let part = |value: &str| {
        value
            .get(..if all_day { 10 } else { 16 })
            .unwrap_or(value)
            .to_owned()
    };
    let early = words::error_ends_early(EN);
    if !starts.is_empty() && !ends.is_empty() && part(ends) < part(starts) {
        *error = Some(early);
    } else if error.as_deref() == Some(early.as_str()) {
        *error = None;
    }
}

impl RoomScreen for OccurrenceTimeForm {
    fn key(&self) -> String {
        format!(
            "calendar/event/{}/occurrence/{}/edit",
            self.id, self.original_start
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            let failed = |b: &mut Build<'_>, sentence: &str| {
                room(wire::RoomKind::Editor, &self.key())
                    .title(&words::edit_occurrence_day(EN))
                    .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
                    .build()
            };
            let revision = match b.run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            ) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => return failed(b, &error.0),
            };
            let Some(revision) = revision else {
                return failed(b, &words::error_not_found(EN));
            };
            let event = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => return failed(b, &error.0),
            };
            let Some(event) = event else {
                return failed(b, &words::error_not_found(EN));
            };
            let exception = match b.run(
                &reads::OCCURRENCE_BY_KEY,
                &Args::new()
                    .text("series_id", &self.id)
                    .text("original_start", &self.original_start),
            ) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => return failed(b, &error.0),
            };
            let effective = match effective_occurrence_time(
                b.door,
                &event,
                &self.original_start,
                exception.as_ref(),
            ) {
                Ok(values) => values,
                Err(error) => return failed(b, &error.0),
            };
            let wall = |value: &str| {
                civil::editor_wall(
                    value,
                    &effective.2,
                    effective.3.as_deref(),
                    b.door.time_zone(),
                )
            };
            let Some(starts) = wall(&effective.0) else {
                return failed(b, &shared::date_invalid(EN));
            };
            let Some(ends) = effective
                .1
                .as_deref()
                .map(wall)
                .unwrap_or(Some(String::new()))
            else {
                return failed(b, &shared::date_invalid(EN));
            };
            self.expected_rev = Some(revision.seq);
            self.expected_current = occurrence_expected_current(exception.as_ref());
            self.event_title.clone_from(&event.title);
            self.original_instants = (effective.2 == "zoned").then_some((effective.0, effective.1));
            self.timing = effective.2;
            self.series_timing = event.timing;
            self.zone = effective.3;
            self.all_day = self.timing == "all-day";
            b.ui.fields.reset("starts", &starts);
            b.ui.fields.reset("ends", &ends);
            let held = |own: Option<&str>, series: Option<&str>| {
                own.or(series)
                    .filter(|link| !link.is_empty())
                    .map(str::to_owned)
            };
            let own = exception.as_ref();
            let call = held(
                own.and_then(|row| row.conference_url.as_deref()),
                event.conference_url.as_deref(),
            );
            let link = held(own.and_then(|row| row.url.as_deref()), event.url.as_deref());
            self.join = if call.is_none() && link.is_some() {
                "url"
            } else {
                "conference_url"
            };
            b.ui.fields.reset("join", call.or(link).unwrap_or_default());
            self.starts_before.clone_from(&starts);
            self.can_clear_end = event.ends.is_none();
            self.loaded_values = self.values(&b.ui.fields);
            self.loaded = true;
        }

        let mut all_day = form::toggle(
            &mut b.sel,
            "all_day",
            &words::field_all_day(EN),
            self.all_day,
        );
        if self.all_day {
            all_day = all_day.hint(&words::all_day_no_time(EN));
        }
        let (starts, ends) = time_fields(
            b,
            self.clock(),
            self.starts_error.as_deref(),
            self.ends_error.as_deref(),
        );
        let join = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "join",
            &words::field_join_link(EN),
            wire::RoomTextKind::Url,
            "",
            2048,
        )
        .row(&words::join_link_hint(EN));
        let dirty = self.values(&b.ui.fields) != self.loaded_values;
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("occurrence:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("occurrence:cancel".to_owned()),
                save_enabled: true,
                dirty,
                drafted: false,
            },
        );
        let block = form::form(
            vec![starts.build(), ends.build(), all_day.build(), join.build()],
            Vec::new(),
            Save::Explicit(save),
        );
        let mut content = vec![
            blocks::footnote(&words::occurrence_only_this_day(EN)),
            block,
        ];
        match self.series_facts(b) {
            Ok(series) => content.extend(series),
            Err(sentence) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::edit_occurrence_day(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        }
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::edit_occurrence_day(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "starts" => {
                if let Input::Moment(moment) = input {
                    let raw = moment.trim();
                    let value = if self.all_day {
                        raw.get(..10).unwrap_or(raw).to_owned()
                    } else {
                        raw.to_owned()
                    };
                    let timing = if self.all_day {
                        "all-day"
                    } else {
                        self.timing.as_str()
                    };
                    let valid = if self.all_day {
                        crate::kit::civil::epoch_day_of(&value).is_some()
                    } else if timing == "floating" {
                        centraid_vault::time::zone::parse_wall_iso(&value).is_some()
                    } else {
                        civil::editor_instant(&value, self.zone.as_deref(), e.door.time_zone())
                            .is_some()
                    };
                    if value.is_empty() || !valid {
                        self.starts_error = Some(shared::date_invalid(EN));
                        return Outcome::default();
                    }
                    if !self.ends_changed {
                        let old_end = e.ui.fields.value("ends").unwrap_or("").to_owned();
                        if let Some(delta) = temporal_delta_ms(&self.starts_before, &old_end)
                            && let Some(field) = e.ui.fields.get_mut("ends")
                        {
                            field.set(centraid_vault::time::recurrence::shift_temporal(
                                &value, delta,
                            ));
                        }
                    }
                    if let Some(field) = e.ui.fields.get_mut("starts") {
                        field.set(&value);
                    }
                    self.original_instants = None;
                    self.starts_before.clone_from(&value);
                    self.starts_error = None;
                    mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                }
                Outcome::default()
            }
            "ends" => {
                if let Input::Moment(moment) = input {
                    let raw = moment.trim();
                    let value = if self.all_day {
                        raw.get(..10).unwrap_or(raw).to_owned()
                    } else {
                        raw.to_owned()
                    };
                    let timing = if self.all_day {
                        "all-day"
                    } else {
                        self.timing.as_str()
                    };
                    let valid = if value.is_empty() {
                        true
                    } else if self.all_day {
                        crate::kit::civil::epoch_day_of(&value).is_some()
                    } else if timing == "floating" {
                        centraid_vault::time::zone::parse_wall_iso(&value).is_some()
                    } else {
                        civil::editor_instant(&value, self.zone.as_deref(), e.door.time_zone())
                            .is_some()
                    };
                    if !valid {
                        self.ends_error = Some(shared::date_invalid(EN));
                        return Outcome::default();
                    }
                    if let Some(field) = e.ui.fields.get_mut("ends") {
                        field.set(&value);
                    }
                    self.ends_error = None;
                    mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                }
                self.ends_changed = true;
                Outcome::default()
            }
            "all_day" => {
                if let Input::Flag(on) = input
                    && self.all_day != *on
                {
                    self.original_instants = None;
                    for (name, default_time) in [("starts", "09:00"), ("ends", "10:00")] {
                        let current = e.ui.fields.value(name).unwrap_or("").to_owned();
                        if let Some(field) = e.ui.fields.get_mut(name) {
                            if *on {
                                field.set(current.get(..10).unwrap_or(&current));
                            } else if current.len() == 10 {
                                field.set(format!("{current}T{default_time}"));
                            }
                        }
                    }
                    self.all_day = *on;
                    self.timing = if *on {
                        "all-day".to_owned()
                    } else if self.series_timing == "floating" {
                        "floating".to_owned()
                    } else {
                        "zoned".to_owned()
                    };
                    self.starts_before = e.ui.fields.value("starts").unwrap_or("").to_owned();
                    mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                }
                Outcome::default()
            }
            "join" => {
                self.join_changed = true;
                Outcome::default()
            }
            "series:edit" => {
                if self.values(&e.ui.fields) == self.loaded_values {
                    Outcome::swap(&format!("calendar/event/{}/edit", self.id))
                } else {
                    Outcome::refuse(&words::edit_series_after_day(EN))
                }
            }
            "occurrence:cancel" => Outcome::pop(),
            "occurrence:save" => {
                let starts = e.ui.fields.value("starts").unwrap_or("").trim();
                let ends = e.ui.fields.value("ends").unwrap_or("").trim();
                if starts.is_empty() {
                    self.starts_error = Some(words::error_starts_required(EN));
                    return Outcome::default();
                }
                let target_timing = if self.all_day {
                    "all-day"
                } else {
                    self.timing.as_str()
                };
                self.starts_error = None;
                self.ends_error = None;
                let (starts, ends) = if let Some(held) = &self.original_instants
                    && !self.ends_changed
                {
                    held.clone()
                } else {
                    let encode = |value: &str| {
                        if self.all_day {
                            let day = value.get(..10)?;
                            civil::epoch_day_of(day).map(|_| day.to_owned())
                        } else if target_timing == "floating" {
                            centraid_vault::time::zone::parse_wall_iso(value)
                                .map(|_| value.to_owned())
                        } else {
                            civil::editor_instant(value, self.zone.as_deref(), e.door.time_zone())
                        }
                    };
                    let Some(start) = self
                        .original_instants
                        .as_ref()
                        .map(|(start, _)| start.clone())
                        .or_else(|| encode(starts))
                    else {
                        self.starts_error = Some(shared::date_invalid(EN));
                        return Outcome::default();
                    };
                    let end = if ends.is_empty() {
                        None
                    } else if let Some(end) = if target_timing == "zoned" {
                        self.clock().end(e.door, &start, ends)
                    } else {
                        encode(ends)
                    } {
                        Some(end)
                    } else {
                        self.ends_error = Some(shared::date_invalid(EN));
                        return Outcome::default();
                    };
                    mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                    if self.ends_error.is_some() {
                        return Outcome::default();
                    }
                    (start, end)
                };
                let mut payload = json!({
                    "id": self.id,
                    "original_start": self.original_start,
                    "action": "override",
                    "expected_rev": self.expected_rev,
                    "expected_current": self.expected_current,
                    "preserve_exact": true,
                    "timing": target_timing,
                    "starts": starts,
                    "ends": ends,
                    "zone": if target_timing == "zoned" { self.zone.clone().or_else(|| e.door.time_zone().map(|zone| zone.name().to_owned())) } else { None },
                });
                if payload["expected_rev"].is_null() || payload["expected_current"].is_null() {
                    return Outcome::refuse(&shared::read_failed(EN));
                }
                for name in calendar_move::KEPT_OF_A_DAY {
                    if let Some(value) = self.expected_current.get(name).filter(|v| !v.is_null()) {
                        payload[*name] = value.clone();
                    }
                }
                if self.join_changed {
                    let conf = e.ui.fields.value("join").unwrap_or("").trim();
                    payload[self.join] = if conf.is_empty() {
                        Value::Null
                    } else {
                        Value::String(conf.to_owned())
                    };
                }
                match e
                    .door
                    .act(&Act::new("event.edit_occurrence", payload.take()))
                {
                    Ok(done) if done.supersedes_undo => Outcome {
                        nav: super::screen::Nav::Pop,
                        status: Some(super::screen::Status {
                            sentence: done.sentence,
                            undo: done.undo,
                            refused: false,
                            seq: 0,
                        }),
                        ..Outcome::default()
                    },
                    Ok(_) => Outcome::pop(),
                    Err(error) => Outcome::refuse(&error.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

impl EventForm {
    fn read_guest_page(&mut self, b: &Build<'_>, query: String) {
        if !std::mem::take(&mut self.guest_page_due) {
            return;
        }
        let mut request = SearchRequest::across(vec!["person".to_owned()], query, 20);
        if let Some(after) = self.guest_search_next.clone() {
            request.page = PageRequest::after(20, after);
        }
        match b.door.search_page(&request) {
            Ok(SearchAnswer::Data { page, .. }) => {
                for person in page.rows {
                    if !self.guest_results.iter().any(|(id, _)| *id == person.id) {
                        self.guest_results.push((person.id, person.title));
                    }
                }
                self.guest_search_next = page.next;
                self.guest_page_failed = false;
            }
            Ok(SearchAnswer::Denied(_)) | Err(_) => {
                self.guest_page_failed = true;
                self.guest_page_due = self.guest_results.is_empty();
            }
        }
    }

    fn blank() -> Self {
        Self {
            editing_id: None,
            split_at: None,
            copying: None,
            recurring_edit: false,
            expected_rev: None,
            initial_day: None,
            initial_minute: None,
            loaded: false,
            all_day: false,
            original_timing: None,
            initial_start: None,
            original_zone: None,
            original_rule: None,
            original_busy: true,
            original_travel: None,
            starts_changed: false,
            ends_changed: false,
            location_changed: false,
            url_changed: false,
            conference_url_changed: false,
            links: Vec::new(),
            notes_changed: false,
            repeat_changed: false,
            reminders_changed: false,
            attachments_changed: false,
            calendar_id: String::new(),
            guest_person_id: None,
            guest_person_title: None,
            guest_search_query: String::new(),
            guest_search_next: None,
            guest_page_due: false,
            guest_page_failed: false,
            guest_results: Vec::new(),
            repeat: "none".to_owned(),
            rule: None,
            alerts: Vec::new(),
            new_alerts: NewAlerts::default(),
            alert_sheet: None,
            zone_sheet: None,
            zone_city: None,
            busy: true,
            travel: "none".to_owned(),
            zone: String::new(),
            attachments: Vec::new(),
            next_att_slot: 1,
            sheet: None,
            drafted: false,
            title_error: None,
            starts_error: None,
            ends_error: None,
            loaded_values: Vec::new(),
            keeps_draft: false,
            more: false,
        }
    }

    fn new_event(day: Option<String>) -> Self {
        Self {
            initial_day: day,
            ..Self::blank()
        }
    }

    /// Whether the alerts are the event's own, and not yet the ones a new event starts with.
    fn keeps_alerts(&self) -> bool {
        self.editing_id.is_some() || self.copying.is_some() || self.reminders_changed
    }

    fn start_alerts(&mut self) {
        if !self.keeps_alerts() {
            self.alerts = self.new_alerts.starting(&self.calendar_id, self.all_day);
        }
    }

    fn copy_of(id: String, day: Option<String>) -> Self {
        Self {
            copying: Some(Copying {
                id,
                day,
                place: None,
            }),
            keeps_draft: true,
            ..Self::blank()
        }
    }

    /// Fills the form with the copied event a week later, at its own wall time.
    fn fill_copy(
        &mut self,
        b: &mut Build<'_>,
        calendars: &[reads::CalendarRow],
    ) -> Result<(), Refused> {
        let Some(copying) = &mut self.copying else {
            return Ok(());
        };
        let id = copying.id.as_str();
        let mut event = b
            .run(&reads::BY_ID, &Args::new().text("id", id))?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| Refused(words::error_not_found(EN)))?;
        if let Some(day) = &copying.day {
            let exception = b.run(
                &reads::OCCURRENCE_BY_KEY,
                &Args::new()
                    .text("series_id", id)
                    .text("original_start", day),
            )?;
            held_on_day(b.door, &mut event, day, exception.rows.into_iter().next())?;
        }
        let alerts = b
            .run(&reads::REMINDERS, &Args::new().text("event_id", id))?
            .rows;
        let phone = b
            .run(
                &entity_reads::FOLLOWED_STORES,
                &Args::new().text("system", "calendar"),
            )?
            .rows;
        let week_on = |value: &str| {
            let wall = civil::editor_wall(
                value,
                &event.timing,
                event.zone.as_deref(),
                b.door.time_zone(),
            )?;
            let (day, time) = wall.split_at_checked(10)?;
            Some(format!("{}{time}", shift_day(day, 7)))
        };
        let starts =
            week_on(&event.starts).ok_or_else(|| Refused(words::occurrence_not_found(EN)))?;
        let ends = event.ends.as_deref().and_then(week_on).unwrap_or_default();
        for (name, value) in [
            ("title", Some(event.title.as_str())),
            ("starts", Some(starts.as_str())),
            ("ends", Some(ends.as_str())),
            ("location", event.location.as_deref()),
            ("url", event.url.as_deref()),
            ("conference_url", event.conference_url.as_deref()),
            ("notes", event.description.as_deref()),
        ] {
            b.ui.fields.reset(name, value.unwrap_or_default());
        }
        copying.place = event
            .location
            .zip(event.lat)
            .zip(event.lon)
            .map(|((place, lat), lon)| (place, lat, lon));
        self.all_day = event.timing == "all-day";
        if event.timing == "floating" {
            self.original_timing = Some(event.timing);
        }
        self.zone = event
            .zone
            .or_else(|| b.door.time_zone().map(|zone| zone.name().to_owned()))
            .unwrap_or_default();
        self.alerts = longest_first(alerts.iter().map(|alert| alert.offset_min).collect());
        self.busy = event.busy;
        self.travel = event
            .travel_min
            .map_or("none".to_owned(), |minutes| minutes.to_string());
        let follows_phone = |id: &str| {
            phone
                .iter()
                .any(|store| store.retired_at.is_none() && store.fills.as_deref() == Some(id))
        };
        let own: Vec<reads::CalendarRow> = calendars
            .iter()
            .filter(|calendar| !follows_phone(&calendar.id))
            .cloned()
            .collect();
        self.calendar_id = event
            .calendar_id
            .filter(|id| own.iter().any(|calendar| calendar.id == *id))
            .or_else(|| {
                landing_calendar(b.door, if own.is_empty() { calendars } else { &own })
                    .map(|calendar| calendar.id.clone())
            })
            .unwrap_or_default();
        Ok(())
    }

    fn edit_event(id: String) -> Self {
        Self {
            editing_id: Some(id),
            ..Self::blank()
        }
    }

    /// The zone a typed wall time is read in: the event's own, or none for floating and all-day.
    fn wall_zone(&self) -> Option<&str> {
        let zoned = matches!(
            self.original_timing.as_deref(),
            None | Some("zoned" | "all-day")
        );
        (zoned && !self.all_day && !self.zone.is_empty()).then_some(self.zone.as_str())
    }

    fn clock(&self) -> EventClock<'_> {
        let zone = self.wall_zone();
        EventClock {
            all_day: self.all_day,
            floating: self.original_timing.as_deref() == Some("floating"),
            zone,
            city: self.zone_city,
            original_start: self
                .initial_start
                .as_deref()
                .filter(|_| !self.starts_changed && self.original_zone.as_deref() == zone),
            can_clear_end: true,
        }
    }

    /// The rule the Repeats row stands for.
    fn chosen_rule(&self) -> Option<String> {
        if self.repeat == "custom" {
            self.rule.clone()
        } else {
            choice_to_rule(&self.repeat).map(str::to_owned)
        }
    }

    fn save_draft(&self, e: &Event<'_>) {
        if self.editing_id.is_some() || self.keeps_draft {
            return;
        }
        let route = self
            .initial_day
            .as_deref()
            .map(|day| format!("calendar/new/{day}"))
            .unwrap_or_else(|| "calendar/new".to_owned());
        let fields = json!({
            "route": route,
            "title": e.ui.fields.value("title").unwrap_or(""),
            "starts": e.ui.fields.value("starts").unwrap_or(""),
            "ends": e.ui.fields.value("ends").unwrap_or(""),
            "location": e.ui.fields.value("location").unwrap_or(""),
            "url": e.ui.fields.value("url").unwrap_or(""),
            "conference_url": e.ui.fields.value("conference_url").unwrap_or(""),
            "guest": e.ui.fields.value("guest").unwrap_or(""),
            "guest_person_id": self.guest_person_id,
            "guest_person_title": self.guest_person_title,
            "notes": e.ui.fields.value("notes").unwrap_or(""),
            "all_day": self.all_day,
            "repeat": self.repeat,
            "rule": self.rule,
            "alerts": self.reminders_changed.then_some(&self.alerts),
            "busy": self.busy,
            "travel": self.travel,
            "zone": self.zone,
            "calendar_id": self.calendar_id,
        });
        put_event_draft(e.door, &fields);
    }

    fn values(&self, fields: &super::field::Fields) -> Vec<String> {
        let mut values = fields.values(&[
            "title",
            "starts",
            "ends",
            "location",
            "url",
            "conference_url",
            "guest",
            "notes",
        ]);
        values.extend([
            self.all_day.to_string(),
            self.calendar_id.clone(),
            self.repeat.clone(),
            self.rule.clone().unwrap_or_default(),
            format!("{:?}", self.alerts),
            self.busy.to_string(),
            self.travel.clone(),
            self.zone.clone(),
            self.guest_person_id.clone().unwrap_or_default(),
        ]);
        for att in &self.attachments {
            values.push(
                fields
                    .value(&format!("att_{}_url", att.slot))
                    .map_or_else(|| att.url.clone(), str::to_owned),
            );
            values.push(
                fields
                    .value(&format!("att_{}_title", att.slot))
                    .map_or_else(|| att.title.clone(), str::to_owned),
            );
        }
        values
    }

    fn is_dirty(&self, fields: &super::field::Fields) -> bool {
        self.drafted || self.values(fields) != self.loaded_values
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.editing_id.is_none()
            && !self.keeps_draft
            && let Some(key) = draft_key(door)
        {
            let _ = door.device_delete(&key);
        }
    }
}

impl RoomScreen for EventForm {
    fn key(&self) -> String {
        match (&self.editing_id, &self.split_at) {
            (Some(id), Some(day)) => format!("calendar/event/{id}/occurrence/{day}/following"),
            (Some(id), None) => format!("calendar/event/{id}/edit"),
            (None, _) => match &self.copying {
                Some(Copying { id, day, .. }) => day.as_ref().map_or_else(
                    || format!("calendar/event/{id}/duplicate"),
                    |day| format!("calendar/event/{id}/occurrence/{day}/duplicate"),
                ),
                None => NEW_EVENT.to_owned(),
            },
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(sheet) = &self.sheet {
            return sheet.room(b, &self.key());
        }
        if let Some(sheet) = &self.alert_sheet {
            let day = b.ui.fields.value("starts").unwrap_or("").get(..10);
            let day = day.map_or_else(|| b.door.today(), str::to_owned);
            return sheet.room(b, &self.key(), &day);
        }
        let key = self.key();
        if let Some(sheet) = &mut self.zone_sheet {
            return sheet.room(b, &key);
        }
        let calendars = match b.all(&reads::CALENDARS, &Args::new()) {
            Ok(calendars) => calendars,
            Err(error) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::edit_event(EN))
                    .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if !self.loaded {
            if let Some(id) = &self.editing_id {
                let revision =
                    match b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id)) {
                        Ok(answer) => answer.rows.into_iter().next(),
                        Err(error) => {
                            return room(wire::RoomKind::Editor, &self.key())
                                .title(&words::edit_event(EN))
                                .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                                .build();
                        }
                    };
                let Some(revision) = revision else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::edit_event(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                };
                self.expected_rev = Some(revision.seq);
                let event = match b.run(&reads::BY_ID, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(error) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::edit_event(EN))
                            .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(mut ev) = event else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::edit_event(EN))
                        .failed(
                            &mut b.sel,
                            &words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                };
                if let Some(day) = &self.split_at {
                    match effective_occurrence_time(b.door, &ev, day, None) {
                        Ok((starts, ends, ..)) => {
                            ev.starts = starts;
                            ev.ends = ends;
                        }
                        Err(error) => {
                            return room(wire::RoomKind::Editor, &self.key())
                                .title(&words::action_split(EN))
                                .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                                .build();
                        }
                    }
                }
                let reminders = match b.run(&reads::REMINDERS, &Args::new().text("event_id", id)) {
                    Ok(answer) => answer.rows,
                    Err(error) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::edit_event(EN))
                            .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let url_attachments =
                    match b.run(&reads::ATTACHMENTS, &Args::new().text("event_id", id)) {
                        Ok(answer) => answer.rows,
                        Err(error) => {
                            return room(wire::RoomKind::Editor, &self.key())
                                .title(&words::edit_event(EN))
                                .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                                .build();
                        }
                    };
                {
                    self.original_timing = Some(ev.timing.clone());
                    self.initial_start = (ev.timing == "zoned").then(|| ev.starts.clone());
                    self.original_zone = ev.zone.clone();
                    self.recurring_edit = ev.rule.is_some() && self.split_at.is_none();
                    b.ui.fields.reset("title", &ev.title);
                    let wall = |value: &str| {
                        civil::editor_wall(
                            value,
                            &ev.timing,
                            ev.zone.as_deref(),
                            b.door.time_zone(),
                        )
                    };
                    let starts = wall(&ev.starts);
                    if starts.is_none() {
                        self.starts_error = Some(shared::date_invalid(EN));
                    }
                    let ends = ev.ends.as_deref().map(wall);
                    if matches!(ends, Some(None)) {
                        self.ends_error = Some(shared::date_invalid(EN));
                    }
                    b.ui.fields.reset("starts", starts.unwrap_or_default());
                    b.ui.fields
                        .reset("ends", ends.flatten().unwrap_or_default());
                    b.ui.fields
                        .reset("location", ev.location.as_deref().unwrap_or(""));
                    b.ui.fields.reset("url", ev.url.as_deref().unwrap_or(""));
                    b.ui.fields
                        .reset("conference_url", ev.conference_url.as_deref().unwrap_or(""));
                    b.ui.fields
                        .reset("notes", ev.description.as_deref().unwrap_or(""));
                    self.attachments.clear();
                    for att in url_attachments {
                        let slot = self.next_att_slot;
                        self.next_att_slot += 1;
                        let title = att.title.unwrap_or_default();
                        b.ui.fields.reset(&format!("att_{slot}_url"), &att.url);
                        b.ui.fields.reset(&format!("att_{slot}_title"), &title);
                        self.attachments.push(AttachmentDraft {
                            slot,
                            url: att.url,
                            title,
                            media_type: att.media_type,
                        });
                    }
                    self.all_day = ev.timing == "all-day";
                    self.calendar_id = ev.calendar_id.unwrap_or_default();
                    self.repeat = rule_to_choice(ev.rule.as_deref()).to_owned();
                    if self.repeat == "custom" {
                        self.rule.clone_from(&ev.rule);
                    }
                    self.original_rule = ev.rule;
                    self.alerts =
                        longest_first(reminders.iter().map(|alert| alert.offset_min).collect());
                    self.busy = ev.busy;
                    self.original_busy = ev.busy;
                    self.travel = ev.travel_min.map_or("none".to_owned(), |m| m.to_string());
                    self.original_travel = ev.travel_min;
                    self.zone = ev
                        .zone
                        .clone()
                        .or_else(|| b.door.time_zone().map(|zone| zone.name().to_owned()))
                        .unwrap_or_default();
                    self.loaded_values = self.values(&b.ui.fields);
                    self.loaded = true;
                }
            } else if self.copying.is_some() {
                if let Err(error) = self.fill_copy(b, &calendars) {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::duplicate_event(EN))
                        .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                        .build();
                }
                self.loaded_values = self.values(&b.ui.fields);
                self.loaded = true;
            } else {
                let default_day = self.initial_day.clone().unwrap_or_else(|| b.door.today());
                let explicit_slot = self.all_day || self.initial_minute.is_some();
                if let Some(key) = draft_key(b.door)
                    && let Some(raw) = b.door.device_get(&key)
                    && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                    && let Some(fields) = parsed.get("fields").and_then(Value::as_object)
                {
                    let draft_day = fields
                        .get("route")
                        .and_then(Value::as_str)
                        .and_then(|route| route.strip_prefix("calendar/new/"));
                    let saved_start = fields
                        .get("starts")
                        .and_then(Value::as_str)
                        .and_then(|s| s.get(..10));
                    let keep_times = !explicit_slot
                        && self
                            .initial_day
                            .as_deref()
                            .is_none_or(|day| draft_day == Some(day) || saved_start == Some(day));
                    self.drafted = true;
                    for name in [
                        "title",
                        "starts",
                        "ends",
                        "location",
                        "url",
                        "conference_url",
                        "guest",
                        "notes",
                    ] {
                        if !keep_times && matches!(name, "starts" | "ends") {
                            continue;
                        }
                        if let Some(v) = fields.get(name).and_then(Value::as_str) {
                            b.ui.fields.get_or(name, v);
                        }
                    }
                    self.guest_person_id = fields
                        .get("guest_person_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    self.guest_person_title = fields
                        .get("guest_person_title")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if !explicit_slot
                        && let Some(ad) = fields.get("all_day").and_then(Value::as_bool)
                    {
                        self.all_day = ad;
                    }
                    if let Some(r) = fields.get("repeat").and_then(Value::as_str) {
                        self.repeat = r.to_owned();
                    }
                    let text = |name: &str| fields.get(name).and_then(Value::as_str);
                    for (name, slot) in [
                        ("travel", &mut self.travel),
                        ("zone", &mut self.zone),
                        ("calendar_id", &mut self.calendar_id),
                    ] {
                        if let Some(value) = text(name) {
                            value.clone_into(slot);
                        }
                    }
                    if let Some(leads) = fields.get("alerts").and_then(Value::as_array) {
                        self.alerts =
                            longest_first(leads.iter().filter_map(Value::as_i64).collect());
                        self.reminders_changed = true;
                    }
                    self.rule = text("rule").map(str::to_owned);
                    if let Some(busy) = fields.get("busy").and_then(Value::as_bool) {
                        self.busy = busy;
                    }
                }
                let (start, end) = suggested_times(
                    &default_day,
                    &b.door.now_local(),
                    self.initial_minute,
                    self.all_day,
                );
                b.ui.fields.get_or("starts", &start);
                b.ui.fields.get_or("ends", &end);
                if self.zone.is_empty()
                    && let Some(zone) = b.door.time_zone()
                {
                    zone.name().clone_into(&mut self.zone);
                }
                if !calendars.iter().any(|held| held.id == self.calendar_id)
                    && let Some(first) = landing_calendar(b.door, &calendars)
                {
                    self.calendar_id.clone_from(&first.id);
                }
                match NewAlerts::read(b.door) {
                    Ok(read) => self.new_alerts = read,
                    Err(error) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::add_event(EN))
                            .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                            .build();
                    }
                }
                self.start_alerts();
                self.loaded_values = self.values(&b.ui.fields);
                self.loaded = true;
            }
            let held = |name: &str| {
                let value = b.ui.fields.value(name).unwrap_or("");
                !value.trim().is_empty()
            };
            self.links = match (held("conference_url"), held("url")) {
                (true, true) => vec!["conference_url", "url"],
                (false, true) => vec!["url"],
                _ => vec!["conference_url"],
            };
        }

        let mut title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_title(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required()
        .title();
        if let Some(err) = &self.title_error {
            title = title.error(err);
        }
        let all_day = form::toggle(
            &mut b.sel,
            "all_day",
            &words::field_all_day(EN),
            self.all_day,
        );
        let (starts, ends) = time_fields(
            b,
            self.clock(),
            self.starts_error.as_deref(),
            self.ends_error.as_deref(),
        );
        let copying = self.copying.is_some();
        let starts = if copying { starts.month_open() } else { starts };
        let mut fields = vec![title.build()];
        let mut additional_blocks = Vec::new();
        let location_sheet = super::mention::take(b, "location");
        let place = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "location",
            &words::field_location(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .hint(&words::field_location_hint(EN))
        .mentions(location_sheet)
        .build();
        let times = [starts.build(), ends.build(), all_day.build()];
        if copying {
            fields.extend(times);
            fields.push(place);
        } else {
            fields.push(place);
            if !self.recurring_edit {
                fields.extend(times);
            }
        }
        let mut repeat_options = vec![
            blocks::option("none", &words::repeat_none(EN), self.repeat == "none"),
            blocks::option("daily", &words::repeat_daily(EN), self.repeat == "daily"),
            blocks::option("weekly", &words::repeat_weekly(EN), self.repeat == "weekly"),
            blocks::option(
                "monthly",
                &words::repeat_monthly(EN),
                self.repeat == "monthly",
            ),
            blocks::option("yearly", &words::repeat_yearly(EN), self.repeat == "yearly"),
        ];
        let custom_label = match self.rule.as_deref().filter(|_| self.repeat == "custom") {
            Some(rule) => words::calendar_repeat_rule(EN, rule),
            None => words::repeat_custom(EN),
        };
        repeat_options.push(blocks::option(
            "custom",
            &custom_label,
            self.repeat == "custom",
        ));
        if !copying {
            fields.push(
                form::choice(
                    &mut b.sel,
                    "repeat",
                    &words::field_repeats(EN),
                    wire::RoomChoiceStyle::Menu,
                    repeat_options,
                )
                .build(),
            );
        }
        if !calendars.is_empty() {
            let cal_opts = calendars
                .iter()
                .map(|c| blocks::option(&c.id, &c.title, c.id == self.calendar_id))
                .collect();
            fields.push(
                form::choice(
                    &mut b.sel,
                    "calendar_id",
                    &words::field_calendar(EN),
                    wire::RoomChoiceStyle::Menu,
                    cal_opts,
                )
                .build(),
            );
        }
        let mut alerts = form::item_pick(
            &mut b.sel,
            "alerts",
            &words::section_alerts(EN),
            &alert_sheet::summary(b.door, &self.alerts, self.all_day),
            "",
        )
        .value_at_end();
        if self.all_day
            && let Some(day) =
                b.ui.fields
                    .value("starts")
                    .and_then(|value| value.get(..10))
            && self.alerts.iter().any(|lead| {
                let (days, clock) = notify_words::day_minute(*lead);
                format!("{}T{clock}", b.door.shift_day(day, days)) < b.door.now_local()
            })
        {
            alerts = alerts.hint(&words::all_day_alert_past(EN));
        }
        if !self.alerts.is_empty()
            && let Some((line, open)) = notify_words::alert_note(b)
        {
            alerts = alerts.note(&line).accessory(open);
        }
        let before_calendar = fields.len() - usize::from(copying && !calendars.is_empty());
        fields.insert(before_calendar, alerts.build());
        if self.editing_id.is_none() && !copying {
            let query = if self.guest_person_id.is_some() {
                String::new()
            } else {
                b.ui.fields.value("guest").unwrap_or("").trim().to_owned()
            };
            if query != self.guest_search_query {
                self.guest_search_query.clone_from(&query);
                self.guest_search_next = None;
                self.guest_results.clear();
                self.guest_page_due = true;
                self.guest_page_failed = false;
            }
            fields.push(
                form::text(
                    &mut b.sel,
                    &mut b.ui.fields,
                    "guest",
                    &words::section_guests(EN),
                    wire::RoomTextKind::Line,
                    "",
                    MAX_TEXT,
                )
                .hint(&words::field_guest_hint(EN))
                .build(),
            );
            let mut guest_people: Vec<wire::RoomBlock> = Vec::new();
            if !query.is_empty() {
                self.read_guest_page(b, query);
                guest_people.extend(self.guest_results.iter().map(|(id, title)| {
                    let selector = format!("guest/person/{id}");
                    blocks::row(&mut b.sel, &selector, title, Handler::Tag(selector.clone()))
                        .selected(self.guest_person_id.as_ref() == Some(id))
                        .into_block()
                }));
                if guest_people.is_empty() {
                    guest_people.push(blocks::prose(&if self.guest_page_failed {
                        shared::read_failed(EN)
                    } else {
                        words::guest_no_people_found(EN)
                    }));
                }
                let mut people =
                    blocks::section(&mut b.sel, "guest/people", &words::section_guest_people(EN))
                        .blocks(guest_people);
                if self.guest_search_next.is_some() {
                    people = people.next_page(&mut b.sel, "guest/people/next");
                    if self.guest_page_failed {
                        people = people.next_page_failed();
                    }
                }
                additional_blocks.push(people.into_block());
            }
        }
        b.ui.fields.takes_mentions("notes");
        let notes_sheet = super::mention::field_sheet(b, "notes");
        fields.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "notes",
                &words::field_notes(EN),
                wire::RoomTextKind::Paragraph,
                "",
                MAX_NOTES,
            )
            .mentions(notes_sheet)
            .build(),
        );

        fields
            .push(form::disclosure(&mut b.sel, "more", &words::field_more(EN), self.more).build());
        if self.more {
            fields.push(
                form::choice(
                    &mut b.sel,
                    "busy",
                    &words::field_show_as(EN),
                    wire::RoomChoiceStyle::Menu,
                    vec![
                        blocks::option("busy", &words::show_busy(EN), self.busy),
                        blocks::option("free", &words::show_free(EN), !self.busy),
                    ],
                )
                .build(),
            );
            if self.wall_zone().is_some() {
                fields.push(
                    form::item_pick(
                        &mut b.sel,
                        "zone",
                        &words::field_zone(EN),
                        &self
                            .zone_city
                            .map_or_else(|| zones::city(&self.zone), str::to_owned),
                        "",
                    )
                    .value_at_end()
                    .build(),
                );
            }
            fields.push(
                form::choice(
                    &mut b.sel,
                    "travel",
                    &words::field_travel(EN),
                    wire::RoomChoiceStyle::Menu,
                    travel_options(&self.travel),
                )
                .build(),
            );
            let labels = [words::field_join_link(EN), words::field_url(EN)];
            for (name, label) in self.links.iter().zip(labels) {
                fields.push(
                    form::text(
                        &mut b.sel,
                        &mut b.ui.fields,
                        name,
                        &label,
                        wire::RoomTextKind::Url,
                        "",
                        2048,
                    )
                    .hint(&words::join_link_hint(EN))
                    .build(),
                );
            }
        }

        let dirty = self.is_dirty(&b.ui.fields);
        let save = if copying { form::done } else { form::explicit };
        let save_spec = save(
            &mut b.sel,
            Explicit {
                save_label: &if copying {
                    words::quick_add(EN)
                } else {
                    shared::kit_save(EN)
                },
                save: Handler::Tag("form:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("form:cancel".to_owned()),
                save_enabled: true,
                dirty,
                drafted: self.drafted,
            },
        );
        let att_groups: Vec<wire::RoomFieldGroup> = self
            .attachments
            .iter()
            .map(|att| {
                let slot = att.slot;
                let url_f = form::text(
                    &mut b.sel,
                    &mut b.ui.fields,
                    &format!("att_{slot}_url"),
                    &words::field_attachment_url(EN),
                    wire::RoomTextKind::Url,
                    &att.url,
                    2048,
                )
                .build();
                let title_f = form::text(
                    &mut b.sel,
                    &mut b.ui.fields,
                    &format!("att_{slot}_title"),
                    &words::field_attachment_title(EN),
                    wire::RoomTextKind::Line,
                    &att.title,
                    MAX_TEXT,
                )
                .build();
                form::group(
                    &format!("repeat/att/{slot}"),
                    vec![url_f, title_f],
                    Handler::Tag(format!("att:rm:{slot}")),
                    &mut b.sel,
                )
            })
            .collect();
        let att_repeat = form::repeat(
            &mut b.sel,
            "repeat/attachments",
            &words::repeat_attachments(EN),
            att_groups,
            &words::add_attachment(EN),
            Handler::Tag("att:add".to_owned()),
        );
        let second = if copying {
            "location"
        } else if self.recurring_edit {
            "repeat"
        } else {
            "starts"
        };
        form::cards(&mut fields, &[second, "more"]);
        let repeats = if self.more && !copying {
            vec![att_repeat]
        } else {
            Vec::new()
        };
        let form_block = form::ready_to_type(
            form::form(fields, repeats, Save::Explicit(save_spec)),
            self.editing_id.is_none() && self.split_at.is_none() && !copying,
        );
        let title_str = if self.split_at.is_some() {
            words::action_split(EN)
        } else if self.editing_id.is_some() {
            words::edit_event(EN)
        } else if copying {
            words::duplicate_event(EN)
        } else {
            words::add_event(EN)
        };
        additional_blocks.insert(0, form_block);
        if copying {
            additional_blocks.push(blocks::footnote(&words::duplicate_note(EN)));
        }
        room(wire::RoomKind::Editor, &self.key())
            .title(&title_str)
            .ready(additional_blocks)
            .build()
    }

    fn take_words(&mut self, e: &mut Event<'_>, words: &str) {
        let line = super::home_add::one_line(words);
        e.ui.fields.reset("title", line.clone());
        self.on(e, "title", &Input::Text(line));
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(picked) = super::mention::pick(&mut e.ui.fields, "notes", tag) {
            if picked {
                self.notes_changed = true;
                self.save_draft(e);
            }
            return Outcome::default();
        }
        if let Some(picked) = super::mention::pick(&mut e.ui.fields, "location", tag) {
            if picked {
                self.location_changed = true;
                self.save_draft(e);
            }
            return Outcome::default();
        }
        if let Some(outcome) = notify_words::alert_settings(tag) {
            return outcome;
        }
        if tag == "more" {
            if let Input::Flag(on) = input {
                self.more = *on;
            }
            return Outcome::default();
        }
        if let Some(heard) = RepeatSheet::on(&mut self.sheet, e, tag, input) {
            return match heard {
                Heard::Open(outcome) => *outcome,
                Heard::Closed | Heard::Payment(_) => Outcome::default(),
                Heard::Rule(rule, _) => {
                    "custom".clone_into(&mut self.repeat);
                    self.rule = Some(rule);
                    self.repeat_changed = true;
                    self.save_draft(e);
                    Outcome::default()
                }
            };
        }
        if let Some(heard) = AlertSheet::on(&mut self.alert_sheet, e, tag, input) {
            return match heard {
                alert_sheet::Heard::Open(outcome) => *outcome,
                alert_sheet::Heard::Closed => Outcome::default(),
                alert_sheet::Heard::Done(leads) => {
                    if leads != self.alerts {
                        self.alerts = leads;
                        self.reminders_changed = true;
                        self.save_draft(e);
                    }
                    Outcome::default()
                }
            };
        }
        if let Some(heard) = ZoneSheet::on(&mut self.zone_sheet, e, tag, input) {
            if let zone_sheet::Heard::Chosen(zone, city) = heard {
                self.zone = zone;
                self.zone_city = Some(city);
                self.save_draft(e);
            }
            return Outcome::default();
        }
        if self.recurring_edit && matches!(tag, "all_day" | "starts" | "ends") {
            return Outcome::refuse(&words::recurring_time_edit_blocked(EN));
        }
        match tag {
            "all_day" => {
                if let Input::Flag(on) = input {
                    if *on != self.all_day {
                        for (name, default_time) in [("starts", "09:00"), ("ends", "10:00")] {
                            let current = e.ui.fields.value(name).unwrap_or("").to_owned();
                            if let Some(field) = e.ui.fields.get_mut(name) {
                                if *on {
                                    field.set(current.get(..10).unwrap_or(&current));
                                } else if current.len() == 10 {
                                    field.set(format!("{current}T{default_time}"));
                                }
                            }
                        }
                        self.starts_changed = true;
                        self.ends_changed = true;
                        if self.keeps_alerts() {
                            let alerts = alert_sheet::for_timing(&self.alerts, *on);
                            self.reminders_changed |= alerts != self.alerts;
                            self.alerts = alerts;
                        }
                    }
                    self.all_day = *on;
                    self.start_alerts();
                    mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                }
                self.save_draft(e);
                Outcome::default()
            }
            "calendar_id" => {
                if let Input::Option(opt) = input {
                    opt.clone_into(&mut self.calendar_id);
                    self.start_alerts();
                }
                self.save_draft(e);
                Outcome::default()
            }
            "repeat" => {
                if let Input::Option(opt) = input {
                    if opt == "custom" {
                        let start = e.ui.fields.value("starts").unwrap_or("").to_owned();
                        let current = self.chosen_rule();
                        self.sheet = Some(RepeatSheet::open(
                            current.as_deref(),
                            start.get(..10).unwrap_or(&start),
                            &mut e.ui.fields,
                        ));
                    } else {
                        self.repeat_changed = true;
                        opt.clone_into(&mut self.repeat);
                        self.rule = None;
                    }
                }
                self.save_draft(e);
                Outcome::default()
            }
            "alerts" => {
                self.alert_sheet = Some(AlertSheet::open(
                    &self.alerts,
                    self.all_day,
                    &mut e.ui.fields,
                ));
                Outcome::default()
            }
            "zone" => {
                let starts = e.ui.fields.value("starts").unwrap_or("").to_owned();
                let at = self.clock().start(e.door, &starts);
                zone_sheet::show(
                    &mut self.zone_sheet,
                    e,
                    &self.zone,
                    self.zone_city,
                    at.as_deref(),
                )
            }
            "travel" => {
                if let Input::Option(opt) = input {
                    opt.clone_into(&mut self.travel);
                }
                self.save_draft(e);
                Outcome::default()
            }
            "busy" => {
                if let Input::Option(opt) = input {
                    self.busy = opt != "free";
                }
                self.save_draft(e);
                Outcome::default()
            }
            "next:guest/people" => {
                self.guest_page_due = self.guest_search_next.is_some();
                Outcome::default()
            }
            tag if tag.starts_with("guest/person/") => {
                let id = &tag["guest/person/".len()..];
                if let Some((_, title)) = self
                    .guest_results
                    .iter()
                    .find(|(person_id, _)| person_id == id)
                {
                    self.guest_person_id = Some(id.to_owned());
                    self.guest_person_title = Some(title.clone());
                    if let Some(address) = e.ui.fields.get_mut("guest") {
                        address.set(title);
                    }
                    self.save_draft(e);
                }
                Outcome::default()
            }
            "starts" | "ends" => {
                if let Input::Moment(moment) = input {
                    let raw = moment.trim();
                    let value = if self.all_day {
                        raw.get(..10).unwrap_or(raw).to_owned()
                    } else {
                        raw.to_owned()
                    };
                    let valid = if self.all_day {
                        crate::kit::civil::epoch_day_of(&value).is_some()
                    } else if self.original_timing.as_deref() == Some("floating") {
                        centraid_vault::time::zone::parse_wall_iso(&value).is_some()
                    } else {
                        civil::editor_instant(&value, self.wall_zone(), e.door.time_zone())
                            .is_some()
                    };
                    if value.is_empty() && tag == "ends" {
                        if let Some(field) = e.ui.fields.get_mut("ends") {
                            field.set("");
                        }
                        self.ends_changed = true;
                        self.ends_error = None;
                    } else if value.is_empty() || !valid {
                        if tag == "starts" {
                            self.starts_error = Some(shared::date_invalid(EN));
                        } else {
                            self.ends_error = Some(shared::date_invalid(EN));
                        }
                    } else {
                        if tag == "starts" && !self.ends_changed {
                            let old_start = e.ui.fields.value("starts").unwrap_or("").to_owned();
                            let old_end = e.ui.fields.value("ends").unwrap_or("").to_owned();
                            if let Some(end_delta) = temporal_delta_ms(&old_start, &old_end)
                                && temporal_delta_ms(&old_start, &value).is_some()
                                && let Some(field) = e.ui.fields.get_mut("ends")
                            {
                                field.set(centraid_vault::time::recurrence::shift_temporal(
                                    &value, end_delta,
                                ));
                            }
                        }
                        if let Some(field) = e.ui.fields.get_mut(tag) {
                            field.set(&value);
                        }
                        if tag == "starts" {
                            self.starts_changed = true;
                            self.starts_error = None;
                        } else {
                            self.ends_changed = true;
                            self.ends_error = None;
                        }
                        mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                    }
                }
                self.save_draft(e);
                Outcome::default()
            }
            "title" | "location" | "url" | "conference_url" | "guest" | "notes" => {
                match tag {
                    "location" => self.location_changed = true,
                    "url" => self.url_changed = true,
                    "conference_url" => self.conference_url_changed = true,
                    "notes" => self.notes_changed = true,
                    "guest" => {
                        self.guest_person_id = None;
                        self.guest_person_title = None;
                    }
                    _ => {}
                }
                self.save_draft(e);
                Outcome::default()
            }
            "att:add" => {
                let slot = self.next_att_slot;
                self.next_att_slot += 1;
                self.attachments.push(AttachmentDraft {
                    slot,
                    url: String::new(),
                    title: String::new(),
                    media_type: None,
                });
                self.attachments_changed = true;
                Outcome::default()
            }
            tag if tag.starts_with("att:rm:") => {
                if let Ok(slot) = tag["att:rm:".len()..].parse::<usize>()
                    && let Some(pos) = self.attachments.iter().position(|a| a.slot == slot)
                {
                    self.attachments.remove(pos);
                    self.attachments_changed = true;
                }
                Outcome::default()
            }
            tag if tag.starts_with("att_") => {
                self.attachments_changed = true;
                Outcome::default()
            }
            "form:cancel" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "form:save" => {
                let title = e.ui.fields.value("title").unwrap_or("").trim().to_owned();
                let raw_starts = e.ui.fields.value("starts").unwrap_or("").trim().to_owned();
                let raw_ends = e.ui.fields.value("ends").unwrap_or("").trim().to_owned();
                if title.is_empty() {
                    self.title_error = Some(words::error_title_required(EN));
                    return Outcome::default();
                }
                self.title_error = None;
                if raw_starts.is_empty() && self.editing_id.is_none() {
                    self.starts_error = Some(words::error_starts_required(EN));
                    return Outcome::default();
                }
                let wall_zone = self.wall_zone().map(str::to_owned);
                let valid_timing = |raw: &str| {
                    if self.all_day {
                        crate::kit::civil::epoch_day_of(raw.get(..10).unwrap_or(raw)).is_some()
                    } else if self.original_timing.as_deref() == Some("floating") {
                        centraid_vault::time::zone::parse_wall_iso(raw).is_some()
                    } else {
                        civil::editor_instant(raw, wall_zone.as_deref(), e.door.time_zone())
                            .is_some()
                    }
                };
                if !raw_starts.is_empty() && !valid_timing(&raw_starts) {
                    self.starts_error = Some(shared::date_invalid(EN));
                    return Outcome::default();
                }
                self.starts_error = None;
                if !raw_ends.is_empty() && !valid_timing(&raw_ends) {
                    self.ends_error = Some(shared::date_invalid(EN));
                    return Outcome::default();
                }
                self.ends_error = None;
                let mut payload = Map::new();
                payload.insert("title".to_owned(), Value::String(title));
                let zone_changed = self.wall_zone().is_some()
                    && self.original_timing.as_deref() == Some("zoned")
                    && self.original_zone.as_deref() != Some(self.zone.as_str());
                let time_changed = self.editing_id.is_none()
                    || self.starts_changed
                    || self.ends_changed
                    || zone_changed
                    || (self.original_timing.as_deref() == Some("all-day")) != self.all_day;
                if time_changed {
                    mind_order(&e.ui.fields, self.all_day, &mut self.ends_error);
                    if self.ends_error.is_some() {
                        return Outcome::default();
                    }
                    if self.all_day {
                        payload.insert(
                            "starts".to_owned(),
                            Value::String(raw_starts.get(..10).unwrap_or(&raw_starts).to_owned()),
                        );
                        payload.insert("timing".to_owned(), Value::String("all-day".to_owned()));
                        if raw_ends.is_empty() {
                            if self.editing_id.is_some() {
                                payload.insert("ends".to_owned(), Value::Null);
                            }
                        } else {
                            payload.insert(
                                "ends".to_owned(),
                                Value::String(raw_ends.get(..10).unwrap_or(&raw_ends).to_owned()),
                            );
                        }
                        if self.original_timing.as_deref() == Some("zoned") {
                            payload.insert("zone".to_owned(), Value::Null);
                        }
                    } else if self.original_timing.as_deref() == Some("floating") {
                        payload.insert("starts".to_owned(), Value::String(raw_starts.clone()));
                        payload.insert("timing".to_owned(), Value::String("floating".to_owned()));
                        if raw_ends.is_empty() {
                            if self.editing_id.is_some() {
                                payload.insert("ends".to_owned(), Value::Null);
                            }
                        } else {
                            payload.insert("ends".to_owned(), Value::String(raw_ends.clone()));
                        }
                    } else {
                        let zone_name = self
                            .wall_zone()
                            .map(str::to_owned)
                            .or_else(|| e.door.time_zone().map(|zone| zone.name().to_owned()))
                            .unwrap_or_else(|| "Etc/UTC".to_owned());
                        let clock = EventClock {
                            zone: Some(&zone_name),
                            ..self.clock()
                        };
                        let Some(starts) = clock.start(e.door, &raw_starts) else {
                            return Outcome::refuse(&shared::date_invalid(EN));
                        };
                        payload.insert("timing".to_owned(), Value::String("zoned".to_owned()));
                        payload.insert("zone".to_owned(), Value::String(zone_name.clone()));
                        if raw_ends.is_empty() {
                            if self.editing_id.is_some() {
                                payload.insert("ends".to_owned(), Value::Null);
                            }
                        } else {
                            let Some(ends) = clock.end(e.door, &starts, &raw_ends) else {
                                return Outcome::refuse(&shared::date_invalid(EN));
                            };
                            payload.insert("ends".to_owned(), Value::String(ends));
                        }
                        payload.insert("starts".to_owned(), Value::String(starts));
                    }
                }
                let loc = e.ui.fields.value("location").unwrap_or("").trim();
                if self.editing_id.is_none() && !loc.is_empty() {
                    payload.insert("location".to_owned(), Value::String(loc.to_owned()));
                } else if self.location_changed {
                    payload.insert(
                        "location".to_owned(),
                        if loc.is_empty() {
                            Value::Null
                        } else {
                            Value::String(loc.to_owned())
                        },
                    );
                }
                if let Some(Copying {
                    place: Some((place, lat, lon)),
                    ..
                }) = &self.copying
                    && place.trim() == loc
                {
                    payload.insert("lat".to_owned(), json!(lat));
                    payload.insert("lon".to_owned(), json!(lon));
                }
                let url = e.ui.fields.value("url").unwrap_or("").trim();
                if self.editing_id.is_none() && !url.is_empty() {
                    payload.insert("url".to_owned(), Value::String(url.to_owned()));
                } else if self.url_changed {
                    payload.insert(
                        "url".to_owned(),
                        if url.is_empty() {
                            Value::Null
                        } else {
                            Value::String(url.to_owned())
                        },
                    );
                }
                let conf = e.ui.fields.value("conference_url").unwrap_or("").trim();
                if self.editing_id.is_none() && !conf.is_empty() {
                    payload.insert("conference_url".to_owned(), Value::String(conf.to_owned()));
                } else if self.conference_url_changed {
                    payload.insert(
                        "conference_url".to_owned(),
                        if conf.is_empty() {
                            Value::Null
                        } else {
                            Value::String(conf.to_owned())
                        },
                    );
                }
                if self.editing_id.is_none() || self.attachments_changed {
                    let atts: Vec<Value> = self
                        .attachments
                        .iter()
                        .filter_map(|att| {
                            let url =
                                e.ui.fields
                                    .value(&format!("att_{}_url", att.slot))
                                    .unwrap_or(att.url.as_str())
                                    .trim();
                            if url.is_empty() {
                                return None;
                            }
                            let title =
                                e.ui.fields
                                    .value(&format!("att_{}_title", att.slot))
                                    .unwrap_or(att.title.as_str())
                                    .trim();
                            let mut obj = json!({ "url": url });
                            if !title.is_empty() {
                                obj["title"] = Value::String(title.to_owned());
                            }
                            if let Some(mt) = &att.media_type {
                                obj["media_type"] = Value::String(mt.clone());
                            }
                            Some(obj)
                        })
                        .collect();
                    if self.editing_id.is_some() || !atts.is_empty() {
                        payload.insert("attachments".to_owned(), Value::Array(atts));
                    }
                }
                payload.insert(
                    "mentions".to_owned(),
                    e.ui.fields.pins_of(&["notes", "location"]),
                );
                let notes = e.ui.fields.value("notes").unwrap_or("").trim();
                if self.editing_id.is_none() && !notes.is_empty() {
                    payload.insert("description".to_owned(), Value::String(notes.to_owned()));
                } else if self.notes_changed {
                    payload.insert(
                        "description".to_owned(),
                        if notes.is_empty() {
                            Value::Null
                        } else {
                            Value::String(notes.to_owned())
                        },
                    );
                }
                let rule = self.chosen_rule();
                if self.editing_id.is_none() {
                    if let Some(rule) = rule {
                        payload.insert("rule".to_owned(), Value::String(rule));
                    }
                } else if self.repeat_changed && rule != self.original_rule {
                    payload.insert("rule".to_owned(), rule.map_or(Value::Null, Value::String));
                }
                let leads = &self.alerts;
                if self.editing_id.is_none() {
                    payload.insert("reminders".to_owned(), json!(leads));
                } else if self.reminders_changed {
                    payload.insert(
                        "reminders".to_owned(),
                        if leads.is_empty() {
                            Value::Null
                        } else {
                            json!(leads)
                        },
                    );
                }
                if self.editing_id.is_none() || self.busy != self.original_busy {
                    payload.insert("busy".to_owned(), Value::Bool(self.busy));
                }
                let travel = self.travel.parse::<i64>().ok();
                if self.editing_id.is_none() {
                    if let Some(minutes) = travel {
                        payload.insert("travel_min".to_owned(), json!(minutes));
                    }
                } else if travel != self.original_travel {
                    payload.insert(
                        "travel_min".to_owned(),
                        travel.map_or(Value::Null, |m| json!(m)),
                    );
                }

                let action_name = if let Some(id) = &self.editing_id {
                    let Some(expected_rev) = self.expected_rev else {
                        return Outcome::refuse(&shared::read_failed(EN));
                    };
                    payload.insert("id".to_owned(), Value::String(id.clone()));
                    payload.insert("expected_rev".to_owned(), json!(expected_rev));
                    if let Some(day) = &self.split_at {
                        payload.insert("original_start".to_owned(), json!(day));
                        "event.split"
                    } else {
                        "event.edit"
                    }
                } else {
                    if !self.calendar_id.is_empty() {
                        payload.insert(
                            "calendar_id".to_owned(),
                            Value::String(self.calendar_id.clone()),
                        );
                    }
                    let guest = e.ui.fields.value("guest").unwrap_or("").trim();
                    if let Some(person_id) = self.guest_person_id.as_deref() {
                        payload.insert("guests".to_owned(), json!([{ "person_id": person_id }]));
                    } else if !guest.is_empty() {
                        payload.insert("guests".to_owned(), json!([{ "address": guest }]));
                    }
                    "event.propose"
                };

                if !self.alerts.is_empty() {
                    e.door.want_alerts();
                }
                match e.door.act(&Act::new(action_name, Value::Object(payload))) {
                    Ok(done) if done.supersedes_undo => {
                        self.clear_draft(e.door);
                        let mut hidden = hidden_calendars(e.door);
                        if self.editing_id.is_none() && hidden.remove(&self.calendar_id) {
                            save_hidden(e.door, &hidden);
                        }
                        // The day the page under this one shows is on another event now.
                        let nav = match (&self.split_at, &self.editing_id) {
                            (Some(_), Some(id)) => super::screen::Nav::Leave(id.clone()),
                            _ => super::screen::Nav::Pop,
                        };
                        Outcome {
                            nav,
                            status: Some(super::screen::Status {
                                sentence: done.sentence,
                                undo: done.undo,
                                refused: false,
                                seq: 0,
                            }),
                            ..Outcome::default()
                        }
                    }
                    Ok(_) => {
                        self.clear_draft(e.door);
                        Outcome::pop()
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

fn choice_to_rule(choice: &str) -> Option<&'static str> {
    match choice {
        "daily" => Some("FREQ=DAILY"),
        "weekly" => Some("FREQ=WEEKLY"),
        "monthly" => Some("FREQ=MONTHLY"),
        "yearly" => Some("FREQ=YEARLY"),
        _ => None,
    }
}

fn rule_to_choice(rule: Option<&str>) -> &'static str {
    match rule {
        Some("FREQ=DAILY") => "daily",
        Some("FREQ=WEEKLY") => "weekly",
        Some("FREQ=MONTHLY") => "monthly",
        Some("FREQ=YEARLY") => "yearly",
        Some(_) => "custom",
        _ => "none",
    }
}

#[derive(Default)]
struct ImportIcsRoom {
    error: Option<String>,
    /// The chosen file, read and checked but not yet saved.
    file: Option<IcsFile>,
}

struct IcsFile {
    name: String,
    events: Vec<Value>,
    rejected: usize,
}

impl RoomScreen for ImportIcsRoom {
    fn key(&self) -> String {
        IMPORT_ICS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut content = Vec::new();
        if let Some(error) = &self.error {
            content.push(blocks::prose(error));
        }
        let mut choose = blocks::action(
            &mut b.sel,
            "ics/choose-file",
            &if self.file.is_some() {
                words::ics_choose_another(EN)
            } else {
                words::ics_choose_file(EN)
            },
            "",
            Handler::Tag("ics:choose-file".to_owned()),
        );
        let mut actions = Vec::new();
        let subtitle = self.file.as_ref().map(|file| file.name.clone());
        if let Some(file) = &self.file {
            let (mut fresh, mut repeating, mut held) = (0_u64, 0_u64, 0_u64);
            for event in &file.events {
                let uid = event
                    .get("uid")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let seen = b.run(
                    &reads::ICS_SEEN,
                    &Args::new().text("key", centraid_vault::commands::event::ics_uid_key(uid)),
                );
                let seen = match seen {
                    Ok(answer) => answer.rows.first().copied().unwrap_or(0) > 0,
                    Err(error) => {
                        return room(wire::RoomKind::PushedPage, IMPORT_ICS)
                            .title(&words::more_import_ics(EN))
                            .back(&mut b.sel, &words::app_title(EN))
                            .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                if seen {
                    held += 1;
                } else {
                    fresh += 1;
                    repeating += u64::from(event.get("rule").is_some_and(|rule| !rule.is_null()));
                }
            }
            let count = |label: String, value: u64| {
                blocks::fact(&label, &value.to_string(), wire::RoomFactKind::Text)
            };
            let mut facts = vec![
                count(words::ics_events(EN), fresh),
                count(words::ics_repeating(EN), repeating),
                count(words::ics_already_here(EN), held),
            ];
            if file.rejected > 0 {
                facts.push(count(words::ics_skipped(EN), file.rejected as u64));
            }
            let heading = if fresh == 0 {
                words::ics_none_ready(EN)
            } else {
                words::ics_ready(EN)
            };
            content.push(
                blocks::section(&mut b.sel, "section/ready", &heading)
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .block(blocks::inline_facts(facts))
                    .into_block(),
            );
            if fresh == 0 {
                if file.rejected == 0 {
                    content.push(blocks::quiet(&words::ics_nothing_new(EN)));
                }
            } else {
                let mut import = blocks::action(
                    &mut b.sel,
                    "ics/import",
                    &words::ics_import_count(EN, fresh),
                    "",
                    Handler::Tag("ics:import".to_owned()),
                );
                import.primary = true;
                actions.push(import);
            }
            choose.link = true;
        } else {
            choose.primary = true;
        }
        actions.push(choose);
        content.push(blocks::action_stack(actions));
        let mut frame = room(wire::RoomKind::PushedPage, IMPORT_ICS)
            .title(&words::more_import_ics(EN))
            .back(&mut b.sel, &words::app_title(EN));
        if let Some(name) = &subtitle {
            frame = frame.subtitle(name);
        }
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "ics:choose-file" => Outcome::effect(
                "import:ics:file-result",
                wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                    types: vec!["text/calendar".to_owned(), "ics".to_owned()],
                    multiple: false,
                    temporary: false,
                }),
            ),
            "import:ics:file-result" => {
                let Input::Effect(result) = input else {
                    return Outcome::default();
                };
                match result.outcome.as_ref() {
                    Some(wire::shell_effect_result::Outcome::Failed(failed))
                        if failed.cancelled => {}
                    Some(wire::shell_effect_result::Outcome::Picked(picked)) => {
                        match self.read_file(e, picked) {
                            Ok(file) => {
                                self.error = None;
                                self.file = Some(file);
                            }
                            Err(sentence) => {
                                self.file = None;
                                self.error = Some(sentence);
                            }
                        }
                    }
                    _ => {
                        self.file = None;
                        self.error = Some(words::error_ics_invalid(EN));
                    }
                }
                Outcome::default()
            }
            "ics:import" => self.import(e),
            _ => Outcome::default(),
        }
    }
}

impl ImportIcsRoom {
    fn read_file(&self, e: &mut Event<'_>, picked: &wire::ShellPicked) -> Result<IcsFile, String> {
        let invalid = || words::error_ics_invalid(EN);
        let file = picked.items.first().ok_or_else(invalid)?;
        let staged = file.stage_handle.as_ref().ok_or_else(invalid)?;
        let bytes = e
            .door
            .held_bytes(&staged.content_hash, MAX_ICS as u64)
            .map_err(|_| invalid())?;
        let raw = String::from_utf8(bytes).map_err(|_| invalid())?;
        let parsed = centraid_core::device::inbox::parse_ics_calendar(&raw);
        if parsed
            .method
            .as_deref()
            .is_some_and(|method| !method.eq_ignore_ascii_case("PUBLISH"))
            || parsed.unsupported_recurrence_id_count > 0
            || parsed.invalid_event_count > 0
            || parsed.duplicate_uid_count > 0
        {
            return Err(invalid());
        }
        if parsed.events.is_empty() {
            return Err(words::error_ics_empty(EN));
        }
        let preview = e
            .door
            .command_result(
                "event.import_ics",
                &json!({
                    "events": parsed.events,
                    "arrived_via": "ics",
                    "arrived_label": words::origin_ics(EN),
                    "dry_run": true,
                }),
            )
            .map_err(|_| invalid())?;
        let readable: std::collections::BTreeSet<usize> =
            serde_json::from_value(preview["readable"].clone()).map_err(|_| invalid())?;
        let total = parsed.events.len();
        let events: Vec<_> = parsed
            .events
            .into_iter()
            .enumerate()
            .filter_map(|(i, event)| readable.contains(&(i + 1)).then_some(event))
            .collect();
        Ok(IcsFile {
            name: file.name.clone(),
            rejected: total - events.len(),
            events,
        })
    }

    fn import(&mut self, e: &mut Event<'_>) -> Outcome {
        let Some(file) = &self.file else {
            return Outcome::default();
        };
        let event_count = file.events.len() as u64;
        let input = json!({
            "events": file.events,
            "rejected": file.rejected,
            "arrived_via": "ics",
            "arrived_label": words::origin_ics(EN),
        });
        let done = match e.door.act(&Act::new("event.import_ics", input)) {
            Ok(done) => done,
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        let number = |name: &str| {
            done.output
                .as_ref()
                .and_then(|output| output.get(name))
                .and_then(Value::as_u64)
        };
        let imported = number("imported").unwrap_or(event_count);
        let skipped = number("skipped").unwrap_or(0);
        let sentence = if skipped == 0 {
            words::status_ics_imported(EN, imported)
        } else {
            fill(
                &words::status_ics_import_summary(EN),
                &[
                    ("imported", &imported.to_string()),
                    ("skipped", &skipped.to_string()),
                ],
            )
        };
        Outcome {
            nav: super::screen::Nav::Pop,
            status: Some(super::screen::Status {
                sentence,
                undo: done.undo,
                refused: false,
                seq: 0,
            }),
            ..Outcome::default()
        }
    }
}

/// A `mailto:` to an invite's organizer, the event's title as its subject. `None` for an address
/// that is not one mailbox.
fn mailto(address: &str, title: &str) -> Option<String> {
    let address = address.trim();
    let address = address
        .strip_prefix("mailto:")
        .or_else(|| address.strip_prefix("MAILTO:"))
        .unwrap_or(address);
    let (user, host) = address.split_once('@')?;
    if user.is_empty()
        || !host.contains('.')
        || address
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '&' | '#' | '/' | '<' | '>'))
    {
        return None;
    }
    let subject = percent_encode(title);
    Some(if subject.is_empty() {
        format!("mailto:{address}")
    } else {
        format!("mailto:{address}?subject={subject}")
    })
}

/// Seconds between 1970-01-01 and 2001-01-01, the epoch of iOS's `calshow:` addresses.
const CALSHOW_EPOCH_UNIX_SECONDS: i64 = 978_307_200;

/// The instant the event, or the occurrence being shown, starts at. `None` when the start does
/// not resolve.
fn occurrence_start_ms(door: &dyn Door, event: &reads::EventDetail) -> Option<i64> {
    use centraid_vault::time::recurrence::parse_instant_ms;
    match event.timing.as_str() {
        "zoned" => parse_instant_ms(&event.starts),
        "all-day" => parse_instant_ms(&door.day_start(event.starts.get(..10)?)),
        _ => parse_instant_ms(&door.resolve_wall_time(&event.starts).ok()?.instant),
    }
}

pub(super) fn directions_url(
    platform: &str,
    location: Option<&str>,
    coordinates: Option<(f64, f64)>,
) -> Option<String> {
    let destination = match location.map(str::trim) {
        Some(text) if text.is_empty() || text.contains("://") => return None,
        Some(text) => text.to_owned(),
        None => {
            let (lat, lon) = coordinates?;
            (lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| format!("{lat},{lon}"))?
        }
    };
    let base = match platform {
        "ios" => "https://maps.apple.com/?daddr=",
        "android" => "https://www.google.com/maps/dir/?api=1&destination=",
        _ => return None,
    };
    Some(format!("{base}{}", percent_encode(&destination)))
}

/// Where the phone's own Calendar opens an event the phone stated. iOS cannot open one event, so
/// it opens the day the occurrence starts on. Android opens the event by its row id, which a
/// `local:` source id carries; for a `uid:` one the address names the event's iCalendar UID and
/// the shell finds the row. `None` for any other platform or source id.
fn phone_calendar_url(platform: &str, external_id: &str, start_ms: i64) -> Option<String> {
    match platform {
        "ios" => Some(format!(
            "calshow:{}",
            start_ms.div_euclid(1000) - CALSHOW_EPOCH_UNIX_SECONDS
        )),
        "android" => {
            if let Some(row) = external_id.strip_prefix("local:") {
                (!row.is_empty() && row.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| format!("content://com.android.calendar/events/{row}"))
            } else {
                let uid = external_id
                    .strip_prefix("uid:")
                    .filter(|uid| !uid.is_empty())?;
                Some(format!(
                    "content://com.android.calendar/events?uid={}",
                    percent_encode(uid)
                ))
            }
        }
        _ => None,
    }
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod occurrence_time_tests {
    use super::{Act, Door, Refused, event_segment, inherited_occurrence_end};
    use crate::room::door::Done;
    use centraid_domain::apps::calendar::EventSummary;

    #[test]
    fn week_overflow_counts_only_hidden_all_day_items() {
        use super::{all_day_beyond_two, wire};
        let all_day = wire::RoomCalendarItem {
            all_day: true,
            ..Default::default()
        };
        let mut items = vec![
            all_day.clone(),
            wire::RoomCalendarItem::default(),
            all_day.clone(),
        ];
        assert_eq!(all_day_beyond_two(&items), 0);
        items.push(all_day);
        assert_eq!(all_day_beyond_two(&items), 1);
    }

    #[test]
    fn suggested_event_times_respect_local_time_and_explicit_choices() {
        use super::suggested_times;
        let now = "2026-12-31T14:46:00";
        let day = "2026-12-31";
        assert_eq!(
            suggested_times(day, now, None, false),
            ("2026-12-31T15:00".into(), "2026-12-31T16:00".into())
        );
        assert_eq!(
            suggested_times(day, now, Some(510), false).0,
            "2026-12-31T08:30"
        );
        assert_eq!(
            suggested_times(day, now, Some(1410), false).1,
            "2027-01-01T00:30"
        );
        assert_eq!(
            suggested_times(day, "2026-12-31T23:50", None, false).0,
            "2027-01-01T00:00"
        );
        assert_eq!(
            suggested_times("2027-01-02", now, None, false).0,
            "2027-01-02T09:00"
        );
        assert_eq!(
            suggested_times(day, now, None, true),
            (day.into(), day.into())
        );
    }

    struct MemberUtcDoor;

    impl Door for MemberUtcDoor {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _act: &Act) -> Result<Done, Refused> {
            Err(Refused("unused in display test".to_owned()))
        }

        fn undo(&self) -> Result<Done, Refused> {
            Err(Refused("unused in display test".to_owned()))
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn time_zone(&self) -> Option<centraid_vault::time::FireZone> {
            centraid_vault::time::FireZone::named("Etc/UTC").ok()
        }
    }

    #[test]
    fn inherited_duration_preserves_all_day_spans_and_floating_wall_time() {
        assert_eq!(
            inherited_occurrence_end("2026-06-22", "2026-06-01", Some("2026-06-04")).as_deref(),
            Some("2026-06-25")
        );
        assert_eq!(
            inherited_occurrence_end(
                "2026-07-06T10:00",
                "2026-06-01T09:15",
                Some("2026-06-01T11:45")
            )
            .as_deref(),
            Some("2026-07-06T12:30")
        );
    }

    #[test]
    fn inherited_zoned_duration_uses_elapsed_time_across_dst() {
        assert_eq!(
            inherited_occurrence_end(
                "2026-03-15T06:30:00.000Z",
                "2026-03-08T06:30:00.000Z",
                Some("2026-03-08T07:30:00.000Z")
            )
            .as_deref(),
            Some("2026-03-15T07:30:00.000Z")
        );
    }

    #[test]
    fn missing_series_end_stays_missing_and_zoned_display_uses_event_zone() {
        assert_eq!(
            inherited_occurrence_end("2026-07-06T10:00", "2026-06-01T09:15", None),
            None
        );
        assert_eq!(
            crate::kit::civil::editor_wall(
                "2026-11-01T05:30:00.000Z",
                "zoned",
                Some("America/New_York"),
                None
            )
            .as_deref(),
            Some("2026-11-01T01:30")
        );
    }

    #[test]
    fn calendar_grid_uses_member_zone_for_event_day_and_segment() {
        let event = EventSummary {
            id: "event-cross-zone".to_owned(),
            title: "Member-zone event".to_owned(),
            calendar_id: None,
            starts: "2026-06-18T02:00:00.000Z".to_owned(),
            ends: Some("2026-06-18T03:00:00.000Z".to_owned()),
            timing: "zoned".to_owned(),
            zone: Some("America/Los_Angeles".to_owned()),
            rule: None,
            status: "confirmed".to_owned(),
            busy: true,
            location: None,
            starred_at: None,
        };

        assert_eq!(
            event_segment(&event, "2026-06-18", &MemberUtcDoor),
            Some((120, 180, "02:00".to_owned(), false))
        );
    }
}

#[cfg(test)]
mod day_alert_tests {
    use super::{EventForm, event_lead};
    use crate::kit::civil::HourCycle::{H12, H24};
    use crate::room::door::CycleDoor;

    #[test]
    fn an_all_day_alert_sounds_on_the_day_and_a_new_event_has_none_until_one_is_chosen() {
        assert_eq!(event_lead(&CycleDoor(H24), 0, true), "On the day, 09:00");
        assert_eq!(event_lead(&CycleDoor(H12), 0, true), "On the day, 9:00 AM");
        assert_eq!(event_lead(&CycleDoor(H24), 10, true), "On the day, 08:50");
        assert_eq!(
            event_lead(&CycleDoor(H12), 1440, true),
            "The day before, 9:00 AM"
        );
        assert_eq!(
            event_lead(&CycleDoor(H24), 600, true),
            "The day before, 23:00"
        );
        assert_eq!(event_lead(&CycleDoor(H24), 0, false), "At the start");
        assert!(EventForm::new_event(None).alerts.is_empty());
    }
}

#[cfg(test)]
mod phone_calendar_url_tests {
    use super::{directions_url, phone_calendar_url};

    #[test]
    fn directions_only_hand_off_the_destination_as_a_single_parameter() {
        let text = Some(" 5 São + Co #2 & Gate=3 ");
        assert_eq!(
            directions_url("android", text, None).as_deref(),
            Some(
                "https://www.google.com/maps/dir/?api=1&destination=5%20S%C3%A3o%20%2B%20Co%20%232%20%26%20Gate%3D3"
            )
        );
        assert_eq!(
            directions_url("ios", text, None).as_deref(),
            Some("https://maps.apple.com/?daddr=5%20S%C3%A3o%20%2B%20Co%20%232%20%26%20Gate%3D3")
        );
        assert_eq!(
            directions_url("ios", None, Some((12.8, -80.7))).as_deref(),
            Some("https://maps.apple.com/?daddr=12.8%2C-80.7")
        );
        assert_eq!(directions_url("android", Some("   "), None), None);
        assert_eq!(directions_url("ios", Some(""), Some((12.0, 77.0))), None);
        assert_eq!(
            directions_url("ios", Some("https://meet.example/a"), None),
            None
        );
        assert_eq!(directions_url("ios", None, Some((92.0, 0.0))), None);
        assert_eq!(directions_url("", text, None), None);
    }

    #[test]
    fn ios_opens_the_day_by_seconds_since_2001() {
        assert_eq!(
            phone_calendar_url("ios", "ABC#1", 978_307_200_000).as_deref(),
            Some("calshow:0")
        );
        assert_eq!(
            phone_calendar_url("ios", "ABC", 1_781_532_000_000).as_deref(),
            Some("calshow:803224800")
        );
        assert_eq!(
            phone_calendar_url("ios", "ABC", 978_307_199_000).as_deref(),
            Some("calshow:-1")
        );
    }

    #[test]
    fn android_opens_the_event_by_its_row_id() {
        assert_eq!(
            phone_calendar_url("android", "local:42", 0).as_deref(),
            Some("content://com.android.calendar/events/42")
        );
        assert_eq!(phone_calendar_url("android", "local:", 0), None);
        assert_eq!(phone_calendar_url("android", "local:4/../x", 0), None);
        assert_eq!(phone_calendar_url("android", "other:abc", 0), None);
        assert_eq!(phone_calendar_url("android", "uid:", 0), None);
    }

    #[test]
    fn android_names_a_uid_event_for_the_shell_to_find() {
        assert_eq!(
            phone_calendar_url("android", "uid:a b&c@x.org", 0).as_deref(),
            Some("content://com.android.calendar/events?uid=a%20b%26c%40x.org")
        );
    }

    #[test]
    fn an_unknown_platform_has_no_address() {
        assert_eq!(phone_calendar_url("", "local:42", 0), None);
    }
}
