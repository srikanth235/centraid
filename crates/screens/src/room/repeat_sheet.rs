use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::money::repeats::{Mode, payment_days};
use centraid_vault::time::recurrence::{RecurrenceAnchor, next_due};
use centraid_vault::time::rrule::{DAY_TOKENS, DayRule, Freq, ParsedRrule, parse};

use super::blocks;
use super::calendar::{parse_ymd, shift_month};
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::Handler;
use crate::kit::civil::{self, ymd_to_days};
use crate::strings::{Locale, calendar as words, fill, money, reminders, shared};

const EN: Locale = Locale::En;

/// The Custom repeat sheet an event, a reminder and a payment share. Every, the end date and the
/// count live in the form's own fields.
pub(super) struct RepeatSheet {
    freq: String,
    /// `BYDAY` tokens in the board's Monday-first order.
    weekdays: Vec<&'static str>,
    ends: String,
    touched: bool,
    /// The parts of the opened rule the sheet has no control for, kept while its frequency stands.
    opened: Option<ParsedRrule>,
    /// What the next one counts from, which only a reminder asks.
    next_one: Option<NextOne>,
    /// What only a payment asks and shows.
    payment: Option<Payment>,
    month_day: Option<i64>,
}

struct NextOne {
    anchor: RecurrenceAnchor,
    /// The reminder's due, or today when it has none.
    due: String,
}

pub(super) struct Payment {
    pub name: String,
    pub amount: String,
    pub mode: Mode,
    /// The day the rule counts from.
    pub starts_on: String,
    /// The first day a payment may still land on.
    pub from: String,
}

/// How a payment repeats and what happens on its day.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Plan {
    pub rule: String,
    pub mode: Mode,
}

impl Payment {
    fn next_three(&self, b: &mut Build<'_>, rule: &str) -> Vec<wire::RoomBlock> {
        let today = b.door.today();
        let rows: Vec<wire::RoomBlock> =
            payment_days(rule, &self.starts_on, &self.from, "9999-12-31", 3)
                .into_iter()
                .map(|day| {
                    blocks::still_row(
                        &mut b.sel,
                        &format!("repeat/next/{day}"),
                        &civil::short(EN, &day, &today),
                    )
                    .amount(&self.amount, wire::RoomTone::Neutral)
                    .into_block()
                })
                .collect();
        let mut content = Vec::new();
        if !rows.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/repeat/next", &money::repeat_next(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        content.push(blocks::footnote(&money::repeat_bank(EN)));
        content
    }
}

/// What a tag did to the open sheet.
pub(super) enum Heard {
    /// The sheet stays; the outcome says anything there is to say.
    Open(Box<Outcome>),
    Closed,
    /// Done, with the rule to keep and what its next one counts from.
    Rule(String, RecurrenceAnchor),
    Payment(Plan),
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

fn weekday_token(day: &str) -> Option<&'static str> {
    parse_ymd(day).map(|(y, m, d)| {
        WEEKDAY_TOKENS[usize::try_from((ymd_to_days(y, m, d) + 3).rem_euclid(7)).unwrap_or(0)]
    })
}

impl RepeatSheet {
    /// The sheet over `rule`, or a weekly repeat on the start's weekday when there is none.
    pub(super) fn open(
        rule: Option<&str>,
        start_day: &str,
        fields: &mut super::field::Fields,
    ) -> Self {
        let parsed = rule.and_then(parse);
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
            None => (
                "weekly",
                1,
                weekday_token(start_day).into_iter().collect(),
                "never",
            ),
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
            opened: parsed,
            next_one: None,
            payment: None,
            month_day: None,
        }
    }

    /// Asks what happens on the day of a payment, and shows the days that come next.
    pub(super) fn paying(mut self, payment: Payment) -> Self {
        if self.weekdays.is_empty() {
            self.weekdays.extend(weekday_token(&payment.starts_on));
        }
        self.payment = Some(payment);
        self.touched = true;
        self
    }

    fn payment_day(&self) -> i64 {
        let kept = self
            .opened
            .as_ref()
            .and_then(|rule| rule.by_month_day.first().copied());
        let start = self
            .payment
            .as_ref()
            .and_then(|payment| civil::day_of_month_of(&payment.starts_on));
        self.month_day
            .or(kept)
            .or(start.map(i64::from))
            .unwrap_or(1)
    }

    /// A payment's rule leaves out the day its start already gives, so it follows a changed start.
    fn payment_rule(&self, mut rule: ParsedRrule) -> ParsedRrule {
        let Some(payment) = &self.payment else {
            return rule;
        };
        let start = weekday_token(&payment.starts_on);
        if rule.freq == Freq::Weekly
            && self.weekdays.first().copied() == start
            && self.weekdays.len() == 1
        {
            rule.by_day.clear();
        }
        rule.by_month_day.clear();
        let day = self.payment_day();
        let given = civil::day_of_month_of(&payment.starts_on).map(i64::from);
        if rule.freq == Freq::Monthly && Some(day) != given {
            rule.by_month_day.push(day);
        }
        rule
    }

    /// Asks what the next one counts from, for a reminder due on `due`.
    pub(super) fn asking_next(mut self, anchor: RecurrenceAnchor, due: &str) -> Self {
        self.next_one = Some(NextOne {
            anchor,
            due: due.to_owned(),
        });
        self
    }

    fn anchor(&self) -> RecurrenceAnchor {
        self.next_one
            .as_ref()
            .map_or(RecurrenceAnchor::Scheduled, |next| next.anchor)
    }

    fn counts_from_done(&self) -> bool {
        self.anchor() == RecurrenceAnchor::Completion
    }

    /// The rule the sheet stands for, or `None` while a number in it does not read.
    fn rule(&self, fields: &super::field::Fields) -> Option<String> {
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
        let kept = self
            .opened
            .clone()
            .filter(|rule| rule.freq == freq && !self.counts_from_done());
        let by_day = if self.counts_from_done() {
            Vec::new()
        } else if freq == Freq::Weekly {
            self.weekdays
                .iter()
                .filter_map(|token| DAY_TOKENS.iter().position(|day| day == token))
                .map(|day| DayRule {
                    ordinal: None,
                    day: u8::try_from(day).unwrap_or(0),
                })
                .collect()
        } else {
            kept.as_ref()
                .map(|rule| rule.by_day.clone())
                .unwrap_or_default()
        };
        let kept = kept.as_ref();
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
            self.payment_rule(ParsedRrule {
                freq,
                interval: number(INTERVAL)?,
                count,
                until,
                wkst: kept.and_then(|rule| rule.wkst),
                by_day,
                by_month_day: kept.map(|r| r.by_month_day.clone()).unwrap_or_default(),
                by_month: kept.map(|r| r.by_month.clone()).unwrap_or_default(),
                by_year_day: kept.map(|r| r.by_year_day.clone()).unwrap_or_default(),
                by_week_no: kept.map(|r| r.by_week_no.clone()).unwrap_or_default(),
                by_set_pos: kept.map(|r| r.by_set_pos.clone()).unwrap_or_default(),
            })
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
            .filter(|(code, _)| self.payment.is_none() || *code != "daily")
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
        if self.freq == "weekly" && !self.counts_from_done() {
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
        if self.payment.is_some() && self.freq == "monthly" {
            let held = self.payment_day();
            let mut on = form::choice(
                &mut b.sel,
                "month_day",
                &money::repeat_on(EN),
                wire::RoomChoiceStyle::Menu,
                (1..=31)
                    .map(|day: u32| {
                        blocks::option(
                            &day.to_string(),
                            &fill(&money::repeat_the(EN), &[("day", &civil::ordinal(day))]),
                            i64::from(day) == held,
                        )
                    })
                    .collect(),
            );
            if held > 28 {
                on = on.hint(&money::repeat_short_month(EN));
            }
            fields.push(on.build());
        }
        if let Some(next) = &self.next_one {
            fields.push(
                form::choice(
                    &mut b.sel,
                    "next_one",
                    &reminders::repeat_next_one(EN),
                    wire::RoomChoiceStyle::Radio,
                    vec![
                        wire::RoomOption {
                            meta: self.on_schedule(next, interval),
                            ..blocks::option(
                                RecurrenceAnchor::Scheduled.as_str(),
                                &reminders::repeat_from_date(EN),
                                !self.counts_from_done(),
                            )
                        },
                        wire::RoomOption {
                            meta: self.after_done(interval),
                            ..blocks::option(
                                RecurrenceAnchor::Completion.as_str(),
                                &reminders::repeat_from_done(EN),
                                self.counts_from_done(),
                            )
                        },
                    ],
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
                    blocks::option(
                        "after",
                        &if self.ends == "after" {
                            words::ends_after(EN)
                        } else {
                            words::ends_after_times(EN)
                        },
                        self.ends == "after",
                    ),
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
        if let Some(payment) = &self.payment {
            let asks = payment.mode == Mode::Ask;
            fields.push(
                form::choice(
                    &mut b.sel,
                    "when_due",
                    &money::repeat_when(EN),
                    wire::RoomChoiceStyle::Radio,
                    vec![
                        wire::RoomOption {
                            meta: money::repeat_auto_meta(EN),
                            ..blocks::option("auto", &money::repeat_auto(EN), !asks)
                        },
                        wire::RoomOption {
                            meta: money::repeat_ask_meta(EN),
                            ..blocks::option("ask", &money::repeat_ask(EN), asks)
                        },
                    ],
                )
                .build(),
            );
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
        let mut content = Vec::new();
        if let Some(payment) = &self.payment {
            content.push(
                blocks::still_row(&mut b.sel, "repeat/payment", &payment.name)
                    .amount(&payment.amount, wire::RoomTone::Neutral)
                    .into_block(),
            );
        }
        content.push(form::form(fields, Vec::new(), Save::Explicit(save)));
        if let Some(rule) = self.rule(&b.ui.fields) {
            match (&self.payment, &self.next_one) {
                (Some(payment), _) => content.extend(payment.next_three(b, &rule)),
                (None, Some(next)) => {
                    content.push(blocks::prose(&says(b.door, &rule, next.anchor, &next.due)));
                }
                (None, None) => {
                    content.push(blocks::prose(&words::calendar_repeat_rule(EN, &rule)));
                }
            }
        }
        let title = if self.next_one.is_some() || self.payment.is_some() {
            reminders::field_repeat(EN)
        } else {
            words::custom_repeat_title(EN)
        };
        room(wire::RoomKind::Sheet, key)
            .title(&title)
            .ready(content)
            .build()
    }

    /// The days the repeat lands on, "Monday and Thursday, whenever you tick it".
    fn on_schedule(&self, next: &NextOne, interval: u64) -> String {
        let day = next.due.get(..10).unwrap_or_default();
        let days = match self.freq.as_str() {
            "daily" => return reminders::repeat_every_days(EN, interval),
            "monthly" => match civil::day_of_month_of(day) {
                Some(day) => fill(
                    &reminders::repeat_the_day(EN),
                    &[("day", &civil::ordinal(day))],
                ),
                None => return String::new(),
            },
            "yearly" => civil::yearly(EN, &format!("--{}", day.get(5..).unwrap_or_default())),
            _ if self.weekdays.is_empty() => civil::weekday_full(EN, day),
            _ => words::and_list(
                EN,
                &self
                    .weekdays
                    .iter()
                    .map(|token| words::weekday_named(EN, token))
                    .collect::<Vec<_>>(),
            ),
        };
        fill(&reminders::repeat_whenever(EN), &[("days", &days)])
    }

    fn after_done(&self, interval: u64) -> String {
        match self.freq.as_str() {
            "daily" => reminders::repeat_days_after(EN, interval),
            "monthly" => reminders::repeat_months_after(EN, interval),
            "yearly" => reminders::repeat_years_after(EN, interval),
            _ => reminders::repeat_weeks_after(EN, interval),
        }
    }

    /// Answers the sheet's own tags; `None` for any other tag, which leaves the sheet as it was.
    pub(super) fn on(
        slot: &mut Option<Self>,
        e: &mut Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Heard> {
        const TAGS: [&str; 11] = [
            "freq",
            "next_one",
            "weekday",
            "repeat_ends",
            "interval",
            "count",
            "until",
            "month_day",
            "when_due",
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
                    return Some(Heard::Open(Box::new(if said {
                        Outcome::default()
                    } else {
                        Outcome::refuse(&words::repeat_unfinished(EN))
                    })));
                };
                let anchor = sheet.anchor();
                let mode = sheet.payment.as_ref().map(|payment| payment.mode);
                *slot = None;
                return Some(match mode {
                    Some(mode) => Heard::Payment(Plan { rule, mode }),
                    None => Heard::Rule(rule, anchor),
                });
            }
            _ => {}
        }
        sheet.touched = true;
        match (tag, input) {
            ("freq", Input::Option(opt)) => opt.clone_into(&mut sheet.freq),
            ("next_one", Input::Option(opt)) => {
                if let Some(next) = &mut sheet.next_one {
                    next.anchor = RecurrenceAnchor::from_stored(Some(opt));
                }
            }
            ("month_day", Input::Option(opt)) => {
                if let Ok(day) = opt.parse::<i64>() {
                    sheet.month_day = Some(day);
                }
            }
            ("when_due", Input::Option(opt)) => {
                if let Some(payment) = &mut sheet.payment {
                    payment.mode = if opt == "ask" { Mode::Ask } else { Mode::Auto };
                }
            }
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
        Some(Heard::Open(Box::default()))
    }
}

/// "Every Monday and Thursday. Next: Thursday 5 November.", for a reminder due on the local `due`.
pub(super) fn says(door: &dyn Door, rule: &str, anchor: RecurrenceAnchor, due: &str) -> String {
    let every = super::schedule_words::repeat_from(EN, rule, anchor);
    let now = centraid_vault::clock::format_iso_ms(door.now_ms());
    let next = door
        .time_zone()
        .or_else(|| centraid_vault::time::FireZone::named("Etc/UTC").ok())
        .and_then(|zone| next_due(rule, due, &zone, anchor, &now));
    let sentence = match (&next, anchor) {
        (None, _) => reminders::repeat_says_last(EN),
        (Some(_), RecurrenceAnchor::Scheduled) => reminders::repeat_says_next(EN),
        (Some(_), RecurrenceAnchor::Completion) => reminders::repeat_says_next_done(EN),
    };
    let day = next.map_or_else(String::new, |next| {
        civil::long(EN, next.get(..10).unwrap_or(&next), &door.today())
    });
    fill(&sentence, &[("repeat", &every), ("day", &day)])
}
