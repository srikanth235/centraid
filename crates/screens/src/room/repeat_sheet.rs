use centraid_api_proto::core_v1 as wire;

use super::blocks;
use super::calendar::{parse_ymd, shift_month};
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::Handler;
use crate::kit::civil::ymd_to_days;
use crate::strings::{Locale, calendar as words, fill, shared};

const EN: Locale = Locale::En;

/// The Custom repeat sheet an event and a reminder share. Every, the end date and the count live in
/// the form's own fields.
pub(super) struct RepeatSheet {
    freq: String,
    /// `BYDAY` tokens in the board's Monday-first order.
    weekdays: Vec<&'static str>,
    ends: String,
    touched: bool,
}

/// What a tag did to the open sheet.
pub(super) enum Heard {
    /// The sheet stays; the outcome says anything there is to say.
    Open(Outcome),
    Closed,
    /// Done, with the rule to keep.
    Rule(String),
}

/// The sheet's two numbers, each with the most it takes.
const INTERVAL: (&str, i64) = ("interval", 999);
const COUNT: (&str, i64) = ("count", 9999);

/// What is wrong with the number typed in one of them.
fn number_error(fields: &super::field::Fields, (name, most): (&str, i64)) -> Option<String> {
    let typed = fields.value(name).unwrap_or("").trim();
    let fits = typed
        .parse::<i64>()
        .is_ok_and(|number| (1..=most).contains(&number));
    (!fits && !typed.is_empty())
        .then(|| fill(&words::number_between(EN), &[("most", &most.to_string())]))
}

/// The weekday chips, Monday first, as `BYDAY` tokens.
const WEEKDAY_TOKENS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

impl RepeatSheet {
    /// The sheet over `rule`, or a weekly repeat on the start's weekday when there is none.
    pub(super) fn open(
        rule: Option<&str>,
        start_day: &str,
        fields: &mut super::field::Fields,
    ) -> Self {
        use centraid_vault::time::rrule::Freq;
        let parsed = rule.and_then(centraid_vault::time::rrule::parse);
        let start_token = parse_ymd(start_day).map(|(y, m, d)| {
            WEEKDAY_TOKENS[usize::try_from((ymd_to_days(y, m, d) + 3).rem_euclid(7)).unwrap_or(0)]
        });
        let (freq, interval, weekdays, ends) = match &parsed {
            Some(rule) => {
                let freq = match rule.freq {
                    Freq::Daily => "daily",
                    Freq::Weekly => "weekly",
                    Freq::Monthly => "monthly",
                    Freq::Yearly => "yearly",
                };
                let weekdays = WEEKDAY_TOKENS
                    .iter()
                    .copied()
                    .filter(|token| {
                        rule.by_day
                            .iter()
                            .any(|day| day.ordinal.is_none() && day.token() == *token)
                    })
                    .collect();
                if let Some(until) = rule.until.as_deref().filter(|u| u.len() >= 8) {
                    fields.reset(
                        "until",
                        format!("{}-{}-{}", &until[0..4], &until[4..6], &until[6..8]),
                    );
                }
                if let Some(count) = rule.count {
                    fields.reset("count", count.to_string());
                }
                let ends = if rule.count.is_some() {
                    "after"
                } else if rule.until.is_some() {
                    "on"
                } else {
                    "never"
                };
                (freq, rule.interval, weekdays, ends)
            }
            None => ("weekly", 1, start_token.into_iter().collect(), "never"),
        };
        fields.reset("interval", interval.to_string());
        if fields.value("until").unwrap_or("").is_empty()
            && let Some((_, _, day)) = parse_ymd(start_day)
        {
            fields.reset("until", shift_month(start_day, 1, day));
        }
        if fields.value("count").unwrap_or("").is_empty() {
            fields.reset("count", "10");
        }
        Self {
            freq: freq.to_owned(),
            weekdays,
            ends: ends.to_owned(),
            // With no rule yet, the opening weekly choice is itself what Done keeps.
            touched: rule.is_none(),
        }
    }

    /// The rule the sheet stands for, or `None` while a number in it does not read.
    fn rule(&self, fields: &super::field::Fields) -> Option<String> {
        use centraid_vault::time::rrule::{DAY_TOKENS, DayRule, Freq, ParsedRrule};
        let number = |(name, most): (&str, i64)| {
            fields
                .value(name)
                .and_then(|text| text.trim().parse::<i64>().ok())
                .filter(|n| (1..=most).contains(n))
        };
        let freq = match self.freq.as_str() {
            "daily" => Freq::Daily,
            "monthly" => Freq::Monthly,
            "yearly" => Freq::Yearly,
            _ => Freq::Weekly,
        };
        let by_day = if freq == Freq::Weekly {
            self.weekdays
                .iter()
                .filter_map(|token| DAY_TOKENS.iter().position(|day| day == token))
                .map(|day| DayRule {
                    ordinal: None,
                    day: u8::try_from(day).unwrap_or(0),
                })
                .collect()
        } else {
            Vec::new()
        };
        let (count, until) = match self.ends.as_str() {
            "after" => (Some(number(COUNT)?), None),
            "on" => {
                let day = fields.value("until").unwrap_or("");
                crate::kit::civil::epoch_day_of(day)?;
                (None, Some(day.replace('-', "")))
            }
            _ => (None, None),
        };
        Some(
            ParsedRrule {
                freq,
                interval: number(INTERVAL)?,
                count,
                until,
                wkst: None,
                by_day,
                by_month_day: Vec::new(),
                by_month: Vec::new(),
                by_year_day: Vec::new(),
                by_week_no: Vec::new(),
                by_set_pos: Vec::new(),
            }
            .to_canonical(),
        )
    }

    pub(super) fn room(&self, b: &mut Build<'_>, key: &str) -> wire::Room {
        let interval =
            b.ui.fields
                .value("interval")
                .and_then(|text| text.trim().parse::<u64>().ok())
                .unwrap_or(1);
        let unit = match self.freq.as_str() {
            "daily" => words::unit_days(EN, interval),
            "monthly" => words::unit_months(EN, interval),
            "yearly" => words::unit_years(EN, interval),
            _ => words::unit_weeks(EN, interval),
        };
        let freq = form::choice(
            &mut b.sel,
            "freq",
            &words::field_frequency(EN),
            wire::RoomChoiceStyle::Segmented,
            [
                ("daily", words::repeat_daily(EN)),
                ("weekly", words::repeat_weekly(EN)),
                ("monthly", words::repeat_monthly(EN)),
                ("yearly", words::repeat_yearly(EN)),
            ]
            .iter()
            .map(|(code, label)| blocks::option(code, label, self.freq == *code))
            .collect(),
        );
        let mut every = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "interval",
            &words::field_every(EN),
            wire::RoomTextKind::Number,
            "",
            6,
        )
        .suffix(&unit);
        if let Some(error) = number_error(&b.ui.fields, INTERVAL) {
            every = every.error(&error);
        }
        let mut fields = vec![freq.build(), every.build()];
        if self.freq == "weekly" {
            let short = [
                words::weekday_mon(EN),
                words::weekday_tue(EN),
                words::weekday_wed(EN),
                words::weekday_thu(EN),
                words::weekday_fri(EN),
                words::weekday_sat(EN),
                words::weekday_sun(EN),
            ];
            let mut days: Vec<wire::RoomOption> = WEEKDAY_TOKENS
                .iter()
                .zip(short)
                .map(|(token, label)| blocks::option(token, &label, self.weekdays.contains(token)))
                .collect();
            days.rotate_left(b.door.first_weekday().clamp(1, 7) as usize - 1);
            fields.push(
                form::choice(
                    &mut b.sel,
                    "weekday",
                    &words::field_on_days(EN),
                    wire::RoomChoiceStyle::Days,
                    days,
                )
                .build(),
            );
        }
        fields.push(
            form::choice(
                &mut b.sel,
                "repeat_ends",
                &words::field_repeat_ends(EN),
                wire::RoomChoiceStyle::Radio,
                vec![
                    blocks::option("never", &words::ends_never(EN), self.ends == "never"),
                    blocks::option("on", &words::ends_on_date(EN), self.ends == "on"),
                    blocks::option("after", &words::ends_after(EN), self.ends == "after"),
                ],
            )
            .build(),
        );
        match self.ends.as_str() {
            "on" => {
                let day = b.ui.fields.value("until").unwrap_or("").to_owned();
                fields.push(
                    form::moment(
                        &mut b.sel,
                        b.door,
                        "until",
                        &words::ends_on_date(EN),
                        form::When::Day(&day),
                    )
                    .inline_with_previous()
                    .build(),
                );
            }
            "after" => {
                let count =
                    b.ui.fields
                        .value("count")
                        .and_then(|text| text.trim().parse::<u64>().ok())
                        .unwrap_or(0);
                let times = words::field_count(EN, count);
                let mut after = form::text(
                    &mut b.sel,
                    &mut b.ui.fields,
                    "count",
                    &words::ends_after(EN),
                    wire::RoomTextKind::Number,
                    "",
                    6,
                )
                .suffix(&times)
                .inline_with_previous();
                if let Some(error) = number_error(&b.ui.fields, COUNT) {
                    after = after.error(&error);
                }
                fields.push(after.build());
            }
            _ => {}
        }
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::custom_repeat_done(EN),
                save: Handler::Tag("repeat:done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("repeat:cancel".to_owned()),
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        );
        let mut content = vec![form::form(fields, Vec::new(), Save::Explicit(save))];
        if let Some(rule) = self.rule(&b.ui.fields) {
            content.push(blocks::prose(&words::calendar_repeat_rule(EN, &rule)));
        }
        room(wire::RoomKind::Sheet, key)
            .title(&words::custom_repeat_title(EN))
            .ready(content)
            .build()
    }

    /// Answers the sheet's own tags; `None` for any other tag, which leaves the sheet as it was.
    pub(super) fn on(
        slot: &mut Option<Self>,
        e: &mut Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Heard> {
        const TAGS: [&str; 8] = [
            "freq",
            "weekday",
            "repeat_ends",
            "interval",
            "count",
            "until",
            "repeat:cancel",
            "repeat:done",
        ];
        if !TAGS.contains(&tag) {
            return None;
        }
        let Some(sheet) = slot else {
            return Some(Heard::Closed);
        };
        match tag {
            "repeat:cancel" => {
                *slot = None;
                return Some(Heard::Closed);
            }
            "repeat:done" => {
                if !sheet.touched {
                    *slot = None;
                    return Some(Heard::Closed);
                }
                let Some(rule) = sheet.rule(&e.ui.fields) else {
                    let said = [INTERVAL, COUNT]
                        .into_iter()
                        .any(|number| number_error(&e.ui.fields, number).is_some());
                    return Some(Heard::Open(if said {
                        Outcome::default()
                    } else {
                        Outcome::refuse(&words::repeat_unfinished(EN))
                    }));
                };
                *slot = None;
                return Some(Heard::Rule(rule));
            }
            _ => {}
        }
        sheet.touched = true;
        match (tag, input) {
            ("freq", Input::Option(opt)) => opt.clone_into(&mut sheet.freq),
            ("repeat_ends", Input::Option(opt)) => opt.clone_into(&mut sheet.ends),
            ("weekday", Input::Option(opt)) => {
                if let Some(token) = WEEKDAY_TOKENS.iter().find(|token| **token == opt.as_str()) {
                    if sheet.weekdays.contains(token) {
                        sheet.weekdays.retain(|day| day != token);
                    } else {
                        sheet.weekdays.push(token);
                        sheet
                            .weekdays
                            .sort_by_key(|day| WEEKDAY_TOKENS.iter().position(|t| t == day));
                    }
                }
            }
            ("until", Input::Moment(day)) => {
                if let Some(field) = e.ui.fields.get_mut("until") {
                    field.set(day.get(..10).unwrap_or(day));
                }
            }
            _ => {}
        }
        Some(Heard::Open(Outcome::default()))
    }
}
